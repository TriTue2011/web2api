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

/// Sổ mới của quản trị, đã cài module và xác nhận thiết bị.
async fn mo_so() -> (Tam, AppState) {
    let tam = Tam::tao(&["chitieu"]);
    let st = tam.trang_thai();
    assert_eq!(qt(&st, "POST", CAI, json!({"cau_hinh": {}})).await.0, 200);
    xac_nhan(&st).await;
    (tam, st)
}

async fn ghi(st: &AppState, viec: &str, ts: Value) -> (u16, Value) {
    lam(st, KHOA_QT, "ghi", viec, ts).await
}

async fn doc(st: &AppState, viec: &str, ts: Value) -> Value {
    lam(st, KHOA_QT, "doc", viec, ts).await.1
}

/// Hôm nay theo giờ nhà, cùng thước với máy chủ (`NHA`); lấy ngày UTC sẽ lệch kỳ vào đầu tháng.
fn hom_nay_nha() -> chrono::NaiveDate {
    chrono::Utc::now().with_timezone(&chrono_tz::Asia::Ho_Chi_Minh).date_naive()
}

/// Ngày có ngày-trong-tháng cho trước, cách đây hơn một tháng, dạng YYYY-MM-DD.
fn ngay_cach(ngay: u32) -> String {
    use chrono::Datelike;
    (35..70)
        .map(|n| hom_nay_nha() - chrono::TimeDelta::days(n))
        .find(|d| d.day() == ngay)
        .expect("ngày")
        .to_string()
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
        (json!({"hu": "không có", "so_tien": 1}), "các hũ này: Thiết Yếu"),
        (json!({"hu": "thuc_an", "so_tien": 1}), "Không rõ hũ"),
        (json!({"hu": "___", "so_tien": 1}), "Không rõ hũ"),
        // Viết có gạch nối vẫn là hũ đó: qua được bước tìm hũ, dừng ở bước số tiền.
        (json!({"hu": "thiet_yeu", "so_tien": 0}), "từ 1 đồng"),
        (json!({"hu": "gia-dinh-cho-di", "so_tien": 0}), "từ 1 đồng"),
        (json!({"so_tien": 50_000, "ghi_chu": "tiền rau"}), "thiếu hũ. Các hũ: Thiết Yếu"),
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
    // Khoản ghi hồi tố 62 ngày trước không thay ngày mở sổ nên chưa đủ dữ liệu ba kỳ.
    assert!(doc("de_xuat", json!({})).await["co_du_lieu_ba_ky"] == false);

    for (viec, ts) in [("cong_ty_tam_ung", json!({"so_tien": 500, "mo_ta": "ứng"})), ("cong_ty_chi", json!({"so_tien": 700, "mo_ta": "vé"}))] {
        assert_eq!(ghi(viec, ts).await.0, 200);
    }
    let (_, v) = ghi("giai_chi", json!({})).await;
    assert_eq!((&v["so_du"], &v["giai_chi"][0]["so_du"], &v["giao_dich"]), (&json!(0), &json!(-200), &json!([])), "{v}");
    assert_eq!(ghi("giai_chi", json!({})).await.0, 502);
    assert_eq!(ghi("cong_ty_xoa", json!({"id": 1})).await.0, 502, "đã giải chi thì không xoá được");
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

#[tokio::test]
async fn doi_ngay_bat_dau_ky_gan_lai_nhan_cac_khoan_da_ghi() {
    let (_tam, st) = mo_so().await;
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 10_000_000, "ngay_bat_dau": 1})).await.0, 200);
    let ngay = ngay_cach(15);
    let thang_cu = ngay[..7].to_string();
    let thang_moi = {
        use chrono::Months;
        chrono::NaiveDate::parse_from_str(&ngay, "%Y-%m-%d")
            .expect("ngày")
            .checked_sub_months(Months::new(1))
            .expect("tháng trước")
            .format("%Y-%m")
            .to_string()
    };
    let luc = format!("{ngay}T12:00:00+07:00");
    let (_, v) = ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 123_000, "ngay": ngay})).await;
    assert_eq!(v["thang"], thang_cu, "{v}");
    assert_eq!(ghi(&st, "thu_nhap_them", json!({"mo_ta": "thưởng", "so_tien": 500_000})).await.0, 200);
    assert_eq!(ghi(&st, "chi_phi_dac_biet", json!({"mo_ta": "đặc biệt", "so_tien": 200_000})).await.0, 200);
    // Cố định thu nhập thêm và chi phí đặc biệt vào cùng ngày 15 (giờ nhà, trước mốc 16) với nhãn
    // kỳ cũ: đổi ngày bắt đầu kỳ phải dời cả ba khoản bất kể ngày chạy test.
    {
        let kho = rusqlite::Connection::open(st.cau_hinh.data_dir.join("du_lieu/chi-tieu/chi_tieu.db")).expect("kho");
        for bang in ["thu_nhap_them", "chi_phi_dac_biet"] {
            let sua = kho
                .execute(&format!("UPDATE {bang} SET thoi_gian=?1, thang=?2"), rusqlite::params![luc, thang_cu])
                .expect("dời ngày");
            assert_eq!(sua, 1, "{bang}");
        }
    }
    let v = doc(&st, "xem_ngan_sach", json!({"thang": thang_cu.clone()})).await;
    assert_eq!(
        (v["thu_nhap_them"].as_array().map(Vec::len), v["chi_phi_dac_biet"].as_array().map(Vec::len)),
        (Some(1), Some(1)),
        "{v}"
    );

    // Kỳ bắt đầu ngày 16: cả ba khoản ngày 15 chuyển sang kỳ tháng trước và biến khỏi kỳ cũ.
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"ngay_bat_dau": 16})).await.0, 200);
    assert_eq!(doc(&st, "xem_lich_su", json!({"thang": thang_moi.clone()})).await["tong_tien"], 123_000);
    assert_eq!(doc(&st, "xem_lich_su", json!({"thang": thang_cu.clone()})).await["tong_tien"], 0);
    let v = doc(&st, "xem_ngan_sach", json!({"thang": thang_moi})).await;
    assert_eq!(
        (v["thu_nhap_them"].as_array().map(Vec::len), v["chi_phi_dac_biet"].as_array().map(Vec::len)),
        (Some(1), Some(1)),
        "{v}"
    );
    let v = doc(&st, "xem_ngan_sach", json!({"thang": thang_cu})).await;
    assert_eq!(
        (v["thu_nhap_them"].as_array().map(Vec::len), v["chi_phi_dac_biet"].as_array().map(Vec::len)),
        (Some(0), Some(0)),
        "{v}"
    );
}

