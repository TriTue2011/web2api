//! Sổ lượng dùng theo tài khoản đã lưu (bản Rust của `app/luong_dung_tai_khoan.py`, NV197d).
//!
//! - Ghi ở MỘT điểm chung: cổng riêng tư ([`crate::rieng_tu::CongRa`]) bọc mọi lượt gọi của người dùng tới nhà cung cấp dựng
//!   sẵn. Nhà cung cấp chỉ báo tài khoản nào vừa phục vụ bằng [`bao_phuc_vu`] (email, đúng khoá trong bể tài khoản của nó);
//!   cổng đổi (module, email) sang mã tài khoản đã lưu rồi ghi một lượt. Nhà cung cấp không báo thì không ghi: không đoán.
//! - Sổ là `<data>/luong_dung_tai_khoan.json` (số liệu dùng, không phải bí mật), cùng khuôn với bản Python nên trang quản trị đọc
//!   chung (`kho_tk::tom_tat_dung_tu_so`): `{"tai_khoan": {mã: {"ngay": {"YYYY-MM-DD": {...}}, "thay_lan_cuoi", "het_han_muc_den"}}}`.
//! - Lỗi phân loại theo MÃ HTTP (429 hạn mức, 401/403 hết phiên, còn lại khác), không dò chữ. 429 thì đặt `het_han_muc_den` theo
//!   `retry-after` nhà cung cấp gửi, không có thì 1 giờ. Không ghi nội dung hội thoại, không ghi bí mật.
//! - Không bao giờ làm hỏng đường gọi: lỗi đọc, ghi sổ chỉ vào nhật ký.

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Map, Value, json};

use crate::AppState;
use crate::api_tai_khoan::kho_tk::{REL_LUONG_DUNG, doc_kho_tai_khoan, ngay_utc_tu_unix};
use crate::be_tai_khoan::LyDo;
use crate::thoi_gian::unix_now_secs;

const TRAN_NGAY: usize = 90;
const TRAN_TAI_KHOAN: usize = 500;
const CHO_MAC_DINH: i64 = 3600;
const O_NGAY: [&str; 6] = ["luot", "token_vao", "token_ra", "loi_han_muc", "loi_het_phien", "loi_khac"];

static KHOA: Mutex<()> = Mutex::new(());

/// Trong một lượt: tài khoản phục vụ cuối cùng, và lỗi của từng tài khoản đã thử (email, mã kiểu HTTP, số giây chờ).
#[derive(Default)]
struct Luot {
    phuc_vu: Option<String>,
    loi: Vec<(String, u16, Option<i64>)>,
}

type O = Arc<Mutex<Luot>>;

tokio::task_local! {
    static PHUC_VU: O;
}

/// Nhà cung cấp gọi khi đã chọn tài khoản cho lượt này (gọi lại khi đổi tài khoản: tài khoản cuối cùng được tính).
/// Ngoài một lượt do cổng bọc (ví dụ việc nền) thì không làm gì.
pub fn bao_phuc_vu(email: &str) {
    let _ = PHUC_VU.try_with(|c| c.lock().unwrap_or_else(PoisonError::into_inner).phuc_vu = Some(email.to_owned()));
}

/// Nhà cung cấp gọi khi một tài khoản hỏng giữa lượt rồi đổi sang tài khoản khác (như bản Python ghi mỗi lần thử): tài khoản
/// hết lượt vẫn được ghi «hết hạn mức» kèm lúc hồi dù tài khoản sau phục vụ được. Ngoài lượt thì không làm gì.
pub fn bao_loi(email: &str, ly_do: LyDo, hoi_sau: Option<u64>) {
    let ma = match ly_do {
        LyDo::HetHanMuc | LyDo::QuaTai => 429,
        LyDo::SaiMatKhau | LyDo::TaiKhoanBiKhoa | LyDo::CanXacMinh | LyDo::PhienHetHan | LyDo::CanDangNhapLai => 401,
        LyDo::LoiMang | LyDo::KhongRo => 502,
    };
    let hoi_sau = hoi_sau.and_then(|g| i64::try_from(g).ok());
    let _ = PHUC_VU.try_with(|c| c.lock().unwrap_or_else(PoisonError::into_inner).loi.push((email.to_owned(), ma, hoi_sau)));
}

/// Bọc việc sắp đưa vào `tokio::spawn` trong một lượt: tác vụ mới không tự mang ngữ cảnh của lượt, thiếu bước này thì
/// tài khoản nó báo sẽ không được ghi.
pub fn mang_theo<F: Future>(f: F) -> impl Future<Output = F::Output> {
    let o = PHUC_VU.try_with(Arc::clone).ok();
    async move {
        match o {
            Some(o) => PHUC_VU.scope(o, f).await,
            None => f.await,
        }
    }
}

