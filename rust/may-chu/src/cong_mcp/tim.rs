//! «Tìm rồi chạy» cho cổng `/mcp` (kế hoạch W2A mục 19a). Khi số công cụ đang bật vượt ngưỡng, `tools/list` chỉ bày hai
//! công cụ bao ngoài thay vì cả danh sách; mô hình tìm bằng chữ rồi mới chạy:
//!
//! - `tim_cong_cu` {truy_van, so_luong?} → định nghĩa đầy đủ (tên, mô tả, lược đồ tham số) của vài công cụ khớp nhất.
//! - `goi_cong_cu` {ten, tham_so?} → chạy đúng công cụ đó.
//!
//! BA QUYẾT ĐỊNH (chốt trước khi viết):
//! 1. Khuôn mẫu: cách `cong_cu.rs` khai báo công cụ (`mo_ta_cong_cu`, `kiem_tham_so`, `goi_cong_cu`) và cách `mod.rs`
//!    đi qua một đường duy nhất: kiểm tên → kiểm tham số → giữ chỗ đồng thời → kiểm lại khoá → chạy → làm sạch đầu ra.
//! 2. Hợp đồng: ngưỡng là số công cụ ĐANG BẬT (mặc định 12, `WEB2API_MCP_NGUONG_TIM`); chỉ khi số đó LỚN HƠN ngưỡng mới
//!    đổi chế độ. Tên lạ, công cụ đang tắt, tên bao ngoài lồng nhau đều trả đúng lỗi «Công cụ không có» (-32602) như gọi
//!    thẳng một tên lạ. `tim_cong_cu` không có kết quả thì trả danh sách rỗng kèm tên mọi công cụ đang bật, không phải lỗi.
//! 3. Điểm đấu nối: `mod.rs::tools/list` (đổi danh sách), `mod.rs::xu_ly_goi_cong_cu` (bóc `goi_cong_cu` thành tên + tham số
//!    thật rồi đi CÙNG đường với gọi thẳng), `cong_cu::goi_cong_cu` (nhánh `tim_cong_cu`). Danh sách cũ chỉ còn dùng khi dưới ngưỡng.
//!
//! BẤT BIẾN AN TOÀN: `goi_cong_cu` KHÔNG có đường chạy riêng. Nó chỉ đổi tên và tham số, mọi cổng phía sau (tên phải nằm
//! trong `CONG_CU_TEN` và đang bật, kiểm tham số, giữ chỗ đồng thời, kiểm lại khoá sát lúc chạy, làm sạch đầu ra, kiểm
//! toán) là mã dùng chung với gọi thẳng, nên không thể gọi được thứ mà gọi thẳng không gọi được.
//!
//! Xếp hạng: `module_rust/tro_ly/xep_hang.rs` có sẵn bộ chấm BM25 chịu gõ sai nhưng hàm là `pub(super)` trong module
//! riêng tư của trợ lý (ngoài vùng của gói này), nên đây là bản rút gọn cùng thuật toán và cùng ngưỡng giống chữ. Nếu
//! A mở `xep_hang` ra `pub(crate)` thì nên dùng chung và xoá phần chấm điểm ở đây.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::quan_tri::tien_ich::bo_dau;

use super::CauHinhMcp;
use super::cong_cu::{
    CAU_DAU_RA, CONG_CU_TEN, dang_bat, kiem_chuoi_tham_so, kiem_so_nguyen_tham_so, mo_ta_cong_cu, tao_annotations,
    tao_schema,
};

pub(crate) const TIM: &str = "tim_cong_cu";
pub(crate) const GOI: &str = "goi_cong_cu";
/// Số công cụ đang bật mà vượt mức này thì `tools/list` chỉ bày cặp tìm + gọi. Lý do ở phần đo trong thông điệp commit.
pub(crate) const NGUONG_MAC_DINH: usize = 12_usize;

const TRAN_TRUY_VAN: usize = 200_usize;
const KET_QUA_MAC_DINH: i64 = 5_i64;
const KET_QUA_TOI_DA: i64 = 10_i64;
/// Tên công cụ nhắc ba lần trong tài liệu chấm điểm: gõ đúng tên phải thắng lời mô tả dài.
const TRONG_SO_TEN: usize = 3_usize;

