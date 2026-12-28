//! Các tuyến vận hành tài khoản: đăng nhập lẻ/hàng loạt, công tắc tự đăng nhập lại,
//! dán hàng loạt, khôi phục phiên và tái dùng hồ sơ trình duyệt.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::AppState;
use crate::api_danh_tinh;
use crate::kho::{doc_tep_bi_mat_rel_json, ghi_tep_bi_mat_rel_json, nap_snapshot_va_model};
use crate::loi::LoiApi;
use crate::thoi_gian::{format_iso_utc, unix_now_secs};
use crate::kho_web::PhienWeb;
use crate::xac_thuc_web::{
    chan_khach, chuoi_tuy_chon_str, doc_than, ghi_nhat_ky, json_tra, kiem_step_up, loi,
    nguoi_thuc_hien_tu_phien, phien_quan_tri,
};

use super::hang_loat::{
    BiMatOtp, DongDaTach, REL_TU_DANG_NHAP_LAI, chay_va_ghi_tang_d, co_khoa_trong_kho_khoi_phuc,
    ket_qua_dang_chay_khoi_phuc, la_ho_so_hop_le, la_khoa_hop_le, lay_trang_thai_khoi_phuc,
    ly_do_dung_khoi_phuc, nhan_module_an_toan, tach_danh_sach_tai_khoan, tach_dong,
    tao_ban_ghi_tang_bo_qua, tao_luot_id_khoi_phuc, tom_tat_tien_trinh, xoa_can_nguoi_khoi_phuc,
};
use super::may_dang_nhap;
use super::kho_tk::{
    BangPhanLoaiAi, cach_dang_nhap_cua, doc_kho_tai_khoan, kiem_module_da_cai, map_loi_ghi_bi_mat, str_cua,
    tim_theo_id,
};

fn gan_no_store(mut resp: Response) -> Response {
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn tra_ket_qua(kq: Result<Response, LoiApi>) -> Response {
    match kq {
        Ok(r) => gan_no_store(r),
        Err(e) => gan_no_store(e.into_response()),
    }
}

fn chuoi_bat_buoc<'a>(than: &'a Map<String, Value>, ten: &str) -> Result<&'a str, LoiApi> {
    let s = chuoi_tuy_chon_str(than, ten)?;
    if s.trim().is_empty() {
        return Err(LoiApi::new(
            400_u16,
            format!("Thiếu trường «{ten}»."),
            None,
            Some("invalid_value"),
        ));
    }
    Ok(s)
}

fn lay_query_param(req: &Request, ten: &str) -> String {
    let Some(q) = req.uri().query() else {
        return String::new();
    };
    let Ok(url) = reqwest::Url::parse(&format!("http://localhost/?{q}")) else {
        return String::new();
    };
    for (k, v) in url.query_pairs() {
        if k == ten {
            return v.into_owned();
        }
    }
    String::new()
}

fn doc_bo_qua_email(than: &Map<String, Value>) -> Result<HashSet<String>, LoiApi> {
    let Some(val) = than.get("bo_qua_email") else {
        return Ok(HashSet::new());
    };
    let Some(arr) = val.as_array() else {
        return Err(loi(
            400_u16,
            "«bo_qua_email» phải là danh sách chuỗi.",
            "invalid_value",
        ));
    };
    let mut out = HashSet::with_capacity(arr.len());
    for muc in arr {
        let Some(s) = muc.as_str() else {
            return Err(loi(
                400_u16,
                "«bo_qua_email» phải là danh sách chuỗi.",
                "invalid_value",
            ));
        };
        out.insert(s.trim().to_ascii_lowercase());
    }
    Ok(out)
}

fn kiem_module_dang_chay(state: &AppState, module_id: &str) -> Result<(), LoiApi> {
    kiem_module_da_cai(state, module_id)?;
    let mut snap = nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    if !snap.dang_chay.contains(module_id) {
        return Err(LoiApi::new(
            404_u16,
            format!("Module «{}» chưa chạy.", nhan_module_an_toan(module_id)),
            None,
            Some("module_chua_chay"),
        ));
    }
    Ok(())
}

fn tim_email_trong_ban_ghi_module(
    state: &AppState,
    module_id: &str,
    khoa: &str,
) -> Result<(bool, String), LoiApi> {
    let rel = format!("bi_mat/mo-dun/{module_id}/tai_khoan.json");
    let loi_doc = || loi(503_u16, "Không đọc được kho tài khoản của module.", "khong_doc_duoc");
    let val = doc_tep_bi_mat_rel_json(&state.cau_hinh, &rel, state.bo_giai_ma.as_ref())
        .map_err(|_| loi_doc())?;
    let Some(val) = val else {
        return Ok((false, String::new()));
    };
    let kho = val.as_object().ok_or_else(loi_doc)?;
    let Some(ban_ghi) = kho.get("ban_ghi") else {
        return Ok((false, String::new()));
    };
    Ok(match ban_ghi {
        Value::Object(map) => {
            if let Some(muc) = map.get(khoa) {
                let email = muc
                    .as_object()
                    .and_then(|o| o.get("email"))
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| s.contains('@'))
                    .unwrap_or_default();
                (true, email)
            } else {
                (false, String::new())
            }
        }
        Value::Array(arr) => {
            for muc in arr {
                let Some(o) = muc.as_object() else {
                    continue;
                };
                let khop = o.get("khoa").and_then(Value::as_str) == Some(khoa)
                    || o.get("id").and_then(Value::as_str) == Some(khoa);
                if khop {
                    let email = o
                        .get("email")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_lowercase())
                        .filter(|s| s.contains('@'))
                        .unwrap_or_default();
                    return Ok((true, email));
                }
            }
            (false, String::new())
        }
        _ => return Err(loi_doc()),
    })
}

