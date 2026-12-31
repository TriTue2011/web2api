//! Tự phục vụ và quản trị tài khoản. Mọi thao tác truy cập dữ liệu qua phiên
//! đã xác thực hoặc khoá quản trị; khoá khách luôn gắn chủ theo phiên.

use std::fs;
use std::path::PathBuf;

use hmac::{Hmac, Mac};
use sha2::Sha256;

use super::*;
use crate::kho::{self, BanGhiKhoaKhach};
use crate::thoi_gian::{ghi_iso_utc_secs, la_tuong_lai, parse_iso_utc_secs, unix_now_secs};
use crate::xac_thuc::{giao_pham_vi, khoa_het_han_hoac_tu_tat, pham_vi_nam_trong_tran};

fn loi_2fa() -> LoiApi {
    loi(401, "Mã xác thực không chính xác.", "invalid_totp")
}

fn loi_nguoi_dung() -> LoiApi {
    loi(404, "Không tìm thấy người dùng.", "user_not_found")
}

fn doi_mat_khau_dong_thoi() -> LoiApi {
    loi(409, "Mật khẩu vừa được thay đổi ở nơi khác. Tải lại trang rồi thử lại.",
        "password_changed_concurrently")
}

pub(crate) fn chuan_hoa_pham_vi(
    state: &AppState, v: &Value, ten: &str, cho_phep_rong: bool,
) -> Result<Vec<String>, LoiApi> {
    let arr = v.as_array().filter(|arr| arr.len() <= 64).ok_or_else(|| {
        LoiApi::new(400, format!("Trường «{ten}» phải là danh sách mã phạm vi (tối đa 64 phần tử)."),
            None, Some("invalid_value"))
    })?;
    let mut ds = Vec::new();
    let mut snapshot = None;
    for v in arr {
        let pv = v.as_str().filter(|pv| kho::la_ma_pham_vi(pv)).ok_or_else(|| {
            LoiApi::new(400, format!("Trường «{ten}» chỉ nhận «*», mã khả năng hoặc «<kha_nang>@<module>»."),
                None, Some("invalid_value"))
        })?;
        if let Some((_, module)) = pv.split_once('@') {
            let snap = snapshot.get_or_insert_with(|| {
                let mut snap = kho::nap_snapshot_va_model(&state.cau_hinh.data_dir);
                state.nha_cung_cap.gop_vao_snapshot(&mut snap);
                snap
            });
            if !snap.catalog.contains_key(module) && !snap.tu_xa.contains_key(module)
                && !snap.dang_chay.contains(module)
            {
                return Err(LoiApi::new(400, format!("Module «{module}» không tồn tại trên hệ thống."),
                    None, Some("module_not_found")));
            }
        }
        if !ds.iter().any(|x| x == pv) {
            ds.push(pv.to_owned());
        }
    }
    if ds.is_empty() && !cho_phep_rong {
        return Err(LoiApi::new(400, format!("Trường «{ten}» không được rỗng."),
            None, Some("invalid_value")));
    }
    Ok(ds)
}

pub(super) fn thong_tin(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    let (nd, phien) = kiem_phien(state, req, false)?;
    // Lỗi đọc kho 2FA phải truyền lên, không mặc định báo đã bật.
    let bat_2fa = state.kho_web.trang_thai_2fa(&nd.id)?.0;
    let step_up = phien.da_xac_nhan_lai(state.kho_web.stepup_cua_so_giay());
    Ok(json_tra(json!({
        "id": nd.id, "ten_dang_nhap": nd.ten_dang_nhap, "vai": nd.vai, "csrf": phien.csrf,
        "bat_2fa": bat_2fa, "pham_vi_toi_da": nd.pham_vi_toi_da_hien_thi(), "step_up": step_up,
    })))
}

pub(crate) async fn kiem_mat_khau(
    state: &AppState, nd: &NguoiDung, mk: &str, ip: DiaChiKhach, loi_sai: impl Fn() -> LoiApi,
) -> Result<(), LoiApi> {
    if giu(&state.xac_thuc_web.gioi_han).ten_khoa(ip, &nd.ten_dang_nhap) {
        state.kho_web.kiem_mat_khau(mk.to_owned(), None).await?;
        return Err(loi_sai());
    }
    if !state.kho_web.kiem_mat_khau(mk.to_owned(), Some(nd.bam_mat_khau.clone())).await? {
        giu(&state.xac_thuc_web.gioi_han).ten_sai(&state.cau_hinh.xac_thuc_web, ip, &nd.ten_dang_nhap);
        return Err(loi_sai());
    }
    Ok(())
}

