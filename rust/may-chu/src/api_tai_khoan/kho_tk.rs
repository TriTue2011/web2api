//! Kho tài khoản đã lưu, bảng phân loại AI, sổ lượng dùng thụ động và dựng bản công khai.
//!
//! Dùng chung định dạng trên đĩa với máy chủ Python (`bi_mat/_tai_khoan_da_luu.json` W2A1+AAD,
//! `bi_mat/_tai_khoan_da_luu_ket_qua_dang_nhap.json`, `bi_mat/_tai_khoan_da_luu_trang_thai.json`,
//! `luong_dung_tai_khoan.json`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use chon_model_rs::thuan::id_hop_le;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::AppState;
use crate::cau_hinh::CauHinh;
use crate::crypto::{BoGiaiMaKhoa, so_bang_thoi_gian_hang};
use crate::kho::{
    LoiGhiBiMat, doc_manifest_nhom_va_loai_module, doc_tep_bi_mat_rel_json,
    duong_an_toan_trong_goc, ghi_tep_bi_mat_rel_json, kiem_tra_va_chuan_hoa_url_dia_chi,
    nap_snapshot_va_model,
};
use crate::kho_web::{bam_sha256, giai_base32};
use crate::loi::LoiApi;
use crate::thoi_gian::{format_iso_utc, unix_now_secs};

pub(crate) const REL_TAI_KHOAN_DA_LUU: &str = "bi_mat/_tai_khoan_da_luu.json";
pub(crate) const REL_KET_QUA_DANG_NHAP: &str = "bi_mat/_tai_khoan_da_luu_ket_qua_dang_nhap.json";
pub(crate) const REL_TRANG_THAI_THU_LAI: &str = "bi_mat/_tai_khoan_da_luu_trang_thai.json";
pub(crate) const REL_LUONG_DUNG: &str = "luong_dung_tai_khoan.json";

pub(crate) const TRANG_THAI_TAM_DUNG: &str = "tam_dung";
pub(crate) const BAC_GOI_KHONG_BIET: &str = "khong_biet";
pub(crate) const TIEN_TO_ID: &str = "tk-";

pub(crate) const DOI_DAI_EMAIL: usize = 254_usize;
pub(crate) const DOI_DAI_MAT_KHAU: usize = 256_usize;
pub(crate) const DOI_DAI_TOTP: usize = 256_usize;
pub(crate) const DOI_DAI_NHAN: usize = 120_usize;
pub(crate) const DOI_DAI_MODULE_ID: usize = 64_usize;
pub(crate) const DOI_DAI_NHOM: usize = 64_usize;
pub(crate) const DOI_DAI_BAC_GOI: usize = 64_usize;
pub(crate) const DOI_DAI_LOAI_TK: usize = 64_usize;
pub(crate) const DOI_DAI_DICH_DUNG: usize = 64_usize;
pub(crate) const DOI_DAI_DIA_CHI: usize = 2048_usize;
pub(crate) const DOI_DAI_BI_MAT: usize = 4096_usize;

pub(crate) const KIEU_BI_MAT_CHO_PHEP: &[&str] = &["mat_khau", "khoa_api", "token", "cookie"];
pub(crate) const NGUON_NHAP_CHO_PHEP: &[&str] = &["ninerouter", "sub2api", "cpa"];
pub(crate) const TRANG_THAI_DUONG_HOP_LE: &[&str] = &[
    "san_sang",
    "het_han_muc",
    "can_xac_minh_dien_thoai",
    "can_dang_nhap_lai",
    "chua_lien_ket",
];
pub(crate) const KET_QUA_DANG_NHAP_CHO_PHEP: &[&str] = &["thanh_cong", "can_nguoi", "that_bai"];
pub(crate) const THU_TU_DUONG_UU_TIEN: &[&str] = &["codex", "web"];