fn kiem_khoa_thuoc_module(state: &AppState, module_id: &str, khoa: &str) -> Result<String, LoiApi> {
    if !la_khoa_hop_le(khoa) {
        return Err(loi(
            400_u16,
            "Trường «khoa» không hợp lệ.",
            "khoa_khong_hop_le",
        ));
    }
    let kq_module = tim_email_trong_ban_ghi_module(state, module_id, khoa);
    let co_trong_kp = co_khoa_trong_kho_khoi_phuc(state, module_id, khoa);
    let bg_luu = match tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), khoa) {
        Ok(bg) => bg,
        Err(_) if co_trong_kp || matches!(&kq_module, Ok((true, _))) => None,
        Err(e) => return Err(e),
    };
    let (co_trong_luu, email_luu) = match bg_luu {
        Some(bg) => {
            let mod_chu = bg.get("module_id").and_then(Value::as_str).unwrap_or("");
            if mod_chu.is_empty() || mod_chu == module_id {
                let em = bg
                    .get("email")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| s.contains('@'))
                    .unwrap_or_default();
                (true, em)
            } else {
                (false, String::new())
            }
        }
        None => (false, String::new()),
    };

    let (co_trong_mod, email_mod) = match kq_module {
        Ok(kq) => kq,
        Err(_) if co_trong_kp || co_trong_luu => return Ok(email_luu),
        Err(e) => return Err(e),
    };
    if !co_trong_mod && !co_trong_kp && !co_trong_luu {
        return Err(loi(
            404_u16,
            "Không có tài khoản này trong module.",
            "tai_khoan_khong_co",
        ));
    }
    Ok(if !email_mod.is_empty() {
        email_mod
    } else {
        email_luu
    })
}

// ── 1. POST /api/tai-khoan/da-luu/{id}/dang-nhap ─────────────────────────────

pub async fn dang_nhap_da_luu(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let kq: Result<Response, LoiApi> = async {
        chan_khach(&state, &req)?;
        let phien = phien_quan_tri(&state, &req)?;
        kiem_step_up(&state, &phien)?;
        let than = doc_than(&state, req).await?;
        let module_id = chuoi_bat_buoc(&than, "module_id")?;
        kiem_module_da_cai(&state, module_id)?;

        let Some(ban_ghi) = tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), &id)? else {
            return Err(loi(
                404_u16,
                "Không tìm thấy tài khoản đã lưu.",
                "khong_tim_thay",
            ));
        };
        if ban_ghi.get("trang_thai").and_then(Value::as_str) == Some("tam_dung") {
            return Err(loi(
                403_u16,
                "Tài khoản đã tạm dừng; bật lại mới đăng nhập được.",
                "tam_dung",
            ));
        }

        let module_chot = module_giu_chot(&ban_ghi);
        let dung_moi = may_dang_nhap::dung_duong_moi(&state, module_id, &ban_ghi);
        let noi_kem = than.get("noi_kem").and_then(Value::as_bool) == Some(true);
        let kiem_lai = than.get("kiem_tra_lai").and_then(Value::as_bool) == Some(true);
        let mut ly_do_chot = ly_do_dung_khoi_phuc(&state, module_chot, &id);
        // Người bấm «Kiểm tra lại» sau khi đã xử lý thủ công: gỡ chốt «cần người» (không gỡ chốt «ngừng sau hai lỗi»).
        if dung_moi && kiem_lai && ly_do_chot == Some("can_nguoi") {
            xoa_can_nguoi_khoi_phuc(&state, module_chot, &id).map_err(map_loi_ghi_bi_mat)?;
            ly_do_chot = None;
        }
        if let Some(ly_do) = ly_do_chot {
            let tt = lay_trang_thai_khoi_phuc(&state, module_chot, &id);
            return Ok(json_tra(json!({
                "thanh_cong": false,
                "can_nguoi": tt.get("can_nguoi").cloned().unwrap_or_else(|| json!(false)),
                "cho_2fa": false,
                "huong_dan": tt.get("huong_dan").cloned().unwrap_or_else(|| json!("")),
                "ma_loi": ly_do,
            })));
        }

        let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
        let la_ho_so = !bang.cach_dang_nhap.ho_so.is_empty()
            && cach_dang_nhap_cua(&bang, &ban_ghi) == bang.cach_dang_nhap.ho_so;
        let co_bi_mat = !str_cua(&ban_ghi, "bi_mat").is_empty()
            || !str_cua(&ban_ghi, "mat_khau").is_empty();
        let khong_can_mk = may_dang_nhap::module_khong_can_mat_khau(str_cua(&ban_ghi, "module_id").trim());
        if !la_ho_so && !co_bi_mat && !khong_can_mk {
            return Err(loi(
                404_u16,
                "Không tìm thấy tài khoản đã lưu.",
                "khong_tim_thay",
            ));
        }

        if dung_moi {
            // Chạy riêng: người dùng đóng trang giữa chừng thì lượt vẫn chạy hết và ghi được kết quả vào sổ.
            let (st, chot) = (state.clone(), module_chot.to_owned());
            let kq = tokio::spawn(async move { may_dang_nhap::chay_mot_luot(&st, &id, &chot, &ban_ghi, noi_kem).await })
                .await
                .map_err(|_| loi(500_u16, "Lượt đăng nhập dừng đột ngột.", "loi_noi_bo"))?;
            return Ok(json_tra(kq.json()));
        }
        Err(loi(
            502_u16,
            "Module chưa triển khai đăng nhập.",
            "chua_ho_tro",
        ))
    }
    .await;
    tra_ket_qua(kq)
}