/// Kết quả một lượt cho sổ: lỗi từng tài khoản đã thử và tài khoản phục vụ cuối cùng.
pub(crate) struct BaoCao {
    loi: Vec<(String, u16, Option<i64>)>,
    phuc_vu: Option<String>,
}

/// Chạy một lượt gọi và trả kèm những gì nhà cung cấp đã báo.
pub(crate) async fn trong_luot<F: Future>(f: F) -> (F::Output, BaoCao) {
    let o: O = Arc::default();
    let kq = PHUC_VU.scope(Arc::clone(&o), f).await;
    let Luot { phuc_vu, loi } = std::mem::take(&mut *o.lock().unwrap_or_else(PoisonError::into_inner));
    (kq, BaoCao { loi, phuc_vu })
}

/// Ghi sổ cho tài khoản đã lưu của `module_id`: mỗi lỗi giữa lượt một dòng, rồi kết quả cuối (`ma`, `hoi_sau` = `retry-after`)
/// cho tài khoản phục vụ — trừ khi lượt hỏng và tài khoản ấy đã có dòng lỗi của chính nó (không đếm hai lần).
pub(crate) async fn ghi(state: &AppState, module_id: &str, bc: BaoCao, ma: u16, hoi_sau: Option<i64>) {
    let mut dong = bc.loi;
    if let Some(e) = bc.phuc_vu
        && ((200..300).contains(&ma) || !dong.iter().any(|(x, ..)| *x == e))
    {
        dong.push((e, ma, hoi_sau));
    }
    if dong.is_empty() {
        return;
    }
    let (state, module_id) = (state.clone(), module_id.to_owned());
    let _ = tokio::task::spawn_blocking(move || {
        let Ok(kho) = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref()) else { return };
        let bay_gio = unix_now_secs();
        for (email, ma, hoi_sau) in dong {
            let Some(id) = tim_ma(&kho, &module_id, &email) else { continue };
            if let Err(e) = ghi_vao_so(&state.cau_hinh.data_dir, &id, ma, hoi_sau, bay_gio) {
                tracing::warn!(chi_tiet = %e, "sổ lượng dùng: không ghi được (bỏ qua, không chặn lượt gọi)");
            }
        }
    })
    .await;
}

/// Số giây trong tiêu đề `retry-after` (chỉ nhận số).
pub(crate) fn giay(retry_after: Option<&str>) -> Option<i64> {
    retry_after?.trim().parse::<i64>().ok().filter(|s| *s >= 0)
}

fn tim_ma(kho: &Map<String, Value>, module_id: &str, email: &str) -> Option<String> {
    let email = email.trim();
    kho.iter()
        .find(|(_, b)| {
            let s = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("");
            s("loai") != "nhap" && s("module_id") == module_id && !email.is_empty() && s("email").eq_ignore_ascii_case(email)
        })
        .map(|(id, _)| id.clone())
}