const PHAN_LOAI_JSON: &str = include_str!("../../../../du_lieu/phan_loai_ai.json");

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct TuyChonDangNhapBang {
    pub(crate) id: String,
    pub(crate) nhan: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct MucDangNhapBang {
    #[serde(default)]
    pub(crate) cho_phep: Vec<String>,
    #[serde(default)]
    pub(crate) nhom_tai_khoan_luu: String,
    #[serde(default)]
    pub(crate) qua_tai_khoan_luu: String,
    #[serde(default)]
    pub(crate) tuy_chon: Vec<TuyChonDangNhapBang>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct MucCachDangNhap {
    #[serde(default)]
    pub(crate) ho_so: String,
    #[serde(default)]
    pub(crate) email: String,
    #[serde(default)]
    pub(crate) truong_ho_so: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct MucTaiKhoanDnh {
    #[serde(default)]
    pub(crate) ten_moi: String,
    #[serde(default)]
    pub(crate) bi_danh_cu: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BangPhanLoaiAi {
    #[serde(default)]
    pub(crate) nhom: Vec<String>,
    #[serde(default)]
    pub(crate) loai_theo_nhom: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub(crate) dich_dung: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    #[serde(default)]
    pub(crate) nhom_cu_sang_nhom_ai: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) thu_tu_uu_tien_dich_dung: Vec<String>,
    #[serde(default)]
    pub(crate) ten_nhom: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) ten_loai: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) ten_dich_dung: BTreeMap<String, String>,
    pub(crate) dang_nhap_bang: MucDangNhapBang,
    pub(crate) cach_dang_nhap: MucCachDangNhap,
    pub(crate) tai_khoan_dnh: MucTaiKhoanDnh,
}

impl BangPhanLoaiAi {
    /// Tải bảng phân loại gốc từ `du_lieu/phan_loai_ai.json` và hợp nhất `nhom` từ `modules/*/manifest.json`.
    pub(crate) fn tai(data_dir: &Path) -> Self {
        let mut bang: Self = serde_json::from_str(PHAN_LOAI_JSON).unwrap_or_else(|_| Self {
            nhom: Vec::new(),
            loai_theo_nhom: BTreeMap::new(),
            dich_dung: BTreeMap::new(),
            nhom_cu_sang_nhom_ai: BTreeMap::new(),
            thu_tu_uu_tien_dich_dung: Vec::new(),
            ten_nhom: BTreeMap::new(),
            ten_loai: BTreeMap::new(),
            ten_dich_dung: BTreeMap::new(),
            dang_nhap_bang: MucDangNhapBang {
                cho_phep: vec![String::new()],
                nhom_tai_khoan_luu: String::new(),
                qua_tai_khoan_luu: String::new(),
                tuy_chon: Vec::new(),
            },
            cach_dang_nhap: MucCachDangNhap {
                ho_so: String::new(),
                email: String::new(),
                truong_ho_so: String::new(),
            },
            tai_khoan_dnh: MucTaiKhoanDnh {
                ten_moi: "tai_khoan_dnh_id".to_owned(),
                bi_danh_cu: Vec::new(),
            },
        });
        let (_nhom_map, _loai_map, manifest_map) = doc_manifest_nhom_va_loai_module(data_dir);
        for mf in manifest_map.values() {
            let Some(nhom_obj) = mf.get("nhom").and_then(Value::as_object) else {
                continue;
            };
            let Some(nid) = nhom_obj
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if !bang.nhom.iter().any(|x| x == nid) {
                bang.nhom.push(nid.to_owned());
                let nten = nhom_obj
                    .get("ten")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(nid);
                bang.ten_nhom.insert(nid.to_owned(), nten.to_owned());
            }
        }
        bang
    }

    pub(crate) fn nhom_hieu_luc<'a>(&'a self, nhom: &'a str) -> &'a str {
        self.nhom_cu_sang_nhom_ai
            .get(nhom)
            .map_or(nhom, String::as_str)
    }

    pub(crate) fn thu_tu_dich_dung(&self, dich_dung: &str) -> usize {
        self.thu_tu_uu_tien_dich_dung
            .iter()
            .position(|x| x == dich_dung)
            .unwrap_or(self.thu_tu_uu_tien_dich_dung.len())
    }

    pub(crate) fn loai_cho_nhom(&self, nhom: &str) -> &[String] {
        self.loai_theo_nhom.get(nhom).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn dich_cho_nhom_loai(&self, nhom: &str, loai: &str) -> &[String] {
        self.dich_dung
            .get(nhom)
            .and_then(|m| m.get(loai))
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn truong_ho_so(&self) -> &str {
        if self.cach_dang_nhap.truong_ho_so.is_empty() {
            "ho_so_google"
        } else {
            &self.cach_dang_nhap.truong_ho_so
        }
    }

    pub(crate) fn truong_tai_khoan_dnh(&self) -> &str {
        if self.tai_khoan_dnh.ten_moi.is_empty() {
            "tai_khoan_dnh_id"
        } else {
            &self.tai_khoan_dnh.ten_moi
        }
    }

    pub(crate) fn cach_cho_phep(&self, s: &str) -> bool {
        (!self.cach_dang_nhap.ho_so.is_empty() && s == self.cach_dang_nhap.ho_so)
            || (!self.cach_dang_nhap.email.is_empty() && s == self.cach_dang_nhap.email)
    }

    pub(crate) fn json_bang_phan_loai(&self) -> Value {
        let mut loai_theo_nhom = Map::new();
        for nhom in &self.nhom {
            let ds: Vec<Value> = self
                .loai_cho_nhom(nhom)
                .iter()
                .map(|x| Value::String(x.clone()))
                .collect();
            loai_theo_nhom.insert(nhom.clone(), Value::Array(ds));
        }

        let mut dich_dung_phang = Map::new();
        for (nhom, theo_loai) in &self.dich_dung {
            for (loai, ds) in theo_loai {
                let items: Vec<Value> = ds.iter().map(|x| Value::String(x.clone())).collect();
                dich_dung_phang.insert(format!("{nhom}|{loai}"), Value::Array(items));
            }
        }

        let tuy_chon: Vec<Value> = self
            .dang_nhap_bang
            .tuy_chon
            .iter()
            .map(|t| json!({"id": t.id, "nhan": t.nhan}))
            .collect();

        json!({
            "nhom": self.nhom,
            "loai_theo_nhom": loai_theo_nhom,
            "dich_dung_theo_nhom_loai": dich_dung_phang,
            "ten_nhom": self.ten_nhom,
            "ten_loai": self.ten_loai,
            "ten_dich_dung": self.ten_dich_dung,
            "dang_nhap_bang": {
                "tuy_chon": tuy_chon,
                "qua_tai_khoan_luu": self.dang_nhap_bang.qua_tai_khoan_luu,
                "nhom_tai_khoan_luu": self.dang_nhap_bang.nhom_tai_khoan_luu,
            },
            "kieu_bi_mat": KIEU_BI_MAT_CHO_PHEP,
            "ten_kieu_bi_mat": ten_kieu_bi_mat_json(),
            "ten_trang_thai_duong": ten_trang_thai_duong_json(),
        })
    }
}

pub(crate) fn ten_kieu_bi_mat_json() -> Value {
    json!({
        "mat_khau": "Mật khẩu",
        "khoa_api": "Khoá API",
        "token": "Token",
        "cookie": "Cookie",
    })
}

pub(crate) fn ten_trang_thai_duong_json() -> Value {
    json!({
        "san_sang": "Sẵn sàng",
        "het_han_muc": "Hết hạn mức",
        "can_xac_minh_dien_thoai": "Cần xác minh điện thoại",
        "can_dang_nhap_lai": "Cần đăng nhập lại",
        "chua_lien_ket": "Chưa liên kết",
    })
}

pub(crate) fn loi_invalid_value() -> LoiApi {
    LoiApi::new(400_u16, "Giá trị không hợp lệ.", None, Some("invalid_value"))
}

pub(crate) fn loi_invalid_email() -> LoiApi {
    LoiApi::new(
        400_u16,
        "Địa chỉ email không hợp lệ.",
        None,
        Some("invalid_email"),
    )
}

pub(crate) fn loi_khong_tim_thay() -> LoiApi {
    LoiApi::new(
        404_u16,
        "Không tìm thấy tài khoản đã lưu.",
        None,
        Some("khong_tim_thay"),
    )
}

pub(crate) fn loi_kho_hong() -> LoiApi {
    LoiApi::new(
        500_u16,
        "Kho tài khoản đã lưu không đọc được hoặc bị hỏng.",
        Some("server_error"),
        Some("kho_hong"),
    )
}

pub(crate) fn map_loi_ghi_bi_mat(e: LoiGhiBiMat) -> LoiApi {
    match e {
        LoiGhiBiMat::ThieuKhoaChinh(msg) => {
            LoiApi::new(503_u16, msg, Some("server_error"), Some("thieu_khoa_chinh"))
        }
        LoiGhiBiMat::LoiKho(msg) => {
            LoiApi::new(500_u16, msg, Some("server_error"), Some("kho_hong"))
        }
    }
}

pub(crate) fn kiem_module_da_cai(state: &AppState, module_id: &str) -> Result<(), LoiApi> {
    if !id_hop_le(module_id) {
        let sach = loi_openai_thuan_rs::thuan::nhac_lai(
            module_id,
            loi_openai_thuan_rs::thuan::TRAN_TOKEN,
        );
        return Err(LoiApi::new(
            404_u16,
            format!("Module «{sach}» chưa được cài."),
            None,
            Some("module_chua_cai"),
        ));
    }
    let mut snap = nap_snapshot_va_model(&state.cau_hinh.data_dir);
    state.nha_cung_cap.gop_vao_snapshot(&mut snap);
    if snap.module_ton_tai(module_id) {
        return Ok(());
    }
    let (nhom_map, _loai_map, _mf) = doc_manifest_nhom_va_loai_module(&state.cau_hinh.data_dir);
    if nhom_map.contains_key(module_id) {
        return Ok(());
    }
    let sach = loi_openai_thuan_rs::thuan::nhac_lai(
        module_id,
        loi_openai_thuan_rs::thuan::TRAN_TOKEN,
    );
    Err(LoiApi::new(
        404_u16,
        format!("Module «{sach}» chưa được cài."),
        None,
        Some("module_chua_cai"),
    ))
}

pub(crate) fn nhom_cua_module(state: &AppState, module_id: &str) -> String {
    let (nhom_map, _loai_map, _mf) = doc_manifest_nhom_va_loai_module(&state.cau_hinh.data_dir);
    nhom_map
        .get(module_id)
        .cloned()
        .unwrap_or_else(|| module_id.to_owned())
}

pub(crate) fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn che_email(email: &str) -> String {
    match email.split_once('@') {
        Some((_dau, mien)) if !mien.is_empty() => format!("…***@{mien}"),
        _ => "…".to_owned(),
    }
}

pub(crate) fn che_dia_chi(dia_chi: &str) -> String {
    let d = dia_chi.trim();
    if d.is_empty() {
        return String::new();
    }
    if d.contains('@') && !d.contains("://") {
        return che_email(d);
    }
    let full = if d.contains("://") {
        d.to_owned()
    } else {
        format!("https://{d}")
    };
    let Ok(url) = reqwest::Url::parse(&full) else {
        return "…".to_owned();
    };
    let Some(may) = url.host_str().filter(|s| !s.is_empty()) else {
        return "…".to_owned();
    };
    let scheme = url.scheme();
    if may.contains(':') || may.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return format!("{scheme}://***");
    }
    let nhan: Vec<&str> = may.split('.').collect();
    let duoi = if nhan.len() >= 2_usize {
        format!("{}.{}", nhan[nhan.len() - 2_usize], nhan[nhan.len() - 1_usize])
    } else {
        may.to_owned()
    };
    let dau = may.chars().next().unwrap_or('*');
    format!("{scheme}://{dau}***.{duoi}")
}

fn kiem_ky_tu(gia_tri: &str) -> Result<(), LoiApi> {
    if gia_tri
        .bytes()
        .any(|b| matches!(b, 0x00..=0x08 | 0x0b | 0x0c | 0x0e..=0x1f | 0x7f))
    {
        return Err(loi_invalid_value());
    }
    Ok(())
}

fn la_email_hop_le(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return false;
    }
    if !local
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-'))
    {
        return false;
    }
    if !domain
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return false;
    }
    let Some((truoc_cham, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    !truoc_cham.is_empty() && tld.len() >= 2_usize && tld.bytes().all(|b| b.is_ascii_alphabetic())
}

pub(crate) fn chuan_hoa_email(raw: &str) -> Result<String, LoiApi> {
    kiem_ky_tu(raw)?;
    let e = raw.trim().to_lowercase();
    if e.is_empty() || e.chars().count() > DOI_DAI_EMAIL || !la_email_hop_le(&e) {
        return Err(loi_invalid_email());
    }
    Ok(e)
}

pub(crate) fn kiem_mat_khau(raw: &str) -> Result<String, LoiApi> {
    kiem_ky_tu(raw)?;
    if raw.is_empty() || raw.chars().count() > DOI_DAI_MAT_KHAU {
        return Err(loi_invalid_value());
    }
    Ok(raw.to_owned())
}

pub(crate) fn kiem_bi_mat(raw: &str) -> Result<String, LoiApi> {
    kiem_ky_tu(raw)?;
    if raw.is_empty() || raw.chars().count() > DOI_DAI_BI_MAT {
        return Err(loi_invalid_value());
    }
    Ok(raw.to_owned())
}

pub(crate) fn kiem_totp_secret(raw: Option<&str>) -> Result<Option<String>, LoiApi> {
    let Some(val) = raw else {
        return Ok(None);
    };
    kiem_ky_tu(val)?;
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > DOI_DAI_TOTP {
        return Err(loi_invalid_value());
    }
    let sach: String = trimmed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if (6_usize..=8_usize).contains(&sach.len()) && sach.bytes().all(|b| b.is_ascii_digit()) {
        return Err(loi_invalid_value());
    }
    let khong_dem = sach.trim_end_matches('=');
    if !(16_usize..=128_usize).contains(&khong_dem.len()) {
        return Err(loi_invalid_value());
    }
    if !khong_dem
        .bytes()
        .all(|b| matches!(b, b'A'..=b'Z' | b'2'..=b'7'))
    {
        return Err(loi_invalid_value());
    }
    if giai_base32(&sach).is_none() {
        return Err(loi_invalid_value());
    }
    Ok(Some(sach))
}

pub(crate) fn kiem_nhan(raw: Option<&str>) -> Result<String, LoiApi> {
    let Some(val) = raw else {
        return Ok(String::new());
    };
    kiem_ky_tu(val)?;
    let n = val.trim();
    if n.chars().count() > DOI_DAI_NHAN {
        return Err(loi_invalid_value());
    }
    Ok(n.to_owned())
}

pub(crate) fn kiem_trang_thai(raw: &str) -> Result<String, LoiApi> {
    let t = raw.trim();
    if t.is_empty() || t == TRANG_THAI_TAM_DUNG {
        Ok(t.to_owned())
    } else {
        Err(loi_invalid_value())
    }
}

pub(crate) fn kiem_chuoi_gioi_han(raw: &str, tran: usize) -> Result<String, LoiApi> {
    kiem_ky_tu(raw)?;
    let s = raw.trim();
    if s.chars().count() > tran {
        return Err(loi_invalid_value());
    }
    Ok(s.to_owned())
}

pub(crate) fn kiem_kieu_bi_mat(raw: &str) -> Result<String, LoiApi> {
    kiem_ky_tu(raw)?;
    let k = raw.trim();
    if k.is_empty() {
        return Ok(String::new());
    }
    if KIEU_BI_MAT_CHO_PHEP.contains(&k) {
        Ok(k.to_owned())
    } else {
        Err(loi_invalid_value())
    }
}

pub(crate) fn kiem_loai_tai_khoan(
    bang: &BangPhanLoaiAi,
    loai: &str,
    nhom: &str,
) -> Result<String, LoiApi> {
    kiem_ky_tu(loai)?;
    let l = loai.trim();
    if l.chars().count() > DOI_DAI_LOAI_TK {
        return Err(loi_invalid_value());
    }
    if l.is_empty() {
        return Ok(String::new());
    }
    if bang.loai_cho_nhom(nhom).iter().any(|x| x == l) {
        Ok(l.to_owned())
    } else {
        Err(loi_invalid_value())
    }
}

pub(crate) fn kiem_dich_dung(
    bang: &BangPhanLoaiAi,
    dich_dung: &str,
    nhom: &str,
    loai: &str,
) -> Result<String, LoiApi> {
    kiem_ky_tu(dich_dung)?;
    let d = dich_dung.trim();
    if d.chars().count() > DOI_DAI_DICH_DUNG {
        return Err(loi_invalid_value());
    }
    if d.is_empty() {
        return Ok(String::new());
    }
    if bang.dich_cho_nhom_loai(nhom, loai).iter().any(|x| x == d) {
        Ok(d.to_owned())
    } else {
        Err(loi_invalid_value())
    }
}

pub(crate) fn kiem_dung_cho(
    bang: &BangPhanLoaiAi,
    dung_cho: &[Value],
    nhom: &str,
    loai: &str,
) -> Result<Vec<String>, LoiApi> {
    let mut kq = Vec::new();
    for muc in dung_cho {
        let Some(s) = muc.as_str() else {
            return Err(loi_invalid_value());
        };
        let d = kiem_dich_dung(bang, s, nhom, loai)?;
        if !d.is_empty() && !kq.iter().any(|x| x == &d) {
            kq.push(d);
        }
    }
    Ok(kq)
}

pub(crate) fn kiem_dang_nhap_bang(bang: &BangPhanLoaiAi, raw: &str) -> Result<String, LoiApi> {
    kiem_ky_tu(raw)?;
    let s = raw.trim().to_lowercase();
    if bang.dang_nhap_bang.cho_phep.iter().any(|x| x == &s) {
        Ok(s)
    } else {
        Err(loi_invalid_value())
    }
}

pub(crate) fn kiem_cach_dang_nhap(bang: &BangPhanLoaiAi, raw: &str) -> Result<String, LoiApi> {
    kiem_ky_tu(raw)?;
    let s = raw.trim().to_lowercase();
    if s.is_empty() || bang.cach_cho_phep(&s) {
        Ok(s)
    } else {
        Err(loi_invalid_value())
    }
}

pub(crate) fn kiem_dia_chi(raw: &str, loai: &str) -> Result<String, LoiApi> {
    kiem_ky_tu(raw)?;
    let d = raw.trim();
    if d.is_empty() {
        return Ok(String::new());
    }
    if d.chars().count() > DOI_DAI_DIA_CHI {
        return Err(loi_invalid_value());
    }
    if loai == "api" {
        return kiem_tra_va_chuan_hoa_url_dia_chi(d).map_err(|_| loi_invalid_value());
    }
    if loai.is_empty()
        && let Ok(url) = kiem_tra_va_chuan_hoa_url_dia_chi(d)
    {
        return Ok(url);
    }
    chuan_hoa_email(d)
}

pub(crate) fn ma_tai_khoan(email_chuan: &str, phan_vung: &str) -> String {
    let mut goc = String::with_capacity(email_chuan.len() + 1_usize + phan_vung.len());
    goc.push_str(email_chuan);
    if !phan_vung.is_empty() {
        goc.push('\0');
        goc.push_str(phan_vung);
    }
    let bam = bam_sha256(goc.as_bytes());
    format!("{TIEN_TO_ID}{}", &bam[..16_usize])
}

pub(crate) fn ma_bi_mat(kieu_bi_mat: &str, bi_mat: &str) -> String {
    let mut goc = Zeroizing::new(Vec::with_capacity(
        6_usize + kieu_bi_mat.len() + 1_usize + bi_mat.len(),
    ));
    goc.extend_from_slice(b"nv258\0");
    goc.extend_from_slice(kieu_bi_mat.as_bytes());
    goc.push(0_u8);
    goc.extend_from_slice(bi_mat.as_bytes());
    let bam = bam_sha256(&goc);
    format!("{TIEN_TO_ID}{}", &bam[..16_usize])
}

pub(crate) fn ma_tai_khoan_nhap(nguon: &str, dinh_danh: &str) -> String {
    let goc = format!("nhap\0{nguon}\0{dinh_danh}");
    let bam = bam_sha256(goc.as_bytes());
    format!("{TIEN_TO_ID}{}", &bam[..16_usize])
}

pub(crate) fn phan_vung_cua(ban_ghi: &Map<String, Value>) -> &str {
    ban_ghi
        .get("phan_vung")
        .and_then(Value::as_str)
        .unwrap_or("")
}

pub(crate) fn str_cua<'a>(ban_ghi: &'a Map<String, Value>, key: &str) -> &'a str {
    ban_ghi.get(key).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn lay_tai_khoan_dnh_id<'a>(
    bang: &BangPhanLoaiAi,
    ban_ghi: &'a Map<String, Value>,
) -> &'a str {
    if let Some(v) = ban_ghi
        .get(bang.truong_tai_khoan_dnh())
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return v;
    }
    for bd in &bang.tai_khoan_dnh.bi_danh_cu {
        if let Some(v) = ban_ghi
            .get(bd.as_str())
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return v;
        }
    }
    ""
}

pub(crate) fn ho_so_cua<'a>(bang: &BangPhanLoaiAi, ban_ghi: &'a Map<String, Value>) -> &'a str {
    ban_ghi
        .get(bang.truong_ho_so())
        .and_then(Value::as_str)
        .unwrap_or("")
}

pub(crate) fn cach_dang_nhap_cua<'a>(
    bang: &'a BangPhanLoaiAi,
    ban_ghi: &'a Map<String, Value>,
) -> &'a str {
    let v = str_cua(ban_ghi, "cach_dang_nhap").trim();
    if !v.is_empty() {
        let lower_eq = v.eq_ignore_ascii_case(&bang.cach_dang_nhap.ho_so)
            && !bang.cach_dang_nhap.ho_so.is_empty();
        if lower_eq {
            return &bang.cach_dang_nhap.ho_so;
        }
        let email_eq = v.eq_ignore_ascii_case(&bang.cach_dang_nhap.email)
            && !bang.cach_dang_nhap.email.is_empty();
        if email_eq {
            return &bang.cach_dang_nhap.email;
        }
    }
    let kieu_bi_mat = str_cua(ban_ghi, "kieu_bi_mat");
    if !str_cua(ban_ghi, "mat_khau").is_empty()
        || (!str_cua(ban_ghi, "bi_mat").is_empty() && matches!(kieu_bi_mat, "" | "mat_khau"))
    {
        return "email";
    }
    ""
}

pub(crate) fn dung_cho_hieu_luc(ban_ghi: &Map<String, Value>) -> Vec<String> {
    let mut kq = Vec::new();
    if let Some(arr) = ban_ghi.get("dung_cho").and_then(Value::as_array) {
        for x in arr {
            if let Some(s) = x.as_str()
                && !s.is_empty()
                && !kq.iter().any(|k| k == s)
            {
                kq.push(s.to_owned());
            }
        }
    }
    let dd = str_cua(ban_ghi, "dich_dung");
    if !dd.is_empty() && !kq.iter().any(|k| k == dd) {
        kq.push(dd.to_owned());
    }
    kq
}

fn dich_duong_cua_ban_ghi(bang: &BangPhanLoaiAi, ban_ghi: &Map<String, Value>) -> Vec<String> {
    let nhom = bang.nhom_hieu_luc(str_cua(ban_ghi, "nhom"));
    let loai = str_cua(ban_ghi, "loai_tai_khoan");
    let mut kq: Vec<String> = bang.dich_cho_nhom_loai(nhom, loai).to_vec();
    for d in dung_cho_hieu_luc(ban_ghi) {
        if !kq.iter().any(|x| x == &d) {
            kq.push(d);
        }
    }
    kq
}