const K1: f64 = 1.5_f64;
const B: f64 = 0.75_f64;
/// Từ gõ sai vẫn tính là từ kia khi giống nhau từ mức này; từ càng ngắn càng phải giống (cùng bảng với trợ lý).
const GIONG: [(usize, f64); 3] = [(2_usize, 1.0_f64), (4_usize, 0.75_f64), (7_usize, 0.7_f64)];
const GIONG_DAI: f64 = 0.65_f64;

/// Số công cụ đang bật theo cấu hình hiện tại.
pub(crate) fn so_dang_bat(cfg: &CauHinhMcp) -> usize {
    CONG_CU_TEN.iter().filter(|&&t| dang_bat(t, cfg)).count()
}

/// Có đang ở chế độ «tìm rồi chạy» không. Chỉ phụ thuộc cấu hình, nên `tools/list` và `tools/call` luôn nhất quán.
pub(crate) fn che_do_tim(cfg: &CauHinhMcp) -> bool {
    so_dang_bat(cfg) > cfg.nguong_tim_cong_cu
}

/// Hai khai báo bày ở `tools/list` khi ở chế độ tìm.
pub(crate) fn liet_ke_cap() -> Vec<Value> {
    let mut thuoc_tinh_tim = Map::new();
    thuoc_tinh_tim.insert(
        "truy_van".to_owned(),
        json!({"type": "string", "minLength": 1, "maxLength": TRAN_TRUY_VAN}),
    );
    thuoc_tinh_tim.insert(
        "so_luong".to_owned(),
        json!({"type": "integer", "minimum": 1, "maximum": KET_QUA_TOI_DA}),
    );
    let mut thuoc_tinh_goi = Map::new();
    thuoc_tinh_goi.insert("ten".to_owned(), json!({"type": "string", "pattern": "^[a-z][a-z0-9_]{0,63}$"}));
    thuoc_tinh_goi.insert("tham_so".to_owned(), json!({"type": "object"}));
    vec![
        json!({
            "name": TIM,
            "description": format!(
                "Tìm công cụ của cổng theo chữ (không dấu hoặc gõ sai nhẹ vẫn ra); trả định nghĩa đầy đủ của vài công cụ khớp nhất. Gọi trước, rồi chạy công cụ tìm được bằng {GOI}. {CAU_DAU_RA}"
            ),
            "inputSchema": tao_schema(thuoc_tinh_tim, &["truy_van"]),
            "annotations": tao_annotations(true, false, true, false),
        }),
        json!({
            "name": GOI,
            "description": format!(
                "Chạy một công cụ đã tìm thấy bằng {TIM}: ten = tên công cụ, tham_so = tham số đúng theo lược đồ của nó. Cùng kiểm quyền, giới hạn và nhật ký như gọi thẳng công cụ đó."
            ),
            "inputSchema": tao_schema(thuoc_tinh_goi, &["ten"]),
            "annotations": tao_annotations(false, false, false, false),
        }),
    ]
}

/// Bóc lời gọi `goi_cong_cu`: trả (tên thật, tham số thật). Chỉ kiểm hình dạng của lớp bao; tên thật có hợp lệ, đang bật
/// hay không do ĐƯỜNG CHUNG kiểm (cùng lỗi với gọi thẳng một tên lạ), không kiểm riêng ở đây.
pub(crate) fn mo_goi(args: Option<&Value>) -> Result<(String, Option<Value>), String> {
    let map = match args {
        None | Some(Value::Null) => return Err("thiếu tham số: ten".to_owned()),
        Some(Value::Object(m)) => m,
        Some(_) => return Err("arguments phải là đối tượng".to_owned()),
    };
    for k in map.keys() {
        if k != "ten" && k != "tham_so" {
            return Err(format!("tham số lạ: {}", k.chars().take(40_usize).collect::<String>()));
        }
    }
    let Some(ten) = map.get("ten").and_then(Value::as_str) else {
        return Err("thiếu tham số: ten".to_owned());
    };
    match map.get("tham_so") {
        None | Some(Value::Null) => Ok((ten.to_owned(), None)),
        Some(v @ Value::Object(_)) => Ok((ten.to_owned(), Some(v.clone()))),
        Some(_) => Err("tham_so phải là đối tượng".to_owned()),
    }
}