// ── 2. POST /api/tai-khoan/da-luu/{id}/ma-2fa ────────────────────────────────

pub async fn gui_ma_2fa(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    let kq: Result<Response, LoiApi> = async {
        chan_khach(&state, &req)?;
        let phien = phien_quan_tri(&state, &req)?;
        kiem_step_up(&state, &phien)?;
        let than = doc_than(&state, req).await?;
        let module_id = chuoi_bat_buoc(&than, "module_id")?;
        kiem_module_da_cai(&state, module_id)?;

        let Some(ban_ghi) = tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), &id)? else {
            return Err(loi(
                404_u16,
                "Không tìm thấy tài khoản đã lưu.",
                "khong_tim_thay",
            ));
        };
        let ma = Zeroizing::new(chuoi_bat_buoc(&than, "ma")?.to_owned());

        if may_dang_nhap::dung_duong_moi(&state, module_id, &ban_ghi) {
            return match may_dang_nhap::gui_ma_2fa(&state, &ban_ghi, &ma).await {
                Ok(v) => Ok(json_tra(v)),
                Err(kq) => Ok(json_tra(json!({
                    "thanh_cong": false,
                    "ma_loi": kq.ma_loi,
                    "huong_dan": kq.huong_dan,
                }))),
            };
        }
        Err(loi(
            502_u16,
            "Module chưa triển khai nhập mã 2FA.",
            "chua_ho_tro",
        ))
    }
    .await;
    tra_ket_qua(kq)
}

// ── 3. GET /api/tai-khoan/da-luu/{id}/dang-nhap-trang-thai ───────────────────

pub async fn trang_thai_dang_nhap(
    State(state): State<AppState>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    // Kiểm quyền và nạp tài khoản trước (đồng bộ, mượn `req`), rồi mới await để future vẫn `Send`.
    let truoc: Result<(String, Map<String, Value>), LoiApi> = (|| {
        chan_khach(&state, &req)?;
        let _phien = phien_quan_tri(&state, &req)?;
        let module_id = lay_query_param(&req, "module_id");
        kiem_module_da_cai(&state, &module_id)?;

        let Some(ban_ghi) = tim_theo_id(&state.cau_hinh, state.bo_giai_ma.as_ref(), &id)? else {
            return Err(loi(
                404_u16,
                "Không tìm thấy tài khoản đã lưu.",
                "khong_tim_thay",
            ));
        };
        Ok((module_id, ban_ghi))
    })();
    let kq: Result<Response, LoiApi> = match truoc {
        Err(e) => Err(e),
        Ok((module_id, ban_ghi)) if may_dang_nhap::dung_duong_moi(&state, &module_id, &ban_ghi) => {
            match may_dang_nhap::tien_do(&state, &id, &ban_ghi).await {
                Ok(v) => Ok(json_tra(v)),
                Err(kq) => Ok(json_tra(json!({
                    "ok": false,
                    "ma_loi": kq.ma_loi,
                    "huong_dan": kq.huong_dan,
                }))),
            }
        }
        Ok(_) => Err(loi(
            502_u16,
            "Module chưa triển khai theo dõi tiến trình.",
            "chua_ho_tro",
        )),
    };
    tra_ket_qua(kq)
}

// ── 4. GET /api/tai-khoan/tu-dang-nhap-lai ───────────────────────────────────

pub async fn lay_tu_dang_nhap_lai(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = (|| {
        chan_khach(&state, &req)?;
        let _phien = phien_quan_tri(&state, &req)?;
        let doc_res = doc_tep_bi_mat_rel_json(
            &state.cau_hinh,
            REL_TU_DANG_NHAP_LAI,
            state.bo_giai_ma.as_ref(),
        );
        let bat = match doc_res {
            Ok(Some(Value::Object(obj))) => match obj.get("bat") {
                Some(Value::Bool(b)) => *b,
                Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0_f64),
                Some(Value::String(s)) => !s.is_empty(),
                Some(Value::Null) => false,
                None => true,
                Some(Value::Array(a)) => !a.is_empty(),
                Some(Value::Object(m)) => !m.is_empty(),
            },
            Ok(_) => true,
            Err(_) => {
                return Err(loi(503_u16, "Không đọc được cấu hình tự đăng nhập lại.", "khong_doc_duoc"));
            }
        };
        Ok(json_tra(json!({ "bat": bat })))
    })();
    tra_ket_qua(kq)
}

// ── 5. PUT /api/tai-khoan/tu-dang-nhap-lai ───────────────────────────────────