pub(super) async fn doi_mat_khau(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let (nd, _) = kiem_phien(state, &req, false)?;
    let ip = ip_khach(state, &req);
    let (req, than) = doc_than_giu(state, req).await?;
    let cu = super::chuoi_tuy_chon_str(&than, "mat_khau_cu")?;
    let moi = super::chuoi_tuy_chon_str(&than, "mat_khau_moi")?;
    let ma = super::chuoi_tuy_chon_str(&than, "ma_2fa")?;
    let bat_2fa = state.kho_web.trang_thai_2fa(&nd.id)?.0;
    if bat_2fa && ma.is_empty() {
        return Err(loi(400, "Tài khoản đã bật 2FA: đổi mật khẩu cần cung cấp «ma_2fa», không cần mật khẩu cũ.",
            "invalid_input"));
    }
    if !bat_2fa && (cu.is_empty() || moi.is_empty()) {
        return Err(loi(400, "Cần cung cấp mật khẩu cũ và mật khẩu mới.", "invalid_input"));
    }
    if moi.is_empty() {
        return Err(loi(400, "Cần cung cấp mật khẩu mới.", "invalid_input"));
    }
    state.kho_web.kiem_tra_kho_phien()?;
    if bat_2fa {
        giu(&state.xac_thuc_web.gioi_han).hai_buoc_kiem(ip, &nd.id)?;
    } else {
        kiem_mat_khau(state, &nd, cu, ip, || loi(401, "Mật khẩu cũ không chính xác.", "incorrect_password")).await?;
    }
    kho_web::kiem_mat_khau_moi(moi, &nd.ten_dang_nhap)?;
    let bam = state.kho_web.bam_mat_khau(moi.to_owned()).await?;
    let _ghi = giu(&state.xac_thuc_web.ghi);
    let (nd_hien_tai, phien) = kiem_phien(state, &req, false)?;
    if nd_hien_tai.bam_mat_khau != nd.bam_mat_khau || state.kho_web.trang_thai_2fa(&nd.id)?.0 != bat_2fa {
        return Err(doi_mat_khau_dong_thoi());
    }
    if bat_2fa && !kiem_ma_2fa(state, ip, &nd.id, ma)? {
        return Err(loi(401, "Mã xác thực hai bước không chính xác.", "invalid_totp"));
    }
    state.kho_web.dat_bam_mat_khau(&nd.id, bam, Some(&nd.bam_mat_khau))?;
    state.kho_web.thu_hoi_phien_nguoi_dung(&nd.id, Some(&phien.bam))?;
    state.api_trinh_duyet.thu_hoi_theo_nguoi_dung(&nd.id);
    giu(&state.xac_thuc_web.ve_2fa).thu_hoi(&nd.id);
    if !bat_2fa {
        let _ = giu(&state.xac_thuc_web.gioi_han).ten_dung(&state.cau_hinh.xac_thuc_web, ip, &nd.ten_dang_nhap);
    }
    Ok(json_tra(json!({"ok": true})))
}

pub(crate) fn van_tay(state: &AppState, bam: &str) -> String {
    let kq = (|| {
        let key = state.kho_web.lay_hoac_tao_khoa_van_tay()?;
        let mut hmac = Hmac::<Sha256>::new_from_slice(&*key).ok()?;
        hmac.update(bam.as_bytes());
        Some(format!("{:x}", hmac.finalize().into_bytes())[..16].to_string())
    })();
    kq.unwrap_or_else(|| "?".into())
}