pub(crate) fn lay_trang_thai_duong(
    bang: &BangPhanLoaiAi,
    ban_ghi: &Map<String, Value>,
    now: i64,
) -> Map<String, Value> {
    let mut kq = Map::new();
    if str_cua(ban_ghi, "loai") == "nhap" {
        return kq;
    }
    let luu = ban_ghi.get("trang_thai_duong").and_then(Value::as_object);
    let dich_chinh = str_cua(ban_ghi, "dich_dung");
    for dich in dich_duong_cua_ban_ghi(bang, ban_ghi) {
        let entry = luu
            .and_then(|m| m.get(&dich))
            .and_then(Value::as_object);
        let (tt, moc) = if let Some(muc) = entry
            && let Some(tt_s) = muc.get("trang_thai").and_then(Value::as_str)
            && TRANG_THAI_DUONG_HOP_LE.contains(&tt_s)
        {
            let m = muc.get("moc_hoi_lai").and_then(Value::as_i64).unwrap_or(0_i64);
            if tt_s == "het_han_muc" && (m <= 0_i64 || m <= now) {
                ("san_sang", 0_i64)
            } else if tt_s == "het_han_muc" {
                (tt_s, m)
            } else {
                (tt_s, 0_i64)
            }
        } else if dich == dich_chinh {
            ("san_sang", 0_i64)
        } else {
            ("chua_lien_ket", 0_i64)
        };
        kq.insert(dich, json!({"trang_thai": tt, "moc_hoi_lai": moc}));
    }
    kq
}

pub(crate) fn chon_duong(trang_thai_duong: &Map<String, Value>) -> Option<String> {
    let mut thu_tu: Vec<&str> = THU_TU_DUONG_UU_TIEN
        .iter()
        .copied()
        .filter(|d| trang_thai_duong.contains_key(*d))
        .collect();
    for k in trang_thai_duong.keys() {
        if !thu_tu.contains(&k.as_str()) {
            thu_tu.push(k.as_str());
        }
    }
    for duong in thu_tu {
        let tt = trang_thai_duong
            .get(duong)
            .and_then(Value::as_object)
            .and_then(|o| o.get("trang_thai"))
            .and_then(Value::as_str);
        if tt == Some("san_sang") {
            return Some(duong.to_owned());
        }
    }
    None
}

fn kiem_truong_chuoi_tuy_chon(ban_ghi: &Map<String, Value>, key: &str) -> bool {
    match ban_ghi.get(key) {
        None => true,
        Some(Value::String(_)) => true,
        Some(_) => false,
    }
}

fn kiem_ban_ghi_kho(bang: &BangPhanLoaiAi, id: &str, ban_ghi: &Map<String, Value>) -> bool {
    if str_cua(ban_ghi, "loai") == "nhap" {
        let nguon = match ban_ghi.get("nguon").and_then(Value::as_str) {
            Some(s) if NGUON_NHAP_CHO_PHEP.contains(&s) => s,
            _ => return false,
        };
        let dinh_danh = match ban_ghi.get("dinh_danh").and_then(Value::as_str) {
            Some(s) if !s.is_empty() => s,
            _ => return false,
        };
        let bi_mat_ok = ban_ghi
            .get("bi_mat")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        return id == ma_tai_khoan_nhap(nguon, dinh_danh)
            && bi_mat_ok
            && matches!(ban_ghi.get("email"), Some(Value::String(_)))
            && matches!(ban_ghi.get("nhan"), Some(Value::String(_)));
    }

    let Some(email) = ban_ghi.get("email").and_then(Value::as_str) else {
        return false;
    };
    if !matches!(ban_ghi.get("mat_khau"), Some(Value::String(_))) {
        return false;
    }
    let kieu_bm = match ban_ghi.get("kieu_bi_mat") {
        None => "mat_khau",
        Some(Value::String(s)) if KIEU_BI_MAT_CHO_PHEP.contains(&s.as_str()) => s.as_str(),
        Some(_) => return false,
    };
    let pv = phan_vung_cua(ban_ghi);
    if kieu_bm == "mat_khau" {
        if id != ma_tai_khoan(email, pv) {
            return false;
        }
    } else {
        let bi_mat_bm = match ban_ghi.get("bi_mat") {
            None => "",
            Some(Value::String(s)) => s.as_str(),
            Some(_) => return false,
        };
        let hop_le = (id == ma_tai_khoan(email, pv) && !email.is_empty())
            || id == ma_bi_mat(kieu_bm, bi_mat_bm);
        if !hop_le {
            return false;
        }
    }

    for truong in [
        "bi_mat",
        "dia_chi",
        "module_id",
        "nhom",
        "bac_goi",
        "phan_vung",
        "loai_tai_khoan",
        "dich_dung",
        "cach_dang_nhap",
        bang.truong_ho_so(),
    ] {
        if !kiem_truong_chuoi_tuy_chon(ban_ghi, truong) {
            return false;
        }
    }

    if let Some(dc_val) = ban_ghi.get("dung_cho") {
        let Some(arr) = dc_val.as_array() else {
            return false;
        };
        if !arr.iter().all(Value::is_string) {
            return false;
        }
    }

    if let Some(tt_val) = ban_ghi.get("trang_thai_duong") {
        let Some(obj) = tt_val.as_object() else {
            return false;
        };
        for muc_val in obj.values() {
            let Some(muc) = muc_val.as_object() else {
                return false;
            };
            let Some(tt_s) = muc.get("trang_thai").and_then(Value::as_str) else {
                return false;
            };
            if !TRANG_THAI_DUONG_HOP_LE.contains(&tt_s) {
                return false;
            }
            if let Some(moc_val) = muc.get("moc_hoi_lai")
                && moc_val.as_i64().is_none_or(|m| m < 0_i64)
            {
                return false;
            }
        }
    }

    true
}

pub(crate) fn doc_kho_tai_khoan(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> Result<Map<String, Value>, LoiApi> {
    let raw = doc_tep_bi_mat_rel_json(cau_hinh, REL_TAI_KHOAN_DA_LUU, bo_giai_ma)
        .map_err(|_| loi_kho_hong())?;
    let Some(val) = raw else {
        return Ok(Map::new());
    };
    let Value::Object(map) = val else {
        return Err(loi_kho_hong());
    };
    let bang = BangPhanLoaiAi::tai(&cau_hinh.data_dir);
    for (id, bg_val) in &map {
        let Some(bg) = bg_val.as_object() else {
            return Err(loi_kho_hong());
        };
        if !kiem_ban_ghi_kho(&bang, id, bg) {
            return Err(loi_kho_hong());
        }
    }
    Ok(map)
}

pub(crate) fn co_bi_mat_dang_nhap(du_lieu: &Map<String, Value>) -> bool {
    for val in du_lieu.values() {
        let Some(bg) = val.as_object() else {
            continue;
        };
        if !str_cua(bg, "mat_khau").is_empty() || !str_cua(bg, "totp_secret").is_empty() {
            return true;
        }
        let kieu_raw = str_cua(bg, "kieu_bi_mat");
        let kieu = if kieu_raw.is_empty() {
            "mat_khau"
        } else {
            kieu_raw
        };
        if !str_cua(bg, "bi_mat").is_empty()
            && matches!(kieu, "mat_khau" | "cookie" | "token")
        {
            return true;
        }
        if str_cua(bg, "loai") == "nhap" && !str_cua(bg, "bi_mat").is_empty() {
            return true;
        }
    }
    false
}

pub(crate) fn ghi_kho_tai_khoan(
    cau_hinh: &CauHinh,
    du_lieu: &Map<String, Value>,
) -> Result<(), LoiApi> {
    let yeu_cau_ma_hoa = co_bi_mat_dang_nhap(du_lieu);
    ghi_tep_bi_mat_rel_json(
        cau_hinh,
        REL_TAI_KHOAN_DA_LUU,
        &Value::Object(du_lieu.clone()),
        yeu_cau_ma_hoa,
    )
    .map_err(map_loi_ghi_bi_mat)
}

pub(crate) fn tim_theo_id(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
    id: &str,
) -> Result<Option<Map<String, Value>>, LoiApi> {
    let du_lieu = doc_kho_tai_khoan(cau_hinh, bo_giai_ma)?;
    Ok(tim_id_trong_map(&du_lieu, id).map(|(_k, v)| v.clone()))
}

pub(crate) fn tim_id_trong_map<'a>(
    du_lieu: &'a Map<String, Value>,
    id: &str,
) -> Option<(&'a String, &'a Map<String, Value>)> {
    let mut matched = None;
    for (k, v) in du_lieu {
        if so_bang_thoi_gian_hang(k.as_bytes(), id.as_bytes())
            && let Some(obj) = v.as_object()
        {
            matched = Some((k, obj));
        }
    }
    matched
}

/// Sổ kết quả đăng nhập: lỗi cấp tệp/sổ tách khỏi lỗi cấp mục.
/// Lỗi cấp sổ áp cho mọi tài khoản; mục hỏng chỉ áp cho đúng `id` đó.
pub(crate) enum SoKetQuaDangNhap {
    So(Map<String, Value>),
    HongToanBo(Value),
}

impl SoKetQuaDangNhap {
    pub(crate) fn get(&self, id: &str) -> Option<&Value> {
        // Lỗi cấp sổ áp cho mọi tài khoản trên đường liệt kê/chi tiết;
        // sổ đọc được thì chỉ trả mục của đúng `id`.
        match self {
            SoKetQuaDangNhap::HongToanBo(loi) => Some(loi),
            SoKetQuaDangNhap::So(so) => so.get(id),
        }
    }

}

/// Mục hỏng từng chiếc chỉ báo lỗi cho chính mục đó; các mục hợp lệ
/// còn lại vẫn đọc được, không mất toàn bộ sổ vì một mục sai kiểu.
fn chuan_hoa_ket_qua(mut map: Map<String, Value>) -> Map<String, Value> {
    for v in map.values_mut() {
        if !v.is_object() {
            *v = json!({"loi_doc": true});
        }
    }
    map
}

pub(crate) fn doc_ket_qua_dang_nhap(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
) -> SoKetQuaDangNhap {
    // Kiểm tệp thô trước: tệp có trên đĩa, không phải bản mã hoá W2A1
    // mà cũng không phải JSON đối tượng thì hỏng cấp sổ, kể cả khi hàm
    // đọc chung nuốt lỗi giải mã thành giá trị rỗng. Chưa có tệp mới
    // là sổ rỗng; tệp mã hoá để hàm đọc chung giải mã như cũ.
    if let Ok(p) = duong_an_toan_trong_goc(&cau_hinh.data_dir, REL_KET_QUA_DANG_NHAP)
        && let Ok(raw) = fs::read(&p)
        && !raw.starts_with(b"W2A1")
        && !matches!(serde_json::from_slice::<Value>(&raw), Ok(Value::Object(_)))
    {
        tracing::warn!("Tệp kết quả đăng nhập hỏng");
        return SoKetQuaDangNhap::HongToanBo(json!({"loi_doc": true}));
    }
    match doc_tep_bi_mat_rel_json(cau_hinh, REL_KET_QUA_DANG_NHAP, bo_giai_ma) {
        Ok(None) => {
            // Tệp có trên đĩa mà đọc ra None là tệp hỏng, khác hẳn
            // chưa có tệp: báo lỗi cấp sổ, không giả vờ chưa đăng nhập.
            let co_tep = duong_an_toan_trong_goc(&cau_hinh.data_dir, REL_KET_QUA_DANG_NHAP)
                .is_ok_and(|p| p.exists());
            if co_tep {
                tracing::warn!("Tệp kết quả đăng nhập hỏng");
                SoKetQuaDangNhap::HongToanBo(json!({"loi_doc": true}))
            } else {
                SoKetQuaDangNhap::So(Map::new())
            }
        }
        Ok(Some(Value::Object(map))) => SoKetQuaDangNhap::So(chuan_hoa_ket_qua(map)),
        Ok(Some(_)) => {
            tracing::warn!("Tệp kết quả đăng nhập sai cấu trúc");
            SoKetQuaDangNhap::HongToanBo(json!({"loi_doc": true}))
        }
        Err(_) => {
            tracing::warn!("Không đọc được tệp kết quả đăng nhập");
            SoKetQuaDangNhap::HongToanBo(json!({"loi_doc": true}))
        }
    }
}

pub(crate) fn xoa_trang_thai_thu_lai_best_effort(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
    id: &str,
) {
    let Ok(Some(Value::Object(mut map))) =
        doc_tep_bi_mat_rel_json(cau_hinh, REL_TRANG_THAI_THU_LAI, bo_giai_ma)
    else {
        return;
    };
    if map.remove(id).is_some()
        && let Err(e) =
            ghi_tep_bi_mat_rel_json(cau_hinh, REL_TRANG_THAI_THU_LAI, &Value::Object(map), false)
    {
        tracing::warn!(loi = ?std::mem::discriminant(&e), "Không ghi lại được tệp trạng thái thử lại");
    }
}

pub(crate) fn xoa_ket_qua_dang_nhap_best_effort(
    cau_hinh: &CauHinh,
    bo_giai_ma: &dyn BoGiaiMaKhoa,
    id: &str,
) {
    let _khoa_so = super::may_dang_nhap::khoa_so_ket_qua();
    let Ok(Some(Value::Object(mut map))) =
        doc_tep_bi_mat_rel_json(cau_hinh, REL_KET_QUA_DANG_NHAP, bo_giai_ma)
    else {
        return;
    };
    if map.remove(id).is_some()
        && let Err(e) =
            ghi_tep_bi_mat_rel_json(cau_hinh, REL_KET_QUA_DANG_NHAP, &Value::Object(map), false)
    {
        tracing::warn!(loi = ?std::mem::discriminant(&e), "Không ghi lại được sổ kết quả đăng nhập");
    }
}