pub async fn dat_tu_dang_nhap_lai(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = async {
        chan_khach(&state, &req)?;
        let phien = phien_quan_tri(&state, &req)?;
        let than = doc_than(&state, req).await?;
        let Some(bat) = than.get("bat").and_then(Value::as_bool) else {
            return Err(loi(
                400_u16,
                "Trường «bat» phải là true/false.",
                "invalid_value",
            ));
        };

        let du_lieu = json!({
            "bat": bat,
            "cap_nhat": unix_now_secs(),
        });
        {
            let _ghi = state.xac_thuc_web.khoa_ghi();
            ghi_tep_bi_mat_rel_json(&state.cau_hinh, REL_TU_DANG_NHAP_LAI, &du_lieu, false)
                .map_err(map_loi_ghi_bi_mat)?;
        }

        let mut them = BTreeMap::new();
        them.insert(
            "nguoi_thuc_hien".to_owned(),
            Value::String(nguoi_thuc_hien_tu_phien(&phien)),
        );
        ghi_nhat_ky(
            &state,
            "quan_tri",
            "thong_tin",
            &format!(
                "Đặt công tắc tự đăng nhập lại: {}",
                if bat { "BẬT" } else { "TẮT" }
            ),
            them,
        );
        Ok(json_tra(json!({ "bat": bat })))
    }
    .await;
    tra_ket_qua(kq)
}

// ── 6. POST /api/tai-khoan/dan-hang-loat ─────────────────────────────────────

pub async fn dan_hang_loat(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = async {
        chan_khach(&state, &req)?;
        let phien = phien_quan_tri(&state, &req)?;
        let than = doc_than(&state, req).await?;
        let module_id = chuoi_bat_buoc(&than, "module_id")?;
        kiem_module_da_cai(&state, module_id)?;
        let van_ban = chuoi_tuy_chon_str(&than, "van_ban")?;

        let (danh_sach, ds_loi, bo_trung) = tach_dong(van_ban, false);
        let tai_khoan: Vec<Value> = danh_sach
            .iter()
            .map(|tk| {
                json!({
                    "dong": tk.dong,
                    "email": tk.email,
                    "loai": tk.loai,
                })
            })
            .collect();
        let so_dung = tai_khoan.len();
        let so_loi = ds_loi.len();
        drop(danh_sach);

        let loi_json: Vec<Value> = ds_loi
            .into_iter()
            .map(|l| json!({ "dong": l.dong, "loi": l.loi }))
            .collect();
        let bo_trung_json: Vec<Value> = bo_trung
            .into_iter()
            .map(|b| json!({ "dong": b.dong, "email": b.email }))
            .collect();

        let mut them = BTreeMap::new();
        them.insert("module".to_owned(), Value::String(module_id.to_owned()));
        them.insert(
            "nguoi_thuc_hien".to_owned(),
            Value::String(nguoi_thuc_hien_tu_phien(&phien)),
        );
        ghi_nhat_ky(
            &state,
            "quan_tri",
            "thong_tin",
            &format!(
                "Tách danh sách dán hàng loạt cho module «{}»: {so_dung} dòng đúng, {so_loi} dòng lỗi",
                nhan_module_an_toan(module_id)
            ),
            them,
        );

        Ok(json_tra(json!({
            "tai_khoan": tai_khoan,
            "loi": loi_json,
            "bo_trung": bo_trung_json,
        })))
    }
    .await;
    tra_ket_qua(kq)
}

// ── 7. POST /api/tai-khoan/dang-nhap-hang-loat/bat-dau ───────────────────────

fn tach_dong_bat_dau(van_ban: &str) -> (Vec<DongDaTach>, Vec<Value>) {
    let (danh_sach, ds_loi, _) = tach_dong(van_ban, true);
    let loi_json = ds_loi
        .into_iter()
        .map(|l| json!({"dong": l.dong, "loi": l.loi}))
        .collect();
    (danh_sach, loi_json)
}

fn tra_luot(mut thong_tin: Value, ds_loi: Vec<Value>) -> Response {
    if !ds_loi.is_empty() {
        thong_tin["loi"] = Value::Array(ds_loi);
    }
    json_tra(thong_tin)
}