fn khoa_sach(state: &AppState, k: BanGhiKhoaKhach, nd: &NguoiDung) -> Value {
    let now = unix_now_secs();
    let pv = if k.bat && !khoa_het_han_hoac_tu_tat(&k, state.cau_hinh.khach_tu_tat_ngay, now) {
        giao_pham_vi(&k.pham_vi, &nd.tran_pham_vi())
    }
        else { Vec::new() };
    let co_khoa_cu = k.bam_cu.is_some() && k.cu_het_han.as_ref().is_some_and(|hh| la_tuong_lai(hh, now));
    json!({
        "id": k.id, "nhan": k.nhan, "bat": k.bat, "pham_vi": k.pham_vi, "chu_id": k.chu_id,
        "tao_luc": k.tao_luc, "dung_cuoi": k.dung_cuoi, "so_luot": k.so_luot,
        "van_tay": van_tay(state, &k.bam), "het_han": k.het_han, "cu_het_han": k.cu_het_han,
        "co_khoa_cu": co_khoa_cu, "pham_vi_hieu_luc": pv,
    })
}

fn khoa_khach(state: &AppState) -> Result<Vec<BanGhiKhoaKhach>, LoiApi> {
    state.kho_xac_thuc.lay_khoa_khach(&state.cau_hinh).map_err(|_| LoiApi::kho_khoa_khach_hong())
}

pub(super) fn danh_sach_khoa(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    let (nd, _) = kiem_phien(state, req, false)?;
    let ds: Vec<Value> = khoa_khach(state)?.into_iter()
        .filter(|k| k.chu_id.as_deref() == Some(nd.id.as_str()))
        .map(|k| khoa_sach(state, k, &nd)).collect();
    Ok(json_tra(json!({"khoa": ds})))
}

const TOI_DA_NHAN_KHOA: usize = 200;

pub(crate) fn kiem_nhan_khoa(v: Option<&Value>) -> Result<String, LoiApi> {
    let s = match v {
        None | Some(Value::Null) => "",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => {
            return Err(loi(400, "Trường «nhan» phải là chuỗi.", "invalid_value"));
        }
    };
    if s.chars().count() > TOI_DA_NHAN_KHOA {
        return Err(LoiApi::new(
            400,
            format!("Trường «nhan» tối đa {TOI_DA_NHAN_KHOA} ký tự."),
            Some("invalid_request_error"),
            Some("invalid_value"),
        ));
    }
    let sach = s.trim();
    if sach.is_empty() {
        Ok("Khoá khách".into())
    } else {
        Ok(sach.to_owned())
    }
}

pub(super) async fn tao_khoa(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    kiem_phien(state, &req, false)?;
    let (req, than) = doc_than_giu(state, req).await?;
    let nhan = kiem_nhan_khoa(than.get("nhan"))?;
    let het_han = match than.get("het_han") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if parse_iso_utc_secs(s).is_some() => Some(s.clone()),
        Some(_) => {
            return Err(loi(400, "Trường «het_han» phải là chuỗi thời gian ISO hợp lệ.", "invalid_value"));
        }
    };

    let _ghi = giu(&state.xac_thuc_web.ghi);
    let (nd, _) = kiem_phien(state, &req, false)?;
    let (p, mut kho) = tep_khoa(state)?;
    let ds = kho
        .get_mut("khoa")
        .and_then(Value::as_array_mut)
        .ok_or_else(LoiApi::kho_khoa_khach_hong)?;
    if ds
        .iter()
        .filter(|k| k.get("chu_id").and_then(Value::as_str) == Some(nd.id.as_str()))
        .count()
        >= 10
    {
        return Err(loi(400, "Mỗi người dùng chỉ được tạo tối đa 10 khoá API.", "max_keys_reached"));
    }

    let tran = nd.tran_pham_vi();
    let mac_dinh = json!(tran);
    let pv_val = than.get("pham_vi").unwrap_or(&mac_dinh);
    let pv = chuan_hoa_pham_vi(state, pv_val, "pham_vi", false)?;
    for s in &pv {
        if !pham_vi_nam_trong_tran(s, &tran) {
            return Err(LoiApi::thieu_pham_vi(format!(
                "Không thể yêu cầu phạm vi vượt quá giới hạn (thiếu «{s}»)."
            )));
        }
    }

    let khoa_tho = zeroize::Zeroizing::new(format!("w2a_{}", kho_web::sinh_token()));
    let bam = kho_web::bam_sha256(khoa_tho.as_bytes());
    let mut id_khoa = kho_web::sinh_id("kk_");
    while ds
        .iter()
        .any(|k| k.get("id").and_then(Value::as_str) == Some(id_khoa.as_str()))
    {
        id_khoa = kho_web::sinh_id("kk_");
    }
    let tao_luc = ghi_iso_utc_secs(unix_now_secs());

    let mut ban_ghi_luu = json!({
        "id": id_khoa,
        "nhan": nhan,
        "bat": true,
        "pham_vi": pv,
        "chu_id": nd.id,
        "tao_luc": tao_luc,
        "dung_cuoi": Value::Null,
        "so_luot": 0_u64,
        "bam": bam,
    });
    if let Some(ref hh) = het_han {
        ban_ghi_luu["het_han"] = Value::String(hh.clone());
    }
    ds.push(ban_ghi_luu);

    let raw = serde_json::to_vec_pretty(&kho).map_err(|_| LoiApi::kho_khoa_khach_hong())?;
    kho_web::ghi_nguyen_tu(&p, &raw).map_err(|_| LoiApi::kho_khoa_khach_hong())?;
    state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();

    let ban_ghi_sach = json!({
        "id": id_khoa,
        "nhan": nhan,
        "bat": true,
        "pham_vi": pv,
        "chu_id": nd.id,
        "tao_luc": tao_luc,
        "dung_cuoi": Value::Null,
        "so_luot": 0_u64,
        "van_tay": van_tay(state, &bam),
        "het_han": het_han,
        "cu_het_han": Value::Null,
        "co_khoa_cu": false,
    });
    Ok(json_tra(json!({
        "khoa": ban_ghi_sach,
        "khoa_tho": khoa_tho.as_str(),
    })))
}