#[tokio::test]
async fn sua_chi_ngay_bo_trong_giu_nguyen_ngay_cu() {
    let (_tam, st) = mo_so().await;
    let ngay = ngay_cach(15);
    let thang = ngay[..7].to_string();
    let (_, v) = ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 200_000, "ghi_chu": "cũ", "ngay": ngay})).await;
    let id = v["id"].clone();
    let thoi_gian_cu = doc(&st, "xem_lich_su", json!({"thang": thang.clone()})).await["giao_dich"][0]["thoi_gian"].clone();
    for trong in ["", "   "] {
        let (ma, v) = ghi(&st, "sua_chi", json!({"id": id, "ghi_chu": "Tiền điện", "ngay": trong})).await;
        assert_eq!((ma, &v["da_sua"]), (200, &json!(true)), "{v}");
        let v = doc(&st, "xem_lich_su", json!({"thang": thang.clone()})).await;
        assert_eq!(
            (&v["so_luong"], &v["tong_tien"], &v["giao_dich"][0]["ghi_chu"], &v["giao_dich"][0]["thoi_gian"]),
            (&json!(1), &json!(200_000), &json!("Tiền điện"), &thoi_gian_cu),
            "{v}"
        );
    }
    // Yêu cầu chỉ có `ngay` trống vẫn được nhận như trước, chỉ là không ghi đè ngày cũ.
    let (ma, v) = ghi(&st, "sua_chi", json!({"id": id, "ngay": ""})).await;
    assert_eq!((ma, &v["da_sua"]), (200, &json!(true)), "{v}");
    let v = doc(&st, "xem_lich_su", json!({"thang": thang})).await;
    assert_eq!(v["giao_dich"][0]["thoi_gian"], thoi_gian_cu, "{v}");
}