pub(crate) fn dang_nhap_cong_khai(ket_qua: Option<&Map<String, Value>>) -> Value {
    let Some(muc) = ket_qua else {
        return json!({"trang_thai": "chua", "luc": 0_i64, "ma_loi": "", "co_phien": Value::Null});
    };
    if muc.get("loi_doc").and_then(Value::as_bool) == Some(true) {
        return json!({"trang_thai": "loi", "luc": 0_i64, "ma_loi": "khong_doc_duoc_ket_qua", "co_phien": Value::Null});
    }
    let kq = muc.get("ket_qua").and_then(Value::as_str).unwrap_or("");
    let het_han = muc
        .get("phien_het_han")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let tt = if !KET_QUA_DANG_NHAP_CHO_PHEP.contains(&kq) {
        if het_han {
            "can_xu_ly"
        } else {
            return json!({"trang_thai": "chua", "luc": 0_i64, "ma_loi": "", "co_phien": Value::Null});
        }
    } else if kq == "that_bai" {
        "loi"
    } else if kq == "can_nguoi" || het_han {
        "can_xu_ly"
    } else {
        "ok"
    };
    let luc = muc.get("luc").and_then(Value::as_i64).unwrap_or(0_i64);
    let ma_loi = muc.get("ma_loi").and_then(Value::as_str).unwrap_or("");
    let co_phien = match muc.get("co_phien").and_then(Value::as_bool) {
        Some(b) => Value::Bool(b),
        None => Value::Null,
    };
    json!({
        "trang_thai": tt,
        "luc": luc,
        "ma_loi": ma_loi,
        "co_phien": co_phien,
    })
}

pub(crate) fn loai_hien_thi(
    bang: &BangPhanLoaiAi,
    loai_manifest: &BTreeMap<String, String>,
    ban_ghi: &Map<String, Value>,
) -> String {
    let loai = str_cua(ban_ghi, "loai_tai_khoan");
    if !loai.is_empty() {
        return bang
            .ten_loai
            .get(loai)
            .cloned()
            .unwrap_or_else(|| loai.to_owned());
    }
    if str_cua(ban_ghi, "loai") == "nhap" {
        let nguon = str_cua(ban_ghi, "nguon");
        if nguon.is_empty() {
            return "Nhập".to_owned();
        }
        return bang
            .ten_nhom
            .get(nguon)
            .cloned()
            .unwrap_or_else(|| nguon.to_owned());
    }
    let module_id = str_cua(ban_ghi, "module_id");
    if !module_id.is_empty()
        && let Some(ten) = loai_manifest.get(module_id)
    {
        return ten.clone();
    }
    let kieu_raw = str_cua(ban_ghi, "kieu_bi_mat");
    let kieu = if kieu_raw.is_empty() {
        "mat_khau"
    } else {
        kieu_raw
    };
    if kieu == "mat_khau" {
        "Mật khẩu".to_owned()
    } else {
        "API".to_owned()
    }
}

pub(crate) fn doc_so_luong_dung(data_dir: &Path) -> Map<String, Value> {
    let Ok(p) = duong_an_toan_trong_goc(data_dir, REL_LUONG_DUNG) else {
        return Map::new();
    };
    let raw = match fs::read(&p) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Map::new(),
        Err(_) => return Map::new(),
    };
    let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(&raw) else {
        return Map::new();
    };
    root.get("tai_khoan")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn ngay_utc_tu_unix(secs: i64) -> String {
    let iso = format_iso_utc(secs);
    iso.get(..10_usize).unwrap_or("1970-01-01").to_owned()
}

pub(crate) fn la_ngay_iso_don(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10_usize
        && b[4_usize] == b'-'
        && b[7_usize] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4_usize || i == 7_usize || c.is_ascii_digit())
}

fn tong_ngay(
    ds_ngay: &Map<String, Value>,
    tu: Option<&str>,
    den: Option<&str>,
) -> (Vec<Map<String, Value>>, Map<String, Value>) {
    let mut keys: Vec<&String> = ds_ngay.keys().collect();
    keys.sort();
    let mut hang = Vec::new();
    let mut luot = 0_i64;
    let mut token_vao = 0_i64;
    let mut token_ra = 0_i64;
    let mut loi_han_muc = 0_i64;
    let mut loi_het_phien = 0_i64;
    let mut loi_khac = 0_i64;
    for ngay in keys {
        if let Some(t) = tu
            && ngay.as_str() < t
        {
            continue;
        }
        if let Some(d) = den
            && ngay.as_str() > d
        {
            continue;
        }
        let Some(o) = ds_ngay.get(ngay).and_then(Value::as_object) else {
            continue;
        };
        let v_luot = o.get("luot").and_then(Value::as_i64).unwrap_or(0_i64);
        let v_in = o.get("token_vao").and_then(Value::as_i64).unwrap_or(0_i64);
        let v_out = o.get("token_ra").and_then(Value::as_i64).unwrap_or(0_i64);
        let v_hm = o.get("loi_han_muc").and_then(Value::as_i64).unwrap_or(0_i64);
        let v_hp = o
            .get("loi_het_phien")
            .and_then(Value::as_i64)
            .unwrap_or(0_i64);
        let v_khac = o.get("loi_khac").and_then(Value::as_i64).unwrap_or(0_i64);
        luot = luot.saturating_add(v_luot);
        token_vao = token_vao.saturating_add(v_in);
        token_ra = token_ra.saturating_add(v_out);
        loi_han_muc = loi_han_muc.saturating_add(v_hm);
        loi_het_phien = loi_het_phien.saturating_add(v_hp);
        loi_khac = loi_khac.saturating_add(v_khac);

        let mut dong = Map::new();
        dong.insert("ngay".to_owned(), Value::String(ngay.clone()));
        dong.insert("luot".to_owned(), json!(v_luot));
        dong.insert("token_vao".to_owned(), json!(v_in));
        dong.insert("token_ra".to_owned(), json!(v_out));
        dong.insert("loi_han_muc".to_owned(), json!(v_hm));
        dong.insert("loi_het_phien".to_owned(), json!(v_hp));
        dong.insert("loi_khac".to_owned(), json!(v_khac));
        hang.push(dong);
    }
    let mut tong = Map::new();
    tong.insert("luot".to_owned(), json!(luot));
    tong.insert("token_vao".to_owned(), json!(token_vao));
    tong.insert("token_ra".to_owned(), json!(token_ra));
    tong.insert("loi_han_muc".to_owned(), json!(loi_han_muc));
    tong.insert("loi_het_phien".to_owned(), json!(loi_het_phien));
    tong.insert("loi_khac".to_owned(), json!(loi_khac));
    (hang, tong)
}

pub(crate) fn thong_ke_luong_dung(
    so_luong: &Map<String, Value>,
    id: &str,
    tu_ngay: Option<&str>,
    den_ngay: Option<&str>,
) -> Option<(Vec<Value>, Value)> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 128_usize {
        return None;
    }
    let ban = so_luong.get(trimmed)?.as_object()?;
    let ds_ngay = ban.get("ngay")?.as_object()?;
    if ds_ngay.is_empty() {
        return None;
    }
    let (hang, tong) = tong_ngay(ds_ngay, tu_ngay, den_ngay);
    Some((
        hang.into_iter().map(Value::Object).collect(),
        Value::Object(tong),
    ))
}

pub(crate) fn lay_han_muc_tu_so(so_luong: &Map<String, Value>, id: &str) -> Option<Map<String, Value>> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 128_usize {
        return None;
    }
    so_luong
        .get(trimmed)
        .and_then(Value::as_object)
        .and_then(|b| b.get("han_muc"))
        .and_then(Value::as_object)
        .cloned()
}

pub(crate) fn con_het_han_muc(so_luong: &Map<String, Value>, id: &str, now: i64) -> i64 {
    let den = so_luong
        .get(id.trim())
        .and_then(Value::as_object)
        .and_then(|b| b.get("het_han_muc_den"))
        .and_then(Value::as_i64)
        .unwrap_or(0_i64);
    if den > now { den } else { 0_i64 }
}

pub(crate) fn lan_dung_cuoi_tu_so(so_luong: &Map<String, Value>, id: &str) -> i64 {
    so_luong
        .get(id.trim())
        .and_then(Value::as_object)
        .and_then(|b| b.get("thay_lan_cuoi"))
        .and_then(Value::as_i64)
        .unwrap_or(0_i64)
}

pub(crate) fn tom_tat_dung_tu_so(so_luong: &Map<String, Value>, id: &str, now: i64) -> (Value, Value) {
    let hom_nay_str = ngay_utc_tu_unix(now);
    let muc_7_str = ngay_utc_tu_unix(now.saturating_sub(6_i64 * 86_400_i64));
    let mut hom_nay = 0_i64;
    let mut bay_ngay = 0_i64;
    if let Some(ban) = so_luong.get(id.trim()).and_then(Value::as_object)
        && let Some(ds_ngay) = ban.get("ngay").and_then(Value::as_object)
    {
        let (hang, tong) = tong_ngay(ds_ngay, Some(&muc_7_str), Some(&hom_nay_str));
        bay_ngay = tong.get("luot").and_then(Value::as_i64).unwrap_or(0_i64);
        for d in hang {
            if d.get("ngay").and_then(Value::as_str) == Some(hom_nay_str.as_str()) {
                hom_nay = d.get("luot").and_then(Value::as_i64).unwrap_or(0_i64);
            }
        }
    }
    let han_muc = match lay_han_muc_tu_so(so_luong, id) {
        Some(m) if !m.is_empty() => Value::Object(m),
        _ => Value::String("khong_biet".to_owned()),
    };
    (json!({"hom_nay": hom_nay, "7_ngay": bay_ngay}), han_muc)
}

pub(crate) fn dung_thong_ke_14_ngay(so_luong: &Map<String, Value>, id: &str, now: i64) -> Value {
    let hom_nay_str = ngay_utc_tu_unix(now);
    let muc_7_str = ngay_utc_tu_unix(now.saturating_sub(6_i64 * 86_400_i64));
    let muc_14_str = ngay_utc_tu_unix(now.saturating_sub(13_i64 * 86_400_i64));
    let Some(ban) = so_luong.get(id.trim()).and_then(Value::as_object) else {
        return json!({
            "hom_nay": 0_i64,
            "7_ngay": 0_i64,
            "thanh_cong": 0_i64,
            "that_bai": 0_i64,
            "theo_ngay": [],
            "lan_dung_cuoi": 0_i64,
        });
    };
    let Some(ds_ngay) = ban.get("ngay").and_then(Value::as_object) else {
        return json!({
            "hom_nay": 0_i64,
            "7_ngay": 0_i64,
            "thanh_cong": 0_i64,
            "that_bai": 0_i64,
            "theo_ngay": [],
            "lan_dung_cuoi": 0_i64,
        });
    };
    let (hang, _) = tong_ngay(ds_ngay, Some(&muc_14_str), None);
    let bat_dau = hang.len().saturating_sub(14_usize);
    let cat = &hang[bat_dau..];
    let mut hom_nay = 0_i64;
    let mut bay_ngay = 0_i64;
    let mut thanh_cong = 0_i64;
    let mut that_bai = 0_i64;
    let mut theo_ngay = Vec::with_capacity(cat.len());
    for d in cat {
        let ngay = d.get("ngay").and_then(Value::as_str).unwrap_or("");
        let l = d.get("luot").and_then(Value::as_i64).unwrap_or(0_i64);
        let l_hm = d.get("loi_han_muc").and_then(Value::as_i64).unwrap_or(0_i64);
        let l_hp = d.get("loi_het_phien").and_then(Value::as_i64).unwrap_or(0_i64);
        let l_kh = d.get("loi_khac").and_then(Value::as_i64).unwrap_or(0_i64);
        theo_ngay.push(json!({"ngay": ngay, "so_luot": l}));
        thanh_cong = thanh_cong.saturating_add(l);
        that_bai = that_bai
            .saturating_add(l_hm)
            .saturating_add(l_hp)
            .saturating_add(l_kh);
        if ngay == hom_nay_str {
            hom_nay = l;
        }
        if ngay >= muc_7_str.as_str() {
            bay_ngay = bay_ngay.saturating_add(l);
        }
    }
    json!({
        "hom_nay": hom_nay,
        "7_ngay": bay_ngay,
        "thanh_cong": thanh_cong,
        "that_bai": that_bai,
        "theo_ngay": theo_ngay,
        "lan_dung_cuoi": lan_dung_cuoi_tu_so(so_luong, id),
    })
}

fn dot_cua(so_luong: &Map<String, Value>, id: &str) -> Vec<(String, String, Map<String, Value>)> {
    let Some(dot) = so_luong.get(id.trim()).and_then(Value::as_object)
        .and_then(|b| b.get("dot")).and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut ra: Vec<_> = dot.iter().filter_map(|(k, v)| {
        let (module, kn) = k.split_once('|')?;
        Some((module.to_owned(), kn.to_owned(), v.as_object()?.clone()))
    }).collect();
    ra.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    ra
}

fn so_cua(muc: &Map<String, Value>, k: &str) -> f64 {
    muc.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Còn hết lượt không: nguồn đã cho giờ hồi mà giờ ấy qua rồi thì thôi báo hết.
fn con_het(muc: &Map<String, Value>, bay_gio: i64) -> bool {
    muc.get("het_luc").and_then(Value::as_i64).is_some()
        && muc.get("hoi_luc").and_then(Value::as_i64).is_none_or(|g| g > bay_gio)
}

/// Số đã dùng của đợt đang chạy; đợt cũ hết rồi và đã qua giờ hồi thì đợt mới chưa dùng gì.
fn dung_dot(muc: &Map<String, Value>, bay_gio: i64) -> f64 {
    if muc.get("het_luc").and_then(Value::as_i64).is_some() && !con_het(muc, bay_gio) { 0.0 } else { so_cua(muc, "dung") }
}

fn so_hien(so: f64) -> Value {
    if so.fract() == 0.0 && so.abs() <= 9_007_199_254_740_992.0 {
        json!(so as i64)
    } else {
        json!(so)
    }
}

pub(crate) fn han_muc_theo_duong(so_luong: &Map<String, Value>, id: &str, duong: &str) -> Value {
    if duong == "codex"
        && let Some(hm) = lay_han_muc_tu_so(so_luong, id)
    {
        let mut rieng = Map::new();
        for (k, v) in hm {
            if k.starts_with("codex_") {
                rieng.insert(k, v);
            }
        }
        if !rieng.is_empty() {
            return Value::Object(rieng);
        }
    }
    let hop = |module: &str| {
        module == duong
            || module.starts_with(&format!("{duong}-"))
            || module.starts_with(&format!("{duong}_"))
            || (duong == "web" && module.contains("web"))
            || (duong == "codex" && module.contains("codex"))
    };
    // Trang hiện dòng này như hạn mức hỏi đáp: hết lượt ảnh hay video không được thành hết cả tài khoản.
    let ds: Vec<_> = dot_cua(so_luong, id).into_iter().filter(|(module, kn, _)| kn == "chat" && hop(module)).collect();
    if ds.is_empty() {
        return Value::String("khong_biet".to_owned());
    }
    let bay_gio = unix_now_secs();
    let (mut dung, mut tran, mut co_tran, mut luot, mut hoi_luc, mut het) = (0.0, 0.0, true, 0_u64, None::<i64>, false);
    for (_, _, muc) in &ds {
        luot = luot.saturating_add(muc.get("luot").and_then(Value::as_u64).unwrap_or(0));
        if con_het(muc, bay_gio) {
            het = true;
            hoi_luc = hoi_luc.max(muc.get("hoi_luc").and_then(Value::as_i64));
        }
        dung += dung_dot(muc, bay_gio);
        match muc.get("tran").and_then(Value::as_f64) {
            Some(t) => tran += t,
            None => co_tran = false,
        }
    }
    let pct = if het {
        json!(100)
    } else if co_tran && tran > 0.0 {
        so_hien((dung / tran * 100.0).min(100.0))
    } else {
        Value::Null
    };
    json!({
        "goi": duong, "da_dung_pct": pct,
        "hoi_luc": hoi_luc.map_or(Value::Null, |g| json!(g)),
        "het": het, "luot": luot, "token": so_hien(dung), "luc_do": lan_dung_cuoi_tu_so(so_luong, id),
        "uoc_luong": true
    })
}

pub(crate) fn chuan_hoa_goi(bac_goi: &str) -> &'static str {
    let lower = bac_goi.trim().to_lowercase();
    match lower.as_str() {
        "plus" => "plus",
        "free" => "free",
        _ => "khong_biet",
    }
}