fn tep_khoa(state: &AppState) -> Result<(PathBuf, Value), LoiApi> {
    // Xác minh kiểu từng bản ghi trước, giữ nguyên các trường cũ khi ghi lại.
    khoa_khach(state)?;
    let p = kho::duong_an_toan_trong_goc(&state.cau_hinh.data_dir, "khoa_khach.json")
        .map_err(|_| LoiApi::kho_khoa_khach_hong())?;
    match fs::read(&p) {
        Ok(raw) => serde_json::from_slice(&raw).map(|v| (p, v)).map_err(|_| LoiApi::kho_khoa_khach_hong()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((p, json!({"khoa": []}))),
        Err(_) => Err(LoiApi::kho_khoa_khach_hong()),
    }
}

fn xoa_khoa_trong_tep(
    p: PathBuf, mut kho: Value, chu: &str, id: Option<&str>,
) -> Result<bool, LoiApi> {
    let ds = kho.get_mut("khoa").and_then(Value::as_array_mut)
        .ok_or_else(LoiApi::kho_khoa_khach_hong)?;
    let truoc = ds.len();
    ds.retain(|m| !(m.get("chu_id").and_then(Value::as_str) == Some(chu)
        && id.is_none_or(|id| m.get("id").and_then(Value::as_str) == Some(id))));
    if truoc == ds.len() { return Ok(false); }
    let raw = serde_json::to_vec_pretty(&kho).map_err(|_| LoiApi::kho_khoa_khach_hong())?;
    kho_web::ghi_nguyen_tu(&p, &raw).map_err(|_| LoiApi::kho_khoa_khach_hong())?;
    Ok(true)
}

pub(super) fn xoa_khoa(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    let _ghi = giu(&state.xac_thuc_web.ghi);
    let (nd, _) = kiem_phien(state, req, false)?;
    let id = req.uri().path().rsplit('/').next().unwrap_or("");
    let (p, k) = tep_khoa(state)?;
    if !xoa_khoa_trong_tep(p, k, &nd.id, Some(id))? {
        return Err(loi(404, "Không tìm thấy khoá khách.", "key_not_found"));
    }
    state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();
    Ok(json_tra(json!({"ok": true})))
}

pub(super) async fn xac_nhan_lai(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let (nd, _) = kiem_phien(state, &req, false)?;
    if nd.vai != "admin" {
        return Err(LoiApi::new(403, "Chỉ quản trị viên mới có thể xác nhận lại quyền thao tác nguy hiểm.",
            Some("permission_error"), Some("forbidden")));
    }
    let cfg = &state.cau_hinh.xac_thuc_web;
    let ip = ip_khach(state, &req);
    let (bam_khoa, co_bearer) = super::gioi_han::bam_khoa_thu(req.headers());
    giu(&state.xac_thuc_web.gioi_han).ip_kiem(cfg, ip, &bam_khoa, co_bearer)?;
    let (req, than) = doc_than_giu(state, req).await?;
    let mk = super::chuoi_tuy_chon_str(&than, "mat_khau")?;
    let ma = super::chuoi_tuy_chon_str(&than, "ma_2fa")?;
    let khoa = super::chuoi_tuy_chon_str(&than, "khoa_quan_tri")?;
    if mk.is_empty() && ma.is_empty() && khoa.is_empty() {
        return Err(loi(400, "Cần cung cấp «mat_khau», «ma_2fa» hoặc «khoa_quan_tri» để xác nhận lại.", "invalid_input"));
    }
    if !mk.is_empty() {
        if state.kho_web.trang_thai_2fa(&nd.id)?.0 {
            giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
            return Err(loi(401, "Tài khoản đã bật 2FA: xác nhận lại bằng mã 2FA, không dùng mật khẩu.", "can_ma_2fa"));
        }
        if let Err(e) = kiem_mat_khau(state, &nd, mk, ip, loi_step_up).await {
            giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
            return Err(e);
        }
    }
    let _ghi = giu(&state.xac_thuc_web.ghi);
    let (hien_tai, phien) = kiem_phien(state, &req, false)?;
    if hien_tai.vai != "admin" {
        return Err(LoiApi::cam_truy_cap());
    }
    let (hop_le, da_goi_2fa) = if !mk.is_empty() {
        let hop_le = hien_tai.bam_mat_khau == nd.bam_mat_khau && !state.kho_web.trang_thai_2fa(&nd.id)?.0;
        if hop_le {
            let _ = giu(&state.xac_thuc_web.gioi_han).ten_dung(cfg, ip, &nd.ten_dang_nhap);
        }
        (hop_le, false)
    } else if !ma.is_empty() {
        if state.kho_web.trang_thai_2fa(&nd.id)?.0 {
            (kiem_ma_2fa(state, ip, &nd.id, ma)?, true)
        } else {
            (false, false)
        }
    } else {
        (khoa_quan_tri(state, khoa)?, false)
    };
    if !hop_le {
        if !da_goi_2fa {
            giu(&state.xac_thuc_web.gioi_han).ip_sai(cfg, ip, &bam_khoa);
        }
        return Err(loi_step_up());
    }
    if !state.kho_web.xac_nhan_lai_phien(&phien.bam)? {
        return Err(loi(401, "Cần phiên đăng nhập hợp lệ.", "unauthorized"));
    }
    Ok(json_tra(json!({"ok": true, "cua_so_giay": state.kho_web.stepup_cua_so_giay()})))
}

fn loi_step_up() -> LoiApi {
    loi(401, "Thông tin xác nhận lại không chính xác.", "invalid_credentials")
}

pub(super) fn trang_thai_2fa(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    let (nd, _) = kiem_phien(state, req, false)?;
    let (bat, so) = state.kho_web.trang_thai_2fa(&nd.id)?;
    Ok(json_tra(json!({"ok": true, "bat": bat, "so_ma_khoi_phuc_con_lai": so})))
}

async fn kiem_mat_khau_2fa(state: &AppState, nd: &NguoiDung, mk: &str, ip: DiaChiKhach) -> Result<(), LoiApi> {
    if mk.is_empty() {
        return Err(loi(401, "Cần nhập mật khẩu để thực hiện thao tác 2FA.", "invalid_credentials"));
    }
    kiem_mat_khau(state, nd, mk, ip, || loi(401, "Mật khẩu không chính xác.", "invalid_credentials")).await
}

pub(super) async fn bat_dau_2fa(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    let (nd, _) = kiem_phien(state, &req, false)?;
    let ip = ip_khach(state, &req);
    let (req, than) = doc_than_giu(state, req).await?;
    kiem_mat_khau_2fa(state, &nd, super::chuoi_tuy_chon_str(&than, "mat_khau")?, ip).await?;
    let _ghi = giu(&state.xac_thuc_web.ghi);
    let (hien_tai, _) = kiem_phien(state, &req, false)?;
    if hien_tai.bam_mat_khau != nd.bam_mat_khau { return Err(doi_mat_khau_dong_thoi()); }
    let (bi_mat, uri) = state.kho_web.bat_dau_2fa(&nd.id, &nd.ten_dang_nhap)?;
    Ok(json_tra(json!({"ok": true, "bi_mat": bi_mat, "uri": uri})))
}

pub(super) async fn xac_nhan_2fa(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    kiem_phien(state, &req, false)?;
    let ip = ip_khach(state, &req);
    let (req, than) = doc_than_giu(state, req).await?;
    let ma = super::chuoi_tuy_chon_str(&than, "ma")?;
    if ma.is_empty() {
        return Err(loi(400, "Cần nhập mã xác thực từ ứng dụng.", "invalid_input"));
    }
    let _ghi = giu(&state.xac_thuc_web.ghi);
    let (nd, _) = kiem_phien(state, &req, false)?;
    giu(&state.xac_thuc_web.gioi_han).hai_buoc_kiem(ip, &nd.id)?;
    match state.kho_web.xac_nhan_2fa(&nd.id, ma)? {
        Some(ds) => Ok(json_tra(json!({"ok": true, "ma_khoi_phuc": ds}))),
        None => {
            giu(&state.xac_thuc_web.gioi_han).hai_buoc_sai(&state.cau_hinh.xac_thuc_web, ip, &nd.id);
            Err(loi_2fa())
        }
    }
}

pub(super) async fn tat_2fa(state: &AppState, req: Request, tao_lai: bool) -> Result<Response, LoiApi> {
    let (nd, _) = kiem_phien(state, &req, false)?;
    let ip = ip_khach(state, &req);
    let (req, than) = doc_than_giu(state, req).await?;
    kiem_mat_khau_2fa(state, &nd, super::chuoi_tuy_chon_str(&than, "mat_khau")?, ip).await?;
    let ma = super::chuoi_tuy_chon_str(&than, "ma")?;
    if ma.is_empty() {
        let thong_diep = if tao_lai { "Cần nhập mã 2FA để tạo lại mã khôi phục." }
            else { "Cần nhập mã 2FA (hoặc mã khôi phục) để tắt 2FA." };
        return Err(loi(400, thong_diep, "invalid_input"));
    }
    let _ghi = giu(&state.xac_thuc_web.ghi);
    let (hien_tai, _) = kiem_phien(state, &req, false)?;
    if hien_tai.bam_mat_khau != nd.bam_mat_khau { return Err(doi_mat_khau_dong_thoi()); }
    if !kiem_ma_2fa(state, ip, &nd.id, ma)? { return Err(loi_2fa()); }
    if tao_lai {
        let ds = state.kho_web.tao_lai_ma_khoi_phuc(&nd.id)?;
        return Ok(json_tra(json!({"ok": true, "ma_khoi_phuc": ds})));
    }
    state.kho_web.tat_2fa(&nd.id)?;
    giu(&state.xac_thuc_web.ve_2fa).thu_hoi(&nd.id);
    Ok(json_tra(json!({"ok": true})))
}

pub(super) fn danh_sach_nguoi_dung(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    can_quan_tri(state, req)?;
    let ds: Vec<Value> = state.kho_web.nguoi_dung()?.into_iter().map(|nd| {
        let mut sach = nd.sach();
        sach["bat_2fa"] = json!(state.kho_web.trang_thai_2fa(&nd.id)?.0);
        Ok(sach)
    }).collect::<Result<Vec<_>, LoiApi>>()?;
    Ok(json_tra(json!({"nguoi_dung": ds})))
}

fn id_nguoi_dung(req: &Request) -> &str {
    req.uri().path().split('/').nth(3).unwrap_or("")
}

pub(super) fn quan_tri_tat_2fa(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    let _ghi = giu(&state.xac_thuc_web.ghi);
    can_quan_tri(state, req)?;
    kiem_step_up(state, &phien_quan_tri(state, req)?)?;
    let nd = state.kho_web.tim_id(id_nguoi_dung(req))?
        .ok_or_else(|| loi(404, "Không tìm thấy người dùng.", "not_found"))?;
    state.kho_web.kiem_tra_kho_phien()?;
    let da_tat = state.kho_web.trang_thai_2fa(&nd.id).map_or(true, |(bat, _)| bat);
    state.kho_web.tat_2fa(&nd.id)?;
    state.kho_web.thu_hoi_phien_nguoi_dung(&nd.id, None)?;
    state.api_trinh_duyet.thu_hoi_theo_nguoi_dung(&nd.id);
    giu(&state.xac_thuc_web.ve_2fa).thu_hoi(&nd.id);
    Ok(json_tra(json!({"ok": true, "da_tat": da_tat})))
}

fn kiem_vai(v: &Value) -> Result<&'static str, LoiApi> {
    let Some(s) = v.as_str() else {
        return Err(loi(400, "Vai người dùng phải là «admin» hoặc «user».", "invalid_value"));
    };
    match s.trim().to_ascii_lowercase().as_str() {
        "admin" => Ok("admin"),
        "user" => Ok("user"),
        _ => Err(loi(400, "Vai người dùng phải là «admin» hoặc «user».", "invalid_value")),
    }
}

