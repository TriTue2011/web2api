//! 16 tuyến `/api/tai-khoan/*` phần lưu trữ, phân loại, hạn mức, lượng dùng, bí mật/TOTP và Codex.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::AppState;
use crate::be_tai_khoan::NghiViec;
use crate::kho::{doc_manifest_nhom_va_loai_module, doc_tep_bi_mat_rel_json, ghi_tep_bi_mat_rel_json};
use crate::kho_web::sinh_totp_hien_tai;
use crate::loi::LoiApi;
use crate::nha_cung_cap::{BoxFutureNhan, NhaCungCapChat, TienDoLienKet};
use crate::xac_thuc_web::{
    chan_khach, chuoi_tuy_chon_str, doc_than, ghi_nhat_ky, json_tra, kiem_step_up,
    nguoi_thuc_hien_tu_phien, phien_quan_tri,
};

use super::may_dang_nhap;
use super::kho_tk::{
    BAC_GOI_KHONG_BIET, BangPhanLoaiAi, DOI_DAI_MODULE_ID, LuuThamSo, TRANG_THAI_TAM_DUNG, ap_dung_luu, ban_cong_khai,
    BI_CAM_LUC, bi_cam, che_dia_chi, chon_duong, chuan_hoa_goi, con_het_han_muc, doc_ket_qua_dang_nhap, ho_so_cua, lay_tai_khoan_dnh_id,
    doc_kho_tai_khoan, doc_so_luong_dung, dung_thong_ke_14_ngay, duong_cong_khai, ghi_kho_tai_khoan,
    gan_muc_da_do, han_muc_chi_tiet_tu_so, han_muc_dung_chung, han_muc_theo_duong, kiem_kieu_bi_mat, kiem_module_da_cai,
    la_ngay_iso_don, lay_han_muc_tu_so, lay_thoi_gian_hien_tai, lay_trang_thai_duong,
    loi_invalid_value, loi_khong_tim_thay, nhom_cua_module, nhom_duong_cua_ban, str_cua,
    thong_ke_luong_dung, tim_id_trong_map, tim_theo_id, tom_tat_dung_tu_so,
    xoa_ket_qua_dang_nhap_best_effort, xoa_trang_thai_thu_lai_best_effort,
};

const BI_MAT_TOTP_CHU_KY: i64 = 30_i64;
const TRANG_THAI_CHO_THU_LAI: &[&str] = &[
    "can_xac_minh_dien_thoai",
    "can_dang_nhap_lai",
    "chua_lien_ket",
];

fn gan_no_store(mut resp: Response) -> Response {
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

#[cfg(test)]
mod thu_tam_dung {
    use super::*;

    #[derive(Default)]
    struct NhaCungCapGia {
        email: BTreeSet<String>,
    }

    impl NhaCungCapGia {
        fn nhan(&mut self, so: &BTreeMap<String, BTreeSet<String>>, id: &str) {
            self.email = so.get(id).cloned().unwrap_or_default();
        }
    }

    fn lap(kho: &Map<String, Value>) -> BTreeMap<String, BTreeSet<String>> {
        lap_so_tam_dung(kho, |bg| bg.get("noi").and_then(Value::as_str).map(str::to_owned))
    }

    #[test]
    fn tam_dung_bat_lai_xoa_va_doc_lai_kho() {
        let mut kho = Map::new();
        kho.insert("a".into(), json!({
            "module_id": "module-a",
            "noi": "noi-a",
            "email": "  A@Example.COM ",
            "trang_thai": TRANG_THAI_TAM_DUNG
        }));
        let mut chu = NhaCungCapGia::default();
        let mut noi = NhaCungCapGia::default();
        let mong = BTreeSet::from(["a@example.com".to_owned()]);
        let so = lap(&kho);
        chu.nhan(&so, "module-a");
        noi.nhan(&so, "noi-a");
        assert_eq!(chu.email, mong);
        assert_eq!(noi.email, mong);

        let tep = serde_json::to_vec(&kho).unwrap();
        let doc_lai: Map<String, Value> = serde_json::from_slice(&tep).unwrap();
        assert_eq!(lap(&doc_lai), so);

        kho.get_mut("a").unwrap()["trang_thai"] = json!("");
        let so = lap(&kho);
        chu.nhan(&so, "module-a");
        noi.nhan(&so, "noi-a");
        assert!(chu.email.is_empty());
        assert!(noi.email.is_empty());

        kho.get_mut("a").unwrap()["trang_thai"] = json!(TRANG_THAI_TAM_DUNG);
        chu.nhan(&lap(&kho), "module-a");
        assert_eq!(chu.email, mong);
        kho.remove("a");
        chu.nhan(&lap(&kho), "module-a");
        assert!(chu.email.is_empty());
    }

    #[test]
    fn cung_email_chi_dung_dung_noi_va_uu_tien_ban_ghi_con_dung() {
        let kho = json!({
            "a": {
                "module_id": "module-a",
                "noi": "noi-chung",
                "email": " A@Example.com ",
                "trang_thai": TRANG_THAI_TAM_DUNG
            },
            "b": {
                "module_id": "module-b",
                "noi": "noi-chung",
                "email": "a@example.com"
            },
            "c": {
                "module_id": "module-c",
                "email": "   ",
                "trang_thai": TRANG_THAI_TAM_DUNG
            }
        });
        let so = lap(kho.as_object().unwrap());
        assert_eq!(
            so,
            // Bản ghi còn bật ở module khác không gỡ được lệnh dừng ở nơi liên kết chung.
            BTreeMap::from(["module-a", "noi-chung"].map(|n| (n.to_owned(), BTreeSet::from(["a@example.com".to_owned()]))))
        );
        let mut kho = kho.as_object().unwrap().clone();
        kho.insert("d".into(), json!({"module_id": "module-a", "email": "a@example.com"}));
        assert!(lap(&kho).is_empty());
    }
}

fn giai_ma_phan_tram(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0_usize;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1_usize;
            }
            b'%' if i + 2_usize < bytes.len() => {
                let hi = (bytes[i + 1_usize] as char).to_digit(16);
                let lo = (bytes[i + 2_usize] as char).to_digit(16);
                if let (Some(h), Some(l)) = (hi, lo) {
                    out.push(((h << 4) | l) as u8);
                    i += 3_usize;
                } else {
                    out.push(bytes[i]);
                    i += 1_usize;
                }
            }
            b => {
                out.push(b);
                i += 1_usize;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn doc_query_map(req: &Request) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(q) = req.uri().query() else {
        return map;
    };
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k_raw, v_raw) = pair.split_once('=').unwrap_or((pair, ""));
        let k = giai_ma_phan_tram(k_raw);
        let v = giai_ma_phan_tram(v_raw);
        map.insert(k, v);
    }
    map
}

fn query_bool(q: &BTreeMap<String, String>, key: &str) -> bool {
    q.get(key)
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on"))
}

/// Tài khoản đang giữ vai nào trong bể của nơi trả lời chat và đang nghỉ việc gì, vì sao: module của chính bản ghi, không thì đường liên kết cùng nhóm.
fn vai_tro_trong_be(state: &AppState, bang: &BangPhanLoaiAi, bg: &Map<String, Value>) -> (Option<&'static str>, Vec<NghiViec>) {
    let email = str_cua(bg, "email");
    if email.is_empty() || str_cua(bg, "trang_thai") == TRANG_THAI_TAM_DUNG {
        return (None, Vec::new());
    }
    let hoi = |n: Arc<dyn NhaCungCapChat>| n.vai_tro(email).map(|v| (Some(v), n.nghi(email)));
    state.nha_cung_cap.tim(str_cua(bg, "module_id")).and_then(hoi).or_else(|| hoi(nha_lien_ket(state, bang, bg)?)).unwrap_or_default()
}

/// Nhà cung cấp khác cùng nhóm nối được bằng chính tài khoản này: `{module_id, ten, duoc, chua_noi, vai_tro, nghi}`; không có thì `null`.
/// `ten` trùng `ten_duong` của các mục hạn mức để giao diện chia đúng mục cho từng nơi.
/// Mỗi nơi có bể riêng nên vai của cùng một tài khoản ở hai nơi có thể khác nhau.
fn noi_them(state: &AppState, bang: &BangPhanLoaiAi, bg: &Map<String, Value>) -> Value {
    nha_lien_ket(state, bang, bg)
        .filter(|n| n.id() != str_cua(bg, "module_id"))
        .and_then(|n| {
            let email = str_cua(bg, "email");
            let lk = n.lien_ket().filter(|_| !email.is_empty())?;
            let duoc = lk.dung_duoc(email);
            Some(json!({"module_id": n.id(), "ten": lk.ten_duong(), "duoc": duoc == Some(true), "chua_noi": duoc.is_none(), "vai_tro": n.vai_tro(email), "nghi": n.nghi(email)}))
        })
        .unwrap_or(Value::Null)
}

fn liet_ke_cong_khai(
    state: &AppState,
    du_lieu: &Map<String, Value>,
    bang: &BangPhanLoaiAi,
    hien_email: bool,
    now: i64,
) -> Vec<Map<String, Value>> {
    let (_nhom_map, loai_manifest, _mf) = doc_manifest_nhom_va_loai_module(&state.cau_hinh.data_dir);
    let ket_qua_map = doc_ket_qua_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref());
    let so_luong = doc_so_luong_dung(&state.cau_hinh.data_dir);
    let mut ds: Vec<Map<String, Value>> = du_lieu
        .values()
        .filter_map(Value::as_object)
        .map(|bg| {
            let id = str_cua(bg, "id");
            let kq = ket_qua_map.get(id).and_then(Value::as_object);
            let mut ra = ban_cong_khai(bang, &loai_manifest, &so_luong, bg, kq, hien_email, now);
            // Tài khoản danh tính mà bản ghi này đăng nhập nhờ (rỗng = tài khoản riêng); tên trung lập để giao diện
            // không phải biết tên trường của từng nhà.
            let goc = [ho_so_cua(bang, bg), lay_tai_khoan_dnh_id(bang, bg)].into_iter().find(|g| !g.is_empty()).unwrap_or("");
            ra.insert("tai_khoan_goc".to_owned(), json!(goc));
            let (vai, nghi) = vai_tro_trong_be(state, bang, bg);
            ra.insert("vai_tro".to_owned(), json!(vai));
            ra.insert("nghi".to_owned(), json!(nghi));
            ra.insert("noi_them".to_owned(), noi_them(state, bang, bg));
            ra
        })
        .collect();
    ds.sort_by(|a, b| {
        let ca = a.get("cap_nhat").and_then(Value::as_i64).unwrap_or(0_i64);
        let cb = b.get("cap_nhat").and_then(Value::as_i64).unwrap_or(0_i64);
        cb.cmp(&ca)
    });
    ds
}