pub(crate) fn han_muc_chi_tiet_tu_so(so_luong: &Map<String, Value>, id: &str) -> Value {
    if let Some(hm) = lay_han_muc_tu_so(so_luong, id)
        && !hm.is_empty()
    {
        let luc_doc = hm.get("luc_doc").and_then(Value::as_i64).unwrap_or(0_i64);
        return json!({"nguon": "tieu_de", "cap_nhat_luc": luc_doc, "muc": [], "hoi_duoc": false, "lien_ket": null});
    }
    let ds = dot_cua(so_luong, id);
    if ds.is_empty() {
        return json!({"nguon": "khong_biet", "cap_nhat_luc": 0_i64, "muc": [], "hoi_duoc": false, "lien_ket": null});
    }
    let luc_do = lan_dung_cuoi_tu_so(so_luong, id);
    let bay_gio = unix_now_secs();
    let muc: Vec<Value> = ds.into_iter().map(|(module, kn, muc)| {
        let het = con_het(&muc, bay_gio);
        let dung = dung_dot(&muc, bay_gio);
        let tran = muc.get("tran").and_then(Value::as_f64);
        let nhan = match kn.as_str() {
            "chat" => "Chat ước lượng",
            "anh" | "anh_sua" => "Ảnh ước lượng",
            "video" => "Video ước lượng",
            _ => "Ước lượng",
        };
        json!({
            "ten": module.clone(), "module": module, "kha_nang": kn, "nhan": nhan,
            "con_lai": if het { json!(0) } else { tran.map_or(Value::Null, |t| so_hien((t - dung).max(0.0))) },
            "tong": tran.map_or(Value::Null, so_hien),
            "da_dung_pct": match tran {
                _ if het => json!(100),
                Some(t) if t > 0.0 => so_hien((dung / t * 100.0).min(100.0)),
                _ => Value::Null,
            },
            "reset_luc": if het { muc.get("hoi_luc").cloned().unwrap_or(Value::Null) } else { Value::Null },
            "luc_do": luc_do,
            "don_vi": muc.get("don_vi").cloned().unwrap_or(Value::Null),
            "da_dung": so_hien(dung),
            "luot": muc.get("luot").cloned().unwrap_or(json!(0))
        })
    }).collect();
    json!({"nguon": "uoc_luong", "cap_nhat_luc": luc_do, "muc": muc, "hoi_duoc": false, "lien_ket": null})
}

pub(crate) fn gan_muc_da_do(
    han_muc: &mut Value,
    mut muc: Vec<Value>,
    duong: &str,
    ten_duong: &str,
    now: i64,
) {
    muc.retain(Value::is_object);
    if muc.is_empty() {
        return;
    }
    let mut moi_nhat = 0_i64;
    for m in &mut muc {
        m["duong"] = json!(duong);
        m["ten_duong"] = json!(ten_duong);
        moi_nhat = moi_nhat.max(m["luc_do"].as_i64().unwrap_or(0_i64));
        if m["reset_luc"].as_i64().is_some_and(|luc| luc > 0_i64 && luc <= now) {
            m["cu"] = Value::Bool(true);
        }
    }
    // Tài khoản có hai cửa thì mỗi cửa góp phần của mình; số tự đếm trong sổ thì nhường số nhà cung cấp báo.
    if han_muc["nguon"] == "nha_cung_cap"
        && let Some(cu) = han_muc["muc"].as_array()
    {
        moi_nhat = moi_nhat.max(han_muc["cap_nhat_luc"].as_i64().unwrap_or(0_i64));
        muc.splice(0..0, cu.iter().cloned());
    }
    han_muc["nguon"] = json!("nha_cung_cap");
    han_muc["cap_nhat_luc"] = json!(moi_nhat);
    han_muc["muc"] = Value::Array(muc);
}

/// Chỉ đọc khai báo của module, không chuyển số đo giữa các đường.
pub(crate) fn han_muc_dung_chung(khai: Option<&Value>, goi: &str) -> Value {
    let Some(ds) = khai.and_then(Value::as_array) else {
        return json!([]);
    };
    let goi = goi.trim().to_ascii_lowercase();
    let tra_phi = match goi.as_str() {
        "" | BAC_GOI_KHONG_BIET => None,
        "free" => Some(false),
        _ => Some(true),
    };
    let mut ra = Vec::new();
    for muc in ds {
        let Some(m) = muc.as_object() else {
            continue;
        };
        let voi = str_cua(m, "voi");
        let khi = str_cua(m, "khi");
        let ghi_chu = str_cua(m, "ghi_chu").trim();
        let nguon = str_cua(m, "nguon");
        if !id_hop_le(voi) || ghi_chu.is_empty() {
            continue;
        }
        let Ok(url) = reqwest::Url::parse(nguon) else {
            continue;
        };
        if url.scheme() != "https" || url.host_str().is_none()
            || !url.username().is_empty() || url.password().is_some()
        {
            continue;
        }
        let ap_dung = match khi {
            "luon" => Some(true),
            "goi_tra_phi" => match m.get("goi_ap_dung") {
                None => tra_phi,
                Some(Value::Array(ds_goi)) => tra_phi.map(|tra_phi| {
                    tra_phi && ds_goi.iter().any(|g| {
                        g.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case(&goi))
                    })
                }),
                Some(_) => continue,
            },
            _ => continue,
        };
        ra.push(json!({
            "voi": voi,
            "khi": khi,
            "ghi_chu": ghi_chu,
            "nguon": nguon,
            "ap_dung": ap_dung,
        }));
    }
    Value::Array(ra)
}

pub(crate) fn ban_cong_khai(
    bang: &BangPhanLoaiAi,
    loai_manifest: &BTreeMap<String, String>,
    so_luong: &Map<String, Value>,
    ban_ghi: &Map<String, Value>,
    ket_qua: Option<&Map<String, Value>>,
    hien_email: bool,
    now: i64,
) -> Map<String, Value> {
    let id = str_cua(ban_ghi, "id");
    let email = str_cua(ban_ghi, "email");
    let nhan_esc = escape_html(str_cua(ban_ghi, "nhan"));
    let (dung, han_muc) = tom_tat_dung_tu_so(so_luong, id, now);
    let bac_raw = str_cua(ban_ghi, "bac_goi");
    let bac_goi = if bac_raw.is_empty() {
        BAC_GOI_KHONG_BIET
    } else {
        bac_raw
    };
    let cap_nhat = ban_ghi.get("cap_nhat").and_then(Value::as_i64).unwrap_or(0_i64);
    let mut ra = Map::new();

    if str_cua(ban_ghi, "loai") == "nhap" {
        let nguon = str_cua(ban_ghi, "nguon");
        let email_che = if email.is_empty() {
            Value::Null
        } else {
            Value::String(che_email(email))
        };
        ra.insert("id".to_owned(), json!(id));
        ra.insert("loai".to_owned(), json!("nhap"));
        ra.insert("nguon".to_owned(), json!(nguon));
        ra.insert("nhom".to_owned(), json!(nguon));
        ra.insert("bac_goi".to_owned(), json!(bac_goi));
        ra.insert("loai_tai_khoan".to_owned(), json!(""));
        ra.insert("dich_dung".to_owned(), json!(""));
        ra.insert("dung_cho".to_owned(), json!([]));
        ra.insert("cach_dang_nhap".to_owned(), json!(""));
        ra.insert(bang.truong_ho_so().to_owned(), json!(""));
        ra.insert("trang_thai_duong".to_owned(), json!({}));
        ra.insert("module_id".to_owned(), json!(""));
        ra.insert("email_che".to_owned(), email_che);
        ra.insert("nhan".to_owned(), json!(nhan_esc));
        ra.insert("co_bi_mat".to_owned(), json!(!str_cua(ban_ghi, "bi_mat").is_empty()));
        ra.insert("trang_thai".to_owned(), json!(str_cua(ban_ghi, "trang_thai")));
        ra.insert("bi_cam".to_owned(), json!(bi_cam(ban_ghi)));
        ra.insert("cap_nhat".to_owned(), json!(cap_nhat));
        ra.insert("dung".to_owned(), dung);
        ra.insert("han_muc".to_owned(), han_muc);
        ra.insert("dang_nhap".to_owned(), dang_nhap_cong_khai(ket_qua));
        ra.insert(
            "loai_hien_thi".to_owned(),
            json!(loai_hien_thi(bang, loai_manifest, ban_ghi)),
        );
    } else {
        let nhom_hl = bang.nhom_hieu_luc(str_cua(ban_ghi, "nhom"));
        let dnh_id = lay_tai_khoan_dnh_id(bang, ban_ghi);
        let kieu_raw = str_cua(ban_ghi, "kieu_bi_mat");
        let kieu_bi_mat = if kieu_raw.is_empty() {
            "mat_khau"
        } else {
            kieu_raw
        };
        let co_bi_mat =
            !str_cua(ban_ghi, "bi_mat").is_empty() || !str_cua(ban_ghi, "mat_khau").is_empty();
        let tt_duong = lay_trang_thai_duong(bang, ban_ghi, now);

        ra.insert("id".to_owned(), json!(id));
        ra.insert("email_che".to_owned(), json!(che_email(email)));
        ra.insert("nhan".to_owned(), json!(nhan_esc));
        ra.insert("module_id".to_owned(), json!(str_cua(ban_ghi, "module_id")));
        ra.insert("nhom".to_owned(), json!(nhom_hl));
        ra.insert("bac_goi".to_owned(), json!(bac_goi));
        ra.insert(
            "loai_tai_khoan".to_owned(),
            json!(str_cua(ban_ghi, "loai_tai_khoan")),
        );
        ra.insert("dich_dung".to_owned(), json!(str_cua(ban_ghi, "dich_dung")));
        ra.insert(
            "dang_nhap_bang".to_owned(),
            json!(str_cua(ban_ghi, "dang_nhap_bang")),
        );
        ra.insert(bang.truong_tai_khoan_dnh().to_owned(), json!(dnh_id));
        for bd in &bang.tai_khoan_dnh.bi_danh_cu {
            ra.insert(bd.clone(), json!(dnh_id));
        }
        ra.insert(
            "cach_dang_nhap".to_owned(),
            json!(cach_dang_nhap_cua(bang, ban_ghi)),
        );
        ra.insert(bang.truong_ho_so().to_owned(), json!(ho_so_cua(bang, ban_ghi)));
        ra.insert(
            "dia_chi_che".to_owned(),
            json!(che_dia_chi(str_cua(ban_ghi, "dia_chi"))),
        );
        ra.insert("kieu_bi_mat".to_owned(), json!(kieu_bi_mat));
        ra.insert("co_bi_mat".to_owned(), json!(co_bi_mat));
        ra.insert("dung_cho".to_owned(), json!(dung_cho_hieu_luc(ban_ghi)));
        ra.insert("trang_thai_duong".to_owned(), Value::Object(tt_duong));
        ra.insert(
            "co_mat_khau".to_owned(),
            json!(!str_cua(ban_ghi, "mat_khau").is_empty()),
        );
        ra.insert(
            "co_totp".to_owned(),
            json!(!str_cua(ban_ghi, "totp_secret").is_empty()),
        );
        ra.insert("trang_thai".to_owned(), json!(str_cua(ban_ghi, "trang_thai")));
        ra.insert("bi_cam".to_owned(), json!(bi_cam(ban_ghi)));
        ra.insert("cap_nhat".to_owned(), json!(cap_nhat));
        ra.insert("dung".to_owned(), dung);
        ra.insert("han_muc".to_owned(), han_muc);
        ra.insert("dang_nhap".to_owned(), dang_nhap_cong_khai(ket_qua));
        ra.insert(
            "loai_hien_thi".to_owned(),
            json!(loai_hien_thi(bang, loai_manifest, ban_ghi)),
        );
    }

    if hien_email && !email.is_empty() {
        ra.insert("email".to_owned(), json!(escape_html(email)));
    }
    ra
}