/// Kiểm tham số của `tim_cong_cu` (cùng cách viết với `cong_cu::kiem_tham_so`).
pub(crate) fn kiem_tham_so(args: Option<&Value>) -> Result<Map<String, Value>, String> {
    let map = match args {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => return Err("arguments phải là đối tượng".to_owned()),
    };
    for k in map.keys() {
        if k != "truy_van" && k != "so_luong" {
            return Err(format!("tham số lạ: {}", k.chars().take(40_usize).collect::<String>()));
        }
    }
    let Some(tv) = map.get("truy_van") else {
        return Err("thiếu tham số: truy_van".to_owned());
    };
    kiem_chuoi_tham_so("truy_van", tv, |s| {
        let so_ky_tu = s.trim().chars().count();
        if (1_usize..=TRAN_TRUY_VAN).contains(&so_ky_tu) {
            Ok(())
        } else {
            Err("độ dài ngoài 1..200")
        }
    })?;
    if let Some(v) = map.get("so_luong") {
        kiem_so_nguyen_tham_so("so_luong", v, 1_i64, KET_QUA_TOI_DA)?;
    }
    Ok(map)
}

/// Chạy `tim_cong_cu`. Chỉ xét công cụ ĐANG BẬT, nên công cụ tắt không bao giờ lộ ra ở đây.
pub(crate) fn thuc_hien(cfg: &CauHinhMcp, args: &Map<String, Value>) -> Map<String, Value> {
    let truy_van = args.get("truy_van").and_then(Value::as_str).unwrap_or_default();
    let so_luong = args
        .get("so_luong")
        .and_then(Value::as_i64)
        .unwrap_or(KET_QUA_MAC_DINH)
        .clamp(1_i64, KET_QUA_TOI_DA) as usize;

    let bat: Vec<(&'static str, Value)> = CONG_CU_TEN
        .iter()
        .filter(|&&t| dang_bat(t, cfg))
        .filter_map(|&t| mo_ta_cong_cu(t).map(|d| (t, d)))
        .collect();
    let tai_lieu: Vec<Vec<String>> = bat.iter().map(|(t, d)| tu_cua_cong_cu(t, d)).collect();
    let diem = cham(&tach_tu(truy_van), &tai_lieu);
    let mut thu_tu: Vec<usize> = (0_usize..bat.len()).filter(|&i| diem[i] > 0.0_f64).collect();
    thu_tu.sort_by(|&a, &b| diem[b].total_cmp(&diem[a]));
    thu_tu.truncate(so_luong);

    let mut ra = Map::new();
    ra.insert(
        "cong_cu".to_owned(),
        Value::Array(thu_tu.iter().map(|&i| bat[i].1.clone()).collect()),
    );
    ra.insert("tong_so_cong_cu".to_owned(), json!(bat.len()));
    if thu_tu.is_empty() {
        // Không khớp thì cho mô hình thấy toàn bộ tên để tự chọn lại; tên thôi, không kèm lược đồ.
        ra.insert(
            "ten_cong_cu".to_owned(),
            Value::Array(bat.iter().map(|(t, _)| json!(t)).collect()),
        );
    }
    ra
}

/// Các từ để chấm điểm một công cụ: tên (nhắc nhiều lần), mô tả, và tên tham số.
fn tu_cua_cong_cu(ten: &str, dinh_nghia: &Value) -> Vec<String> {
    let mut tu = Vec::new();
    for _ in 0..TRONG_SO_TEN {
        tu.extend(tach_tu(ten));
    }
    if let Some(m) = dinh_nghia.get("description").and_then(Value::as_str) {
        tu.extend(tach_tu(m));
    }
    if let Some(Value::Object(tt)) = dinh_nghia.pointer("/inputSchema/properties") {
        for k in tt.keys() {
            tu.extend(tach_tu(k));
        }
    }
    tu
}

/// Bỏ dấu, bỏ dấu câu, tách từ.
fn tach_tu(s: &str) -> Vec<String> {
    bo_dau(s)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Độ giống hai từ theo dãy con chung dài nhất: 2·chung / (dài a + dài b).
fn giong(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0_f64;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut h = vec![0_usize; b.len() + 1_usize];
    for x in &a {
        let mut cheo = 0_usize;
        for (j, y) in b.iter().enumerate() {
            let cu = h[j + 1_usize];
            h[j + 1_usize] = if x == y { cheo + 1_usize } else { cu.max(h[j]) };
            cheo = cu;
        }
    }
    2.0_f64 * h[b.len()] as f64 / (a.len() + b.len()).max(1_usize) as f64
}

/// Từ `go` có thể là `that` gõ sai không; trả độ giống, 0 là không. Có chữ số là mã: sai một chữ số là thứ khác.
fn la_go_sai(go: &str, that: &str) -> f64 {
    let dai = go.chars().count().max(that.chars().count());
    if go != that
        && (go.chars().chain(that.chars()).any(|c| c.is_ascii_digit())
            || go.chars().count().abs_diff(that.chars().count()) > 2_usize)
    {
        return 0.0_f64;
    }
    let can = GIONG.iter().find(|(d, _)| dai <= *d).map_or(GIONG_DAI, |g| g.1);
    Some(giong(go, that)).filter(|g| *g >= can).unwrap_or(0.0_f64)
}

/// Điểm BM25 của câu trên từng tài liệu, đưa về 0–1 theo tài liệu cao nhất. Từ hiếm nặng hơn từ hay gặp.
fn cham(cau: &[String], muc: &[Vec<String>]) -> Vec<f64> {
    let mut diem = vec![0.0_f64; muc.len()];
    let tong: usize = muc.iter().map(Vec::len).sum();
    if cau.is_empty() || tong == 0_usize {
        return diem;
    }
    let tb = tong as f64 / muc.len() as f64;
    let mut so_muc: HashMap<&str, usize> = HashMap::new();
    for m in muc {
        for t in m.iter().map(String::as_str).collect::<HashSet<_>>() {
            *so_muc.entry(t).or_default() += 1_usize;
        }
    }
    for q in cau.iter().collect::<HashSet<_>>() {
        // Từ có thật trong bộ công cụ thì chỉ tính đúng từ đó, không kéo theo từ gần giống.
        let gan: HashMap<&str, f64> = if so_muc.contains_key(q.as_str()) {
            HashMap::from([(q.as_str(), 1.0_f64)])
        } else {
            so_muc
                .keys()
                .map(|t| (*t, la_go_sai(q, t)))
                .filter(|(_, g)| *g > 0.0_f64)
                .collect()
        };
        if gan.is_empty() {
            continue;
        }
        let co = |m: &Vec<String>| {
            m.iter()
                .filter_map(|t| gan.get(t.as_str()))
                .copied()
                .fold((0.0_f64, 0.0_f64), |(n, g), x| (n + 1.0_f64, g.max(x)))
        };
        let co_muc: Vec<(f64, f64)> = muc.iter().map(co).collect();
        let df = co_muc.iter().filter(|c| c.0 > 0.0_f64).count() as f64;
        let idf = (1.0_f64 + (muc.len() as f64 - df + 0.5_f64) / (df + 0.5_f64)).ln();
        for (i, (tf, g)) in co_muc.into_iter().enumerate().filter(|(_, c)| c.0 > 0.0_f64) {
            diem[i] += g * idf * (K1 + 1.0_f64) * tf / (tf + K1 * (1.0_f64 - B + B * muc[i].len() as f64 / tb));
        }
    }
    let cao = diem.iter().copied().fold(0.0_f64, f64::max);
    if cao > 0.0_f64 {
        diem.iter_mut().for_each(|d| *d /= cao);
    }
    diem
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> CauHinhMcp {
        CauHinhMcp::tu_tra_cuu(&|_: &str| None)
    }

    fn ten_dau(truy_van: &str) -> Option<String> {
        let mut a = Map::new();
        a.insert("truy_van".to_owned(), json!(truy_van));
        thuc_hien(&cfg(), &a)["cong_cu"]
            .as_array()
            .and_then(|v| v.first())
            .and_then(|d| d["name"].as_str())
            .map(str::to_owned)
    }

    #[test]
    fn tim_theo_chu_khong_dau_va_go_sai() {
        for (cau, ten) in [
            ("nhật ký gần đây", "nhat_ky_gan_day"),
            ("nhat ky", "nhat_ky_gan_day"),
            ("nhat kyy gan day", "nhat_ky_gan_day"),
            ("tài khoản", "tai_khoan"),
            ("tai khoanf", "tai_khoan"),
            ("tổng quan phiên bản", "tong_quan"),
            ("trạng thái phiên đăng nhập", "dang_nhap_trang_thai"),
        ] {
            assert_eq!(ten_dau(cau).as_deref(), Some(ten), "{cau}");
        }
    }

    #[test]
    fn cau_la_khong_ra_gi_nhung_van_liet_ke_ten_de_chon_lai() {
        let mut a = Map::new();
        a.insert("truy_van".to_owned(), json!("hello world xyz"));
        let r = thuc_hien(&cfg(), &a);
        assert!(r["cong_cu"].as_array().unwrap().is_empty());
        assert_eq!(r["ten_cong_cu"].as_array().unwrap().len(), so_dang_bat(&cfg()));
    }

    #[test]
    fn cong_cu_dang_tat_khong_bao_gio_lo_ra() {
        // man_hinh / chẩn đoán / tự kiểm / bắt đầu đăng nhập đang TẮT ở cấu hình mặc định.
        for cau in ["chẩn đoán đăng nhập", "màn hình đăng nhập", "tự kiểm đăng nhập", "đăng nhập bắt đầu"] {
            let mut a = Map::new();
            a.insert("truy_van".to_owned(), json!(cau));
            a.insert("so_luong".to_owned(), json!(KET_QUA_TOI_DA));
            let r = thuc_hien(&cfg(), &a);
            for d in r["cong_cu"].as_array().unwrap() {
                let t = d["name"].as_str().unwrap();
                assert!(dang_bat(t, &cfg()), "{cau} lộ công cụ tắt {t}");
            }
        }
    }

    #[test]
    fn so_luong_duoc_cat_dung() {
        let mut a = Map::new();
        a.insert("truy_van".to_owned(), json!("tai khoan nhat ky tong quan dang nhap"));
        a.insert("so_luong".to_owned(), json!(2_i64));
        assert_eq!(thuc_hien(&cfg(), &a)["cong_cu"].as_array().unwrap().len(), 2_usize);
    }

    #[test]
    fn mo_goi_chi_nhan_dung_hinh_dang() {
        assert_eq!(
            mo_goi(Some(&json!({"ten": "tong_quan"}))).unwrap(),
            ("tong_quan".to_owned(), None)
        );
        assert_eq!(
            mo_goi(Some(&json!({"ten": "nhat_ky_gan_day", "tham_so": {"so_dong": 3}}))).unwrap(),
            ("nhat_ky_gan_day".to_owned(), Some(json!({"so_dong": 3})))
        );
        for sai in [
            json!({}),
            json!({"ten": 5}),
            json!({"ten": "tong_quan", "la": 1}),
            json!({"ten": "tong_quan", "tham_so": [1]}),
            json!([1]),
        ] {
            assert!(mo_goi(Some(&sai)).is_err(), "{sai}");
        }
        assert!(mo_goi(None).is_err());
    }

    #[test]
    fn kiem_tham_so_tim() {
        assert!(kiem_tham_so(Some(&json!({"truy_van": "nhat ky"}))).is_ok());
        for sai in [
            json!({}),
            json!({"truy_van": ""}),
            json!({"truy_van": "   "}),
            json!({"truy_van": "x".repeat(TRAN_TRUY_VAN + 1)}),
            json!({"truy_van": "a", "so_luong": 0}),
            json!({"truy_van": "a", "so_luong": 11}),
            json!({"truy_van": "a", "la": 1}),
        ] {
            assert!(kiem_tham_so(Some(&sai)).is_err(), "{sai}");
        }
    }
}