#[tokio::test]
async fn doi_luong_khong_tinh_lai_thu_nhap_ky_truoc() {
    let (_tam, st) = mo_so().await;
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 10_000_000, "ngay_bat_dau": 1})).await.0, 200);
    let cu = (chrono::Utc::now() - chrono::TimeDelta::days(62)).format("%Y-%m-%d").to_string();
    assert_eq!(ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 100_000, "ngay": cu})).await.0, 200);
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 20_000_000})).await.0, 200);

    let v = doc(&st, "thong_ke", json!({"so_ky": 3})).await;
    assert_eq!((&v["ky"][0]["thu_nhap"], &v["ky"][2]["thu_nhap"]), (&json!(10_000_000), &json!(20_000_000)), "{v}");
    let thang_cu = v["ky"][0]["thang"].clone();
    let v = doc(&st, "xem_ngan_sach", json!({"thang": thang_cu})).await;
    assert_eq!((&v["luong"], &v["thu_nhap_ky"]), (&json!(10_000_000), &json!(10_000_000)), "{v}");
}

#[tokio::test]
async fn doi_luong_cung_ngay_bat_dau_khong_ghi_nguoc_luong_cu() {
    use chrono::{Datelike, Months};
    let (_tam, st) = mo_so().await;
    let nay = hom_nay_nha();
    let dau = nay.with_day(1).expect("đầu tháng");
    let ky_truoc = dau.checked_sub_months(Months::new(1)).expect("kỳ trước").format("%Y-%m").to_string();

    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 10_000_000, "ngay_bat_dau": 1})).await.0, 200);
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 20_000_000, "ngay_bat_dau": 1})).await.0, 200);
    assert_eq!(doc(&st, "xem_ngan_sach", json!({"thang": ky_truoc})).await["luong"], 10_000_000);
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 15_000_000, "ngay_bat_dau": 10})).await.0, 200);
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"ngay_bat_dau": 1})).await.0, 200);

    let v = doc(&st, "xem_ngan_sach", json!({"thang": ky_truoc})).await;
    assert_eq!((&v["luong"], &v["thu_nhap_ky"]), (&json!(10_000_000), &json!(10_000_000)), "{v}");
}

#[tokio::test]
async fn de_xuat_chia_theo_so_ky_that_co_du_lieu() {
    let (_tam, st) = mo_so().await;
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 10_000_000, "ngay_bat_dau": 1})).await.0, 200);
    // Chỉ kỳ trước có dữ liệu: chi Thiết Yếu 5 triệu trên thu nhập 10 triệu là 50%, không phải 50/3.
    // Ngày cuối kỳ trước suy từ nhãn kỳ hiện tại máy chủ trả (giờ nhà), không lấy ngày UTC:
    // lúc 01:00 ngày 01/05 giờ Việt Nam, UTC vẫn 30/04 nên ngày dựng theo UTC rơi sai kỳ.
    let cu = {
        let ky_nay = doc(&st, "xem_ngan_sach", json!({})).await["thang"].as_str().expect("kỳ").to_string();
        let dau_ky = chrono::NaiveDate::parse_from_str(&format!("{ky_nay}-01"), "%Y-%m-%d").expect("đầu kỳ");
        (dau_ky - chrono::TimeDelta::days(1)).format("%Y-%m-%d").to_string()
    };
    assert_eq!(ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 5_000_000, "ngay": cu})).await.0, 200);
    // Tuổi sổ thay đổi nhưng chỉ một kỳ có chi.
    let kho = rusqlite::Connection::open(st.cau_hinh.data_dir.join("du_lieu/chi-tieu/chi_tieu.db")).expect("kho");
    let cuoi_ky = chrono::NaiveDate::parse_from_str(&cu, "%Y-%m-%d").expect("cuối kỳ trước");
    for lui in 1..=3 {
        let ngay = cuoi_ky.checked_sub_months(chrono::Months::new(lui - 1)).expect("ngày tạo");
        let tao_luc = format!("{ngay}T12:00:00+07:00");
        assert_eq!(kho.execute("UPDATE so SET tao_luc=?1", [tao_luc]).expect("dời ngày tạo"), 1);
        let v = doc(&st, "de_xuat", json!({})).await;
        assert_eq!(v["co_du_lieu_ba_ky"], lui == 3, "{v}");
        assert!(v["de_xuat"].to_string().contains("1 kỳ gần đây chi trung bình 50.0%"), "{v}");
    }
    let ngay = cuoi_ky.checked_sub_months(chrono::Months::new(1)).expect("hai kỳ trước").to_string();
    let (_, v) = ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 3_000_000, "ngay": ngay})).await;
    assert_eq!(v["da_ghi"], true, "{v}");
    let v = doc(&st, "de_xuat", json!({})).await;
    assert_eq!(v["co_du_lieu_ba_ky"], true, "{v}");
    assert!(v["de_xuat"].to_string().contains("2 kỳ gần đây chi trung bình 40.0%"), "{v}");
}