fn chuoi_tuy_chon<'a>(than: &'a Than, ten: &str) -> Result<Option<&'a str>, LoiApi> {
    match than.get(ten) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(LoiApi::new(
            400,
            format!("Trường «{ten}» phải là chuỗi."),
            Some("invalid_request_error"),
            Some("invalid_value"),
        )),
    }
}

pub(super) async fn tao_nguoi_dung(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    kiem_step_up(state, &phien_quan_tri(state, &req)?)?;
    let (req, than) = doc_than_giu(state, req).await?;
    let vai = than.get("vai").map(kiem_vai).transpose()?.unwrap_or("user");
    let tran = match than.get("pham_vi_toi_da").filter(|v| !v.is_null()) {
        Some(v) => chuan_hoa_pham_vi(state, v, "pham_vi_toi_da", true)?,
        None => vec![if vai == "admin" { "*" } else { "chat" }.into()],
    };
    let ten = match chuoi_tuy_chon(&than, "ten_dang_nhap")? {
        None | Some("") => kho_web::sinh_ten_dang_nhap(),
        Some(s) => kho_web::kiem_ten_dang_nhap(s)?,
    };
    let mk = match chuoi_tuy_chon(&than, "mat_khau")? {
        None | Some("") => kho_web::sinh_mat_khau(),
        Some(s) => s.to_owned(),
    };
    kho_web::kiem_mat_khau_moi(&mk, &ten)?;
    let bam = state.kho_web.bam_mat_khau(mk.clone()).await?;
    let _ghi = giu(&state.xac_thuc_web.ghi);
    kiem_step_up(state, &phien_quan_tri(state, &req)?)?;
    let nd = NguoiDung::moi(ten.clone(), vai.into(), bam, tran);
    state.kho_web.tao_nguoi_dung(nd.clone(), false)?;
    state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();
    Ok(json_tra(json!({"nguoi_dung": nd.sach(), "ten_dang_nhap": ten, "mat_khau": mk})))
}