fn xay_chi_tiet(
    state: &AppState,
    bang: &BangPhanLoaiAi,
    du_lieu: &Map<String, Value>,
    ban_ghi: &Map<String, Value>,
    hien_email: bool,
    now: i64,
) -> Value {
    let (_nhom_map, loai_manifest, mf) = doc_manifest_nhom_va_loai_module(&state.cau_hinh.data_dir);
    let ket_qua_map = doc_ket_qua_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref());
    let so_luong = doc_so_luong_dung(&state.cau_hinh.data_dir);
    let id = str_cua(ban_ghi, "id");
    let kq = ket_qua_map.get(id).and_then(Value::as_object);
    let ck = ban_cong_khai(bang, &loai_manifest, &so_luong, ban_ghi, kq, hien_email, now);
    let mut ra = Map::new();
    ra.insert("id".to_owned(), json!(id));
    ra.insert("email_che".to_owned(), ck.get("email_che").cloned().unwrap_or(Value::String(String::new())));
    ra.insert("nhan".to_owned(), ck.get("nhan").cloned().unwrap_or(Value::String(String::new())));
    ra.insert("module_id".to_owned(), ck.get("module_id").cloned().unwrap_or(Value::String(String::new())));
    ra.insert("nhom".to_owned(), ck.get("nhom").cloned().unwrap_or(Value::String(String::new())));
    ra.insert("bac_goi".to_owned(), ck.get("bac_goi").cloned().unwrap_or(Value::String(String::new())));
    ra.insert(
        "loai_hien_thi".to_owned(),
        ck.get("loai_hien_thi").cloned().unwrap_or(Value::String(String::new())),
    );
    ra.insert("trang_thai".to_owned(), ck.get("trang_thai").cloned().unwrap_or(Value::String(String::new())));
    ra.insert("bi_cam".to_owned(), json!(bi_cam(ban_ghi)));
    ra.insert("dang_nhap".to_owned(), ck.get("dang_nhap").cloned().unwrap_or(json!({})));
    // Gói người dùng tự khai thắng; không khai thì hỏi module đang giữ phiên (gói đọc từ chính phiên đăng nhập).
    let goi = goi_hien(state, ban_ghi).unwrap_or_else(|| BAC_GOI_KHONG_BIET.to_owned());
    let khai = mf.get(str_cua(ban_ghi, "module_id")).and_then(|m| m.get("han_muc_chung"));
    ra.insert("dung_chung".to_owned(), han_muc_dung_chung(khai, &goi));
    ra.insert("goi".to_owned(), Value::String(goi));
    ra.insert("dung".to_owned(), dung_thong_ke_14_ngay(&so_luong, id, now));
    ra.insert("duong".to_owned(), Value::Array(duong_cong_khai(bang, ban_ghi, now)));
    let mut han_muc = han_muc_chi_tiet_tu_so(&so_luong, id);
    let email = str_cua(ban_ghi, "email");
    if !email.is_empty()
        && let Some(ncc) = nha_lien_ket(state, bang, ban_ghi)
        && let Some(lk) = ncc.lien_ket()
    {
        let noi = lk.dung_duoc(email);
        han_muc["lien_ket"] = json!(noi);
        // Tài khoản chưa nối hay phiên đã hỏng thì không có gì để hỏi: đừng mời bấm một nút chắc chắn hỏng.
        han_muc["hoi_duoc"] = json!(noi == Some(true) && lk.do_lai(email).is_some());
        gan_muc_da_do(&mut han_muc, lk.cac_muc(email), lk.duong(), lk.ten_duong(), now);
    }
    if !email.is_empty()
        && let Some(web) = state.nha_cung_cap.tim(str_cua(ban_ghi, "module_id"))
    {
        if web.do_lai(email).is_some() {
            han_muc["hoi_duoc"] = json!(true);
        }
        gan_muc_da_do(&mut han_muc, web.cac_muc(email), "web", "Web", now);
    }
    ra.insert("han_muc".to_owned(), han_muc);
    if hien_email
        && let Some(em) = ck.get("email")
    {
        ra.insert("email".to_owned(), em.clone());
    }
    let _ = du_lieu;
    Value::Object(ra)
}

fn chuoi_tuy_chon_owned(than: &Map<String, Value>, key: &str) -> Result<Option<String>, LoiApi> {
    match than.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(loi_invalid_value()),
    }
}

fn chuoi_bat_buoc_owned(than: &Map<String, Value>, key: &str) -> Result<String, LoiApi> {
    let val = chuoi_tuy_chon_str(than, key)?;
    if val.trim().is_empty() {
        return Err(LoiApi::new(
            400_u16,
            format!("Thiếu trường «{key}»."),
            None,
            Some("invalid_value"),
        ));
    }
    Ok(val.to_owned())
}

fn tai_khoan_dnh_id_tuy_chon(
    bang: &BangPhanLoaiAi,
    than: &Map<String, Value>,
) -> Result<Option<String>, LoiApi> {
    let mut keys: Vec<&str> = Vec::with_capacity(1_usize + bang.tai_khoan_dnh.bi_danh_cu.len());
    keys.push(bang.truong_tai_khoan_dnh());
    for bd in &bang.tai_khoan_dnh.bi_danh_cu {
        keys.push(bd.as_str());
    }
    for ten in keys {
        if let Some(v) = than.get(ten)
            && !v.is_null()
        {
            return match v.as_str() {
                Some(s) => Ok(Some(s.to_owned())),
                None => Err(loi_invalid_value()),
            };
        }
    }
    Ok(None)
}

fn dung_cho_tuy_chon(than: &Map<String, Value>) -> Result<Option<Vec<Value>>, LoiApi> {
    match than.get("dung_cho") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => Ok(Some(arr.clone())),
        Some(_) => Err(loi_invalid_value()),
    }
}

fn cach_va_ho_so(
    bang: &BangPhanLoaiAi,
    than: &Map<String, Value>,
    du_lieu: &Map<String, Value>,
) -> Result<(Option<String>, Option<String>), LoiApi> {
    let cach = chuoi_tuy_chon_owned(than, "cach_dang_nhap")?;
    let ho_so = match chuoi_tuy_chon_owned(than, bang.truong_ho_so())? {
        Some(s) if !s.is_empty() => Some(s),
        _ => chuoi_tuy_chon_owned(than, "ho_so")?,
    };
    if let Some(ref c) = cach
        && !bang.cach_dang_nhap.ho_so.is_empty()
        && c.trim().eq_ignore_ascii_case(&bang.cach_dang_nhap.ho_so)
        && let Some(ref h) = ho_so
        && !h.is_empty()
        && tim_id_trong_map(du_lieu, h).is_none()
    {
        return Err(loi_invalid_value());
    }
    Ok((cach, ho_so))
}

fn bi_mat_moi_tu_muc(muc: &Map<String, Value>) -> Result<(Option<String>, Option<String>, bool), LoiApi> {
    let kieu_raw = chuoi_tuy_chon_owned(muc, "kieu_bi_mat")?;
    let kieu_sach = match kieu_raw.as_deref() {
        Some(k) if !k.is_empty() => kiem_kieu_bi_mat(k)?,
        _ => String::new(),
    };
    let la_khoa = matches!(kieu_sach.as_str(), "khoa_api" | "token" | "cookie");
    let bi_mat = chuoi_tuy_chon_owned(muc, "bi_mat")?;
    if la_khoa && bi_mat.as_deref().is_none_or(str::is_empty) {
        return Err(LoiApi::new(
            400_u16,
            "Thiếu giá trị «bi_mat» (khoá/token/cookie).",
            None,
            Some("invalid_value"),
        ));
    }
    let kieu_opt = if kieu_sach.is_empty() {
        None
    } else {
        Some(kieu_sach)
    };
    Ok((bi_mat, kieu_opt, la_khoa))
}

fn module_va_nhom_tu_muc(
    state: &AppState,
    muc: &Map<String, Value>,
) -> Result<(Option<String>, Option<String>), LoiApi> {
    let Some(mid_val) = muc.get("module_id") else {
        return Ok((None, None));
    };
    if mid_val.is_null() {
        return Ok((None, None));
    }
    let Some(mid_raw) = mid_val.as_str() else {
        return Err(loi_invalid_value());
    };
    let mid = mid_raw.trim();
    if mid.is_empty() {
        return Ok((Some(String::new()), Some(String::new())));
    }
    if mid.chars().count() > DOI_DAI_MODULE_ID {
        return Err(loi_invalid_value());
    }
    kiem_module_da_cai(state, mid)?;
    let nhom = nhom_cua_module(state, mid);
    Ok((Some(mid.to_owned()), Some(nhom)))
}

fn loi_thieu_lien_ket(nhom: &str) -> LoiApi {
    LoiApi::new(
        409_u16,
        format!(
            "Nhóm «{nhom}» chưa có nhà cung cấp nào liên kết bằng mã (hoặc kho tài khoản của nó không đọc được; xem nhật ký)."
        ),
        None,
        Some("thieu_module"),
    )
}

/// Nhà cung cấp cho liên kết bằng mã thuộc đúng nhóm của tài khoản (nhóm đọc từ manifest, không so tên module).
/// Gói hiện trên thẻ và trong chi tiết (một nguồn cho cả hai): người dùng khai thắng, không khai thì hỏi module.
fn goi_hien(state: &AppState, ban_ghi: &Map<String, Value>) -> Option<String> {
    match chuan_hoa_goi(str_cua(ban_ghi, "bac_goi")) {
        BAC_GOI_KHONG_BIET => goi_tu_module(state, ban_ghi),
        g => Some(g.to_owned()),
    }
}

/// Gói thật mà module sở hữu tài khoản đọc được từ phiên, theo email của tài khoản.
fn goi_tu_module(state: &AppState, ban_ghi: &Map<String, Value>) -> Option<String> {
    let email = str_cua(ban_ghi, "email");
    state.nha_cung_cap.tim(str_cua(ban_ghi, "module_id"))?.goi_tai_khoan(email).filter(|_| !email.is_empty())
}

pub(crate) fn nha_lien_ket(
    state: &AppState,
    bang: &BangPhanLoaiAi,
    ban_ghi: &Map<String, Value>,
) -> Option<std::sync::Arc<dyn NhaCungCapChat>> {
    let nhom = bang.nhom_hieu_luc(str_cua(ban_ghi, "nhom"));
    state.nha_cung_cap.co_lien_ket().find(|n| n.nhom().map_or_else(|| nhom_cua_module(state, n.id()), str::to_owned) == nhom)
}

/// Còn bản ghi đang bật ở đúng module này với cùng email (không phân biệt hoa thường, bỏ khoảng trắng hai đầu) hay không.
fn con_ban_bat_cung_email(kho: &Map<String, Value>, module: &str, email: &str) -> bool {
    kho.values().filter_map(Value::as_object).any(|bg| {
        str_cua(bg, "trang_thai") != TRANG_THAI_TAM_DUNG
            && str_cua(bg, "module_id").trim() == module
            && str_cua(bg, "email").trim().eq_ignore_ascii_case(email.trim())
    })
}

/// Nhà liên kết còn bản ghi riêng đang bật cùng email thì không chặn ở đó. Bản bật ở module gốc cũng gỡ chặn cả
/// đường liên kết (trong `lap_so_tam_dung`), vì chính nó đang dùng đường ấy.
fn so_tam_dung_that(
    kho: &Map<String, Value>,
    lien_ket: impl Fn(&Map<String, Value>) -> Option<String>,
) -> BTreeMap<String, BTreeSet<String>> {
    lap_so_tam_dung(kho, |bg| lien_ket(bg).filter(|noi| !con_ban_bat_cung_email(kho, noi.trim(), str_cua(bg, "email"))))
}

/// Chỉ bản ghi còn bật cùng module gốc và email mới được gỡ chặn, trước khi mở rộng sang nhà liên kết.
fn lap_so_tam_dung(
    kho: &Map<String, Value>,
    lien_ket: impl Fn(&Map<String, Value>) -> Option<String>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut dung = BTreeMap::<String, BTreeSet<String>>::new();
    let mut dung_duoc = BTreeMap::<String, BTreeSet<String>>::new();
    for bg in kho.values().filter_map(Value::as_object) {
        if str_cua(bg, "trang_thai") == TRANG_THAI_TAM_DUNG {
            continue;
        }
        let module = str_cua(bg, "module_id").trim();
        let email = str_cua(bg, "email").trim().to_ascii_lowercase();
        if !module.is_empty() && !email.is_empty() {
            dung_duoc.entry(module.to_owned()).or_default().insert(email);
        }
    }
    for bg in kho.values().filter_map(Value::as_object) {
        if str_cua(bg, "trang_thai") != TRANG_THAI_TAM_DUNG {
            continue;
        }
        let module = str_cua(bg, "module_id").trim();
        let email = str_cua(bg, "email").trim().to_ascii_lowercase();
        if email.is_empty() || dung_duoc.get(module).is_some_and(|ds| ds.contains(&email)) {
            continue;
        }
        let noi_lien_ket = lien_ket(bg);
        for noi in [Some(module), noi_lien_ket.as_deref()].into_iter().flatten() {
            let noi = noi.trim();
            if !noi.is_empty() {
                dung.entry(noi.to_owned()).or_default().insert(email.clone());
            }
        }
    }
    dung
}

#[cfg(test)]
mod tests_so_tam_dung {
    use super::*;

