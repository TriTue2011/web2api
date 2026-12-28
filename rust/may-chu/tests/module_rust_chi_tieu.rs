#![forbid(unsafe_code)]
//! Sổ chi tiêu chạy bằng Rust: mỗi người một sổ, cổng vượt tổng, tệp hỏng không bị ghi đè.

mod chung_module;

use std::fs;
use std::os::unix::fs::PermissionsExt;

use chung_module::{KHOA_QT, Tam, goi, khoa_khach, qt};
use may_chu::AppState;
use may_chu::kho_web::bam_sha256;
use serde_json::{Value, json};

const CAI: &str = "/api/modules/chitieu/cai";

async fn lam(st: &AppState, khoa: &str, tb: &str, viec: &str, ts: Value) -> (u16, Value) {
    // Giãn lượt theo cửa sổ giới hạn thật (8 lệnh/5 giây), không tắt giới hạn hay tự thử lại lệnh ghi.
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    let duong = format!("/api/thiet-bi/chi_tieu.{tb}/hanh-dong");
    goi(st, "POST", &duong, Some(khoa), json!({"hanh_dong": viec, "tham_so": ts})).await
}

/// Hai khoá khách được dùng sổ chi tiêu.
fn hai_khach(tam: &Tam) -> [String; 2] {
    let a = khoa_khach(tam);
    let b = format!("w2a_{}", "b".repeat(43));
    let mut kho: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    kho["khoa"][0]["pham_vi"] = json!(["thiet_bi:ghi@chitieu"]);
    let mut hai = kho["khoa"][0].clone();
    hai["id"] = json!("kh_2");
    hai["bam"] = json!(bam_sha256(b.as_bytes()));
    kho["khoa"].as_array_mut().expect("mảng").push(hai);
    tam.ghi("khoa_khach.json", &kho);
    [a, b]
}

async fn xac_nhan(st: &AppState) {
    for (tb, rr) in [("doc", "doc"), ("ghi", "ghi")] {
        let (ma, v) = qt(st, "POST", &format!("/api/thiet-bi/chi_tieu.{tb}/xac-nhan"), json!({"rui_ro": rr})).await;
        assert_eq!(ma, 200, "{v}");
    }
}