pub(crate) fn duong_cong_khai(
    bang: &BangPhanLoaiAi,
    ban_ghi: &Map<String, Value>,
    now: i64,
) -> Vec<Value> {
    let tt = lay_trang_thai_duong(bang, ban_ghi, now);
    let mut thu_tu: Vec<&str> = THU_TU_DUONG_UU_TIEN
        .iter()
        .copied()
        .filter(|d| tt.contains_key(*d))
        .collect();
    for k in tt.keys() {
        if !thu_tu.contains(&k.as_str()) {
            thu_tu.push(k.as_str());
        }
    }
    thu_tu
        .into_iter()
        .map(|d| {
            let muc = tt.get(d).and_then(Value::as_object);
            let ts = muc
                .and_then(|o| o.get("trang_thai"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let moc = muc
                .and_then(|o| o.get("moc_hoi_lai"))
                .and_then(Value::as_i64)
                .unwrap_or(0_i64);
            json!({"dich": d, "trang_thai": ts, "moc_hoi_lai": moc})
        })
        .collect()
}

pub(crate) fn nhom_duong_cua_ban(
    bang: &BangPhanLoaiAi,
    ck: &Map<String, Value>,
) -> (String, String) {
    let nhom = bang.nhom_hieu_luc(str_cua(ck, "nhom")).to_owned();
    let mut duong = str_cua(ck, "dich_dung").to_owned();
    if duong.is_empty()
        && let Some(first) = ck
            .get("dung_cho")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
    {
        duong = first.to_owned();
    }
    (nhom, duong)
}

fn co_provider(ban_ghi: &Map<String, Value>) -> bool {
    !str_cua(ban_ghi, "nhom").is_empty() || !str_cua(ban_ghi, "module_id").is_empty()
}

fn khop_provider(
    bang: &BangPhanLoaiAi,
    ban_ghi: &Map<String, Value>,
    nhom: &str,
    module_id: &str,
) -> bool {
    if !nhom.is_empty()
        && bang.nhom_hieu_luc(str_cua(ban_ghi, "nhom")) == bang.nhom_hieu_luc(nhom)
    {
        return true;
    }
    !module_id.is_empty() && str_cua(ban_ghi, "module_id") == module_id
}

fn cung_email(du_lieu: &Map<String, Value>, email_chuan: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in du_lieu {
        let Some(b) = v.as_object() else {
            continue;
        };
        if str_cua(b, "loai") != "nhap" && !email_chuan.is_empty() && str_cua(b, "email") == email_chuan
        {
            out.push(k.clone());
        }
    }
    out
}

fn chon_ban_ghi_theo_phan_vung(
    bang: &BangPhanLoaiAi,
    du_lieu: &Map<String, Value>,
    email_chuan: &str,
    nhom: &str,
    module_id: &str,
) -> Result<(String, String), LoiApi> {
    let cung = cung_email(du_lieu, email_chuan);
    let pv = if !nhom.is_empty() {
        bang.nhom_hieu_luc(nhom)
    } else {
        module_id
    };
    if !pv.is_empty() {
        // Tìm theo nhà cung cấp trước khi cấp ID, kể cả bản ghi chưa phân vùng.
        for k in &cung {
            if let Some(b) = du_lieu.get(k).and_then(Value::as_object)
                && khop_provider(bang, b, nhom, module_id)
            {
                return Ok((k.clone(), phan_vung_cua(b).to_owned()));
            }
        }
        for k in &cung {
            if let Some(b) = du_lieu.get(k).and_then(Value::as_object)
                && !co_provider(b)
                && phan_vung_cua(b).is_empty()
            {
                return Ok((k.clone(), String::new()));
            }
        }
        let id_cu = ma_tai_khoan(email_chuan, "");
        if !du_lieu.contains_key(&id_cu) {
            return Ok((id_cu, String::new()));
        }
        let id_pv = ma_tai_khoan(email_chuan, pv);
        if !du_lieu.contains_key(&id_pv) {
            return Ok((id_pv, pv.to_owned()));
        }
        // ID phân vùng đang thuộc bản ghi không khớp nhà cung cấp:
        // không cấp phân vùng phụ, báo xung đột thay vì ghi đè.
        return Err(loi_invalid_value());
    }
    if cung.len() > 1_usize {
        return Err(loi_invalid_value());
    }
    if let Some(first) = cung.first() {
        let pv_cu = du_lieu
            .get(first)
            .and_then(Value::as_object)
            .map_or("", phan_vung_cua)
            .to_owned();
        return Ok((first.clone(), pv_cu));
    }
    Ok((ma_tai_khoan(email_chuan, ""), String::new()))
}

/// Đổi ID thì chuyển cả tham chiếu đăng nhập hộ và hồ sơ sang ID mới.
fn cap_nhat_tham_chieu_dnh(
    bang: &BangPhanLoaiAi,
    du_lieu: &mut Map<String, Value>,
    id_cu: &str,
    id_moi: &str,
) {
    let mut truong: Vec<String> = vec![
        bang.truong_tai_khoan_dnh().to_owned(),
        bang.truong_ho_so().to_owned(),
    ];
    truong.extend(bang.tai_khoan_dnh.bi_danh_cu.iter().cloned());
    for val in du_lieu.values_mut() {
        let Some(bg) = val.as_object_mut() else { continue };
        for t in &truong {
            if bg.get(t).and_then(Value::as_str) == Some(id_cu) {
                bg.insert(t.clone(), Value::String(id_moi.to_owned()));
            }
        }
    }
}

fn xung_dot_phan_vung(
    bang: &BangPhanLoaiAi,
    du_lieu: &Map<String, Value>,
    email_chuan: &str,
    nhom: &str,
    module_id: &str,
    tru_id: &str,
) -> bool {
    if email_chuan.is_empty() || (nhom.is_empty() && module_id.is_empty()) {
        return false;
    }
    for k in cung_email(du_lieu, email_chuan) {
        if k != tru_id
            && let Some(b) = du_lieu.get(&k).and_then(Value::as_object)
            && khop_provider(bang, b, nhom, module_id)
        {
            return true;
        }
    }
    false
}

/// Tham số đã chuẩn hoá để lưu hoặc cập nhật một tài khoản đã lưu.
#[derive(Default)]
pub(crate) struct LuuThamSo {
    pub(crate) id: Option<String>,
    pub(crate) email: Option<String>,
    pub(crate) mat_khau: Option<String>,
    pub(crate) totp_secret: Option<String>,
    pub(crate) nhan: Option<String>,
    pub(crate) trang_thai: Option<String>,
    pub(crate) module_id: Option<String>,
    pub(crate) nhom: Option<String>,
    pub(crate) bac_goi: Option<String>,
    pub(crate) loai_tai_khoan: Option<String>,
    pub(crate) dich_dung: Option<String>,
    pub(crate) dang_nhap_bang: Option<String>,
    pub(crate) tai_khoan_dnh_id: Option<String>,
    pub(crate) dung_cho: Option<Vec<Value>>,
    pub(crate) dia_chi: Option<String>,
    pub(crate) bi_mat: Option<String>,
    pub(crate) kieu_bi_mat: Option<String>,
    pub(crate) cach_dang_nhap: Option<String>,
    pub(crate) ho_so: Option<String>,
}

/// Thực hiện lưu/cập nhật vào `du_lieu` (trong bộ nhớ). Trả `(ban_ghi_moi, id, thong_tin_doi)`.
pub(crate) fn ap_dung_luu(
    bang: &BangPhanLoaiAi,
    du_lieu: &mut Map<String, Value>,
    p: LuuThamSo,
    now: i64,
) -> Result<(Map<String, Value>, String, bool), LoiApi> {
    let totp = kiem_totp_secret(p.totp_secret.as_deref())?;
    let mut nhan_sach = kiem_nhan(p.nhan.as_deref())?;
    let mut kieu_moi = match p.kieu_bi_mat.as_deref() {
        Some(k) => kiem_kieu_bi_mat(k)?,
        None => String::new(),
    };

    let (id_opt, mut phan_vung_moi, email_chuan, cu_opt) = if let Some(ref req_id) = p.id {
        let Some((k_cu, cu_ref)) = tim_id_trong_map(du_lieu, req_id) else {
            return Err(loi_khong_tim_thay());
        };
        let cu_cloned = cu_ref.clone();
        let k_cloned = k_cu.clone();
        if kieu_moi.is_empty() {
            let k_old = str_cua(&cu_cloned, "kieu_bi_mat");
            kieu_moi = if k_old.is_empty() {
                "mat_khau".to_owned()
            } else {
                k_old.to_owned()
            };
        }
        let email_cu = str_cua(&cu_cloned, "email");
        let email_chuan = match p.email.as_deref() {
            None => email_cu.to_owned(),
            Some(e) if e == che_email(email_cu) => email_cu.to_owned(),
            Some(e) if e.trim().is_empty() && email_cu.is_empty() => String::new(),
            Some(e) => {
                let ec = chuan_hoa_email(e)?;
                if ec != email_cu {
                    return Err(loi_invalid_value());
                }
                ec
            }
        };
        let pv = phan_vung_cua(&cu_cloned).to_owned();
        (Some(k_cloned), pv, email_chuan, Some(cu_cloned))
    } else {
        let mid_tim = match p.module_id.as_deref() {
            Some(m) => kiem_chuoi_gioi_han(m, DOI_DAI_MODULE_ID)?,
            None => String::new(),
        };
        let nhom_tim = match p.nhom.as_deref() {
            Some(n) => kiem_chuoi_gioi_han(n, DOI_DAI_NHOM)?,
            None => String::new(),
        };
        let email_tho = p.email.as_deref().map(str::trim).unwrap_or("");
        let (id_opt, pv, email_chuan) = if !email_tho.is_empty() {
            let ec = chuan_hoa_email(email_tho)?;
            let (id_chon, pv_chon) =
                chon_ban_ghi_theo_phan_vung(bang, du_lieu, &ec, &nhom_tim, &mid_tim)?;
            (Some(id_chon), pv_chon, ec)
        } else if matches!(kieu_moi.as_str(), "khoa_api" | "token" | "cookie") {
            (None, String::new(), String::new())
        } else {
            return Err(loi_invalid_email());
        };
        let cu_cloned = id_opt
            .as_deref()
            .and_then(|k| du_lieu.get(k))
            .and_then(Value::as_object)
            .cloned();
        if kieu_moi.is_empty() {
            let k_old = cu_cloned.as_ref().map_or("", |c| str_cua(c, "kieu_bi_mat"));
            kieu_moi = if k_old.is_empty() {
                "mat_khau".to_owned()
            } else {
                k_old.to_owned()
            };
        }
        (id_opt, pv, email_chuan, cu_cloned)
    };

    let cu = cu_opt.as_ref();

    let mut cach_moi = cu.map_or(String::new(), |c| str_cua(c, "cach_dang_nhap").to_owned());
    if let Some(c_in) = p.cach_dang_nhap.as_deref() {
        cach_moi = kiem_cach_dang_nhap(bang, c_in)?;
    }
    let mut ho_so_moi = cu.map_or(String::new(), |c| ho_so_cua(bang, c).to_owned());
    if let Some(h_in) = p.ho_so.as_deref() {
        ho_so_moi = kiem_chuoi_gioi_han(h_in, DOI_DAI_MODULE_ID)?;
    }
    if !bang.cach_dang_nhap.ho_so.is_empty()
        && cach_moi == bang.cach_dang_nhap.ho_so
        && ho_so_moi.is_empty()
    {
        return Err(loi_invalid_value());
    }

    let bi_mat_moi = if let Some(bm) = p.bi_mat.as_deref() {
        kiem_bi_mat(bm)?
    } else if let Some(mk) = p.mat_khau.as_deref() {
        kieu_moi = "mat_khau".to_owned();
        kiem_mat_khau(mk)?
    } else if let Some(c) = cu {
        let cu_bm = str_cua(c, "bi_mat");
        if cu_bm.is_empty() {
            str_cua(c, "mat_khau").to_owned()
        } else {
            cu_bm.to_owned()
        }
    } else if (!bang.cach_dang_nhap.ho_so.is_empty() && cach_moi == bang.cach_dang_nhap.ho_so)
        || p.module_id.as_deref().is_some_and(|m| super::may_dang_nhap::module_khong_can_mat_khau(m.trim()))
    {
        String::new()
    } else {
        return Err(loi_invalid_value());
    };

    if kieu_moi == "mat_khau" && email_chuan.is_empty() {
        return Err(loi_invalid_value());
    }
    let mat_khau_moi = if kieu_moi == "mat_khau" {
        bi_mat_moi.clone()
    } else {
        String::new()
    };

    let id_nguon = id_opt.unwrap_or_else(|| ma_bi_mat(&kieu_moi, &bi_mat_moi));
    let cu_hieu_luc = cu.or_else(|| du_lieu.get(&id_nguon).and_then(Value::as_object));
    if p.nhan.is_none() {
        nhan_sach = cu_hieu_luc.map_or(String::new(), |c| str_cua(c, "nhan").to_owned());
    }

    let totp_cuoi = if p.totp_secret.is_none() {
        cu_hieu_luc.map_or(String::new(), |c| str_cua(c, "totp_secret").to_owned())
    } else {
        totp.unwrap_or_default()
    };

    let mut tt_moi = cu_hieu_luc.map_or(String::new(), |c| str_cua(c, "trang_thai").to_owned());
    if let Some(tt_in) = p.trang_thai.as_deref() {
        tt_moi = kiem_trang_thai(tt_in)?;
    }

    let mut module_moi = cu_hieu_luc.map_or(String::new(), |c| str_cua(c, "module_id").to_owned());
    if let Some(m_in) = p.module_id.as_deref() {
        module_moi = kiem_chuoi_gioi_han(m_in, DOI_DAI_MODULE_ID)?;
    }
    let mut nhom_moi = cu_hieu_luc.map_or(String::new(), |c| str_cua(c, "nhom").to_owned());
    if let Some(n_in) = p.nhom.as_deref() {
        nhom_moi = kiem_chuoi_gioi_han(n_in, DOI_DAI_NHOM)?;
    }
    let nhom_hl = bang.nhom_hieu_luc(&nhom_moi);
    if xung_dot_phan_vung(bang, du_lieu, &email_chuan, nhom_hl, &module_moi, &id_nguon) {
        return Err(loi_invalid_value());
    }
    let mut id_final = id_nguon.clone();
    if let Some(c) = cu_hieu_luc {
        let kieu_cu = match str_cua(c, "kieu_bi_mat") {
            "" => "mat_khau",
            k => k,
        };
        let bm_cu = match str_cua(c, "bi_mat") {
            "" => str_cua(c, "mat_khau"),
            s => s,
        };
        // Nguồn tạo ID xét theo công thức, không theo kiểu bí mật:
        // tài khoản khoá API có email vẫn có ID email đã phân vùng.
        let pv_cu = phan_vung_cua(c);
        let id_email = !email_chuan.is_empty()
            && id_nguon == ma_tai_khoan(&email_chuan, pv_cu);
        if id_nguon == ma_bi_mat(kieu_cu, bm_cu) && !id_email {
            // Chỉ ID suy từ bí mật mới đổi theo bí mật mới.
            id_final = ma_bi_mat(&kieu_moi, &bi_mat_moi);
        } else {
            // Chỉ đổi ID phân vùng khi nhà cung cấp hiệu lực thật sự
            // thay đổi, bất kể kiểu bí mật. Nhà cũ tính từ nhóm hiệu
            // lực (rỗng thì module) của bản ghi cũ, không lấy phân
            // vùng lịch sử làm nhà cũ: sửa nhãn cho bản ghi đã chuyển
            // nhóm bằng mã cũ thì giữ nguyên cặp ID/phân vùng.
            let nhom_cu_hl = bang.nhom_hieu_luc(str_cua(c, "nhom"));
            let nha_cu = if nhom_cu_hl.is_empty() {
                str_cua(c, "module_id")
            } else {
                nhom_cu_hl
            };
            let nha_moi = if nhom_hl.is_empty() {
                module_moi.as_str()
            } else {
                nhom_hl
            };
            if id_email
                && !pv_cu.is_empty()
                && !nha_moi.is_empty()
                && nha_moi != nha_cu
            {
                phan_vung_moi = nha_moi.to_owned();
                id_final = ma_tai_khoan(&email_chuan, &phan_vung_moi);
            }
        }
    }
    let id_cu_can_xoa = if id_final != id_nguon {
        if du_lieu.contains_key(&id_final) {
            return Err(loi_invalid_value());
        }
        Some(id_nguon)
    } else {
        None
    };
    let mut bac_goi_moi = cu_hieu_luc.map_or(String::new(), |c| str_cua(c, "bac_goi").to_owned());
    if let Some(b_in) = p.bac_goi.as_deref() {
        bac_goi_moi = kiem_chuoi_gioi_han(b_in, DOI_DAI_BAC_GOI)?;
    }

    let mut p = p;
    // Thêm lại theo email thì tích luỹ đích; sửa theo ID thì thay danh sách.
    if p.id.is_none()
        && !email_chuan.is_empty()
        && let Some(c) = cu_hieu_luc
        && let Some(ds) = p.dung_cho.as_mut()
    {
        let mut gop: Vec<Value> = dung_cho_hieu_luc(c).into_iter().map(Value::String).collect();
        for dich in ds.drain(..) {
            if !gop.contains(&dich) {
                gop.push(dich);
            }
        }
        *ds = gop;
    }

    let mut loai_moi =
        cu_hieu_luc.map_or(String::new(), |c| str_cua(c, "loai_tai_khoan").to_owned());
    if let Some(l_in) = p.loai_tai_khoan.as_deref() {
        loai_moi = kiem_loai_tai_khoan(bang, l_in, nhom_hl)?;
    } else if !loai_moi.is_empty() && !bang.loai_cho_nhom(nhom_hl).iter().any(|x| x == &loai_moi)
    {
        loai_moi.clear();
    }

    let mut dich_dung_moi = cu_hieu_luc.map_or(String::new(), |c| str_cua(c, "dich_dung").to_owned());
    if let Some(d_in) = p.dich_dung.as_deref() {
        dich_dung_moi = kiem_dich_dung(bang, d_in, nhom_hl, &loai_moi)?;
    } else if !dich_dung_moi.is_empty()
        && !bang
            .dich_cho_nhom_loai(nhom_hl, &loai_moi)
            .iter()
            .any(|x| x == &dich_dung_moi)
    {
        dich_dung_moi.clear();
    }

    let mut dnb_moi = cu_hieu_luc.map_or(String::new(), |c| str_cua(c, "dang_nhap_bang").to_owned());
    if let Some(dnb_in) = p.dang_nhap_bang.as_deref() {
        dnb_moi = kiem_dang_nhap_bang(bang, dnb_in)?;
    }
    let mut tk_dnh_moi =
        cu_hieu_luc.map_or(String::new(), |c| lay_tai_khoan_dnh_id(bang, c).to_owned());
    if let Some(dnh_in) = p.tai_khoan_dnh_id.as_deref() {
        tk_dnh_moi = kiem_chuoi_gioi_han(dnh_in, DOI_DAI_MODULE_ID)?;
    }
    // Tự tham chiếu tới id cũ thì đi theo id mới.
    if let Some(id_cu) = &id_cu_can_xoa
        && tk_dnh_moi == *id_cu
    {
        tk_dnh_moi = id_final.clone();
    }
    if !bang.dang_nhap_bang.qua_tai_khoan_luu.is_empty()
        && dnb_moi == bang.dang_nhap_bang.qua_tai_khoan_luu
        && tk_dnh_moi.is_empty()
    {
        return Err(loi_invalid_value());
    }

    let mut dung_cho_moi = if let Some(dc_in) = p.dung_cho.as_deref() {
        kiem_dung_cho(bang, dc_in, nhom_hl, &loai_moi)?
    } else {
        cu_hieu_luc.map_or_else(Vec::new, dung_cho_hieu_luc)
    };
    if !dich_dung_moi.is_empty() && !dung_cho_moi.iter().any(|x| x == &dich_dung_moi) {
        dung_cho_moi.push(dich_dung_moi.clone());
    }
    // Tra danh sách đích hợp lệ theo nhóm hiệu lực để khớp với loai_moi và dich_dung_moi.
    let cho_phep_dc: BTreeSet<&str> = bang
        .dich_cho_nhom_loai(nhom_hl, &loai_moi)
        .iter()
        .map(String::as_str)
        .collect();
    dung_cho_moi.retain(|d| cho_phep_dc.contains(d.as_str()));

    let mut tt_duong_moi = Map::new();
    if let Some(c) = cu_hieu_luc
        && let Some(tt_cu) = c.get("trang_thai_duong").and_then(Value::as_object)
    {
        for (d, muc_v) in tt_cu {
            if let Some(muc) = muc_v.as_object()
                && let Some(ts) = muc.get("trang_thai").and_then(Value::as_str)
                && TRANG_THAI_DUONG_HOP_LE.contains(&ts)
            {
                let moc = muc
                    .get("moc_hoi_lai")
                    .and_then(Value::as_i64)
                    .filter(|m| *m >= 0_i64)
                    .unwrap_or(0_i64);
                tt_duong_moi.insert(d.clone(), json!({"trang_thai": ts, "moc_hoi_lai": moc}));
            }
        }
    }
    let mut dich_ban_ghi: Vec<String> = bang.dich_cho_nhom_loai(nhom_hl, &loai_moi).to_vec();
    for d in &dung_cho_moi {
        if !dich_ban_ghi.iter().any(|x| x == d) {
            dich_ban_ghi.push(d.clone());
        }
    }
    let dich_set: BTreeSet<&str> = dich_ban_ghi.iter().map(String::as_str).collect();
    for d in &dich_ban_ghi {
        if !tt_duong_moi.contains_key(d) {
            let mac_dinh = if d == &dich_dung_moi {
                "san_sang"
            } else {
                "chua_lien_ket"
            };
            tt_duong_moi.insert(d.clone(), json!({"trang_thai": mac_dinh, "moc_hoi_lai": 0_i64}));
        }
    }
    tt_duong_moi.retain(|k, _| dich_set.contains(k.as_str()));

    let mut dia_chi_moi = cu_hieu_luc.map_or(String::new(), |c| str_cua(c, "dia_chi").to_owned());
    if let Some(dc_in) = p.dia_chi.as_deref() {
        dia_chi_moi = kiem_dia_chi(dc_in, &loai_moi)?;
    }

    let thong_tin_doi = match cu_hieu_luc {
        None => true,
        Some(c) => {
            let bm_cu = {
                let s = str_cua(c, "bi_mat");
                if s.is_empty() {
                    str_cua(c, "mat_khau")
                } else {
                    s
                }
            };
            bm_cu != bi_mat_moi || str_cua(c, "totp_secret") != totp_cuoi
        }
    };

    let mut ban_ghi = Map::new();
    ban_ghi.insert("id".to_owned(), json!(id_final));
    ban_ghi.insert("email".to_owned(), json!(email_chuan));
    ban_ghi.insert("phan_vung".to_owned(), json!(phan_vung_moi));
    ban_ghi.insert("nhan".to_owned(), json!(nhan_sach));
    ban_ghi.insert("mat_khau".to_owned(), json!(mat_khau_moi));
    ban_ghi.insert("bi_mat".to_owned(), json!(bi_mat_moi));
    ban_ghi.insert("kieu_bi_mat".to_owned(), json!(kieu_moi));
    ban_ghi.insert("dia_chi".to_owned(), json!(dia_chi_moi));
    ban_ghi.insert("totp_secret".to_owned(), json!(totp_cuoi));
    // Sửa hay lưu đè tài khoản đã bị nhà cung cấp khoá không mở khoá nó.
    if let Some(luc) = cu_hieu_luc.filter(|c| bi_cam(c) && str_cua(c, "module_id") == module_moi).and_then(|c| c.get(BI_CAM_LUC)) {
        TRANG_THAI_TAM_DUNG.clone_into(&mut tt_moi);
        ban_ghi.insert(BI_CAM_LUC.to_owned(), luc.clone());
    }
    ban_ghi.insert("trang_thai".to_owned(), json!(tt_moi));
    ban_ghi.insert("module_id".to_owned(), json!(module_moi));
    ban_ghi.insert("nhom".to_owned(), json!(nhom_moi));
    ban_ghi.insert("bac_goi".to_owned(), json!(bac_goi_moi));
    ban_ghi.insert("loai_tai_khoan".to_owned(), json!(loai_moi));
    ban_ghi.insert("dich_dung".to_owned(), json!(dich_dung_moi));
    ban_ghi.insert("dang_nhap_bang".to_owned(), json!(dnb_moi));
    ban_ghi.insert(bang.truong_tai_khoan_dnh().to_owned(), json!(tk_dnh_moi));
    ban_ghi.insert("cach_dang_nhap".to_owned(), json!(cach_moi));
    ban_ghi.insert(bang.truong_ho_so().to_owned(), json!(ho_so_moi));
    ban_ghi.insert("dung_cho".to_owned(), json!(dung_cho_moi));
    ban_ghi.insert("trang_thai_duong".to_owned(), Value::Object(tt_duong_moi));
    ban_ghi.insert("cap_nhat".to_owned(), json!(now));

    if let Some(id_cu) = id_cu_can_xoa {
        cap_nhat_tham_chieu_dnh(bang, du_lieu, &id_cu, &id_final);
        du_lieu.remove(&id_cu);
    }
    du_lieu.insert(id_final.clone(), Value::Object(ban_ghi.clone()));
    Ok((ban_ghi, id_final, thong_tin_doi))
}

/// Lúc nhà cung cấp khoá tài khoản mà bản ghi được giữ lại; có nó thì bản ghi dừng vĩnh viễn, chỉ gỡ bằng cách xoá.
pub(crate) const BI_CAM_LUC: &str = "bi_cam_luc";

#[cfg(test)]
mod kiem {
    use super::*;

    fn bang() -> BangPhanLoaiAi {
        BangPhanLoaiAi::tai(Path::new("khong-co-du-lieu-test"))
    }

    #[test]
    fn doi_bi_mat_khong_email_doi_id() {
        let bang = bang();
        let mut du_lieu = Map::new();
        let (_, id_cu, _) = ap_dung_luu(
            &bang,
            &mut du_lieu,
            LuuThamSo {
                bi_mat: Some("khoa-cu".to_owned()),
                kieu_bi_mat: Some("khoa_api".to_owned()),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        let (ban_ghi, id_moi, _) = ap_dung_luu(
            &bang,
            &mut du_lieu,
            LuuThamSo {
                id: Some(id_cu.clone()),
                bi_mat: Some("khoa-moi".to_owned()),
                kieu_bi_mat: Some("khoa_api".to_owned()),
                ..Default::default()
            },
            2,
        )
        .unwrap();
        assert_ne!(id_moi, id_cu);
        assert!(!du_lieu.contains_key(&id_cu));
        assert!(kiem_ban_ghi_kho(&bang, &id_moi, &ban_ghi));
    }

    #[test]
    fn chuyen_nhom_khong_bi_lan_sau_ghi_de() {
        let bang = bang();
        let mut du_lieu = Map::new();
        let luu = |du_lieu: &mut Map<String, Value>, id: Option<String>, nhom: &str| {
            ap_dung_luu(
                &bang,
                du_lieu,
                LuuThamSo {
                    id,
                    email: Some("a@example.com".to_owned()),
                    mat_khau: Option::Some("mat-khau-mau".to_owned()),
                    nhom: Some(nhom.to_owned()),
                    ..Default::default()
                },
                1,
            )
            .unwrap()
            .1
        };
        let _id_a = luu(&mut du_lieu, None, "nhom-a");
        let id_b = luu(&mut du_lieu, None, "nhom-b");
        let id_c = luu(&mut du_lieu, Some(id_b), "nhom-c");
        let _id_b_moi = luu(&mut du_lieu, None, "nhom-b");
        assert_eq!(du_lieu.len(), 3);
        assert_eq!(
            du_lieu[&id_c].as_object().map(|b| str_cua(b, "nhom")),
            Some("nhom-c")
        );
    }

    #[test]
    fn chuyen_nhom_khoa_api_giai_phong_id_phan_vung_cu() {
        let bang = bang();
        let mut du_lieu = Map::new();
        let luu = |du_lieu: &mut Map<String, Value>, id: Option<String>, nhom: &str| {
            ap_dung_luu(
                &bang,
                du_lieu,
                LuuThamSo {
                    id,
                    email: Some("a@example.com".to_owned()),
                    bi_mat: Some("khoa-gia-mau".to_owned()),
                    kieu_bi_mat: Some("khoa_api".to_owned()),
                    nhom: Some(nhom.to_owned()),
                    ..Default::default()
                },
                1,
            )
            .unwrap()
            .1
        };
        let _id_a = luu(&mut du_lieu, None, "nhom-a");
        let id_b = luu(&mut du_lieu, None, "nhom-b");
        let id_c = luu(&mut du_lieu, Some(id_b.clone()), "nhom-c");
        assert_ne!(id_c, id_b);
        let _id_b_moi = luu(&mut du_lieu, None, "nhom-b");
        assert_eq!(du_lieu.len(), 3);
        assert_eq!(
            du_lieu[&id_c].as_object().map(|b| str_cua(b, "nhom")),
            Some("nhom-c")
        );
    }

    #[test]
    fn sua_nhan_hai_lan_giu_id_phan_vung_lich_su() {
        let bang = bang();
        let mut du_lieu = Map::new();
        let luu = |du_lieu: &mut Map<String, Value>, nhom: &str| {
            ap_dung_luu(
                &bang,
                du_lieu,
                LuuThamSo {
                    email: Some("a@example.com".to_owned()),
                    bi_mat: Some("khoa-gia-mau".to_owned()),
                    kieu_bi_mat: Some("khoa_api".to_owned()),
                    nhom: Some(nhom.to_owned()),
                    ..Default::default()
                },
                1,
            )
            .unwrap()
            .1
        };
        let _id_a = luu(&mut du_lieu, "nhom-a");
        let id_b = luu(&mut du_lieu, "nhom-b");
        // Bản ghi lịch sử hợp lệ: đã thuộc nhóm C nhưng ID và phân
        // vùng vẫn là B như mã cũ để lại.
        let bg = du_lieu.get_mut(&id_b).unwrap().as_object_mut().unwrap();
        bg.insert("nhom".to_owned(), json!("nhom-c"));
        assert!(kiem_ban_ghi_kho(&bang, &id_b, du_lieu[&id_b].as_object().unwrap()));
        for nhan in ["Nhãn một", "Nhãn hai"] {
            let (_, id_sau, _) = ap_dung_luu(
                &bang,
                &mut du_lieu,
                LuuThamSo {
                    id: Some(id_b.clone()),
                    nhan: Some(nhan.to_owned()),
                    ..Default::default()
                },
                2,
            )
            .unwrap();
            assert_eq!(id_sau, id_b);
        }
        assert_eq!(du_lieu.len(), 2);
    }

    #[test]
    fn doi_nha_cung_cap_giu_id_va_them_lai_khong_ghi_de() {
        let bang = bang();
        let mut du_lieu = Map::new();
        let luu = |du_lieu: &mut Map<String, Value>, id: Option<String>, nhom: &str| {
            ap_dung_luu(
                &bang,
                du_lieu,
                LuuThamSo {
                    id,
                    email: Some("a@example.com".to_owned()),
                    mat_khau: Option::Some("mat-khau-mau".to_owned()),
                    nhom: Some(nhom.to_owned()),
                    ..Default::default()
                },
                1,
            )
            .unwrap()
            .1
        };
        let _id_a = luu(&mut du_lieu, None, "nhom-a");
        let id_b = luu(&mut du_lieu, None, "nhom-b");
        let id_c = luu(&mut du_lieu, Some(id_b.clone()), "nhom-c");
        assert_ne!(id_c, id_b);
        let id_b_moi = luu(&mut du_lieu, None, "nhom-b");
        assert_eq!(id_b_moi, id_b);
        assert_eq!(du_lieu.len(), 3);
        assert_eq!(
            du_lieu[&id_c].as_object().map(|b| str_cua(b, "nhom")),
            Some("nhom-c")
        );
    }

    #[test]
    fn doi_khoa_api_khong_email_sang_mat_khau_bi_tu_choi() {
        let bang = bang();
        let mut du_lieu = Map::new();
        let (_, id_cu, _) = ap_dung_luu(
            &bang,
            &mut du_lieu,
            LuuThamSo {
                bi_mat: Some("khoa-cu".to_owned()),
                kieu_bi_mat: Some("khoa_api".to_owned()),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        assert!(ap_dung_luu(
            &bang,
            &mut du_lieu,
            LuuThamSo {
                id: Some(id_cu),
                bi_mat: Some("mat-khau-mau".to_owned()),
                kieu_bi_mat: Some("mat_khau".to_owned()),
                ..Default::default()
            },
            2,
        )
        .is_err());
        assert_eq!(du_lieu.len(), 1);
    }

    #[test]
    fn luu_theo_email_giu_kieu_khoa_api_va_nhan() {
        let bang = bang();
        let mut du_lieu = Map::new();
        ap_dung_luu(
            &bang,
            &mut du_lieu,
            LuuThamSo {
                email: Some("a@example.com".to_owned()),
                bi_mat: Some("khoa-api-mau".to_owned()),
                kieu_bi_mat: Some("khoa_api".to_owned()),
                nhan: Some("Tài khoản gia đình".to_owned()),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        let (ban_ghi, _, _) = ap_dung_luu(
            &bang,
            &mut du_lieu,
            LuuThamSo {
                email: Some("a@example.com".to_owned()),
                ..Default::default()
            },
            2,
        )
        .unwrap();
        assert_eq!(str_cua(&ban_ghi, "kieu_bi_mat"), "khoa_api");
        assert_eq!(str_cua(&ban_ghi, "mat_khau"), "");
        assert_eq!(str_cua(&ban_ghi, "bi_mat"), "khoa-api-mau");
        assert_eq!(str_cua(&ban_ghi, "nhan"), "Tài khoản gia đình");
    }

    #[test]
    fn doi_nha_cung_cap_giu_id_khong_phan_vung() {
        let bang = bang();
        let mut du_lieu = Map::new();
        let luu = |du_lieu: &mut Map<String, Value>, id: Option<String>, nhom: &str| {
            ap_dung_luu(
                &bang,
                du_lieu,
                LuuThamSo {
                    id,
                    email: Some("a@example.com".to_owned()),
                    mat_khau: Option::Some("mat-khau-mau".to_owned()),
                    nhom: Some(nhom.to_owned()),
                    ..Default::default()
                },
                1,
            )
            .unwrap()
            .1
        };
        let id_a = luu(&mut du_lieu, None, "nhom-a");
        // Một tài khoản duy nhất của email: đổi nhóm không đổi ID.
        assert_eq!(luu(&mut du_lieu, Some(id_a.clone()), "nhom-b"), id_a);
        assert_eq!(du_lieu.len(), 1);
    }

    #[test]
    fn sua_nhan_khong_chuan_hoa_phan_vung_lich_su() {
        let bang = bang();
        let mut du_lieu = Map::new();
        let (_, id, _) = ap_dung_luu(
            &bang,
            &mut du_lieu,
            LuuThamSo {
                email: Some("a@example.com".to_owned()),
                mat_khau: Option::Some("mat-khau-mau".to_owned()),
                nhom: Some("nhom-a".to_owned()),
                ..Default::default()
            },
            1,
        )
        .unwrap();
        // Phân vùng lịch sử là mã module, khác nhóm hiệu lực.
        du_lieu[&id].as_object_mut().unwrap()
            .insert("phan_vung".to_owned(), json!("module-x"));
        let (_, id_sau, _) = ap_dung_luu(
            &bang,
            &mut du_lieu,
            LuuThamSo {
                id: Some(id.clone()),
                nhan: Some("Nhãn mới".to_owned()),
                ..Default::default()
            },
            2,
        )
        .unwrap();
        assert_eq!(id_sau, id);
    }

    #[test]
    fn ket_qua_hong_tung_muc_khong_lam_mat_muc_hop_le() {
        let so = chuan_hoa_ket_qua(Map::from_iter([
            ("tk-tot".to_owned(), json!({"ket_qua": "thanh_cong"})),
            ("tk-hong".to_owned(), json!(false)),
        ]));
        assert_eq!(so["tk-tot"]["ket_qua"], "thanh_cong");
        assert_eq!(so["tk-hong"]["loi_doc"], true);
        assert!(so.get("tk-khong-co").is_none());
    }
}

pub(crate) fn bi_cam(ban_ghi: &Map<String, Value>) -> bool {
    ban_ghi.get(BI_CAM_LUC).is_some_and(Value::is_number)
}

pub(crate) fn lay_thoi_gian_hien_tai() -> i64 {
    unix_now_secs()
}

#[cfg(test)]
mod thu_han_muc_chi_tiet {
    use super::*;

    struct NhaCungCapGia;

    impl NhaCungCapGia {
        fn cac_muc(&self) -> Vec<Value> {
            vec![
                json!({
                    "ten": "tuan", "nhan": "Tuần", "con_lai": 7, "tong": 10,
                    "da_dung_pct": 30, "reset_luc": 200, "reset_sau_giay": 110,
                    "hang": 1, "luc_do": 90
                }),
                json!({
                    "ten": "gio", "nhan": "Giờ", "con_lai": 0, "tong": 5,
                    "da_dung_pct": 100, "reset_luc": 95, "reset_sau_giay": 15,
                    "hang": 2, "luc_do": 80
                }),
            ]
        }
    }

    #[test]
    fn giu_du_truong_dung_duong_va_danh_dau_so_cu() {
        let nha = NhaCungCapGia;
        let mut hm = han_muc_chi_tiet_tu_so(&Map::new(), "tk-gia");
        gan_muc_da_do(&mut hm, nha.cac_muc(), "duong-gia", "Đường giả", 100);
        assert_eq!(hm["nguon"], "nha_cung_cap");
        assert_eq!(hm["cap_nhat_luc"], 90);
        assert_eq!(hm["muc"].as_array().unwrap().len(), 2);
        // Cửa thứ hai của cùng tài khoản góp thêm, không đè số của cửa thứ nhất.
        let mut hai = hm.clone();
        gan_muc_da_do(&mut hai, vec![json!({"ten": "web_1", "luc_do": 70})], "web", "Web", 100);
        assert_eq!(hai["muc"].as_array().unwrap().iter().map(|m| m["duong"].as_str().unwrap()).collect::<Vec<_>>(), ["duong-gia", "duong-gia", "web"]);
        assert_eq!(hai["cap_nhat_luc"], 90);
        assert_eq!(hm["muc"][0], json!({
            "ten": "tuan", "nhan": "Tuần", "con_lai": 7, "tong": 10,
            "da_dung_pct": 30, "reset_luc": 200, "reset_sau_giay": 110,
            "hang": 1, "luc_do": 90, "duong": "duong-gia", "ten_duong": "Đường giả"
        }));
        assert_eq!(hm["muc"][1], json!({
            "ten": "gio", "nhan": "Giờ", "con_lai": 0, "tong": 5,
            "da_dung_pct": 100, "reset_luc": 95, "reset_sau_giay": 15,
            "hang": 2, "luc_do": 80, "duong": "duong-gia", "ten_duong": "Đường giả",
            "cu": true
        }));
    }

    #[test]
    fn khong_co_so_do_thi_giu_nguon_cu() {
        let so = json!({"tk-gia": {"han_muc": {"luc_doc": 50, "con_lai": 3}}});
        let mut hm = han_muc_chi_tiet_tu_so(so.as_object().unwrap(), "tk-gia");
        gan_muc_da_do(&mut hm, Vec::new(), "duong-gia", "Đường giả", 100);
        assert_eq!(hm, json!({
            "nguon": "tieu_de", "cap_nhat_luc": 50, "muc": [],
            "hoi_duoc": false, "lien_ket": null
        }));
    }

    #[test]
    fn dung_chung_theo_goi_khong_chep_so() {
        let khai = json!([
            {
                "voi": "cua-b", "khi": "goi_tra_phi",
                "ghi_chu": "Dùng chung với cửa B.", "nguon": "https://example.invalid/b",
                "con_lai": 99
            },
            {
                "voi": "cua-c", "khi": "luon",
                "ghi_chu": "Dùng chung với cửa C.", "nguon": "https://example.invalid/c"
            },
            {
                "voi": "cua-d", "khi": "luon",
                "ghi_chu": "Nguồn sai.", "nguon": "javascript:void(0)"
            }
        ]);
        for (goi, ap_dung) in [
            ("plus", json!(true)),
            ("free", json!(false)),
            (BAC_GOI_KHONG_BIET, Value::Null),
            ("", Value::Null),
        ] {
            let ds = han_muc_dung_chung(Some(&khai), goi);
            assert_eq!(ds.as_array().unwrap().len(), 2);
            assert_eq!(ds[0]["ap_dung"], ap_dung);
            assert_eq!(ds[0]["voi"], "cua-b");
            assert_eq!(ds[0]["ghi_chu"], "Dùng chung với cửa B.");
            assert_eq!(ds[0]["nguon"], "https://example.invalid/b");
            assert!(ds[0].get("con_lai").is_none());
            assert_eq!(ds[1]["ap_dung"], true);
        }
        assert_eq!(han_muc_dung_chung(None, "plus"), json!([]));
    }

    #[test]
    fn dung_chung_chi_ap_dung_cho_goi_da_khai() {
        let khai = json!([{
            "voi": "cua-b",
            "khi": "goi_tra_phi",
            "goi_ap_dung": ["goi-a", "goi-b"],
            "ghi_chu": "Hai gói này dùng chung với cửa B.",
            "nguon": "https://example.invalid/han-muc"
        }]);
        for (goi, ap_dung) in [
            ("goi-a", json!(true)),
            (" GOI-B ", json!(true)),
            ("goi-c", json!(false)),
            ("free", json!(false)),
            (BAC_GOI_KHONG_BIET, Value::Null),
            ("", Value::Null),
        ] {
            let ds = han_muc_dung_chung(Some(&khai), goi);
            assert_eq!(ds.as_array().unwrap().len(), 1);
            assert_eq!(ds[0]["ap_dung"], ap_dung, "Gói: {goi}");
        }
    }
}