pub async fn bat_dau_hang_loat(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = async {
        chan_khach(&state, &req)?;
        let phien = phien_quan_tri(&state, &req)?;
        let than = doc_than(&state, req).await?;
        let module_id = chuoi_bat_buoc(&than, "module_id")?;
        kiem_module_da_cai(&state, module_id)?;
        let van_ban = chuoi_tuy_chon_str(&than, "van_ban")?;
        let bo_qua = doc_bo_qua_email(&than)?;

        let (danh_sach, ds_loi) = tach_dong_bat_dau(van_ban);
        let giu: Vec<_> = danh_sach
            .into_iter()
            .filter(|tk| !bo_qua.contains(&tk.email.trim().to_ascii_lowercase()))
            .collect();
        if giu.is_empty() {
            return Err(loi(
                400_u16,
                "Không có tài khoản hợp lệ nào để chạy.",
                "khong_co_tai_khoan",
            ));
        }

        if may_dang_nhap::module_dang_nhap_tu_dong_duoc(module_id) {
            return chay_lan_luot(&state, &phien, module_id, &giu, ds_loi);
        }
        let thong_tin = state.api_tai_khoan.bat_dau_luot_bo_qua(module_id, &giu)?;
        drop(giu);

        let luot_id = thong_tin
            .get("luot_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let tong = thong_tin
            .get("tong")
            .and_then(Value::as_u64)
            .unwrap_or(0_u64);
        let mut them = BTreeMap::new();
        them.insert("module".to_owned(), Value::String(module_id.to_owned()));
        them.insert("luot_id".to_owned(), Value::String(luot_id));
        them.insert(
            "nguoi_thuc_hien".to_owned(),
            Value::String(nguoi_thuc_hien_tu_phien(&phien)),
        );
        ghi_nhat_ky(
            &state,
            "quan_tri",
            "thong_tin",
            &format!(
                "Bắt đầu lượt đăng nhập hàng loạt cho module «{}»: {tong} tài khoản",
                nhan_module_an_toan(module_id)
            ),
            them,
        );

        Ok(tra_luot(thong_tin, ds_loi))
    }
    .await;
    tra_ket_qua(kq)
}

// ── 8. GET /api/tai-khoan/dang-nhap-hang-loat/trang-thai ─────────────────────

pub async fn trang_thai_hang_loat(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = (|| {
        chan_khach(&state, &req)?;
        let _phien = phien_quan_tri(&state, &req)?;
        let Some(tt) = state.api_tai_khoan.trang_thai_luot() else {
            return Err(loi(
                404_u16,
                "Chưa có lượt đăng nhập hàng loạt nào.",
                "luot_khong_co",
            ));
        };
        Ok(json_tra(tt))
    })();
    tra_ket_qua(kq)
}

// ── 9. POST /api/tai-khoan/dang-nhap-hang-loat/dung ──────────────────────────

pub async fn dung_hang_loat(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = (|| {
        chan_khach(&state, &req)?;
        let phien = phien_quan_tri(&state, &req)?;
        if !state.api_tai_khoan.dung_luot() {
            return Err(loi(
                404_u16,
                "Không có lượt đăng nhập hàng loạt nào đang chạy.",
                "luot_khong_chay",
            ));
        }
        let mut them = BTreeMap::new();
        them.insert(
            "nguoi_thuc_hien".to_owned(),
            Value::String(nguoi_thuc_hien_tu_phien(&phien)),
        );
        ghi_nhat_ky(
            &state,
            "quan_tri",
            "thong_tin",
            "Dừng lượt đăng nhập hàng loạt theo yêu cầu",
            them,
        );
        Ok(json_tra(json!({ "ok": true })))
    })();
    tra_ket_qua(kq)
}

// ── 10. POST /api/tai-khoan/da-luu/dang-nhap-theo-module ─────────────────────

pub async fn dang_nhap_theo_module(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = async {
        chan_khach(&state, &req)?;
        let phien = phien_quan_tri(&state, &req)?;
        kiem_step_up(&state, &phien)?;
        let than = doc_than(&state, req).await?;
        let module_id = chuoi_bat_buoc(&than, "module_id")?;
        kiem_module_da_cai(&state, module_id)?;
        let module_so_huu = chuoi_bat_buoc(&than, "module_so_huu")?;
        kiem_module_da_cai(&state, module_so_huu)?;

        if may_dang_nhap::module_dang_nhap_tu_dong_duoc(module_so_huu) {
            let chi_chua_dn = than.get("chi_chua_co_ho_so").and_then(Value::as_bool) == Some(true);
            let kho = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
            let email: Vec<&str> = kho
                .iter()
                .filter_map(|(id, v)| Some((id, v.as_object()?)))
                .filter(|(id, b)| {
                    str_cua(b, "module_id") == module_so_huu
                        && str_cua(b, "trang_thai") != "tam_dung"
                        && !(chi_chua_dn && may_dang_nhap::da_ghi_thanh_cong(&state, id))
                })
                .map(|(_, b)| str_cua(b, "email"))
                .collect();
            let (danh_sach, _, _) = tach_dong(&email.join("\n"), true);
            if danh_sach.is_empty() {
                return Err(loi(
                    400_u16,
                    "Không có tài khoản nào cần đăng nhập.",
                    "khong_co_tai_khoan",
                ));
            }
            return chay_lan_luot(&state, &phien, module_so_huu, &danh_sach, Vec::new());
        }
        Err(loi(
            502_u16,
            "Module chưa triển khai đăng nhập.",
            "chua_ho_tro",
        ))
    }
    .await;
    tra_ket_qua(kq)
}

fn module_giu_chot(ban_ghi: &Map<String, Value>) -> &str {
    match str_cua(ban_ghi, "module_id") {
        "" => "tai-khoan-da-luu",
        chu => chu,
    }
}

/// Nghỉ giữa hai tài khoản để trình duyệt của lượt trước đóng hẳn.
const NGHI_GIUA_HAI_TAI_KHOAN: Duration = Duration::from_secs(5);
/// Máy đăng nhập báo bận: chờ `cau_hinh.cho_khi_may_ban_giay` (mặc định 30 giây) rồi thử lại cùng tài khoản, tới
/// `THU_LAI_KHI_MAY_BAN` lần. Tài khoản chờ người nhập mã giữ trình duyệt 10 phút; bỏ cuộc sớm hơn thì các tài khoản sau hỏng oan.
const THU_LAI_KHI_MAY_BAN: usize = 22;

/// Lưu mọi tài khoản của danh sách rồi đăng nhập lần lượt ở nền; tài khoản hỏng không chặn tài khoản sau.
fn chay_lan_luot(
    state: &AppState,
    phien: &Option<PhienWeb>,
    module_id: &str,
    danh_sach: &[DongDaTach],
    ds_loi: Vec<Value>,
) -> Result<Response, LoiApi> {
    /// Đóng lượt dù tác vụ kết thúc kiểu nào, để không kẹt «đang chạy» mãi.
    struct DongLuot(AppState, String);
    impl Drop for DongLuot {
        fn drop(&mut self) {
            self.0.api_tai_khoan.dong_luot(&self.1);
        }
    }

    kiem_step_up(state, phien)?;
    let luot_id = state.api_tai_khoan.mo_luot(module_id, danh_sach)?;
    let giu_luot = DongLuot(state.clone(), luot_id.clone());
    // Không lưu đè bí mật của tài khoản bị chốt vì bước lưu có thể xoá chốt.
    let kho = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref())?;
    let nhom = super::kho_tk::nhom_cua_module(state, module_id);
    let mut vi_tri = Vec::with_capacity(danh_sach.len());
    let muc: Vec<Value> = danh_sach
        .iter()
        .enumerate()
        .filter_map(|(i, tk)| {
            let chot = kho.iter().find_map(|(id, v)| {
                let bg = v.as_object()?;
                let cung_nha = str_cua(bg, "module_id") == module_id
                    || (!nhom.is_empty() && str_cua(bg, "nhom") == nhom);
                if !cung_nha || !str_cua(bg, "email").trim().eq_ignore_ascii_case(tk.email.trim()) {
                    return None;
                }
                ly_do_dung_khoi_phuc(state, module_giu_chot(bg), id)
            });
            if let Some(ly_do) = chot {
                state.api_tai_khoan.ghi_dong(&luot_id, i, "bo_qua", ly_do);
                return None;
            }
            vi_tri.push((i, tk.cookie.is_some()));
            let mut m = json!({"email": tk.email, "module_id": module_id});
            if let Some(mk) = &tk.mat_khau {
                m["mat_khau"] = json!(mk.as_str());
            }
            if let Some(BiMatOtp::Totp(khoa)) = &tk.totp {
                m["totp_secret"] = json!(khoa.as_str());
            }
            Some(m)
        })
        .collect();
    let da_luu = if muc.is_empty() {
        Vec::new()
    } else {
        super::tuyen_luu::luu_danh_sach(state, &muc, &nguoi_thuc_hien_tu_phien(phien))?
    };
    drop(muc);

    let st = state.clone();
    let cho_khi_may_ban = Duration::from_secs_f64(state.cau_hinh.cho_khi_may_ban_giay);
    tokio::spawn(async move {
        let DongLuot(_, luot) = &giu_luot;
        let so = &st.api_tai_khoan;
        let mut da_chay = false;
        'tai_khoan: for (kq, (i, cookie)) in da_luu.into_iter().zip(vi_tri) {
            let (id, ban_ghi) = match kq {
                _ if cookie => {
                    so.ghi_dong(luot, i, "bo_qua", "khong_nhan_cookie");
                    continue;
                }
                Ok(x) => x,
                Err(ma) => {
                    so.ghi_dong(luot, i, "loi", &ma);
                    continue;
                }
            };
            if str_cua(&ban_ghi, "trang_thai") == "tam_dung" {
                so.ghi_dong(luot, i, "bo_qua", "tam_dung");
                continue;
            }
            if da_chay {
                tokio::time::sleep(NGHI_GIUA_HAI_TAI_KHOAN).await;
            }
            if !so.luot_con_chay(luot) {
                break;
            }
            let module = module_giu_chot(&ban_ghi);
            if let Some(ly_do) = ly_do_dung_khoi_phuc(&st, module, &id) {
                so.ghi_dong(luot, i, "bo_qua", ly_do);
                continue;
            }
            da_chay = true;
            so.ghi_dong(luot, i, "dang_chay", "");
            let mut kq = may_dang_nhap::chay_mot_luot(&st, &id, module, &ban_ghi, false).await;
            // Máy đăng nhập bận (việc khác đang giữ trình duyệt) là chuyện của máy ta, không phải của tài khoản: chờ rồi thử
            // lại chính tài khoản này, có hạn — bỏ qua thì tài khoản mới dán không ai đăng nhập hộ (vòng tự đăng nhập lại
            // chỉ quét phiên đang có mà hỏng).
            for _ in 0..THU_LAI_KHI_MAY_BAN {
                if kq.ma_loi != may_dang_nhap::MA_MAY_BAN || !so.luot_con_chay(luot) {
                    break;
                }
                tokio::time::sleep(cho_khi_may_ban).await;
                // Bấm «Dừng» trong lúc chờ thì không đăng nhập thêm lượt nào.
                if !so.luot_con_chay(luot) {
                    break;
                }
                if let Some(ly_do) = ly_do_dung_khoi_phuc(&st, module, &id) {
                    so.ghi_dong(luot, i, "bo_qua", ly_do);
                    continue 'tai_khoan;
                }
                kq = may_dang_nhap::chay_mot_luot(&st, &id, module, &ban_ghi, false).await;
            }
            if kq.thanh_cong {
                so.ghi_dong(luot, i, "xong", "");
            } else {
                so.ghi_dong(luot, i, "loi", &kq.ma_loi);
            }
        }
    });
    Ok(tra_luot(
        json!({"luot_id": luot_id, "module_id": module_id, "tong": danh_sach.len()}),
        ds_loi,
    ))
}