fn ghi_vao_so(data_dir: &Path, id: &str, ma: u16, hoi_sau: Option<i64>, bay_gio: i64) -> Result<(), String> {
    let p = crate::kho::duong_an_toan_trong_goc(data_dir, REL_LUONG_DUNG)?;
    let _khoa = KHOA.lock().unwrap_or_else(PoisonError::into_inner);
    let mut goc = match std::fs::read(&p) {
        Ok(b) => serde_json::from_slice::<Value>(&b).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default(),
        Err(_) => Map::new(),
    };
    let ds = goc.entry("tai_khoan").or_insert_with(|| json!({}));
    if !ds.is_object() {
        *ds = json!({});
    }
    let ds = ds.as_object_mut().ok_or("sổ hỏng")?;
    let ban = ds.entry(id.to_owned()).or_insert_with(|| json!({"ngay": {}, "thay_lan_cuoi": 0}));
    if !ban.get("ngay").is_some_and(Value::is_object) {
        *ban = json!({"ngay": {}, "thay_lan_cuoi": 0});
    }
    let ban = ban.as_object_mut().ok_or("sổ hỏng")?;
    let ngay = ban.get_mut("ngay").and_then(Value::as_object_mut).ok_or("sổ hỏng")?;
    let o = ngay.entry(ngay_utc_tu_unix(bay_gio)).or_insert_with(|| Value::Object(O_NGAY.iter().map(|k| ((*k).to_owned(), json!(0))).collect()));
    let cong = |o: &mut Value, k: &str| {
        let cu = o.get(k).and_then(Value::as_i64).unwrap_or(0);
        o[k] = json!(cu + 1);
    };
    match ma {
        200..=299 => cong(o, "luot"),
        429 => cong(o, "loi_han_muc"),
        401 | 403 => cong(o, "loi_het_phien"),
        _ => cong(o, "loi_khac"),
    }
    if ngay.len() > TRAN_NGAY {
        let mut khoa: Vec<String> = ngay.keys().cloned().collect();
        khoa.sort();
        for k in &khoa[..khoa.len() - TRAN_NGAY] {
            ngay.remove(k);
        }
    }
    if ma == 429 {
        ban.insert("het_han_muc_den".to_owned(), json!(bay_gio + hoi_sau.unwrap_or(CHO_MAC_DINH)));
    }
    ban.insert("thay_lan_cuoi".to_owned(), json!(bay_gio));
    if ds.len() > TRAN_TAI_KHOAN {
        let mut xep: Vec<(i64, String)> = ds.iter().map(|(k, b)| (b.get("thay_lan_cuoi").and_then(Value::as_i64).unwrap_or(0), k.clone())).collect();
        xep.sort();
        for (_, k) in &xep[..xep.len() - TRAN_TAI_KHOAN] {
            ds.remove(k);
        }
    }
    let raw = serde_json::to_vec(&goc).map_err(|e| e.to_string())?;
    crate::kho::ghi_nguyen_tu_quyen(&p, &raw, 0o644).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api_tai_khoan::kho_tk::{doc_so_luong_dung, tom_tat_dung_tu_so};

    fn tam() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("w2a-luong-dung-{}-{}", std::process::id(), crate::kho_web::sinh_token()));
        std::fs::create_dir_all(&d).expect("tạo");
        d
    }

    #[test]
    fn ghi_luot_theo_ma_http_va_doc_lai_bang_trang_quan_tri() {
        let d = tam();
        let bay_gio = 1_798_000_000;
        for ma in [200, 200, 429, 401, 500] {
            ghi_vao_so(&d, "tk-1", ma, Some(120), bay_gio).expect("ghi");
        }
        let so = doc_so_luong_dung(&d);
        let (dung, _) = tom_tat_dung_tu_so(&so, "tk-1", bay_gio);
        assert_eq!(dung, json!({"hom_nay": 2, "7_ngay": 2}));
        let ngay = &so["tk-1"]["ngay"][ngay_utc_tu_unix(bay_gio)];
        assert_eq!((&ngay["loi_han_muc"], &ngay["loi_het_phien"], &ngay["loi_khac"]), (&json!(1), &json!(1), &json!(1)));
        assert_eq!(so["tk-1"]["het_han_muc_den"], json!(bay_gio + 120));
        assert_eq!(so["tk-1"]["thay_lan_cuoi"], json!(bay_gio));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn so_hong_hay_qua_tran_khong_lam_hong_lan_ghi() {
        let d = tam();
        std::fs::write(d.join(REL_LUONG_DUNG), b"khong phai json").expect("ghi");
        ghi_vao_so(&d, "tk-1", 429, None, 1_000_000).expect("ghi đè sổ hỏng");
        assert_eq!(doc_so_luong_dung(&d)["tk-1"]["het_han_muc_den"], json!(1_000_000 + CHO_MAC_DINH));
        for i in 0..(TRAN_NGAY as i64 + 5) {
            ghi_vao_so(&d, "tk-1", 200, None, 1_000_000 + i * 86_400).expect("ghi");
        }
        assert_eq!(doc_so_luong_dung(&d)["tk-1"]["ngay"].as_object().map(Map::len), Some(TRAN_NGAY));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[tokio::test]
    async fn chi_tinh_tai_khoan_nha_cung_cap_bao_cuoi_cung() {
        let (kq, email) = trong_luot(async {
            bao_phuc_vu("a@vi-du.test");
            bao_phuc_vu("b@vi-du.test");
            7
        })
        .await;
        assert_eq!((kq, email.phuc_vu.as_deref()), (7, Some("b@vi-du.test")));
        assert_eq!(trong_luot(async { 1 }).await.1.phuc_vu, None);
        let (_, bc) = trong_luot(async {
            bao_loi("a@vi-du.test", LyDo::HetHanMuc, Some(30));
            bao_loi("c@vi-du.test", LyDo::PhienHetHan, None);
            bao_phuc_vu("b@vi-du.test");
        })
        .await;
        assert_eq!(bc.loi, vec![("a@vi-du.test".to_owned(), 429, Some(30)), ("c@vi-du.test".to_owned(), 401, None)]);
        // Việc tách sang tác vụ khác vẫn báo về đúng lượt nhờ `mang_theo`; không bọc thì mất.
        let (_, email) = trong_luot(async { tokio::spawn(mang_theo(async { bao_phuc_vu("d@vi-du.test") })).await.ok() }).await;
        assert_eq!(email.phuc_vu.as_deref(), Some("d@vi-du.test"));
        let (_, email) = trong_luot(async { tokio::spawn(async { bao_phuc_vu("e@vi-du.test") }).await.ok() }).await;
        assert_eq!(email.phuc_vu, None);
        // Ngoài một lượt do cổng bọc: không làm gì, không panic.
        bao_phuc_vu("c@vi-du.test");
    }
}