pub(super) async fn sua_nguoi_dung(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    can_quan_tri(state, &req)?;
    let (req, than) = doc_than_giu(state, req).await?;
    let vai = than.get("vai").filter(|v| !v.is_null());
    let bat = than.get("bat").filter(|v| !v.is_null());
    let _ghi = giu(&state.xac_thuc_web.ghi);
    let phien = phien_quan_tri(state, &req)?;
    // Đổi trần quyền cũng mở rộng quyền của mọi khoá người đó (giao_pham_vi tính lại mỗi yêu cầu) ⇒ xác nhận lại như đổi vai.
    if vai.is_some() || bat.is_some() || than.get("pham_vi_toi_da").is_some_and(|v| !v.is_null()) { kiem_step_up(state, &phien)?; }
    let vai = vai.map(kiem_vai).transpose()?;
    let bat = bat.map(|v| v.as_bool().ok_or_else(|| loi(400, "Trường «bat» phải là true/false.", "invalid_value"))).transpose()?;
    let tran = than.get("pham_vi_toi_da").filter(|v| !v.is_null())
        .map(|v| chuan_hoa_pham_vi(state, v, "pham_vi_toi_da", true)).transpose()?;
    let id = id_nguoi_dung(&req);
    state.kho_web.kiem_tra_kho_phien()?;
    let nd = state.kho_web.sua_nguoi_dung(id, vai, bat, tran)?;
    state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();
    if !nd.bat || vai.is_some() {
        state.kho_web.thu_hoi_phien_nguoi_dung(id, None)?;
        state.api_trinh_duyet.thu_hoi_theo_nguoi_dung(id);
        giu(&state.xac_thuc_web.ve_2fa).thu_hoi(id);
    }
    Ok(json_tra(json!({"nguoi_dung": nd.sach()})))
}