    #[test]
    fn cung_email_khac_module_khong_go_chan_qua_lien_ket() {
        let kho = json!({
            "a": {"module_id": "a", "email": " User@Example.com ", "trang_thai": TRANG_THAI_TAM_DUNG},
            "b": {"module_id": "b", "email": "user@example.com", "trang_thai": ""}
        });
        let so = lap_so_tam_dung(kho.as_object().unwrap(), |bg| {
            Some(if str_cua(bg, "module_id") == "a" { "b" } else { "a" }.to_owned())
        });
        assert!(so["a"].contains("user@example.com"));
        assert!(so["b"].contains("user@example.com"));
    }

    #[test]
    fn cung_module_va_email_con_bat_thi_go_chan_ca_duong_lien_ket() {
        let kho = json!({
            "a1": {"module_id": "a", "email": "User@example.com", "trang_thai": TRANG_THAI_TAM_DUNG},
            "a2": {"module_id": "a", "email": "user@example.com", "trang_thai": ""}
        });
        let so = lap_so_tam_dung(kho.as_object().unwrap(), |_| Some("b".to_owned()));
        assert!(so.is_empty());
    }

    #[test]
    fn hai_module_chung_nha_lien_ket_khong_go_chan_cho_nhau() {
        let kho = json!({
            "a": {"module_id": "a", "email": "user@example.com", "trang_thai": TRANG_THAI_TAM_DUNG},
            "b": {"module_id": "b", "email": "user@example.com", "trang_thai": ""}
        });
        let so = lap_so_tam_dung(kho.as_object().unwrap(), |_| Some("c".to_owned()));
        assert!(so["a"].contains("user@example.com"));
        assert!(so["c"].contains("user@example.com"));
        assert!(!so.contains_key("b"));
    }

    #[test]
    fn dung_a_khong_chan_b_bat_o_chinh_nha_lien_ket() {
        let kho = json!({
            "a": {"module_id": "a", "email": " user@example.com ", "trang_thai": TRANG_THAI_TAM_DUNG},
            "b": {"module_id": "b", "email": "user@example.com", "trang_thai": ""}
        });
        let kho = kho.as_object().unwrap();
        // Đích b còn bản bật cùng email nên sổ thật chỉ chặn a.
        let so = so_tam_dung_that(kho, |_| Some("b".to_owned()));
        assert!(so["a"].contains("user@example.com"));
        assert!(!so.contains_key("b"));
        // Bỏ bộ lọc ở callback thì b bị chặn: bài này đỏ đúng chỗ đó.
        let so_khong_loc = lap_so_tam_dung(kho, |_| Some("b".to_owned()));
        assert!(so_khong_loc["b"].contains("user@example.com"));
    }

    #[test]
    fn ban_bat_o_module_goc_go_chan_ca_nha_lien_ket() {
        let kho = json!({
            "a1": {"module_id": "a", "email": " MAU ", "trang_thai": TRANG_THAI_TAM_DUNG},
            "a2": {"module_id": "a", "email": "mau", "trang_thai": ""}
        });
        let so = so_tam_dung_that(kho.as_object().unwrap(), |_| Some("b".to_owned()));
        assert!(so.is_empty(), "a2 còn bật và cũng dùng nhà b");
    }

    #[test]
    fn giu_phien_lien_ket_khi_con_ban_ghi_cung_nha_va_email() {
        let kho = json!({
            "b": {"module_id": "b", "email": " MAU ", "nhom": "chung"}
        });
        let kho = kho.as_object().unwrap();
        let lien_ket = |bg: &Map<String, Value>| Some(str_cua(bg, "nhom").to_owned());
        assert!(con_dung_phien_lien_ket(kho, "mau", "chung", lien_ket));
        assert!(!con_dung_phien_lien_ket(kho, "mau", "khac", lien_ket));
        assert!(!con_dung_phien_lien_ket(kho, "khac", "chung", lien_ket));
        assert!(!con_dung_phien_lien_ket(&Map::new(), "mau", "chung", lien_ket));
    }

    #[test]
    fn giu_phien_khi_con_ban_ghi_o_chinh_module_lien_ket() {
        let kho = json!({
            "b": {"module_id": "noi", "email": " MAU "}
        });
        let kho = kho.as_object().unwrap();
        assert!(con_dung_phien_lien_ket(kho, "mau", "noi", |_| None));
        assert!(!con_dung_phien_lien_ket(kho, "khac", "noi", |_| None));
        assert!(!con_dung_phien_lien_ket(kho, "mau", "khac", |_| None));
    }

    #[test]
    fn chi_go_phien_o_noi_khong_con_ban_ghi_dung() {
        let kho = json!({
            "b": {"module_id": "noi", "email": "MAU"}
        });
        let kho = kho.as_object().unwrap();
        assert_eq!(can_go_phien(kho, "mau", "noi", "lk", |_| None), (true, false));
        assert_eq!(can_go_phien(kho, "mau", "khac", "noi", |_| None), (false, true));
        assert_eq!(can_go_phien(kho, "khac", "noi", "", |_| None), (false, true));
    }

    #[test]
    fn hai_id_chung_phien_chi_go_khi_xoa_id_cuoi() {
        let mut kho = json!({
            "tk-a": {"id": "tk-a", "module_id": "web-a", "email": " MAU ", "nhom": "chung"},
            "tk-b": {"id": "tk-b", "module_id": "web-b", "email": "mau", "nhom": "chung"}
        });
        let kho = kho.as_object_mut().unwrap();
        let lien_ket = |bg: &Map<String, Value>| {
            (str_cua(bg, "nhom") == "chung").then(|| "noi".to_owned())
        };
        assert_eq!(kho.len(), 2);
        let a = kho["tk-a"].as_object().unwrap();
        let b = kho["tk-b"].as_object().unwrap();
        assert_ne!(a["id"], b["id"]);
        assert_eq!(lien_ket(a), Some("noi".to_owned()));
        assert_eq!(lien_ket(a), lien_ket(b));
        assert!(str_cua(a, "email").trim().eq_ignore_ascii_case(str_cua(b, "email")));
        kho.remove("tk-a");
        assert!(con_dung_phien_lien_ket(kho, "mau", "noi", lien_ket));
        kho.remove("tk-b");
        assert!(!con_dung_phien_lien_ket(kho, "mau", "noi", lien_ket));
    }
}

/// Đọc lại sau khi nhả khoá ghi; không để lần đồng bộ cũ ghi đè lần mới.
fn dong_bo_tam_dung_mot_lan(state: &AppState) -> Result<(), LoiApi> {
    static KHOA: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _dong_bo = KHOA.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let kho = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref()).map_err(|_| {
        tracing::warn!("không đọc được kho tài khoản, giữ nguyên sổ tạm dừng");
        LoiApi::new(
            503_u16,
            "Đã lưu nhưng thay đổi tạm dừng chưa có hiệu lực.",
            Some("server_error"),
            Some("khong_dong_bo_tam_dung"),
        )
    })?;
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let so = so_tam_dung_that(&kho, |bg| nha_lien_ket(state, &bang, bg).map(|n| n.id().to_owned()));
    state.nha_cung_cap.dat_tam_dung(so);
    // Dừng bằng đường nào (nút, lưu đơn, lưu hàng loạt) cũng qua đây, nên lượt đăng nhập đang chờ của tài khoản bị dừng được đóng ở đây.
    // `huy_luot` tự bỏ qua tài khoản không giữ lượt nào.
    let bi_dung: Vec<_> = kho.values().filter_map(Value::as_object).filter(|bg| str_cua(bg, "trang_thai") == TRANG_THAI_TAM_DUNG).cloned().collect();
    if let Ok(chay) = tokio::runtime::Handle::try_current()
        && !bi_dung.is_empty()
    {
        let state = state.clone();
        chay.spawn(async move {
            for bg in &bi_dung {
                super::may_dang_nhap::huy_luot(&state, bg).await;
            }
        });
    }
    Ok(())
}

pub(crate) fn dong_bo_tam_dung(state: &AppState) -> Result<(), LoiApi> {
    let ket_qua = dong_bo_tam_dung_mot_lan(state);
    if ket_qua.is_err()
        && let Ok(chay) = tokio::runtime::Handle::try_current()
    {
        let state = state.clone();
        chay.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let _ = dong_bo_tam_dung_mot_lan(&state);
        });
    }
    ket_qua
}

/// Trạng thái từng đường, trong đó đường liên kết bằng mã lấy từ phiên THẬT ở nhà cung cấp: phiên chết thì báo cần đăng
/// nhập lại, không giữ chữ «sẵn sàng» đã lưu.
fn trang_thai_duong_that(
    state: &AppState,
    bang: &BangPhanLoaiAi,
    ban_ghi: &Map<String, Value>,
    now: i64,
) -> Map<String, Value> {
    let mut tt = lay_trang_thai_duong(bang, ban_ghi, now);
    let email = str_cua(ban_ghi, "email");
    if email.is_empty() || str_cua(ban_ghi, "loai") == "nhap" {
        return tt;
    }
    if let Some(ncc) = nha_lien_ket(state, bang, ban_ghi)
        && let Some(lk) = ncc.lien_ket()
    {
        let that = match lk.dung_duoc(email) {
            Some(true) => "san_sang",
            Some(false) => "can_dang_nhap_lai",
            None => "chua_lien_ket",
        };
        let cu = tt.get(lk.duong()).and_then(|m| m.get("trang_thai")).and_then(Value::as_str);
        // Hết hạn mức chỉ có nghĩa khi phiên còn sống.
        if cu != Some("het_han_muc") || that != "san_sang" {
            tt.insert(lk.duong().to_owned(), json!({"trang_thai": that, "moc_hoi_lai": 0_i64}));
        }
    }
    tt
}

/// Xin mã liên kết cho tài khoản đã lưu.
async fn bat_dau_lien_ket(state: &AppState, ban_ghi: &Map<String, Value>, nguoi: String) -> Result<Response, LoiApi> {
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let Some(ncc) = nha_lien_ket(state, &bang, ban_ghi) else {
        return Err(loi_thieu_lien_ket(bang.nhom_hieu_luc(str_cua(ban_ghi, "nhom"))));
    };
    let email = str_cua(ban_ghi, "email");
    let Some(lk) = ncc.lien_ket().filter(|_| !email.is_empty()) else {
        return Err(LoiApi::new(400_u16, "Tài khoản này không có email nên không liên kết được.", None, Some("invalid_value")));
    };
    if str_cua(ban_ghi, "trang_thai") == TRANG_THAI_TAM_DUNG {
        return Err(LoiApi::new(403_u16, "Tài khoản đã tạm dừng; bật lại mới liên kết được.", None, Some("tam_dung")));
    }
    let m = lk.bat_dau(email).await?;
    let mut them = BTreeMap::new();
    them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi));
    ghi_nhat_ky(state, "quan_tri", "thong_tin", &format!("Mở liên kết {} cho tài khoản đã lưu", lk.ten_duong()), them);
    Ok(json_tra(json!({"auth_url": m.url, "ma_thiet_bi": m.ma, "het_luc": m.het_luc})))
}

fn kiem_ban_ghi_khong_nhap(
    state: &AppState,
    id: &str,
) -> Result<Map<String, Value>, LoiApi> {
    let Some(ban_ghi) = tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), id)? else {
        return Err(loi_khong_tim_thay());
    };
    if str_cua(&ban_ghi, "loai") == "nhap" {
        return Err(loi_khong_tim_thay());
    }
    Ok(ban_ghi)
}

// ── 1. GET /api/tai-khoan/da-luu ─────────────────────────────────────────────

async fn xu_ly_liet_ke_da_luu(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let q = doc_query_map(&req);
    let nhom_loc = q.get("nhom").map(String::as_str);
    let hien_email = query_bool(&q, "hien_email");
    let du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let now = lay_thoi_gian_hien_tai();
    let mut ds = liet_ke_cong_khai(state, &du_lieu, &bang, hien_email, now);
    if hien_email {
        tracing::info!(
            so_tai_khoan = ds.len(),
            "tai-khoan: quản trị xem email đầy đủ"
        );
    }
    if let Some(nhom) = nhom_loc {
        ds.retain(|b| b.get("nhom").and_then(Value::as_str) == Some(nhom));
    }
    let can_xu_ly = ds
        .iter()
        .filter(|b| {
            b.get("trang_thai").and_then(Value::as_str) != Some(TRANG_THAI_TAM_DUNG)
                && matches!(
                    b.get("dang_nhap")
                        .and_then(Value::as_object)
                        .and_then(|dn| dn.get("trang_thai"))
                        .and_then(Value::as_str),
                    Some("can_xu_ly" | "loi")
                )
        })
        .count();
    let arr: Vec<Value> = ds.into_iter().map(Value::Object).collect();
    Ok(json_tra(json!({
        "tai_khoan": arr,
        "can_xu_ly": can_xu_ly,
        "bi_cam_gan_day": super::may_dang_nhap::so_bi_cam_gan_day(state, hien_email),
    })))
}