#[tokio::test]
async fn moi_nguoi_mot_so_ke_ca_khi_quan_tri_duyet_ho() {
    let tam = Tam::tao(&["chitieu"]);
    let [a, b] = hai_khach(&tam);
    let st = tam.trang_thai();
    assert_eq!(goi(&st, "POST", CAI, None, json!({"cau_hinh": {}})).await.0, 401);
    assert_eq!(goi(&st, "POST", CAI, Some(&a), json!({"cau_hinh": {}})).await.0, 403);
    let (ma, v) = qt(&st, "POST", CAI, json!({"cau_hinh": {}})).await;
    assert_eq!(ma, 200, "{v}");
    let duong = "/api/thiet-bi/chi_tieu.ghi/hanh-dong";
    assert_eq!(goi(&st, "POST", duong, None, json!({"hanh_dong": "giai_chi", "tham_so": {}})).await.0, 401);

    // Chưa xác nhận thiết bị: khách phải chờ duyệt, tiền vào sổ của khách chứ không vào sổ người duyệt.
    let (ma, v) = lam(&st, &a, "ghi", "ghi_chi", json!({"hu": "hưởng", "so_tien": 70_001, "ghi_chu": "bí mật của A"})).await;
    assert_eq!(ma, 202, "{v}");
    let pd = v["phe_duyet_id"].as_str().expect("mã").to_string();
    let (_, v) = qt(&st, "GET", "/api/phe-duyet", Value::Null).await;
    assert!(!v.to_string().contains("70001") && !v.to_string().contains("bí mật của A"), "{v}");
    let bam = v.pointer("/phe_duyet/0/bam").or_else(|| v.pointer("/danh_sach/0/bam")).cloned().unwrap_or(Value::Null);
    let (ma, v) = qt(&st, "POST", &format!("/api/phe-duyet/{pd}/duyet"), json!({"bam": bam})).await;
    assert_eq!(ma, 200, "{v}");

    xac_nhan(&st).await;
    let (_, v) = lam(&st, &a, "doc", "xem_lich_su", json!({})).await;
    assert_eq!((&v["so_luong"], &v["tong_tien"], &v["giao_dich"][0]["hu"]), (&json!(1), &json!(70_001), &json!("Hưởng Thụ")), "{v}");
    let id = v["giao_dich"][0]["id"].clone();
    for khac in [b.as_str(), KHOA_QT] {
        let (_, v) = lam(&st, khac, "doc", "xem_lich_su", json!({})).await;
        assert_eq!(v["so_luong"], 0, "{v}");
        for (viec, ts) in [
            ("sua_chi", json!({"id": id, "so_tien": 1})),
            ("xoa_chi", json!({"id": id})),
            ("tach_chi", json!({"id": id, "danh_sach": [{"hu": "Học Tập", "so_tien": 1}, {"hu": "Học Tập", "so_tien": 70_000}]})),
        ] {
            let (ma, v) = lam(&st, khac, "ghi", viec, ts).await;
            assert!(ma == 502 && v.to_string().contains("Không có"), "{viec}: {ma} {v}");
        }
    }
    // Hũ cũng thuộc riêng từng sổ.
    let (_, v) = lam(&st, &a, "doc", "xem_hu", json!({})).await;
    let hu_a = v["hu"][0]["id"].clone();
    for (viec, ts) in [("sua_hu", json!({"id": hu_a, "ten": "x"})), ("xoa_hu", json!({"id": hu_a}))] {
        assert_eq!(lam(&st, &b, "ghi", viec, ts).await.0, 502);
    }
    let (_, v) = qt(&st, "GET", "/api/nhat-ky?kenh=thiet_bi", Value::Null).await;
    assert!(v.to_string().contains("ghi_chi") && !v.to_string().contains("70001") && !v.to_string().contains("bí mật của A"), "{v}");
    let quyen = |t: &str| fs::metadata(st.cau_hinh.data_dir.join(t)).expect("tệp").permissions().mode() & 0o777;
    assert_eq!((quyen("du_lieu/chi-tieu"), quyen("du_lieu/chi-tieu/chi_tieu.db")), (0o700, 0o600));
}