pub(super) async fn dat_lai_mat_khau(state: &AppState, req: Request) -> Result<Response, LoiApi> {
    kiem_step_up(state, &phien_quan_tri(state, &req)?)?;
    state.kho_web.kiem_tra_kho_phien()?;
    let nd = state.kho_web.tim_id(id_nguoi_dung(&req))?.ok_or_else(loi_nguoi_dung)?;
    let mat_khau = kho_web::sinh_mat_khau();
    let bam = state.kho_web.bam_mat_khau(mat_khau.clone()).await?;
    let _ghi = giu(&state.xac_thuc_web.ghi);
    kiem_step_up(state, &phien_quan_tri(state, &req)?)?;
    // Đổi mật khẩu trước: ghi mật khẩu lỗi thì phiên cũ còn nguyên. Thu hồi
    // phiên lỗi sau đó cũng không được giấu mật khẩu mới đã có hiệu lực;
    // trả mật khẩu kèm cảnh báo để quản trị thử thu hồi lại.
    // Khoá ghi đang giữ nên không phiên mới nào chen vào giữa hai bước.
    let nd = state.kho_web.dat_bam_mat_khau(&nd.id, bam, None)?;
    let thu_hoi = state.kho_web.thu_hoi_phien_nguoi_dung(&nd.id, None);
    state.api_trinh_duyet.thu_hoi_theo_nguoi_dung(&nd.id);
    giu(&state.xac_thuc_web.ve_2fa).thu_hoi(&nd.id);
    if thu_hoi.is_err() {
        return Ok(json_tra(json!({
            "nguoi_dung": nd.sach(),
            "mat_khau_moi": mat_khau,
            "canh_bao": "Mật khẩu mới đã có hiệu lực nhưng thu hồi phiên cũ chưa xong; hãy thử lại thao tác thu hồi phiên.",
        })));
    }
    Ok(json_tra(json!({"nguoi_dung": nd.sach(), "mat_khau_moi": mat_khau})))
}