#[tokio::test]
async fn de_xuat_khong_lay_khoan_hoi_to_lam_ngay_mo_so() {
    use chrono::{Datelike, Months};
    let (_tam, st) = mo_so().await;
    let dau = hom_nay_nha().with_day(1).expect("đầu kỳ");
    let truoc = |n| dau.checked_sub_months(Months::new(n)).expect("kỳ trước").to_string();
    let (ma, v) = ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 5_000_000, "ngay": truoc(2)})).await;
    assert_eq!((ma, &v["da_ghi"]), (200, &json!(true)), "{v}");

    // Khoản trước ngày mở sổ không dùng để đề xuất.
    let v = doc(&st, "de_xuat", json!({})).await;
    assert_eq!(v["co_du_lieu_ba_ky"], false, "{v}");
    assert!(!v["de_xuat"].to_string().contains("chi trung bình"), "{v}");
    assert_eq!(v["phan_bo"][0]["theo_chi_that"], 55.0, "{v}");

    // Khi sổ đã mở từ kỳ có khoản chi, chỉ kỳ đó góp vào trung bình.
    let kho = rusqlite::Connection::open(st.cau_hinh.data_dir.join("du_lieu/chi-tieu/chi_tieu.db")).expect("kho");
    for (lui, du) in [(2, false), (3, true)] {
        let tao_luc = format!("{}T12:00:00+07:00", truoc(lui));
        assert_eq!(kho.execute("UPDATE so SET tao_luc=?1", [tao_luc]).expect("dời ngày tạo"), 1);
        let v = doc(&st, "de_xuat", json!({})).await;
        assert_eq!(v["co_du_lieu_ba_ky"], du, "lùi {lui} kỳ: {v}");
        assert!(v["de_xuat"].to_string().contains("1 kỳ gần đây chi trung bình 50.0%"), "{v}");
    }
}

#[tokio::test]
async fn so_moi_co_chi_ky_nay_va_hoi_to_van_chua_du_ba_ky() {
    let (_tam, st) = mo_so().await;
    let cu = hom_nay_nha().checked_sub_months(chrono::Months::new(3)).expect("ba kỳ trước").to_string();
    for ngay in [cu, hom_nay_nha().to_string()] {
        let (ma, v) = ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 100_000, "ngay": ngay})).await;
        assert_eq!((ma, &v["da_ghi"]), (200, &json!(true)), "{v}");
    }
    let v = doc(&st, "de_xuat", json!({})).await;
    assert_eq!(v["co_du_lieu_ba_ky"], false, "{v}");
}

#[tokio::test]
async fn chi_cua_hu_da_an_duoc_bu_de_tong_con_lai_khop() {
    let (_tam, st) = mo_so().await;
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 10_000_000, "ngay_bat_dau": 1})).await.0, 200);
    assert_eq!(ghi(&st, "ghi_chi", json!({"hu": "Hưởng Thụ", "so_tien": 1_000_000})).await.0, 200);
    let hu = doc(&st, "xem_hu", json!({})).await["hu"].clone();
    let tim = |ten: &str| hu.as_array().expect("mảng").iter().find(|h| h["ten"] == ten).expect("hũ")["id"].clone();
    assert_eq!(ghi(&st, "xoa_hu", json!({"id": tim("Hưởng Thụ")})).await.0, 200);
    // Tổng tỷ lệ trở lại 100% bằng cách tăng Thiết Yếu từ 55% lên 65%.
    assert_eq!(ghi(&st, "sua_hu", json!({"id": tim("Thiết Yếu"), "ty_le": 65})).await.0, 200);

    let v = doc(&st, "xem_ngan_sach", json!({})).await;
    let tong_hu: i64 = v["hu"].as_array().expect("mảng").iter().map(|h| h["con_lai"].as_i64().expect("số")).sum();
    assert_eq!((&v["tong_con_lai"], tong_hu), (&json!(9_000_000), 9_000_000), "{v}");
}