// ── 11. POST /api/tai-khoan/dang-nhap-tu-dong/bat-dau ────────────────────────

pub async fn bat_dau_tu_dong(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = async {
        chan_khach(&state, &req)?;
        let phien = phien_quan_tri(&state, &req)?;
        let than = doc_than(&state, req).await?;
        let module_id = chuoi_bat_buoc(&than, "module_id")?;
        let kieu = match than.get("kieu") {
            None | Some(Value::Null) => "truc_tiep",
            Some(Value::String(s)) if matches!(s.as_str(), "truc_tiep" | "danh_tinh") => s.as_str(),
            Some(_) => {
                return Err(loi(
                    400_u16,
                    "Trường «kieu» không hợp lệ (chỉ nhận \"truc_tiep\" hoặc \"danh_tinh\").",
                    "invalid_value",
                ));
            }
        };
        kiem_module_da_cai(&state, module_id)?;

        let co_van_ban = than.get("van_ban").is_some_and(|v| !v.is_null());
        let co_tai_khoan = than.get("tai_khoan").is_some_and(|v| !v.is_null());
        if co_van_ban && co_tai_khoan {
            return Err(loi(
                400_u16,
                "Không được gửi đồng thời «van_ban» và «tai_khoan».",
                "invalid_value",
            ));
        }
        if !co_van_ban && !co_tai_khoan {
            return Err(loi(
                400_u16,
                "Phải cung cấp một trong hai trường: «tai_khoan» hoặc «van_ban».",
                "invalid_value",
            ));
        }

        let bo_qua = doc_bo_qua_email(&than)?;
        let (danh_sach, ds_loi) = if co_tai_khoan {
            let Some(arr) = than.get("tai_khoan").and_then(Value::as_array) else {
                return Err(loi(
                    400_u16,
                    "Trường «tai_khoan» phải là danh sách.",
                    "invalid_value",
                ));
            };
            let (ds, _trung) =
                tach_danh_sach_tai_khoan(arr).map_err(|msg| loi(400_u16, &msg, "invalid_value"))?;
            (ds, Vec::new())
        } else {
            let van_ban = chuoi_tuy_chon_str(&than, "van_ban")?;
            tach_dong_bat_dau(van_ban)
        };

        let giu: Vec<_> = danh_sach
            .into_iter()
            .filter(|tk| !bo_qua.contains(&tk.email.trim().to_ascii_lowercase()))
            .collect();
        if giu.is_empty() {
            return Err(loi(
                400_u16,
                "Không có tài khoản hợp lệ nào để chạy.",
                "khong_co_tai_khoan",
            ));
        }
        if kieu == "truc_tiep" && may_dang_nhap::module_dang_nhap_tu_dong_duoc(module_id) {
            return chay_lan_luot(&state, &phien, module_id, &giu, ds_loi);
        }
        drop(giu);

        kiem_module_dang_chay(&state, module_id)?;

        if kieu == "truc_tiep" {
            Err(LoiApi::new(
                400_u16,
                format!(
                    "Module «{}» chưa hỗ trợ đăng nhập.",
                    nhan_module_an_toan(module_id)
                ),
                None,
                Some("module_chua_ho_tro"),
            ))
        } else {
            Err(loi(
                400_u16,
                "Thiếu điều kiện đăng nhập qua danh tính (cần provider hỗ trợ tái dùng hồ sơ và module đăng nhập danh tính).",
                "thieu_module_dang_nhap_danh_tinh",
            ))
        }
    }
    .await;
    tra_ket_qua(kq)
}