pub(super) fn xoa_nguoi_dung(state: &AppState, req: &Request) -> Result<Response, LoiApi> {
    let _ghi = giu(&state.xac_thuc_web.ghi);
    kiem_step_up(state, &phien_quan_tri(state, req)?)?;
    let id = id_nguoi_dung(req);
    state.kho_web.kiem_tra_kho_phien()?;
    let nd = state.kho_web.tim_id(id)?;
    let loi_xoa = || loi(500, "Không lưu được trạng thái xoá người dùng.", "user_store_write_error");
    let ten = format!("bi_mat/dang_xoa_{}.json", kho_web::bam_sha256(id.as_bytes()));
    let dau = kho::duong_an_toan_trong_goc(&state.cau_hinh.data_dir, &ten)
        .map_err(|_| loi_xoa())?;
    if nd.is_some() {
        // Ghi dấu trước khi xoá để lần thử lại còn biết phải dọn những gì.
        let raw = serde_json::to_vec(id).map_err(|_| loi_xoa())?;
        kho_web::ghi_nguyen_tu(&dau, &raw).map_err(|_| loi_xoa())?;
        if let Err(e) = state.kho_web.xoa_nguoi_dung(id) {
            let _ = kho_web::xoa_tep(&dau);
            return Err(e);
        }
    } else {
        let raw = kho_web::doc_tep(&dau).map_err(|_| loi_xoa())?
            .ok_or_else(loi_nguoi_dung)?;
        if serde_json::from_slice::<String>(&raw).map_err(|_| loi_xoa())? != id {
            return Err(loi_nguoi_dung());
        }
    }
    state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();
    let (p, k) = tep_khoa(state)?;
    xoa_khoa_trong_tep(p, k, id, None)?;
    state.kho_xac_thuc.xoa_cache_khoa_khach_va_nguoi_dung();
    state.kho_web.thu_hoi_phien_nguoi_dung(id, None)?;
    state.api_trinh_duyet.thu_hoi_theo_nguoi_dung(id);
    giu(&state.xac_thuc_web.ve_2fa).thu_hoi(id);
    kho_web::xoa_tep(&dau).map_err(|_| loi_xoa())?;
    Ok(json_tra(json!({"ok": true})))
}