#[tokio::test]
async fn chi_cua_hu_da_an_vuot_tong_van_giu_phan_am() {
    let (_tam, st) = mo_so().await;
    let (ma, v) = ghi(&st, "ghi_chi", json!({"hu": "Hưởng Thụ", "so_tien": 11_000_000, "xac_nhan_vuot_tong": true})).await;
    assert_eq!((ma, &v["da_ghi"]), (200, &json!(true)), "{v}");
    let hu = doc(&st, "xem_hu", json!({})).await["hu"].clone();
    let tim = |ten: &str| hu.as_array().expect("mảng").iter().find(|h| h["ten"] == ten).expect("hũ")["id"].clone();
    assert_eq!(ghi(&st, "xoa_hu", json!({"id": tim("Hưởng Thụ")})).await.0, 200);
    assert_eq!(ghi(&st, "sua_hu", json!({"id": tim("Thiết Yếu"), "ty_le": 65})).await.0, 200);

    let v = doc(&st, "xem_ngan_sach", json!({})).await;
    let tong_hu: i64 = v["hu"].as_array().expect("mảng").iter().map(|h| h["con_lai"].as_i64().expect("số")).sum();
    assert_eq!(v["tong_da_chi"], 11_000_000, "{v}");
    assert_eq!((&v["tong_con_lai"], tong_hu), (&json!(-1_000_000), -1_000_000), "{v}");
    assert!(!v["canh_bao"].to_string().contains("Chi phí đặc biệt"), "{v}");
}

#[tokio::test]
async fn chi_dac_biet_va_chi_hu_an_cung_thieu_tien_bu() {
    let (_tam, st) = mo_so().await;
    let (_, v) = ghi(&st, "ghi_chi", json!({"hu": "Hưởng Thụ", "so_tien": 1_000_000})).await;
    assert_eq!(v["da_ghi"], true, "{v}");
    let hu = doc(&st, "xem_hu", json!({})).await["hu"].clone();
    let tim = |ten: &str| hu.as_array().expect("mảng").iter().find(|h| h["ten"] == ten).expect("hũ")["id"].clone();
    assert_eq!(ghi(&st, "xoa_hu", json!({"id": tim("Hưởng Thụ")})).await.0, 200);
    assert_eq!(ghi(&st, "sua_hu", json!({"id": tim("Thiết Yếu"), "ty_le": 65})).await.0, 200);
    let (_, v) = ghi(&st, "chi_phi_dac_biet", json!({"mo_ta": "khoản giả", "so_tien": 12_000_000})).await;
    assert_eq!(v["da_ghi"], true, "{v}");

    let v = doc(&st, "xem_ngan_sach", json!({})).await;
    let tong_hu: i64 = v["hu"].as_array().expect("mảng").iter().map(|h| h["con_lai"].as_i64().expect("số")).sum();
    assert_eq!((&v["tong_con_lai"], tong_hu), (&json!(-3_000_000), -3_000_000), "{v}");
    assert_eq!(v["tong_da_chi"], 1_000_000, "{v}");
    assert!(
        v["canh_bao"].as_array().expect("mảng").iter().filter_map(Value::as_str)
            .any(|d| d.contains("Chi phí đặc biệt") && d.contains("còn 2.000.000 đ chưa có chỗ bù")),
        "{v}"
    );
}