// ── 12. POST /api/tai-khoan/khoi-phuc ────────────────────────────────────────

pub async fn khoi_phuc(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = async {
        chan_khach(&state, &req)?;
        let phien = phien_quan_tri(&state, &req)?;
        kiem_step_up(&state, &phien)?;
        let than = doc_than(&state, req).await?;
        let module_id = chuoi_bat_buoc(&than, "module_id")?;
        kiem_module_dang_chay(&state, module_id)?;
        let khoa = chuoi_bat_buoc(&than, "khoa")?;
        let email_that = kiem_khoa_thuoc_module(&state, module_id, khoa)?;
        let email_gui = chuoi_tuy_chon_str(&than, "email")?.trim();
        if !email_that.is_empty() && !email_gui.is_empty() && email_gui.to_lowercase() != email_that
        {
            return Err(loi(
                400_u16,
                "Trường «email» không khớp với tài khoản đã chọn.",
                "invalid_value",
            ));
        }

        let luot_id = tao_luot_id_khoi_phuc();
        let khoa_luot = format!("{module_id}\0{khoa}");
        let Some(_giu_luot) = state.api_tai_khoan.thu_giu_luot_khoi_phuc(&khoa_luot) else {
            return Ok(json_tra(ket_qua_dang_chay_khoi_phuc(&luot_id)));
        };

        let luc = format_iso_utc(unix_now_secs());
        let mut tang_bo_qua = Map::new();
        tang_bo_qua.insert(
            "a".to_owned(),
            Value::String("module không hỗ trợ làm mới phiên".to_owned()),
        );
        tang_bo_qua.insert(
            "b".to_owned(),
            Value::String("module không hỗ trợ đăng nhập tự động".to_owned()),
        );
        tang_bo_qua.insert(
            "c".to_owned(),
            Value::String("module không hỗ trợ chuyển sang tài khoản kế".to_owned()),
        );
        let tang_chi_tiet = vec![
            tao_ban_ghi_tang_bo_qua("a", &luc),
            tao_ban_ghi_tang_bo_qua("b", &luc),
            tao_ban_ghi_tang_bo_qua("c", &luc),
        ];

        let ket_qua =
            chay_va_ghi_tang_d(&state, module_id, khoa, &tang_bo_qua, &tang_chi_tiet, &luot_id)
                .map_err(map_loi_ghi_bi_mat)?;

        let tang = ket_qua.get("tang").and_then(Value::as_str).unwrap_or("d");
        let td: Vec<String> = ket_qua
            .get("tang_da_chay")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let tb = ket_qua
            .get("tang_bo_qua")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let tkq = ket_qua
            .get("tang_ket_qua")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let tien_trinh = tom_tat_tien_trinh(&td, &tb, &tkq);

        let mut them = BTreeMap::new();
        them.insert("module".to_owned(), Value::String(module_id.to_owned()));
        them.insert(
            "nguoi_thuc_hien".to_owned(),
            Value::String(nguoi_thuc_hien_tu_phien(&phien)),
        );
        ghi_nhat_ky(
            &state,
            "quan_tri",
            "thong_tin",
            &format!(
                "Khôi phục tài khoản {khoa} ({}): tầng {tang}; {tien_trinh}",
                nhan_module_an_toan(module_id)
            ),
            them,
        );

        Ok(json_tra(ket_qua))
    }
    .await;
    tra_ket_qua(kq)
}