pub async fn liet_ke_da_luu(State(state): State<AppState>, req: Request) -> Response {
    let resp = match xu_ly_liet_ke_da_luu(&state, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 2. GET /api/tai-khoan/da-luu/{id}/chi-tiet ──────────────────────────────

async fn xu_ly_chi_tiet_da_luu(
    state: &AppState,
    id: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let q = doc_query_map(&req);
    let hien_email = query_bool(&q, "hien_email");
    let du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let Some((_k, ban_ghi)) = tim_id_trong_map(&du_lieu, id) else {
        return Err(loi_khong_tim_thay());
    };
    if str_cua(ban_ghi, "loai") == "nhap" {
        return Err(loi_khong_tim_thay());
    }
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    // Trang tải chi tiết của cả danh sách; chỉ tài khoản đang được xem mới kèm `do=1`.
    if query_bool(&q, "do") {
        do_neu_thieu_so(state, &bang, ban_ghi).await;
    }
    let now = lay_thoi_gian_hien_tai();
    Ok(json_tra(xay_chi_tiet(
        state,
        &bang,
        &du_lieu,
        ban_ghi,
        hien_email,
        now,
    )))
}

/// Xem một tài khoản mà hạn mức chưa đo hoặc số đã cũ thì hỏi nhà cung cấp một lần, chung giãn cách với nút «Kiểm tra lại».
/// Hỏng hay chậm thì trả số đang có: người xem không phải chờ, và lý do hiện khi bấm nút.
async fn do_neu_thieu_so(state: &AppState, bang: &BangPhanLoaiAi, ban_ghi: &Map<String, Value>) {
    const SO_CU_SAU: i64 = 600;
    const CHO_TOI_DA: std::time::Duration = std::time::Duration::from_secs(15);
    let email = str_cua(ban_ghi, "email");
    if email.is_empty() || str_cua(ban_ghi, "trang_thai") == TRANG_THAI_TAM_DUNG {
        return;
    }
    let moi_tu = lay_thoi_gian_hien_tai() - SO_CU_SAU;
    let thieu = |muc: Vec<Value>| !muc.iter().any(|m| m["luc_do"].as_i64().is_some_and(|l| l > moi_tu));
    let ncc = nha_lien_ket(state, bang, ban_ghi);
    let web = state.nha_cung_cap.tim(str_cua(ban_ghi, "module_id"));
    let luot_lk = ncc
        .as_ref()
        .and_then(|n| n.lien_ket())
        .filter(|lk| lk.dung_duoc(email) == Some(true) && thieu(lk.cac_muc(email)))
        .and_then(|lk| lk.do_lai(email));
    let luot_web = web.as_ref().filter(|w| thieu(w.cac_muc(email))).and_then(|w| w.do_lai(email));
    if (luot_lk.is_none() && luot_web.is_none()) || state.api_tai_khoan.kiem_va_ghi_moc_lam_moi(str_cua(ban_ghi, "id")).is_err() {
        return;
    }
    let _ = tokio::time::timeout(CHO_TOI_DA, do_hai_cua(luot_lk, luot_web)).await;
}

/// Đo cả hai cửa của một tài khoản cùng lúc. Một cửa đo được là xong, kèm lý do của cửa còn lại nếu nó hỏng (số của cửa đó vẫn là
/// số cũ); hỏng cả thì trả lý do của cửa liên kết trước.
async fn do_hai_cua(lien_ket: Option<BoxFutureNhan<'_>>, web: Option<BoxFutureNhan<'_>>) -> Result<Option<String>, String> {
    let chay = async |luot: Option<BoxFutureNhan<'_>>| match luot {
        Some(l) => Some(l.await),
        None => None,
    };
    let (a, b) = tokio::join!(chay(lien_ket), chay(web));
    match (a, b) {
        (Some(Ok(())), Some(Err(e))) | (Some(Err(e)), Some(Ok(()))) => Ok(Some(e)),
        (Some(Err(e)), _) | (None, Some(Err(e))) => Err(e),
        _ => Ok(None),
    }
}

pub async fn chi_tiet_da_luu(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let resp = match xu_ly_chi_tiet_da_luu(&state, &id, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 3. POST /api/tai-khoan/da-luu/{id}/chi-tiet/lam-moi ─────────────────────

async fn xu_ly_lam_moi_chi_tiet(
    state: &AppState,
    id: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let ban_ghi = kiem_ban_ghi_khong_nhap(state, id)?;
    if str_cua(&ban_ghi, "trang_thai") == TRANG_THAI_TAM_DUNG {
        return Err(LoiApi::new(
            403_u16,
            "Tài khoản đã tạm dừng; bật lại mới kiểm tra được.",
            None,
            Some("tam_dung"),
        ));
    }
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let ncc = nha_lien_ket(state, &bang, &ban_ghi);
    let email = str_cua(&ban_ghi, "email");
    let web = state.nha_cung_cap.tim(str_cua(&ban_ghi, "module_id")).filter(|_| !email.is_empty());
    let luot_lk = ncc.as_ref()
        .and_then(|n| n.lien_ket())
        .filter(|_| !email.is_empty())
        .and_then(|lk| lk.do_lai(email));
    let luot_web = web.as_ref().and_then(|w| w.do_lai(email));
    if luot_lk.is_none() && luot_web.is_none() {
        return Err(LoiApi::new(
            409_u16,
            "Nhà cung cấp không hỗ trợ hỏi lại hạn mức.",
            None,
            Some("khong_ho_tro_hoi"),
        ));
    }
    // Chỉ giữ mốc cho lượt đo được hỗ trợ.
    let real_id = str_cua(&ban_ghi, "id");
    if let Err(cho_lai_sau_giay) = state.api_tai_khoan.kiem_va_ghi_moc_lam_moi(real_id) {
        let than = json!({
            "error": {
                "message": "Làm mới hạn mức quá sớm.",
                "type": "rate_limit_error",
                "code": "lam_moi_qua_som",
            },
            "cho_lai_sau_giay": cho_lai_sau_giay,
        });
        return Ok((StatusCode::TOO_MANY_REQUESTS, Json(than)).into_response());
    }
    let canh_bao = do_hai_cua(luot_lk, luot_web).await.map_err(|cau| {
        LoiApi::new(502_u16, cau, None, Some("khong_hoi_duoc"))
    })?;
    let du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let Some((_, ban_moi)) = tim_id_trong_map(&du_lieu, id) else {
        return Err(loi_khong_tim_thay());
    };
    if str_cua(ban_moi, "loai") == "nhap" {
        return Err(loi_khong_tim_thay());
    }
    let chi_tiet = xay_chi_tiet(
        state,
        &bang,
        &du_lieu,
        ban_moi,
        query_bool(&doc_query_map(&req), "hien_email"),
        lay_thoi_gian_hien_tai(),
    );
    Ok(json_tra(json!({"chi_tiet": chi_tiet, "canh_bao": canh_bao})))
}

pub async fn lam_moi_chi_tiet(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let resp = match xu_ly_lam_moi_chi_tiet(&state, &id, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 4. GET /api/tai-khoan/tong-quan ──────────────────────────────────────────

async fn xu_ly_tong_quan(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let q = doc_query_map(&req);
    let nha = q.get("nha").map(String::as_str).unwrap_or("");
    let duong = q.get("duong").map(String::as_str).unwrap_or("");
    let hien_email = query_bool(&q, "hien_email");
    let du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let now = lay_thoi_gian_hien_tai();
    let cong = liet_ke_cong_khai(state, &du_lieu, &bang, hien_email, now);

    let mut tong = 0_usize;
    let mut binh_thuong = 0_usize;
    let mut can_xu_ly = 0_usize;
    let mut loi_dem = 0_usize;
    let mut tam_dung = 0_usize;
    let mut chua_biet = 0_usize;
    for b in &cong {
        let (n, d) = nhom_duong_cua_ban(&bang, b);
        if !nha.is_empty() && n != nha {
            continue;
        }
        if !duong.is_empty() && d != duong {
            continue;
        }
        tong += 1_usize;
        if b.get("trang_thai").and_then(Value::as_str) == Some(TRANG_THAI_TAM_DUNG) {
            tam_dung += 1_usize;
            continue;
        }
        match b
            .get("dang_nhap")
            .and_then(Value::as_object)
            .and_then(|dn| dn.get("trang_thai"))
            .and_then(Value::as_str)
        {
            Some("can_xu_ly") => can_xu_ly += 1_usize,
            Some("loi") => loi_dem += 1_usize,
            Some("chua") => chua_biet += 1_usize,
            Some("ok") => binh_thuong += 1_usize,
            _ => {}
        }
    }
    Ok(json_tra(json!({
        "tong": tong,
        "binh_thuong": binh_thuong,
        "can_xu_ly": can_xu_ly,
        "loi": loi_dem,
        "tam_dung": tam_dung,
        "chua_biet": chua_biet,
        "het_limit_theo_muc": [],
        "co_so_lieu_han_muc": false,
        "giu_hang_1": [],
    })))
}

pub async fn tong_quan(State(state): State<AppState>, req: Request) -> Response {
    let resp = match xu_ly_tong_quan(&state, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 5. GET /api/tai-khoan/nhom-loai ──────────────────────────────────────────

async fn xu_ly_nhom_loai(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let q = doc_query_map(&req);
    let hien_email = query_bool(&q, "hien_email");
    let du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let so_luong = doc_so_luong_dung(&state.cau_hinh.data_dir);
    let now = lay_thoi_gian_hien_tai();
    let ds = liet_ke_cong_khai(state, &du_lieu, &bang, hien_email, now);

    let mut gom: BTreeMap<String, BTreeMap<String, Vec<Map<String, Value>>>> = BTreeMap::new();
    for b in ds {
        let nhom = b
            .get("nhom")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let loai = b
            .get("loai_tai_khoan")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        gom.entry(nhom).or_default().entry(loai).or_default().push(b);
    }

    let mut ra = Map::new();
    for (nhom, theo_loai) in gom {
        let mut nhom_obj = Map::new();
        for (loai, mut items) in theo_loai {
            let mut thu_tu: Vec<(usize, usize)> = items
                .iter()
                .enumerate()
                .map(|(idx, b)| {
                    let dd = b.get("dich_dung").and_then(Value::as_str).unwrap_or("");
                    (bang.thu_tu_dich_dung(dd), idx)
                })
                .collect();
            thu_tu.sort_unstable();
            let mut chon: Option<String> = None;
            for (_rank, idx) in thu_tu {
                let b = &items[idx];
                if b.get("trang_thai").and_then(Value::as_str) == Some(TRANG_THAI_TAM_DUNG) {
                    continue;
                }
                let id = b.get("id").and_then(Value::as_str).unwrap_or("");
                if con_het_han_muc(&so_luong, id, now) > 0_i64 {
                    continue;
                }
                chon = Some(id.to_owned());
                break;
            }
            for b in &mut items {
                let id = b.get("id").and_then(Value::as_str).unwrap_or("");
                let dang_dung = chon.as_deref().is_some_and(|c| c == id);
                b.insert("dang_dung".to_owned(), Value::Bool(dang_dung));
            }
            let tk_arr: Vec<Value> = items.into_iter().map(Value::Object).collect();
            let dang_dung_val = match chon {
                Some(s) => Value::String(s),
                None => Value::Null,
            };
            nhom_obj.insert(
                loai,
                json!({
                    "tai_khoan": tk_arr,
                    "dang_dung": dang_dung_val,
                }),
            );
        }
        ra.insert(nhom, Value::Object(nhom_obj));
    }

    Ok(json_tra(json!({"nhom_loai": ra})))
}

pub async fn nhom_loai(State(state): State<AppState>, req: Request) -> Response {
    let resp = match xu_ly_nhom_loai(&state, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 6. GET /api/tai-khoan/bang-phan-loai ─────────────────────────────────────

async fn xu_ly_bang_phan_loai(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    Ok(json_tra(bang.json_bang_phan_loai()))
}

pub async fn bang_phan_loai(State(state): State<AppState>, req: Request) -> Response {
    let resp = match xu_ly_bang_phan_loai(&state, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 7. GET /api/tai-khoan/duong-dung ─────────────────────────────────────────

async fn xu_ly_duong_dung(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let so_luong = doc_so_luong_dung(&state.cau_hinh.data_dir);
    let now = lay_thoi_gian_hien_tai();
    let cong = liet_ke_cong_khai(state, &du_lieu, &bang, false, now);

    // Mỗi module chỉ đọc kho một lần cho cả danh sách.
    let mut cua_web = BTreeMap::new();
    for n in state.nha_cung_cap.tat_ca() {
        let chu = n.id();
        if !may_dang_nhap::co_cua_web_rieng(chu) {
            continue;
        }
        let co = may_dang_nhap::email_co_phien_web(state, chu).map_err(|_| {
            LoiApi::new(503_u16, "Chưa đọc được kho phiên web.", Some("server_error"), Some("khong_doc_duoc"))
        })?;
        let hong: BTreeSet<String> = n.phien_hong().into_iter().map(|e| e.trim().to_ascii_lowercase()).collect();
        cua_web.insert(chu.to_owned(), (n.ten().to_owned(), co, hong));
    }

    let mut ds = Vec::with_capacity(cong.len());
    for ck in cong {
        let id = ck.get("id").and_then(Value::as_str).unwrap_or("");
        let tt = match du_lieu.get(id).and_then(Value::as_object) {
            Some(bg) => trang_thai_duong_that(state, &bang, bg, now),
            None => Map::new(),
        };
        let dang_dung_duong = chon_duong(&tt);
        let bg = du_lieu.get(id).and_then(Value::as_object);
        let ncc = bg.and_then(|b| nha_lien_ket(state, &bang, b));
        let lk = ncc.as_ref().and_then(|n| n.lien_ket());
        let mut duong_arr = Vec::with_capacity(tt.len());
        for (dich, muc_v) in &tt {
            let muc = muc_v.as_object();
            let trang_thai = muc
                .and_then(|o| o.get("trang_thai"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let moc_hoi_lai = muc
                .and_then(|o| o.get("moc_hoi_lai"))
                .and_then(Value::as_i64)
                .unwrap_or(0_i64);
            let lk = lk.filter(|l| l.duong() == dich.as_str());
            let that = lk.and_then(|l| l.han_muc(bg.map_or("", |b| str_cua(b, "email"))));
            let mut d = json!({
                "dich": dich,
                "trang_thai": trang_thai,
                "moc_hoi_lai": moc_hoi_lai,
                "han_muc": that.unwrap_or_else(|| han_muc_theo_duong(&so_luong, id, dich)),
            });
            if let Some(n) = ncc.as_ref().filter(|_| lk.is_some()) {
                d["ten"] = json!(n.ten());
            }
            // Tên hiện trên nút liên kết: nối được bằng mã, hoặc máy tự nối trong trình duyệt của tài khoản.
            let noi_kem = bg.is_some_and(|b| super::may_dang_nhap::noi_kem_duoc(&bang, b));
            if let Some(l) = lk.filter(|l| l.bang_ma() || noi_kem) {
                d["lien_ket"] = json!(l.ten_duong());
                d["noi_kem"] = json!(noi_kem);
                d["bang_ma"] = json!(l.bang_ma());
            }
            duong_arr.push(d);
        }
        // Cửa web không tham gia chọn đường chat.
        if let Some(b) = bg
            && let Some((ten, co, hong)) = cua_web.get(str_cua(b, "module_id").trim())
        {
            let email = str_cua(b, "email").trim().to_ascii_lowercase();
            let trang_thai = if !co.contains(&email) {
                "chua_co_phien"
            } else if hong.contains(&email) {
                "can_phien_moi"
            } else {
                "san_sang"
            };
            duong_arr.push(json!({
                "dich": "web",
                "ten": ten,
                "dan_phien": true,
                "trang_thai": trang_thai,
                "moc_hoi_lai": 0,
                "han_muc": null,
            }));
        }
        ds.push(json!({
            "id": id,
            "goi": bg.and_then(|b| goi_hien(state, b)),
            "email_che": ck.get("email_che").cloned().unwrap_or(Value::String(String::new())),
            "nhom": ck.get("nhom").cloned().unwrap_or(Value::String(String::new())),
            "duong": duong_arr,
            "dang_dung_duong": dang_dung_duong,
        }));
    }
    Ok(json_tra(json!({"tai_khoan": ds})))
}

pub async fn duong_dung(State(state): State<AppState>, req: Request) -> Response {
    let resp = match xu_ly_duong_dung(&state, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 8. POST /api/tai-khoan/da-luu/{id}/lien-ket-codex ────────────────────────

async fn xu_ly_lien_ket_codex(
    state: &AppState,
    id: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let ban_ghi = kiem_ban_ghi_khong_nhap(state, id)?;
    bat_dau_lien_ket(state, &ban_ghi, nguoi_thuc_hien_tu_phien(&phien)).await
}

pub async fn lien_ket_codex(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let resp = match xu_ly_lien_ket_codex(&state, &id, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 9. POST /api/tai-khoan/da-luu/{id}/lien-ket-codex/hoan-tat ──────────────
// Hỏi tiến độ: máy chủ tự nhận phiên khi người dùng duyệt mã. `url_callback` của bản cũ vẫn nhận nhưng không dùng.

async fn xu_ly_hoan_tat_codex(
    state: &AppState,
    id: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let than = doc_than(state, req).await?;
    if let Some(v) = than.get("url_callback")
        && !v.is_string()
    {
        return Err(LoiApi::new(
            400_u16,
            "Thiếu trường «url_callback» (chuỗi).",
            None,
            Some("invalid_value"),
        ));
    }
    let ban_ghi = kiem_ban_ghi_khong_nhap(state, id)?;
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let ncc = nha_lien_ket(state, &bang, &ban_ghi);
    let Some(lk) = ncc.as_ref().and_then(|n| n.lien_ket()) else {
        return Err(loi_thieu_lien_ket(bang.nhom_hieu_luc(str_cua(&ban_ghi, "nhom"))));
    };
    let (thanh_cong, dang_cho, ma_loi, huong_dan) = match lk.tien_do(str_cua(&ban_ghi, "email")) {
        TienDoLienKet::Xong => {
            super::may_dang_nhap::ghi_lien_ket_xong(state, &bang, id, &ban_ghi);
            (true, false, String::new(), String::new())
        }
        TienDoLienKet::Cho(m) => (false, true, "dang_cho".to_owned(), format!("Đang chờ bạn nhập mã {} ở {}.", m.ma, m.url)),
        TienDoLienKet::ChuaBatDau => (false, false, "chua_bat_dau".to_owned(), "Bấm liên kết để lấy mã.".to_owned()),
        TienDoLienKet::Loi { ma_loi, huong_dan } => (false, false, ma_loi, huong_dan),
    };
    Ok(json_tra(json!({
        "thanh_cong": thanh_cong, "dang_cho": dang_cho, "can_nguoi": false, "ma_loi": ma_loi, "huong_dan": huong_dan,
    })))
}

pub async fn hoan_tat_codex(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let resp = match xu_ly_hoan_tat_codex(&state, &id, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 10. POST /api/tai-khoan/da-luu/{id}/thu-lai-codex ────────────────────────

async fn xu_ly_thu_lai_codex(
    state: &AppState,
    id: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let ban_ghi = kiem_ban_ghi_khong_nhap(state, id)?;
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let now = lay_thoi_gian_hien_tai();
    let tt = trang_thai_duong_that(state, &bang, &ban_ghi, now);
    let Some(ncc) = nha_lien_ket(state, &bang, &ban_ghi) else {
        return Err(loi_thieu_lien_ket(bang.nhom_hieu_luc(str_cua(&ban_ghi, "nhom"))));
    };
    let tt_duong = tt
        .get(ncc.lien_ket().map_or("", |lk| lk.duong()))
        .and_then(Value::as_object)
        .and_then(|o| o.get("trang_thai"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !TRANG_THAI_CHO_THU_LAI.contains(&tt_duong) {
        return Err(LoiApi::new(
            409_u16,
            "Đường này không ở trạng thái cần thử liên kết lại.",
            None,
            Some("khong_can_thiet"),
        ));
    }
    bat_dau_lien_ket(state, &ban_ghi, nguoi_thuc_hien_tu_phien(&phien)).await
}

pub async fn thu_lai_codex(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let resp = match xu_ly_thu_lai_codex(&state, &id, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 11. GET /api/tai-khoan/han-muc ───────────────────────────────────────────

async fn xu_ly_han_muc(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let so_luong = doc_so_luong_dung(&state.cau_hinh.data_dir);
    let now = lay_thoi_gian_hien_tai();
    let cong = liet_ke_cong_khai(state, &du_lieu, &bang, false, now);
    let ds: Vec<Value> = cong
        .into_iter()
        .map(|tk| {
            let id = tk.get("id").and_then(Value::as_str).unwrap_or("");
            let hm = match lay_han_muc_tu_so(&so_luong, id) {
                Some(m) if !m.is_empty() => Value::Object(m),
                _ => Value::String("khong_biet".to_owned()),
            };
            json!({"id": id, "han_muc": hm})
        })
        .collect();
    Ok(json_tra(json!({"tai_khoan": ds})))
}

pub async fn han_muc(State(state): State<AppState>, req: Request) -> Response {
    let resp = match xu_ly_han_muc(&state, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 12. GET /api/tai-khoan/luong-dung ────────────────────────────────────────

async fn xu_ly_luong_dung(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let _phien = phien_quan_tri(state, &req)?;
    let q = doc_query_map(&req);

    let trang = match q.get("trang").map(String::as_str) {
        None | Some("") => 1_usize,
        Some(s) => s.trim().parse::<usize>().map_err(|_| {
            LoiApi::new(
                400_u16,
                "trang/moi_trang phải là số nguyên.",
                None,
                Some("invalid_value"),
            )
        })?,
    };
    let moi_trang = match q.get("moi_trang").map(String::as_str) {
        None | Some("") => 30_usize,
        Some(s) => s.trim().parse::<usize>().map_err(|_| {
            LoiApi::new(
                400_u16,
                "trang/moi_trang phải là số nguyên.",
                None,
                Some("invalid_value"),
            )
        })?,
    };
    if trang < 1_usize || !(1_usize..=100_usize).contains(&moi_trang) {
        return Err(LoiApi::new(
            400_u16,
            "trang ≥ 1; moi_trang trong 1..100.",
            None,
            Some("invalid_value"),
        ));
    }

    let tai_khoan_id = q
        .get("tai_khoan_id")
        .map(|s| s.trim())
        .unwrap_or("");
    let so_luong = doc_so_luong_dung(&state.cau_hinh.data_dir);
    let now = lay_thoi_gian_hien_tai();

    if tai_khoan_id.is_empty() {
        let kho = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        let mut ids: Vec<&String> = so_luong.keys().filter(|id| kho.contains_key(*id)).collect();
        ids.sort();
        let mut hang = Vec::with_capacity(ids.len());
        for id in ids {
            let (dung, hm) = tom_tat_dung_tu_so(&so_luong, id, now);
            let hom_nay = dung.get("hom_nay").and_then(Value::as_i64).unwrap_or(0_i64);
            let bay_ngay = dung.get("7_ngay").and_then(Value::as_i64).unwrap_or(0_i64);
            hang.push(json!({
                "tai_khoan_id": id,
                "hom_nay": hom_nay,
                "7_ngay": bay_ngay,
                "han_muc": hm,
            }));
        }
        let tong_hang = hang.len();
        let bat_dau = (trang - 1_usize).saturating_mul(moi_trang);
        let cat: Vec<Value> = hang.into_iter().skip(bat_dau).take(moi_trang).collect();
        return Ok(json_tra(json!({
            "tai_khoan": cat,
            "trang": trang,
            "moi_trang": moi_trang,
            "tong_hang": tong_hang,
        })));
    }

    let du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    if !du_lieu.contains_key(tai_khoan_id) {
        return Err(LoiApi::new(
            404_u16,
            "Tài khoản không có.",
            None,
            Some("not_found"),
        ));
    }

    let tu_ngay = match q.get("tu_ngay").map(String::as_str).filter(|s| !s.is_empty()) {
        Some(s) if la_ngay_iso_don(s) => Some(s),
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "tu_ngay phải dạng YYYY-MM-DD.",
                None,
                Some("invalid_value"),
            ));
        }
        None => None,
    };
    let den_ngay = match q.get("den_ngay").map(String::as_str).filter(|s| !s.is_empty()) {
        Some(s) if la_ngay_iso_don(s) => Some(s),
        Some(_) => {
            return Err(LoiApi::new(
                400_u16,
                "den_ngay phải dạng YYYY-MM-DD.",
                None,
                Some("invalid_value"),
            ));
        }
        None => None,
    };

    let Some((hang, tong)) = thong_ke_luong_dung(&so_luong, tai_khoan_id, tu_ngay, den_ngay) else {
        return Ok(json_tra(json!({
            "tai_khoan_id": tai_khoan_id,
            "ngay": [],
            "tong": Value::Null,
            "trang": trang,
            "moi_trang": moi_trang,
            "tong_hang": 0_usize,
        })));
    };
    let tong_hang = hang.len();
    let bat_dau = (trang - 1_usize).saturating_mul(moi_trang);
    let cat: Vec<Value> = hang.into_iter().skip(bat_dau).take(moi_trang).collect();
    Ok(json_tra(json!({
        "tai_khoan_id": tai_khoan_id,
        "ngay": cat,
        "tong": tong,
        "trang": trang,
        "moi_trang": moi_trang,
        "tong_hang": tong_hang,
    })))
}

pub async fn luong_dung(State(state): State<AppState>, req: Request) -> Response {
    let resp = match xu_ly_luong_dung(&state, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 13. POST /api/tai-khoan/da-luu ───────────────────────────────────────────

fn dung_tham_so_tu_muc_lo(
    state: &AppState,
    bang: &BangPhanLoaiAi,
    du_lieu: &Map<String, Value>,
    muc: &Map<String, Value>,
) -> Result<LuuThamSo, LoiApi> {
    let (mid, nhom) = module_va_nhom_tu_muc(state, muc)?;
    let (bi_mat_moi, kieu_moi, la_khoa) = bi_mat_moi_tu_muc(muc)?;
    let mat_khau_muc = if la_khoa {
        None
    } else {
        chuoi_tuy_chon_owned(muc, "mat_khau")?
    };
    let (cach_muc, ho_so_muc) = cach_va_ho_so(bang, muc, du_lieu)?;
    let id_muc = chuoi_tuy_chon_owned(muc, "id")?.filter(|s| !s.is_empty());
    Ok(LuuThamSo {
        id: id_muc,
        email: chuoi_tuy_chon_owned(muc, "email")?,
        mat_khau: mat_khau_muc,
        totp_secret: chuoi_tuy_chon_owned(muc, "totp_secret")?,
        nhan: chuoi_tuy_chon_owned(muc, "nhan")?,
        trang_thai: chuoi_tuy_chon_owned(muc, "trang_thai")?,
        module_id: mid,
        nhom,
        bac_goi: chuoi_tuy_chon_owned(muc, "bac_goi")?,
        loai_tai_khoan: chuoi_tuy_chon_owned(muc, "loai_tai_khoan")?,
        dich_dung: chuoi_tuy_chon_owned(muc, "dich_dung")?,
        dang_nhap_bang: chuoi_tuy_chon_owned(muc, "dang_nhap_bang")?,
        tai_khoan_dnh_id: tai_khoan_dnh_id_tuy_chon(bang, muc)?,
        dung_cho: dung_cho_tuy_chon(muc)?,
        dia_chi: chuoi_tuy_chon_owned(muc, "dia_chi")?,
        bi_mat: bi_mat_moi,
        kieu_bi_mat: kieu_moi,
        cach_dang_nhap: cach_muc,
        ho_so: ho_so_muc,
    })
}

type KetQuaLuuDong = Vec<Result<(String, Map<String, Value>), String>>;

/// Lưu nhiều tài khoản trong một lần ghi kho. Trả kết quả theo đúng thứ tự vào (mã + bản ghi, hoặc mã lỗi của dòng đó),
/// kèm riêng kết quả đồng bộ tạm dừng để nơi gọi tự quyết có báo lỗi hay không.
pub(super) fn luu_danh_sach(
    state: &AppState,
    ds: &[Value],
    nguoi: &str,
) -> Result<(KetQuaLuuDong, Result<(), LoiApi>), LoiApi> {
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let now = lay_thoi_gian_hien_tai();
    let mut ket_qua = Vec::with_capacity(ds.len());
    let mut ids_can_reset = Vec::new();
    {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        for muc in ds {
            let res = muc
                .as_object()
                .ok_or_else(loi_invalid_value)
                .and_then(|muc| dung_tham_so_tu_muc_lo(state, &bang, &du_lieu, muc))
                .and_then(|tham_so| ap_dung_luu(&bang, &mut du_lieu, tham_so, now));
            match res {
                Ok((bg, id, doi)) => {
                    if doi {
                        ids_can_reset.push(id.clone());
                    }
                    ket_qua.push(Ok((id, bg)));
                }
                Err(e) => {
                    let code = e.code.as_deref().unwrap_or("invalid_value");
                    if matches!(code, "kho_hong" | "thieu_khoa_chinh" | "module_chua_cai") {
                        return Err(e);
                    }
                    ket_qua.push(Err(code.to_owned()));
                }
            }
        }
        if ket_qua.iter().any(Result::is_ok) {
            ghi_kho_tai_khoan(&state.cau_hinh, &du_lieu)?;
        }
        for id in &ids_can_reset {
            xoa_trang_thai_thu_lai_best_effort(&state.cau_hinh, state.bo_giai_ma.as_ref(), id);
        }
    }
    let dong_bo = if ket_qua.iter().any(Result::is_ok) {
        dong_bo_tam_dung(state)
    } else {
        Ok(())
    };
    for id in &ids_can_reset {
        super::hang_loat::xoa_can_nguoi_theo_khoa(state, id);
    }
    let xong = ket_qua.iter().filter(|k| k.is_ok()).count();
    ghi_nhat_ky(
        state,
        "quan_tri",
        "thong_tin",
        &format!("Lưu hàng loạt tài khoản đã lưu ({xong} xong, {} lỗi)", ket_qua.len() - xong),
        BTreeMap::from([("nguoi_thuc_hien".to_owned(), Value::String(nguoi.to_owned()))]),
    );
    Ok((ket_qua, dong_bo))
}

async fn xu_ly_luu_da_luu(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let than = doc_than(state, req).await?;
    let nguoi = nguoi_thuc_hien_tu_phien(&phien);
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let (_nhom_map, loai_manifest, _mf) = doc_manifest_nhom_va_loai_module(&state.cau_hinh.data_dir);
    let so_luong = doc_so_luong_dung(&state.cau_hinh.data_dir);
    let now = lay_thoi_gian_hien_tai();

    if let Some(Value::Array(ds)) = than.get("tai_khoan") {
        let (ket_qua, dong_bo) = luu_danh_sach(state, ds, &nguoi)?;
        // Đồng bộ tạm dừng hỏng thì báo rõ, không coi như đã có hiệu lực.
        dong_bo?;
        let ket_qua_map = doc_ket_qua_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref());
        let mut luu_items = Vec::new();
        let mut loi_items = Vec::new();
        for (idx, kq) in ket_qua.into_iter().enumerate() {
            match kq {
                Ok((id, bg)) => {
                    let kq = ket_qua_map.get(&id).and_then(Value::as_object);
                    luu_items.push(Value::Object(ban_cong_khai(&bang, &loai_manifest, &so_luong, &bg, kq, false, now)));
                }
                Err(ma) => loi_items.push(json!({"dong": idx + 1_usize, "ma": ma})),
            }
        }
        return Ok(json_tra(json!({
            "luu": luu_items,
            "loi": loi_items,
        })));
    }

    // Chế độ đơn.
    let tai_id = chuoi_tuy_chon_owned(&than, "id")?.filter(|s| !s.is_empty());
    let mut email_val = chuoi_tuy_chon_owned(&than, "email")?;
    let (bi_mat_moi, kieu_moi, la_khoa) = bi_mat_moi_tu_muc(&than)?;
    let (mid, nhom) = module_va_nhom_tu_muc(state, &than)?;
    let bac_goi = chuoi_tuy_chon_owned(&than, "bac_goi")?;
    let loai_tk = chuoi_tuy_chon_owned(&than, "loai_tai_khoan")?;
    let dich_dung = chuoi_tuy_chon_owned(&than, "dich_dung")?;
    let dang_nhap_bang = chuoi_tuy_chon_owned(&than, "dang_nhap_bang")?;
    let tai_khoan_dnh_id = tai_khoan_dnh_id_tuy_chon(&bang, &than)?;
    let dung_cho = dung_cho_tuy_chon(&than)?;
    let dia_chi = chuoi_tuy_chon_owned(&than, "dia_chi")?;
    let totp_secret = chuoi_tuy_chon_owned(&than, "totp_secret")?;
    let nhan = chuoi_tuy_chon_owned(&than, "nhan")?;
    let trang_thai = chuoi_tuy_chon_owned(&than, "trang_thai")?;

    let (bk, id_saved, thong_tin_doi) = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        let (cach_them, ho_so_them) = cach_va_ho_so(&bang, &than, &du_lieu)?;
        let la_ho_so = cach_them.as_deref().is_some_and(|c| {
            !bang.cach_dang_nhap.ho_so.is_empty()
                && c.trim().eq_ignore_ascii_case(&bang.cach_dang_nhap.ho_so)
        });
        if la_ho_so
            && email_val.as_deref().is_none_or(str::is_empty)
            && let Some(ref hs_id) = ho_so_them
            && let Some((_k, bg_hs)) = tim_id_trong_map(&du_lieu, hs_id)
        {
            let em_hs = str_cua(bg_hs, "email");
            if !em_hs.is_empty() {
                email_val = Some(em_hs.to_owned());
            }
        }
        if tai_id.is_none() && email_val.as_deref().is_none_or(str::is_empty) && !la_khoa {
            return Err(LoiApi::new(
                400_u16,
                "Thiếu trường «email».",
                None,
                Some("invalid_value"),
            ));
        }
        let mat_khau_yeu_cau = if la_khoa || bi_mat_moi.is_some() || la_ho_so {
            None
        } else if tai_id.is_some() || mid.as_deref().is_some_and(super::may_dang_nhap::module_khong_can_mat_khau) {
            chuoi_tuy_chon_owned(&than, "mat_khau")?.filter(|s| !s.is_empty())
        } else {
            Some(chuoi_bat_buoc_owned(&than, "mat_khau")?)
        };
        let tham_so = LuuThamSo {
            id: tai_id,
            email: email_val,
            mat_khau: mat_khau_yeu_cau,
            totp_secret,
            nhan,
            trang_thai,
            module_id: mid,
            nhom,
            bac_goi,
            loai_tai_khoan: loai_tk,
            dich_dung,
            dang_nhap_bang,
            tai_khoan_dnh_id,
            dung_cho,
            dia_chi,
            bi_mat: bi_mat_moi,
            kieu_bi_mat: kieu_moi,
            cach_dang_nhap: cach_them,
            ho_so: ho_so_them,
        };
        let (bg, id_final, doi) = ap_dung_luu(&bang, &mut du_lieu, tham_so, now)?;
        ghi_kho_tai_khoan(&state.cau_hinh, &du_lieu)?;
        if doi {
            xoa_trang_thai_thu_lai_best_effort(&state.cau_hinh, state.bo_giai_ma.as_ref(), &id_final);
        }
        let ket_qua_map = doc_ket_qua_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref());
        let kq = ket_qua_map.get(&id_final).and_then(Value::as_object);
        let bk = ban_cong_khai(&bang, &loai_manifest, &so_luong, &bg, kq, false, now);
        (bk, id_final, doi)
    };
    let dong_bo = dong_bo_tam_dung(state);

    if thong_tin_doi {
        super::hang_loat::xoa_can_nguoi_theo_khoa(state, &id_saved);
    }

    let dinh_danh_che = bk
        .get("email_che")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            bk.get("dia_chi_che")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("…");
    let mut them = BTreeMap::new();
    them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi));
    ghi_nhat_ky(
        state,
        "quan_tri",
        "thong_tin",
        &format!("Lưu tài khoản đã lưu ({dinh_danh_che})"),
        them,
    );
    dong_bo?;
    Ok(json_tra(json!({"tai_khoan": bk})))
}

pub async fn luu_da_luu(State(state): State<AppState>, req: Request) -> Response {
    let resp = match xu_ly_luu_da_luu(&state, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 14. DELETE /api/tai-khoan/da-luu/{id} ────────────────────────────────────

fn con_dung_phien_lien_ket(
    kho: &Map<String, Value>,
    email: &str,
    nha: &str,
    lien_ket: impl Fn(&Map<String, Value>) -> Option<String>,
) -> bool {
    kho.values().filter_map(Value::as_object).any(|bg| {
        str_cua(bg, "email").trim().eq_ignore_ascii_case(email.trim())
            && (str_cua(bg, "module_id").trim() == nha || lien_ket(bg).as_deref() == Some(nha))
    })
}

const REL_CHO_XOA_PHIEN: &str = "bi_mat/_cho_xoa_phien.json";

fn doc_cho_xoa_phien(state: &AppState) -> Result<Map<String, Value>, LoiApi> {
    match doc_tep_bi_mat_rel_json(&state.cau_hinh, REL_CHO_XOA_PHIEN, state.bo_giai_ma.as_ref()) {
        Ok(None) => Ok(Map::new()),
        Ok(Some(Value::Object(so))) => Ok(so),
        _ => Err(LoiApi::new(
            503_u16,
            "Không đọc được sổ chờ gỡ phiên.",
            Some("server_error"),
            Some("khong_doc_duoc"),
        )),
    }
}

fn ghi_cho_xoa_phien(state: &AppState, so: &Map<String, Value>) -> Result<(), LoiApi> {
    ghi_tep_bi_mat_rel_json(&state.cau_hinh, REL_CHO_XOA_PHIEN, &Value::Object(so.clone()), false)
        .map_err(super::kho_tk::map_loi_ghi_bi_mat)?;
    Ok(())
}

/// Trả `(gỡ phiên liên kết, gỡ phiên module)`: chỉ gỡ ở nơi không còn bản ghi nào dùng.
fn can_go_phien(
    kho: &Map<String, Value>,
    email: &str,
    module: &str,
    nha: &str,
    lien_ket: impl Fn(&Map<String, Value>) -> Option<String>,
) -> (bool, bool) {
    let con = |noi: &str| con_dung_phien_lien_ket(kho, email, noi, &lien_ket);
    (!nha.is_empty() && !con(nha), !module.is_empty() && !con(module))
}

/// Tác vụ chỉ giữ định danh phiên, không giữ mật khẩu của tài khoản đã xoá.
fn go_phien_dang_cho(
    state: &AppState,
    kho: &Map<String, Value>,
    so: &mut Map<String, Value>,
    id: &str,
) -> Result<(), LoiApi> {
    let Some(viec) = so.get(id).and_then(Value::as_object) else {
        return Ok(());
    };
    let email = str_cua(viec, "email");
    let module = str_cua(viec, "module_id");
    let nha = str_cua(viec, "nha_lien_ket");
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let (go_lien_ket, go_module) = can_go_phien(kho, email, module, nha, |bg| {
        nha_lien_ket(state, &bang, bg).map(|n| n.id().to_owned())
    });
    let mut go_lien_ket_hong = false;
    if go_lien_ket
        && let Some(ncc) = state.nha_cung_cap.co_lien_ket().find(|n| n.id() == nha)
        && let Some(lk) = ncc.lien_ket()
    {
        go_lien_ket_hong = lk.go(email).is_err();
    }
    // Module đã gỡ cài vẫn gỡ được phiên; chỉ lỗi thật khi xoá mới giữ tác vụ lại để xoá lại được.
    let go_module_hong = go_module && may_dang_nhap::xoa_phien(state, module, email).is_err();
    if go_lien_ket_hong {
        return Err(loi_go_phien_that_bai());
    }
    if go_module_hong {
        return Err(loi_chua_go_phien());
    }
    so.remove(id);
    ghi_cho_xoa_phien(state, so)
}

fn loi_chua_go_phien() -> LoiApi {
    LoiApi::new(
        503_u16,
        "Chưa gỡ được phiên tài khoản, hãy thử xoá lại.",
        Some("server_error"),
        Some("khong_xoa_duoc_phien"),
    )
}

fn loi_go_phien_that_bai() -> LoiApi {
    LoiApi::new(
        500_u16,
        "Đã xoá khỏi danh sách nhưng chưa xoá được phiên trên máy, hãy bấm xoá lại hoặc xem ổ đĩa.",
        Some("server_error"),
        Some("go_phien_that_bai"),
    )
}

/// Gỡ phiên trước, xoá bản ghi sau: gỡ hỏng thì bản ghi còn để bấm xoá lại.
pub(crate) fn xoa_tai_khoan_luu(state: &AppState, id: &str) -> Result<Option<Map<String, Value>>, LoiApi> {
    let (real_id, da_xoa, go_phien) = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        let mut so = doc_cho_xoa_phien(state)?;
        let (key, da_xoa) = if let Some((k, v)) = tim_id_trong_map(&du_lieu, id) {
            let key = k.clone();
            let da_xoa = v.clone();
            let email = str_cua(&da_xoa, "email");
            let module = str_cua(&da_xoa, "module_id").trim();
            let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
            let nha = nha_lien_ket(state, &bang, &da_xoa).map(|n| n.id().to_owned());
            if !email.is_empty() && (!module.is_empty() || nha.is_some()) {
                so.insert(key.clone(), json!({
                    "id": key,
                    "email": email,
                    "module_id": module,
                    "nha_lien_ket": nha,
                }));
                ghi_cho_xoa_phien(state, &so)?;
            }
            (key, da_xoa)
        } else if let Some((k, viec)) = tim_id_trong_map(&so, id) {
            (k.clone(), viec.clone())
        } else {
            return Ok(None);
        };
        // Gỡ phiên trước khi xoá bản ghi: gỡ hỏng thì bản ghi còn nguyên
        // trong kho để bấm xoá lại, còn trong bộ nhớ hãng đã thôi dùng
        // tài khoản. Kho để xét «còn bản ghi nào dùng phiên» phải trừ
        // chính bản ghi đang xoá, không thì không bao giờ gỡ.
        let con_ban_ghi = du_lieu.contains_key(&key);
        let mut kho_con_lai = du_lieu.clone();
        kho_con_lai.remove(&key);
        let dau_cu = so.get(&key).cloned();
        let go_phien = go_phien_dang_cho(state, &kho_con_lai, &mut so, &key);
        let go_phien = match go_phien {
            Ok(()) if con_ban_ghi => {
                du_lieu.remove(&key);
                match ghi_kho_tai_khoan(&state.cau_hinh, &du_lieu) {
                    Ok(()) => {
                        xoa_trang_thai_thu_lai_best_effort(&state.cau_hinh, state.bo_giai_ma.as_ref(), &key);
                        xoa_ket_qua_dang_nhap_best_effort(&state.cau_hinh, state.bo_giai_ma.as_ref(), &key);
                        super::dang_nhap_tay::xoa_ho_so(state, &da_xoa);
                        Ok(())
                    }
                    Err(e) => {
                        // Phiên đã gỡ mà ghi kho hỏng: giữ lại dấu chờ xoá
                        // để lần xoá sau làm tiếp được phần còn lại.
                        if let Some(dau) = dau_cu {
                            so.insert(key.clone(), dau);
                            let _ = ghi_cho_xoa_phien(state, &so);
                        }
                        Err(e)
                    }
                }
            }
            khac => khac,
        };
        (key, da_xoa, go_phien)
    };
    if go_phien.is_ok() {
        // Đồng bộ phụ: hỏng thì đã ghi nhật ký và hẹn thử lại, không làm hỏng lệnh xoá đã xong.
        let _ = dong_bo_tam_dung(state);
        super::hang_loat::xoa_can_nguoi_theo_khoa(state, &real_id);
    }
    go_phien?;
    Ok(Some(da_xoa))
}

/// Nhà cung cấp cấm một tài khoản mà bản ghi còn phục vụ đường khác (hộp thư Gmail): khoá hẳn bản ghi ở nhà đó thay vì xoá
/// (`bi_cam_luc`: không bật lại, không đăng nhập lại được) và gỡ phiên ở nhà cung cấp như khi xoá, để nhà đó thôi dùng nó còn bí mật vẫn ở lại. `Ok(None)`: không có tài khoản này.
pub(crate) fn tam_dung_vi_bi_cam(state: &AppState, id: &str) -> Result<Option<Map<String, Value>>, LoiApi> {
    let (real_id, ban_ghi) = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        let Some((k, _)) = tim_id_trong_map(&du_lieu, id) else {
            return Ok(None);
        };
        let key = k.clone();
        let Some(bg) = du_lieu.get_mut(&key).and_then(Value::as_object_mut) else {
            return Ok(None);
        };
        bg.insert("trang_thai".to_owned(), Value::String(TRANG_THAI_TAM_DUNG.to_owned()));
        bg.insert(BI_CAM_LUC.to_owned(), json!(lay_thoi_gian_hien_tai()));
        bg.insert("cap_nhat".to_owned(), json!(lay_thoi_gian_hien_tai()));
        let ban_ghi = bg.clone();
        ghi_kho_tai_khoan(&state.cau_hinh, &du_lieu)?;
        let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
        let email = str_cua(&ban_ghi, "email");
        if !email.is_empty()
            && let Some(ncc) = nha_lien_ket(state, &bang, &ban_ghi)
            && let Some(lk) = ncc.lien_ket()
            && let Err(loi) = lk.go(email)
        {
            // Tạm dừng vì bị cấm vẫn tạm dừng, chỉ ghi nhật ký cảnh báo.
            tracing::warn!(%loi, "không gỡ được phiên của tài khoản vừa tạm dừng");
        }
        if let Err(ma) = super::may_dang_nhap::xoa_phien(state, str_cua(&ban_ghi, "module_id").trim(), email) {
            tracing::warn!(%ma, "không gỡ được phiên của tài khoản vừa tạm dừng");
        }
        (key, ban_ghi)
    };
    let dong_bo = dong_bo_tam_dung(state);
    super::hang_loat::xoa_can_nguoi_theo_khoa(state, &real_id);
    dong_bo?;
    Ok(Some(ban_ghi))
}

async fn xu_ly_xoa_da_luu(
    state: &AppState,
    id: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let nguoi = nguoi_thuc_hien_tu_phien(&phien);
    // Xoá chưa xong vẫn phải có dòng nhật ký, nhưng không nói đã xoá khi bản ghi còn để xoá lại.
    let chua_xong = match xoa_tai_khoan_luu(state, id) {
        Ok(da_xoa) => {
            da_xoa.ok_or_else(loi_khong_tim_thay)?;
            None
        }
        Err(e) if matches!(e.code.as_deref(), Some("khong_xoa_duoc_phien" | "go_phien_that_bai")) => Some(e),
        Err(e) => return Err(e),
    };
    let mut them = BTreeMap::new();
    them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi));
    ghi_nhat_ky(
        state,
        "quan_tri",
        "thong_tin",
        if chua_xong.is_some() { "Xoá tài khoản đã lưu chưa hoàn tất" } else { "Xoá tài khoản đã lưu" },
        them,
    );
    if let Some(e) = chua_xong {
        return Err(e);
    }
    Ok(json_tra(json!({"da_xoa": true})))
}

pub async fn xoa_da_luu(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let resp = match xu_ly_xoa_da_luu(&state, &id, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 15. POST /api/tai-khoan/da-luu/{id}/tam-dung ─────────────────────────────

async fn xu_ly_tam_dung_da_luu(
    state: &AppState,
    id: &str,
    req: Request,
) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let than = doc_than(state, req).await?;
    let Some(tam_dung) = than.get("tam_dung").and_then(Value::as_bool) else {
        return Err(LoiApi::new(
            400_u16,
            "Thiếu trường «tam_dung» (true/false).",
            None,
            Some("invalid_value"),
        ));
    };
    let nguoi = nguoi_thuc_hien_tu_phien(&phien);
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let (_nhom_map, loai_manifest, _mf) = doc_manifest_nhom_va_loai_module(&state.cau_hinh.data_dir);
    let so_luong = doc_so_luong_dung(&state.cau_hinh.data_dir);
    let now = lay_thoi_gian_hien_tai();

    let bk = {
        let _ghi = state.xac_thuc_web.khoa_ghi();
        let mut du_lieu = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
        let Some((k, _v)) = tim_id_trong_map(&du_lieu, id) else {
            return Err(loi_khong_tim_thay());
        };
        let key = k.clone();
        let Some(bg) = du_lieu.get_mut(&key).and_then(Value::as_object_mut) else {
            return Err(loi_khong_tim_thay());
        };
        if !tam_dung && bi_cam(bg) {
            return Err(LoiApi::new(
                409_u16,
                "Nhà cung cấp đã khoá tài khoản này nên không bật lại được. Nếu tài khoản đã được mở khoá thì xoá nó ở đây rồi thêm lại.",
                None,
                Some(super::may_dang_nhap::TAI_KHOAN_BI_CAM),
            ));
        }
        let tt_moi = if tam_dung { TRANG_THAI_TAM_DUNG } else { "" };
        bg.insert("trang_thai".to_owned(), Value::String(tt_moi.to_owned()));
        bg.insert("cap_nhat".to_owned(), json!(now));
        let bg_cloned = bg.clone();
        ghi_kho_tai_khoan(&state.cau_hinh, &du_lieu)?;
        let ket_qua_map = doc_ket_qua_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref());
        let kq = ket_qua_map.get(&key).and_then(Value::as_object);
        ban_cong_khai(&bang, &loai_manifest, &so_luong, &bg_cloned, kq, false, now)
    };
    let dong_bo = dong_bo_tam_dung(state);

    let email_che = bk
        .get("email_che")
        .and_then(Value::as_str)
        .unwrap_or("…");
    let hanh = if tam_dung { "Tạm dừng" } else { "Bật lại" };
    let mut them = BTreeMap::new();
    them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi));
    ghi_nhat_ky(
        state,
        "quan_tri",
        "thong_tin",
        &format!("{hanh} tài khoản đã lưu ({email_che})"),
        them,
    );
    dong_bo?;
    Ok(json_tra(json!({"tai_khoan": bk})))
}

pub async fn tam_dung_da_luu(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let resp = match xu_ly_tam_dung_da_luu(&state, &id, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

// ── 15b. PUT, DELETE /api/tai-khoan/da-luu/{id}/phien-web ────────────────────

/// Nhận phiên web người dùng tự lấy từ trình duyệt của mình, cho nhà cung cấp mà máy chủ không tự đăng nhập được. Phiên gắn theo email
/// của đúng tài khoản này, và chỉ lưu khi nhà cung cấp còn nhận nó. Giá trị cookie không vào phản hồi hay nhật ký.
async fn xu_ly_phien_web(state: &AppState, id: &str, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let xoa = req.method() == Method::DELETE;
    let ban_ghi = kiem_ban_ghi_khong_nhap(state, id)?;
    let (chu, email) = (str_cua(&ban_ghi, "module_id").trim(), str_cua(&ban_ghi, "email").trim().to_ascii_lowercase());
    let sai = |cau: &str| LoiApi::new(400_u16, cau, None, Some("invalid_value"));
    let ncc = state.nha_cung_cap.nhan_cookie(chu).map(|(n, _)| n).filter(|_| may_dang_nhap::nhan_phien_web(chu) && !email.is_empty());
    let ncc = ncc.ok_or_else(|| sai("Loại tài khoản này không nhận phiên web dán tay."))?;
    // Lượt đăng nhập đang chạy sẽ ghi phiên của nó lên sau: không báo «đã lưu» cho thứ sắp bị ghi đè.
    let _giu = may_dang_nhap::DangChay::giu(id).ok_or_else(|| {
        LoiApi::new(409_u16, "Tài khoản này đang đăng nhập dở, đợi lượt đó xong.", None, Some("dang_chay"))
    })?;
    let viec = if xoa {
        may_dang_nhap::xoa_phien(state, chu, &email)
    } else {
        let than = doc_than(state, req).await?;
        let mut cookie = Zeroizing::new(than.get("cookie").and_then(Value::as_str).unwrap_or("").trim().to_owned());
        let da_co = cookie.split(';').any(|c| c.trim().starts_with("x-userid="));
        if !cookie.is_empty()
            && let Some(ma) = may_dang_nhap::ma_nguoi_con_thieu(state, chu, &email, da_co)
        {
            *cookie = format!("{}; x-userid={ma}", cookie.trim_end_matches([';', ' ']));
        }
        ncc.kiem_cookie(&cookie).await.map_err(|_| sai("Phiên web không hợp lệ, đã hết hạn hoặc là của tài khoản khác."))?;
        may_dang_nhap::luu_phien_web(state, chu, &email, &cookie)
    };
    viec.map_err(|ma| match ma {
        may_dang_nhap::TAI_KHOAN_DA_XOA => loi_khong_tim_thay(),
        may_dang_nhap::PHIEN_CUA_TAI_KHOAN_KHAC => LoiApi::new(409_u16, "Phiên này là của một tài khoản khác đã lưu.", None, Some(ma)),
        _ => LoiApi::new(503_u16, "Chưa ghi được phiên, hãy thử lại.", Some("server_error"), Some(ma)),
    })?;
    let mut them = BTreeMap::new();
    them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi_thuc_hien_tu_phien(&phien)));
    them.insert("module".to_owned(), Value::String(chu.to_owned()));
    ghi_nhat_ky(state, "quan_tri", "thong_tin", if xoa { "Gỡ phiên web của tài khoản đã lưu" } else { "Nhận phiên web cho tài khoản đã lưu" }, them);
    Ok(json_tra(json!({"ok": true})))
}

pub async fn phien_web(State(state): State<AppState>, Path(id): Path<String>, req: Request) -> Response {
    gan_no_store(xu_ly_phien_web(&state, &id, req).await.unwrap_or_else(IntoResponse::into_response))
}

// ── 16. POST /api/tai-khoan/bi-mat ───────────────────────────────────────────

async fn xu_ly_lay_bi_mat(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    chan_khach(state, &req)?;
    let phien = phien_quan_tri(state, &req)?;
    kiem_step_up(state, &phien)?;
    let than = doc_than(state, req).await?;
    let Some(id_raw) = than.get("id").and_then(Value::as_str) else {
        return Err(LoiApi::new(
            400_u16,
            "Thiếu trường «id» của bản ghi.",
            None,
            Some("invalid_value"),
        ));
    };
    if id_raw.trim().is_empty() {
        return Err(LoiApi::new(
            400_u16,
            "Thiếu trường «id» của bản ghi.",
            None,
            Some("invalid_value"),
        ));
    }
    let hanh_dong = than.get("hanh_dong").and_then(Value::as_str).unwrap_or("");
    if !matches!(hanh_dong, "bi_mat" | "otp") {
        return Err(LoiApi::new(
            400_u16,
            "Trường «hanh_dong» phải là «bi_mat» hoặc «otp».",
            None,
            Some("invalid_value"),
        ));
    }
    let Some(ban_ghi) = tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), id_raw)? else {
        return Err(loi_khong_tim_thay());
    };
    let nguoi = nguoi_thuc_hien_tu_phien(&phien);
    let dia_che = che_dia_chi(str_cua(&ban_ghi, "dia_chi"));

    if hanh_dong == "otp" {
        let totp_tho = Zeroizing::new(str_cua(&ban_ghi, "totp_secret").to_owned());
        if totp_tho.is_empty() {
            return Err(LoiApi::new(
                400_u16,
                "Tài khoản này không có TOTP.",
                None,
                Some("khong_co_totp"),
            ));
        }
        let now = lay_thoi_gian_hien_tai();
        let ma = Zeroizing::new(
            sinh_totp_hien_tai(&totp_tho, now).ok_or_else(|| {
                LoiApi::new(
                    500_u16,
                    "Khoá TOTP trong kho bị hỏng.",
                    Some("server_error"),
                    Some("totp_hong"),
                )
            })?,
        );
        let con_lai = BI_MAT_TOTP_CHU_KY - now.rem_euclid(BI_MAT_TOTP_CHU_KY);
        let mut them = BTreeMap::new();
        them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi));
        them.insert("id_ban_ghi".to_owned(), Value::String(id_raw.to_owned()));
        them.insert("hanh_dong".to_owned(), Value::String("otp".to_owned()));
        ghi_nhat_ky(
            state,
            "quan_tri",
            "thong_tin",
            &format!("Đọc mã OTP tài khoản đã lưu ({dia_che})"),
            them,
        );
        return Ok(json_tra(json!({
            "ma": ma.as_str(),
            "con_lai_giay": con_lai,
        })));
    }

    let bi_mat_tho = Zeroizing::new({
        let bm = str_cua(&ban_ghi, "bi_mat");
        if !bm.is_empty() {
            bm.to_owned()
        } else {
            str_cua(&ban_ghi, "mat_khau").to_owned()
        }
    });
    if bi_mat_tho.is_empty() {
        return Err(LoiApi::new(
            404_u16,
            "Tài khoản này không có bí mật để hiển thị.",
            None,
            Some("khong_co_bi_mat"),
        ));
    }
    let kieu_raw = str_cua(&ban_ghi, "kieu_bi_mat");
    let kieu = if kieu_raw.is_empty() {
        "mat_khau"
    } else {
        kieu_raw
    };
    let mut them = BTreeMap::new();
    them.insert("nguoi_thuc_hien".to_owned(), Value::String(nguoi));
    them.insert("id_ban_ghi".to_owned(), Value::String(id_raw.to_owned()));
    them.insert("hanh_dong".to_owned(), Value::String("bi_mat".to_owned()));
    them.insert("kieu_bi_mat".to_owned(), Value::String(kieu.to_owned()));
    ghi_nhat_ky(
        state,
        "quan_tri",
        "thong_tin",
        &format!("Xem bí mật tài khoản đã lưu ({dia_che})"),
        them,
    );
    Ok(json_tra(json!({
        "kieu": kieu,
        "bi_mat": bi_mat_tho.as_str(),
    })))
}

pub async fn lay_bi_mat(State(state): State<AppState>, req: Request) -> Response {
    let resp = match xu_ly_lay_bi_mat(&state, req).await {
        Ok(r) => r,
        Err(e) => e.into_response(),
    };
    gan_no_store(resp)
}

#[cfg(test)]
mod thu_do_hai_cua {
    use super::*;

    #[tokio::test]
    async fn mot_cua_hong_thi_noi_ro_cua_do_con_so_cu() {
        let luot = |kq: Result<(), &'static str>| -> Option<BoxFutureNhan<'static>> { Some(Box::pin(async move { kq.map_err(str::to_owned) })) };
        for (a, b, mong) in [
            (luot(Ok(())), luot(Ok(())), Ok(None)),
            (luot(Ok(())), None, Ok(None)),
            (luot(Ok(())), luot(Err("web")), Ok(Some("web".to_owned()))),
            (luot(Err("lk")), luot(Ok(())), Ok(Some("lk".to_owned()))),
            (luot(Err("lk")), luot(Err("web")), Err("lk".to_owned())),
            (None, luot(Err("web")), Err("web".to_owned())),
        ] {
            assert_eq!(do_hai_cua(a, b).await, mong);
        }
    }
}