#[tokio::test]
async fn hu_da_nhuong_het_han_muc_hieu_luc_thi_canh_bao() {
    let (_tam, st) = mo_so().await;
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 10_000_000, "ngay_bat_dau": 1})).await.0, 200);
    // Thiết Yếu chi 6,1 triệu, vượt hạn mức 5,5 triệu: Hưởng Thụ nhường 600.000.
    assert_eq!(ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 6_100_000})).await.0, 200);
    // Hưởng Thụ chi đúng 400.000 còn lại của hạn mức hiệu lực: còn 0, dùng 100%, chạm hết hạn mức
    // hiệu lực nên trạng thái là vượt hạn mức như khi dùng hết hạn mức không phải nhường.
    let (_, v) = ghi(&st, "ghi_chi", json!({"hu": "Hưởng Thụ", "so_tien": 400_000})).await;
    assert_eq!(
        (&v["con_lai"], &v["ty_le_da_dung_phan_tram"], &v["trang_thai"]),
        (&json!(0), &json!(100.0), &json!("vuot_han_muc")),
        "{v}"
    );
    let v = doc(&st, "xem_canh_bao", json!({})).await;
    assert!(v["canh_bao"].to_string().contains("Hưởng Thụ"), "{v}");
}

#[tokio::test]
async fn hu_duoc_bu_van_canh_bao_moc_tren_mot_tram_phan_tram() {
    let (_tam, st) = mo_so().await;
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 1_000_000, "nguong": [1.2]})).await.0, 200);
    let (ma, v) = ghi(&st, "ghi_chi", json!({"hu": "Hưởng Thụ", "so_tien": 150_000})).await;
    assert_eq!(ma, 200, "{v}");
    assert_eq!(
        (&v["duoc_bu"], &v["con_lai"], &v["ty_le_da_dung_phan_tram"], &v["trang_thai"]),
        (&json!(50_000), &json!(0), &json!(100.0), &json!("vuot_han_muc")),
        "{v}"
    );
    for ra in [v, doc(&st, "xem_canh_bao", json!({})).await] {
        assert!(
            ra["canh_bao"].as_array().expect("mảng").iter().filter_map(Value::as_str)
                .any(|d| d.contains("Hưởng Thụ") && d.contains("chạm ngưỡng 120%")),
            "{ra}"
        );
    }
}

#[tokio::test]
async fn canh_bao_dung_moc_mot_tram_muoi_phan_tram() {
    let (_tam, st) = mo_so().await;
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 1_000_000, "nguong": [0.65, 1.1]})).await.0, 200);
    let (ma, v) = ghi(&st, "ghi_chi", json!({"hu": "Hưởng Thụ", "so_tien": 109_999})).await;
    assert_eq!(ma, 200, "{v}");
    assert!(!v["canh_bao"].to_string().contains("110%"), "{v}");
    let (ma, v) = ghi(&st, "ghi_chi", json!({"hu": "Hưởng Thụ", "so_tien": 1})).await;
    assert_eq!((ma, &v["duoc_bu"]), (200, &json!(10_000)), "{v}");
    for ra in [v, doc(&st, "xem_canh_bao", json!({})).await] {
        assert!(
            ra["canh_bao"].as_array().expect("mảng").iter().filter_map(Value::as_str)
                .any(|d| d.contains("Hưởng Thụ") && d.contains("chạm ngưỡng 65%, 110%")),
            "{ra}"
        );
    }
    let (ma, v) = ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 990_000, "xac_nhan_vuot_tong": true})).await;
    assert_eq!(ma, 200, "{v}");
    assert!(
        v["canh_bao"].as_array().expect("mảng").iter().filter_map(Value::as_str)
            .any(|d| d.contains("vượt tổng ngân sách kỳ") && d.contains("chạm ngưỡng 65%, 110%")),
        "{v}"
    );
}