#[tokio::test]
async fn ghi_sua_tach_va_cong_vuot_tong() {
    let tam = Tam::tao(&["chitieu"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": {}})).await.0, 200);
    xac_nhan(&st).await;
    let ghi = async |viec: &str, ts: Value| lam(&st, KHOA_QT, "ghi", viec, ts).await;
    let doc = async |viec: &str, ts: Value| lam(&st, KHOA_QT, "doc", viec, ts).await.1;
    assert_eq!(ghi("luu_cau_hinh", json!({"luong": 1_000_000, "ngay_bat_dau": 1, "nguong": [0.8, 0.5]})).await.0, 200);

    // Hưởng Thụ có hạn mức 100.000: chi 150.000 thì được bù 50.000 từ Dự Phòng.
    let (ma, v) = ghi("ghi_chi", json!({"hu": "huong thu", "so_tien": 150_000.0, "ghi_chu": "<b>phim</b>"})).await;
    assert_eq!((ma, &v["duoc_bu"], &v["bu_tu"][0]["ten"], &v["con_lai"]), (200, &json!(50_000), &json!("Dự Phòng & Tiết Kiệm"), &json!(0)), "{v}");
    let id = v["id"].clone();
    // Còn 850.000: khoản lớn hơn phải hỏi lại và chưa ghi gì.
    let (_, v) = ghi("ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 900_000})).await;
    assert_eq!((&v["can_xac_nhan"], &v["da_ghi"], &v["vuot_tong_neu_ghi"]), (&json!(true), &json!(false), &json!(50_000)), "{v}");
    assert_eq!(doc("xem_lich_su", json!({})).await["so_luong"], 1);
    let (_, v) = ghi("sua_chi", json!({"id": id, "so_tien": 1_000_001})).await;
    assert_eq!(v["can_xac_nhan"], true, "{v}");
    // Hai khoản cùng lúc, mỗi khoản một mình thì vừa, cộng lại thì vượt: chỉ một khoản được ghi.
    let mot = || ghi("ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 500_000}));
    let (x, y) = tokio::join!(mot(), mot());
    assert_eq!([&x.1, &y.1].iter().filter(|v| v["da_ghi"] == true).count(), 1, "{x:?} {y:?}");

    for (ts, mong) in [
        (json!({"hu": "không có", "so_tien": 1}), "Các hũ"),
        (json!({"hu": "tiết", "so_tien": 0}), "từ 1 đồng"),
        (json!({"hu": "tiết", "so_tien": 1.5}), "từ 1 đồng"),
        (json!({"hu": "tiết", "so_tien": 1, "ghi_chu": "a".repeat(501)}), "quá dài"),
        (json!({"hu": "tiết", "so_tien": 1, "ngay": "2999-01-01"}), "không ở tương lai"),
        (json!({"hu": "t", "so_tien": 1}), "Không rõ hũ"),
    ] {
        let (ma, v) = ghi("ghi_chi", ts).await;
        assert!(ma == 502 && v.to_string().contains(mong), "{mong}: {ma} {v}");
    }
    let (_, v) = ghi("tach_chi", json!({"id": id, "danh_sach": [{"hu": "Học Tập", "so_tien": 50_000}, {"hu": "Hưởng Thụ", "so_tien": 99_999}]})).await;
    assert!(v.to_string().contains("phải bằng"), "{v}");
    let (ma, _) = ghi("tach_chi", json!({"id": id, "danh_sach": [{"hu": "Học Tập", "so_tien": 50_000}, {"hu": "Hưởng Thụ", "so_tien": 100_000}]})).await;
    assert_eq!(ma, 200);
    assert_eq!(doc("xem_lich_su", json!({})).await["tong_tien"], 650_000);

    // Xoá hũ còn khoản chi: tổng đã chi giữ nguyên, lịch sử vẫn đọc được tên.
    let hoc = doc("xem_hu", json!({})).await["hu"][2]["id"].clone();
    assert_eq!(ghi("xoa_hu", json!({"id": hoc})).await.0, 200);
    let v = doc("xem_ngan_sach", json!({})).await;
    assert_eq!((v["hu"].as_array().map(Vec::len), &v["tong_da_chi"]), (Some(5), &json!(650_000)), "{v}");
    assert!(v["canh_bao"].to_string().contains("tổng ngân sách kỳ"), "{v}");
    assert!(doc("xem_lich_su", json!({})).await.to_string().contains("Học Tập"));
    assert_eq!(doc("thong_ke", json!({"so_ky": 2})).await["ky"][1]["tong_chi"], 650_000);
    assert_eq!(lam(&st, KHOA_QT, "doc", "xem_ngan_sach", json!({"thang": "2026-13"})).await.0, 502);

    // Khoản của ngày đã qua vào đúng kỳ của nó.
    let cu = (chrono::Utc::now() - chrono::TimeDelta::days(62)).format("%Y-%m-%d").to_string();
    let (_, v) = ghi("ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 7, "ngay": cu})).await;
    assert_eq!(v["thang"], cu[..7], "{v}");
    assert_eq!(doc("xem_lich_su", json!({"thang": &cu[..7]})).await["tong_tien"], 7);
    assert!(doc("de_xuat", json!({})).await["co_du_lieu_ba_ky"] == true);

    for (viec, ts) in [("cong_ty_tam_ung", json!({"so_tien": 500, "mo_ta": "ứng"})), ("cong_ty_chi", json!({"so_tien": 700, "mo_ta": "vé"}))] {
        assert_eq!(ghi(viec, ts).await.0, 200);
    }
    let (_, v) = ghi("giai_chi", json!({})).await;
    assert_eq!((&v["so_du"], &v["giai_chi"][0]["so_du"], &v["giao_dich"]), (&json!(0), &json!(-200), &json!([])), "{v}");
    assert_eq!(ghi("giai_chi", json!({})).await.0, 502);
    assert_eq!(ghi("cong_ty_xoa", json!({"id": 1})).await.0, 502, "đã giải chi thì không xoá được");
}

async fn xem_so(st: &AppState, khoa: &str, viec: &str, ts: Value) -> Value {
    let (ma, v) = lam(st, khoa, "doc", viec, ts).await;
    assert_eq!(ma, 200, "{viec}: {v}");
    v
}

async fn ghi_so(st: &AppState, khoa: &str, viec: &str, ts: Value) -> Value {
    let (ma, v) = lam(st, khoa, "ghi", viec, ts).await;
    assert_eq!(ma, 200, "{viec}: {v}");
    assert_eq!(v["ok"], true, "{viec}: {v}");
    v
}

async fn ma_moi_cua(st: &AppState, khoa: &str, chu: &str) -> String {
    let v = ghi_so(st, khoa, "nhan_chia_se", json!({})).await;
    assert_eq!(v["trang_thai"], "cho");
    assert_eq!(v["co_loi_moi"], true);
    let moi = v["loi_moi"].as_array().expect("danh sách lời mời").iter()
        .find(|m| m["nguoi_moi"] == chu).expect("đúng người mời");
    let ma = moi["ma_loi_moi"].as_str().expect("mã lời mời là chuỗi");
    assert!(!ma.trim().is_empty());
    ma.to_string()
}

fn ba_khach_chia_se(tam: &Tam) -> [String; 3] {
    let [a, b] = hai_khach(tam);
    let c = format!("w2a_{}", "c".repeat(43));
    let mut kho: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    let mut ba = kho["khoa"][1].clone();
    ba["id"] = json!("kh_3");
    ba["bam"] = json!(bam_sha256(c.as_bytes()));
    kho["khoa"].as_array_mut().expect("mảng").push(ba);
    tam.ghi("khoa_khach.json", &kho);
    [a, b, c]
}

#[tokio::test]
async fn chia_se_can_khoa_va_dung_pham_vi() {
    let tam = Tam::tao(&["chitieu"]);
    let [a, _] = hai_khach(&tam);
    let mut kho: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    kho["khoa"][0]["pham_vi"] = json!(["thiet_bi:doc@chitieu"]);
    tam.ghi("khoa_khach.json", &kho);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": {}})).await.0, 200);
    xac_nhan(&st).await;
    let duong = "/api/thiet-bi/chi_tieu.ghi/hanh-dong";
    for (viec, ts) in [
        ("moi_chia_se", json!({"nguoi_duoc_moi": "kh_2"})),
        ("nhan_chia_se", json!({"xac_nhan": true, "ma_loi_moi": "mã thử"})),
        ("roi_chia_se", json!({})),
    ] {
        let than = json!({"hanh_dong": viec, "tham_so": ts});
        assert_eq!(goi(&st, "POST", duong, None, than).await.0, 401, "{viec}");
        assert_eq!(lam(&st, &a, "ghi", viec, ts).await.0, 403, "{viec}");
    }
}

#[tokio::test]
async fn nhan_dong_thoi_khong_tao_chuoi_chia_se() {
    let tam = Tam::tao(&["chitieu"]);
    let [a, b, c] = ba_khach_chia_se(&tam);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": {}})).await.0, 200);
    xac_nhan(&st).await;
    for (khoa, tien) in [(&a, 11_001), (&b, 22_002), (&c, 33_003)] {
        ghi_so(&st, khoa, "ghi_chi", json!({"hu": "Học Tập", "so_tien": tien})).await;
    }
    ghi_so(&st, &a, "moi_chia_se", json!({"nguoi_duoc_moi": "kh_2"})).await;
    ghi_so(&st, &b, "moi_chia_se", json!({"nguoi_duoc_moi": "kh_3"})).await;
    let ab = ma_moi_cua(&st, &b, "kh_1").await;
    let bc = ma_moi_cua(&st, &c, "kh_2").await;
    let (x, y) = tokio::join!(
        lam(&st, &b, "ghi", "nhan_chia_se", json!({"xac_nhan": true, "ma_loi_moi": ab})),
        lam(&st, &c, "ghi", "nhan_chia_se", json!({"xac_nhan": true, "ma_loi_moi": bc})),
    );
    assert!(matches!((x.0, y.0), (200, 502) | (502, 200)), "{x:?} {y:?}");
    let (thang, thua, ma_thua, tong_b, tong_c) = if x.0 == 200 {
        (&x.1, &c, &bc, 11_001, 33_003)
    } else {
        (&y.1, &b, &ab, 22_002, 22_002)
    };
    assert_eq!(thang["ok"], true);
    assert_eq!(lam(&st, thua, "ghi", "nhan_chia_se", json!({"xac_nhan": true, "ma_loi_moi": ma_thua})).await.0, 502);
    drop(st);
    let st = tam.trang_thai();
    for (khoa, tong) in [(&a, 11_001), (&b, tong_b), (&c, tong_c)] {
        let v = xem_so(&st, khoa, "xem_lich_su", json!({})).await;
        assert_eq!(v["so_luong"], 1);
        assert_eq!(v["tong_tien"], tong);
    }
}

#[tokio::test]
async fn duyet_ho_loi_moi_khong_doi_nguoi_moi() {
    let tam = Tam::tao(&["chitieu"]);
    let [a, b] = hai_khach(&tam);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": {}})).await.0, 200);
    let (ma, v) = lam(&st, &a, "ghi", "moi_chia_se", json!({"nguoi_duoc_moi": "kh_2"})).await;
    assert_eq!(ma, 202, "{v}");
    let pd = v["phe_duyet_id"].as_str().expect("mã duyệt");
    let (ma, ds) = qt(&st, "GET", "/api/phe-duyet", Value::Null).await;
    assert_eq!(ma, 200, "{ds}");
    let bam = ds.pointer("/phe_duyet/0/bam").or_else(|| ds.pointer("/danh_sach/0/bam")).cloned().unwrap_or(Value::Null);
    let (ma, v) = qt(&st, "POST", &format!("/api/phe-duyet/{pd}/duyet"), json!({"bam": bam})).await;
    assert_eq!(ma, 200, "{v}");
    xac_nhan(&st).await;
    ghi_so(&st, &a, "ghi_chi", json!({"hu": "Học Tập", "so_tien": 41_001, "ghi_chu": "riêng một"})).await;
    let ma = ma_moi_cua(&st, &b, "kh_1").await;
    let nhan = json!({"xac_nhan": true, "ma_loi_moi": ma});
    for khoa in [a.as_str(), KHOA_QT] {
        let (trang_thai, loi) = lam(&st, khoa, "ghi", "nhan_chia_se", nhan.clone()).await;
        assert_eq!(trang_thai, 502);
        assert!(!loi.to_string().contains(&ma));
        assert!(!loi.to_string().contains("riêng một"));
    }
    assert_eq!(xem_so(&st, &b, "xem_lich_su", json!({})).await["tong_tien"], 0);
    ghi_so(&st, &b, "nhan_chia_se", nhan).await;
    assert_eq!(xem_so(&st, &b, "xem_lich_su", json!({})).await["tong_tien"], 41_001);
    assert_eq!(xem_so(&st, KHOA_QT, "xem_lich_su", json!({})).await["tong_tien"], 0);
}

#[tokio::test]
async fn loi_moi_cho_khong_lo_trang_thai_va_xac_nhan_vuot_gan_dung_so() {
    let tam = Tam::tao(&["chitieu"]);
    let [a, b] = hai_khach(&tam);
    let c = format!("w2a_{}", "c".repeat(43));
    let mut kho: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    let mut ba = kho["khoa"][1].clone();
    ba["id"] = json!("kh_3");
    ba["bam"] = json!(bam_sha256(c.as_bytes()));
    kho["khoa"].as_array_mut().expect("mảng").push(ba);
    tam.ghi("khoa_khach.json", &kho);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": {}})).await.0, 200);
    xac_nhan(&st).await;

    // B được hỏi xác nhận vượt tổng trên sổ riêng của B.
    assert_eq!(lam(&st, &b, "ghi", "luu_cau_hinh", json!({"luong": 1000, "ngay_bat_dau": 1})).await.0, 200);
    let khoan = json!({"hu": "Thiết Yếu", "so_tien": 2000, "ghi_chu": "riêng của B"});
    let (_, v) = lam(&st, &b, "ghi", "ghi_chi", khoan.clone()).await;
    assert_eq!((&v["can_xac_nhan"], &v["da_ghi"]), (&json!(true), &json!(false)), "{v}");

    // A và C cùng mời B: lời mời chờ không chặn nhau, đáp mời không kèm mã thứ tự.
    for khoa in [&a, &c] {
        let (ma, v) = lam(&st, khoa, "ghi", "moi_chia_se", json!({"nguoi_duoc_moi": "kh_2"})).await;
        assert_eq!((ma, &v["da_moi"]), (200, &json!(true)), "{v}");
        assert!(v.get("ma_loi_moi").is_none(), "{v}");
    }
    let (_, v) = lam(&st, &b, "ghi", "nhan_chia_se", json!({})).await;
    let ds = v["loi_moi"].as_array().expect("danh sách lời mời").clone();
    assert_eq!(ds.len(), 2, "{v}");
    let ma_a = ds.iter().find(|x| x["nguoi_moi"] == "kh_1").expect("lời mời của A")["ma_loi_moi"].clone();
    assert!(ma_a.is_string(), "{ma_a}");
    let (ma, v) = lam(&st, &b, "ghi", "nhan_chia_se", json!({"xac_nhan": true, "ma_loi_moi": ma_a})).await;
    assert_eq!((ma, &v["da_nhan"]), (200, &json!(true)), "{v}");

    // Xác nhận của sổ riêng B không ghi khoản vào sổ A: hỏi lại, A chưa có khoản nào.
    let mut xac_nhan_khoan = khoan.clone();
    xac_nhan_khoan["xac_nhan_vuot_tong"] = json!(true);
    let (_, v) = lam(&st, &b, "ghi", "ghi_chi", xac_nhan_khoan.clone()).await;
    assert_eq!((&v["can_xac_nhan"], &v["da_ghi"]), (&json!(true), &json!(false)), "{v}");
    let (_, v) = lam(&st, &a, "doc", "xem_lich_su", json!({})).await;
    assert_eq!(v["so_luong"], 0, "{v}");
    // Xác nhận lại khi đã biết sổ đang dùng là sổ A thì mới ghi.
    let (_, v) = lam(&st, &b, "ghi", "ghi_chi", xac_nhan_khoan).await;
    assert_eq!(v["da_ghi"], true, "{v}");
    let (_, v) = lam(&st, &a, "doc", "xem_lich_su", json!({})).await;
    assert_eq!(v["so_luong"], 1, "{v}");

    // C mời B lúc B đang chung sổ với A vẫn thành công như mọi lời mời khác, không dò được trạng thái;
    // A rời thì lời mời đó hết hiệu lực, B không nhận lại được.
    let (ma, v) = lam(&st, &c, "ghi", "moi_chia_se", json!({"nguoi_duoc_moi": "kh_2"})).await;
    assert_eq!((ma, &v["da_moi"]), (200, &json!(true)), "{v}");
    let (_, v) = lam(&st, &b, "ghi", "nhan_chia_se", json!({})).await;
    let ma_c = v["loi_moi"].as_array().expect("danh sách lời mời").iter()
        .find(|x| x["nguoi_moi"] == "kh_3").expect("lời mời của C")["ma_loi_moi"].clone();
    assert_eq!(lam(&st, &a, "ghi", "roi_chia_se", json!({})).await.0, 200);
    assert_eq!(lam(&st, &b, "ghi", "nhan_chia_se", json!({"xac_nhan": true, "ma_loi_moi": ma_c})).await.0, 502);
}

#[tokio::test]
async fn hai_nguoi_chung_so_khi_ca_hai_dong_y() {
    let tam = Tam::tao(&["chitieu"]);
    let [a, b] = hai_khach(&tam);
    // Người thứ ba luôn bị cách ly.
    let c = format!("w2a_{}", "c".repeat(43));
    let mut kho: Value = serde_json::from_str(&tam.doc("khoa_khach.json")).expect("JSON");
    let mut ba = kho["khoa"][1].clone();
    ba["id"] = json!("kh_3");
    ba["bam"] = json!(bam_sha256(c.as_bytes()));
    kho["khoa"].as_array_mut().expect("mảng").push(ba);
    tam.ghi("khoa_khach.json", &kho);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": {}})).await.0, 200);
    xac_nhan(&st).await;
    let ghi = async |khoa: &str, viec: &str, ts: Value| lam(&st, khoa, "ghi", viec, ts).await;
    let doc = async |khoa: &str, viec: &str, ts: Value| lam(&st, khoa, "doc", viec, ts).await.1;

    // Dữ liệu phân biệt rõ cho từng người trước khi mời.
    assert_eq!(ghi(&a, "them_hu", json!({"ten": "Hũ riêng A", "ty_le": 0})).await.0, 200);
    assert_eq!(ghi(&b, "them_hu", json!({"ten": "Hũ riêng B", "ty_le": 0})).await.0, 200);
    let (_, va) = ghi(&a, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 11_111, "ghi_chu": "của A"})).await;
    let id_a = va["id"].clone();
    assert_eq!(ghi(&b, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 22_222, "ghi_chu": "của B"})).await.0, 200);
    assert_eq!(ghi(&c, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 33_333, "ghi_chu": "của C"})).await.0, 200);
    assert_eq!(doc(&b, "xem_lich_su", json!({})).await["tong_tien"], 22_222);

    // Tự mời và sai người nhận đều hỏng; mời không tự cấp quyền.
    assert_eq!(ghi(&a, "moi_chia_se", json!({"nguoi_duoc_moi": "kh_1"})).await.0, 502);
    assert_eq!(ghi(&a, "moi_chia_se", json!({"nguoi_duoc_moi": "kh_2"})).await.0, 200);
    let v = doc(&b, "xem_lich_su", json!({})).await;
    assert_eq!(v["tong_tien"], 22_222, "đang chờ thì B vẫn chỉ thấy sổ riêng: {v}");
    assert!(!v.to_string().contains("của A"));
    assert_eq!(ghi(&c, "nhan_chia_se", json!({"xac_nhan": true})).await.0, 502, "sai người không nhận thay được");
    assert_eq!(ghi(&a, "nhan_chia_se", json!({"xac_nhan": true})).await.0, 502);
    // Người được mời biết tối thiểu để nhận lời, không lộ nội dung tài chính.
    let (_, v) = ghi(&b, "nhan_chia_se", json!({})).await;
    assert_eq!(v["co_loi_moi"], true, "{v}");
    let ma_loi_moi = v["ma_loi_moi"].clone();
    assert!(ma_loi_moi.as_i64().is_some_and(|m| m >= 1), "{v}");
    assert!(!v.to_string().contains("11111") && !v.to_string().contains("của A"), "{v}");
    assert_eq!(doc(&b, "xem_lich_su", json!({})).await["tong_tien"], 22_222, "chưa nhận thì chưa chung");

    // Nhận lời: hai người cùng đọc, ghi trên sổ của A; sổ riêng B không lộ cho A.
    let (ma, v) = ghi(&b, "nhan_chia_se", json!({"xac_nhan": true, "ma_loi_moi": ma_loi_moi})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(ghi(&b, "nhan_chia_se", json!({"xac_nhan": true, "ma_loi_moi": ma_loi_moi})).await.0, 502, "không nhận lặp");
    for khoa in [&a, &b] {
        let v = doc(khoa, "xem_lich_su", json!({})).await;
        assert_eq!(v["tong_tien"], 11_111, "{v}");
        assert!(v.to_string().contains("của A") && !v.to_string().contains("của B"), "{v}");
        assert!(doc(khoa, "xem_hu", json!({})).await.to_string().contains("Hũ riêng A"));
        assert!(!doc(khoa, "xem_hu", json!({})).await.to_string().contains("Hũ riêng B"));
        for viec in ["xem_ngan_sach", "thong_ke", "de_xuat", "xem_canh_bao", "xem_cong_ty"] {
            let v = doc(khoa, viec, json!({})).await;
            assert!(!v.to_string().contains("22222") && !v.to_string().contains("của B"), "{viec}: {v}");
        }
    }
    assert_eq!(doc(&b, "xem_ngan_sach", json!({})).await["tong_da_chi"], 11_111);
    // B ghi vào sổ chung, A thấy ngay.
    assert_eq!(ghi(&b, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 4_444, "ghi_chu": "B ghi chung"})).await.0, 200);
    let v = doc(&a, "xem_lich_su", json!({})).await;
    assert_eq!(v["tong_tien"], 15_555, "{v}");
    // Xung đột cặp và chuỗi chia sẻ bị chặn.
    assert_eq!(ghi(&a, "moi_chia_se", json!({"nguoi_duoc_moi": "kh_3"})).await.0, 502);
    assert_eq!(ghi(&c, "moi_chia_se", json!({"nguoi_duoc_moi": "kh_2"})).await.0, 502);
    // Người thứ ba và quản trị vẫn cách ly, kể cả dùng ID của sổ chung.
    for khoa in [&c, KHOA_QT] {
        let v = doc(khoa, "xem_lich_su", json!({})).await;
        assert!(!v.to_string().contains("của A") && !v.to_string().contains("B ghi chung"), "{v}");
        for (viec, ts) in [
            ("sua_chi", json!({"id": id_a, "so_tien": 1})),
            ("xoa_chi", json!({"id": id_a})),
            ("tach_chi", json!({"id": id_a, "danh_sach": [{"hu": "Học Tập", "so_tien": 1}, {"hu": "Học Tập", "so_tien": 11_110}]})),
        ] {
            assert_eq!(ghi(khoa, viec, ts).await.0, 502, "{viec}");
        }
    }
    assert_eq!(doc(&a, "xem_lich_su", json!({})).await["tong_tien"], 15_555, "dữ liệu gốc không đổi");
    // Quyền giữ qua mở lại kho.
    let st2 = tam.trang_thai();
    let (_, v) = lam(&st2, &b, "doc", "xem_lich_su", json!({})).await;
    assert_eq!(v["tong_tien"], 15_555, "{v}");

    // B rời: trở về sổ riêng cũ nguyên vẹn, A giữ sổ gốc, lời mời cũ không dùng lại được.
    assert_eq!(ghi(&b, "roi_chia_se", json!({})).await.0, 200);
    let v = doc(&b, "xem_lich_su", json!({})).await;
    assert_eq!(v["tong_tien"], 22_222, "{v}");
    assert!(doc(&b, "xem_hu", json!({})).await.to_string().contains("Hũ riêng B"));
    assert_eq!(doc(&a, "xem_lich_su", json!({})).await["tong_tien"], 15_555);
    assert_eq!(ghi(&b, "nhan_chia_se", json!({"xac_nhan": true})).await.0, 502, "lời mời cũ không khôi phục quyền");
    // Mời lại, nhận lại, rồi phía chủ rời.
    assert_eq!(ghi(&a, "moi_chia_se", json!({"nguoi_duoc_moi": "kh_2"})).await.0, 200);
    assert_eq!(ghi(&b, "nhan_chia_se", json!({"xac_nhan": true, "ma_loi_moi": ma_loi_moi})).await.0, 502, "mã lời mời cũ không nhận được lời mới");
    let ma_moi = ghi(&b, "nhan_chia_se", json!({})).await.1["ma_loi_moi"].clone();
    assert_ne!(ma_moi, ma_loi_moi);
    assert_eq!(ghi(&b, "nhan_chia_se", json!({"xac_nhan": true, "ma_loi_moi": ma_moi})).await.0, 200);
    assert_eq!(doc(&b, "xem_lich_su", json!({})).await["tong_tien"], 15_555);
    assert_eq!(ghi(&a, "roi_chia_se", json!({})).await.0, 200);
    assert_eq!(doc(&b, "xem_lich_su", json!({})).await["tong_tien"], 22_222);
    assert_eq!(doc(&a, "xem_lich_su", json!({})).await["tong_tien"], 15_555);
    assert_eq!(doc(&c, "xem_lich_su", json!({})).await["tong_tien"], 33_333);
}

#[tokio::test]
async fn tep_hong_khong_bi_ghi_de() {
    let tam = Tam::tao(&["chitieu"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": {}})).await.0, 200);
    xac_nhan(&st).await;
    let tep = st.cau_hinh.data_dir.join("du_lieu/chi-tieu/chi_tieu.db");
    let hong = "không phải sqlite ".repeat(300);
    fs::write(&tep, &hong).expect("ghi");
    let (ma, v) = lam(&st, KHOA_QT, "ghi", "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 1})).await;
    assert!(ma == 502 && v.to_string().contains("bị hỏng"), "{v}");
    assert_eq!(fs::read_to_string(&tep).expect("đọc"), hong);
}