// ── 13. GET /api/tai-khoan/khoi-phuc/trang-thai ──────────────────────────────

pub async fn trang_thai_khoi_phuc(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = (|| {
        chan_khach(&state, &req)?;
        let _phien = phien_quan_tri(&state, &req)?;
        let module_id = lay_query_param(&req, "module_id");
        let khoa = lay_query_param(&req, "khoa");
        if module_id.is_empty() || khoa.is_empty() {
            return Err(loi(
                400_u16,
                "Thiếu «module_id» hoặc «khoa».",
                "invalid_value",
            ));
        }
        kiem_module_dang_chay(&state, &module_id)?;
        let _ = kiem_khoa_thuoc_module(&state, &module_id, &khoa)?;

        let mut tt = lay_trang_thai_khoi_phuc(&state, &module_id, &khoa);
        tt.insert("module_id".to_owned(), Value::String(module_id));
        tt.insert("khoa".to_owned(), Value::String(khoa));
        Ok(json_tra(Value::Object(tt)))
    })();
    tra_ket_qua(kq)
}

// ── 14. POST /api/tai-khoan/khoi-phuc/xoa-can-nguoi ──────────────────────────

pub async fn xoa_can_nguoi(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = async {
        chan_khach(&state, &req)?;
        let phien = phien_quan_tri(&state, &req)?;
        let than = doc_than(&state, req).await?;
        let module_id = chuoi_bat_buoc(&than, "module_id")?;
        kiem_module_dang_chay(&state, module_id)?;
        let khoa = chuoi_bat_buoc(&than, "khoa")?;
        let _ = kiem_khoa_thuoc_module(&state, module_id, khoa)?;

        let khoa_luot = format!("{module_id}\0{khoa}");
        let Some(_giu_luot) = state.api_tai_khoan.thu_giu_luot_khoi_phuc(&khoa_luot) else {
            return Err(loi(
                409_u16,
                "Tài khoản đang có lượt khôi phục chạy.",
                "dang_chay",
            ));
        };

        xoa_can_nguoi_khoi_phuc(&state, module_id, khoa).map_err(map_loi_ghi_bi_mat)?;

        let mut them = BTreeMap::new();
        them.insert("module".to_owned(), Value::String(module_id.to_owned()));
        them.insert(
            "nguoi_thuc_hien".to_owned(),
            Value::String(nguoi_thuc_hien_tu_phien(&phien)),
        );
        ghi_nhat_ky(
            &state,
            "quan_tri",
            "thong_tin",
            &format!(
                "Xoá trạng thái cần-người của {khoa} ({})",
                nhan_module_an_toan(module_id)
            ),
            them,
        );
        Ok(json_tra(json!({ "ok": true })))
    }
    .await;
    tra_ket_qua(kq)
}

// ── 15. POST /api/tai-khoan/tai-dung ─────────────────────────────────────────

pub async fn tai_dung(State(state): State<AppState>, req: Request) -> Response {
    let kq: Result<Response, LoiApi> = async {
        chan_khach(&state, &req)?;
        let _phien = phien_quan_tri(&state, &req)?;
        let than = doc_than(&state, req).await?;
        let module_id = chuoi_bat_buoc(&than, "module_id")?;
        let ho_so = chuoi_bat_buoc(&than, "ho_so")?;
        kiem_module_dang_chay(&state, module_id)?;
        if !la_ho_so_hop_le(ho_so) {
            return Err(loi(400_u16, "«ho_so» không hợp lệ.", "invalid_value"));
        }

        if api_danh_tinh::tim_theo_ho_so(&state.cau_hinh, state.bo_giai_ma.as_ref(), ho_so)?
            .is_none()
        {
            return Err(loi(
                404_u16,
                "Không tìm thấy hồ sơ trình duyệt này trong kho danh tính.",
                "ho_so_khong_co",
            ));
        }

        Err(LoiApi::new(
            501_u16,
            format!(
                "Module «{}» chưa hỗ trợ tái dùng hồ sơ.",
                nhan_module_an_toan(module_id)
            ),
            None,
            Some("module_chua_ho_tro"),
        ))
    }
    .await;
    tra_ket_qua(kq)
}