#[tokio::test]
async fn canh_bao_tong_theo_tung_nguong_da_dat() {
    let (_tam, st) = mo_so().await;
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 1_000_000, "ngay_bat_dau": 1, "nguong": [0.65, 0.8, 1.0]})).await.0, 200);
    assert_eq!(ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 850_000})).await.0, 200);
    let dong_tong = |v: &Value| {
        v["canh_bao"]
            .as_array()
            .expect("mảng")
            .iter()
            .filter_map(Value::as_str)
            .find(|d| d.contains("tổng ngân sách kỳ"))
            .expect("dòng tổng")
            .to_string()
    };
    // Dùng 85%: dòng tổng liệt kê đúng hai mốc đã chạm là 65% và 80%.
    let dong = dong_tong(&doc(&st, "xem_canh_bao", json!({})).await);
    assert!(dong.contains("chạm ngưỡng 65%, 80%)"), "{dong}");
    // Đổi ngưỡng giữa thành 90% thì cùng mức chi chỉ còn chạm mốc 65%.
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"nguong": [0.65, 0.9, 1.0]})).await.0, 200);
    let dong = dong_tong(&doc(&st, "xem_canh_bao", json!({})).await);
    assert!(dong.contains("chạm ngưỡng 65%)") && !dong.contains("90%"), "{dong}");
    // Chi vượt tổng: câu báo vượt vẫn kèm đủ các mốc đã chạm.
    assert_eq!(
        ghi(&st, "ghi_chi", json!({"hu": "Thiết Yếu", "so_tien": 200_000, "xac_nhan_vuot_tong": true})).await.0,
        200
    );
    let dong = dong_tong(&doc(&st, "xem_canh_bao", json!({})).await);
    assert!(dong.contains("vượt tổng ngân sách kỳ") && dong.contains("chạm ngưỡng 65%, 90%, 100%"), "{dong}");
}

#[tokio::test]
async fn doi_ngay_bat_dau_gan_lai_nhan_lich_su_luong() {
    let (_tam, st) = mo_so().await;
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 20_000_000, "ngay_bat_dau": 1})).await.0, 200);
    // Lịch sử theo ngày hiệu lực gốc: 01/03 lương 10 triệu, 01/04 tăng lên 20 triệu.
    {
        let kho = rusqlite::Connection::open(st.cau_hinh.data_dir.join("du_lieu/chi-tieu/chi_tieu.db")).expect("kho");
        kho.execute("DELETE FROM luong_ky", []).expect("xoá lịch sử");
        for (ngay, luong) in [("2026-03-01", 10_000_000), ("2026-04-01", 20_000_000)] {
            kho.execute(
                "INSERT INTO luong_ky (so_id, ngay, luong) SELECT id, ?1, ?2 FROM so",
                rusqlite::params![ngay, luong],
            )
            .expect("ghi lịch sử");
        }
    }
    // Đổi ngày bắt đầu kỳ thành 10: kỳ chứa ngày 01/04 nay mang nhãn 03 và phải mang mức 20 triệu,
    // kỳ 02 mang mức 10 triệu; không còn mức nào chờ ở kỳ 04 để lương tự quay về mức cũ.
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"ngay_bat_dau": 10})).await.0, 200);
    assert_eq!(doc(&st, "xem_ngan_sach", json!({"thang": "2026-03"})).await["luong"], 20_000_000);
    assert_eq!(doc(&st, "xem_ngan_sach", json!({"thang": "2026-02"})).await["luong"], 10_000_000);
    // Đổi trở lại ngày 1: lịch sử gốc khôi phục nguyên vẹn, kỳ 03 về 10 triệu, kỳ 04 vẫn 20 triệu.
    // Đổi qua lại thêm một vòng nữa cũng không trôi mốc.
    for bd in [1, 10, 1] {
        assert_eq!(ghi(&st, "luu_cau_hinh", json!({"ngay_bat_dau": bd})).await.0, 200);
        let (ky03, ky04) = if bd == 1 { (10_000_000, 20_000_000) } else { (20_000_000, 20_000_000) };
        assert_eq!(doc(&st, "xem_ngan_sach", json!({"thang": "2026-03"})).await["luong"], ky03, "bd={bd}");
        assert_eq!(doc(&st, "xem_ngan_sach", json!({"thang": "2026-04"})).await["luong"], ky04, "bd={bd}");
    }
    // Điều chỉnh lương xuống 15 triệu: kỳ sau giữ 15 triệu, không quay về 20 triệu.
    assert_eq!(ghi(&st, "luu_cau_hinh", json!({"luong": 15_000_000})).await.0, 200);
    let ky_sau = {
        use chrono::{Datelike, Months};
        let dau = hom_nay_nha().with_day(1).expect("đầu tháng");
        dau.checked_add_months(Months::new(2)).expect("kỳ sau").format("%Y-%m").to_string()
    };
    assert_eq!(doc(&st, "xem_ngan_sach", json!({"thang": ky_sau})).await["luong"], 15_000_000);
}
