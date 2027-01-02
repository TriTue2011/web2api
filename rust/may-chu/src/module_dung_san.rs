//! Đăng ký các module «API chính thức» chạy thẳng trên máy chủ Rust (không qua mã Python).
//!
//! Mỗi mục trong [`BANG`] là một module Python có bản Rust: id, tên, địa chỉ gốc mặc định, hook phân loại lỗi.
//! Cấu hình lấy đúng chỗ bản Python lưu: khoá ở `bi_mat/<id>.json` (`api_keys`), địa chỉ ở
//! `modules.json → cau_hinh_cong_khai.base_url`. Thiếu khoá → không đăng ký (module vẫn hiện trong catalog
//! nhưng gọi sẽ báo chưa cấu hình như trước).

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::anh_ai;
use crate::google_flow;
use crate::viettel_ai;
use crate::cau_hinh::CauHinh;
use crate::chuyen_tiep_openai::{CauHinhChuyenTiep, ChuyenTiepOpenai, ds_khoa};
use crate::crypto::BoGiaiMaKhoa;
use crate::kho;
use crate::kho_module::CauHinhGhep;
use crate::nha_cung_cap::{NhaCungCapChat, SoNhaCungCap};

struct MucDungSan {
    id: &'static str,
    ten: &'static str,
    base_mac_dinh: &'static str,
    /// Bỏ/chuẩn hoá base_url theo module (gemini-api tự thêm `/v1beta/openai`).
    chuan_hoa_base: fn(&str, &str) -> Option<String>,
    phan_loai: fn(u16, &str) -> Option<&'static str>,
    kha_nang: &'static [&'static str],
    doi_id_model: fn(&str) -> String,
    goi_y_chan_vung: Option<&'static str>,
    /// Khoá trong `bi_mat/<id>.json` chứa token của proxy, gửi thành header `X-Proxy-Token`.
    truong_proxy_token: Option<&'static str>,
    /// Việc «video» riêng của nhà cung cấp (phải có «video» trong `kha_nang`).
    video: Option<crate::chuyen_tiep_openai::HamVideo>,
    nhan_model: Option<crate::chuyen_tiep_openai::HamNhanModel>,
}

/// grok-api: 401/403 khoá sai, 404 model không có ở khoá này, 429 hết hạn mức, 5xx lỗi máy chủ (như `modules/grok-api/module.py`).
fn phan_loai_grok(ma: u16, _tin: &str) -> Option<&'static str> {
    match ma {
        401 | 403 => Some("khoa_hong"),
        404 => Some("khong_co_o_khoa"),
        429 => Some("het_han_muc"),
        500..=599 => Some("may_chu_loi"),
        _ => None,
    }
}

const GOI_Y_CHAN_VUNG: &str =
    "máy chủ bị chặn vùng — đặt base_url qua proxy (ví dụ Cloudflare Worker deploy/cloudflare-gemini-proxy.js)";

/// gemini-api: chặn vùng là lỗi của MÁY CHỦ, không của khoá. Chỉ nhận câu đặc trưng của Google
/// («User location is not supported…»); chữ «location» trơn có thể là tên tham số trong lỗi đầu vào
/// (ví dụ `properties[location]` sai kiểu) thì không được phân loại là chặn vùng.
fn phan_loai_gemini(ma: u16, tin: &str) -> Option<&'static str> {
    let tin = tin.to_lowercase();
    let chan_vung = [
        "user location is not supported",
        "location is not supported",
        "unsupported location",
        "not supported in your country",
        "not supported in your region",
    ]
    .iter()
    .any(|mau| tin.contains(mau));
    if matches!(ma, 400 | 403) && chan_vung {
        Some("chan_vung")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::phan_loai_gemini;

    #[test]
    fn chi_chan_vung_khi_dung_cau_dac_trung() {
        assert_eq!(
            phan_loai_gemini(400, "User location is not supported for the API use."),
            Some("chan_vung")
        );
        assert_eq!(phan_loai_gemini(403, "location is not supported"), Some("chan_vung"));
        // Lỗi đầu vào nhắc tên tham số location không phải chặn vùng.
        assert_eq!(
            phan_loai_gemini(400, "Invalid value at 'tools[0].function_declarations[0].parameters.properties[location].type'"),
            None
        );
        assert_eq!(phan_loai_gemini(400, "location"), None);
        assert_eq!(phan_loai_gemini(500, "User location is not supported"), None);
    }
}

/// gemini-api: bỏ «/», thiếu `/v1beta/openai` thì tự thêm (proxy chuyển nguyên đường dẫn sang Google).
fn chuan_hoa_base_gemini(gia_tri: &str, mac_dinh: &str) -> Option<String> {
    let s = gia_tri.trim().trim_end_matches('/');
    if s.is_empty() {
        return Some(mac_dinh.to_string());
    }
    let u = reqwest::Url::parse(s).ok()?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return None;
    }
    // Cấu hình công khai không được chứa tài khoản hay mật khẩu trong địa chỉ.
    if !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    if s.ends_with("/v1beta/openai") {
        Some(s.to_string())
    } else if s.ends_with("/v1beta") {
        Some(format!("{s}/openai"))
    } else {
        Some(format!("{s}/v1beta/openai"))
    }
}

fn khong_doi(id: &str) -> String {
    id.to_string()
}

/// Google trả id dạng `models/gemini-2.5-flash`; khách gọi bằng `gemini-api/gemini-2.5-flash`.
fn bo_models(id: &str) -> String {
    id.strip_prefix("models/").unwrap_or(id).to_string()
}

const BANG: &[MucDungSan] = &[
    MucDungSan {
        id: "grok-api",
        ten: "Grok",
        base_mac_dinh: "https://api.x.ai/v1",
        chuan_hoa_base: chuan_hoa_base_xai,
        phan_loai: phan_loai_grok,
        kha_nang: &[],
        doi_id_model: khong_doi,
        goi_y_chan_vung: None,
        truong_proxy_token: None,
        video: None,
        nhan_model: None,
    },
    MucDungSan {
        id: "gemini-api",
        ten: "Gemini",
        base_mac_dinh: "https://generativelanguage.googleapis.com/v1beta/openai",
        chuan_hoa_base: chuan_hoa_base_gemini,
        phan_loai: phan_loai_gemini,
        kha_nang: &["anh", "video"],
        doi_id_model: bo_models,
        goi_y_chan_vung: Some(GOI_Y_CHAN_VUNG),
        truong_proxy_token: Some("proxy_token"),
        video: Some(crate::gemini_veo::lam),
        nhan_model: Some(crate::gemini_veo::nhan_model),
    },
];

/// Bỏ «/» cuối; thiếu hậu tố `/v1` thì thêm; sai scheme, thiếu tên máy hoặc kèm tài khoản/mật khẩu → `None`.
pub fn chuan_hoa_base_xai(gia_tri: &str, mac_dinh: &str) -> Option<String> {
    let s = gia_tri.trim().trim_end_matches('/');
    if s.is_empty() {
        return Some(mac_dinh.to_string());
    }
    let u = reqwest::Url::parse(s).ok()?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        return None;
    }
    if !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    if u.path().trim_end_matches('/').ends_with("/v1") {
        Some(s.to_string())
    } else {
        Some(format!("{s}/v1"))
    }
}

fn tim_muc(id: &str) -> Option<&'static MucDungSan> {
    BANG.iter().find(|m| m.id == id)
}

/// Module này là API chính thức dùng khoá, cài được trong lúc chạy.
pub fn co(id: &str) -> bool {
    id == anh_ai::ID || id == viettel_ai::ID || id == google_flow::ID || tim_muc(id).is_some()
}

/// Dựng nhà cung cấp từ cấu hình đầy đủ (bí mật là giá trị thật). Không gọi mạng.
fn dung(muc: &MucDungSan, cau_hinh: &CauHinh, day_du: &Map<String, Value>) -> Result<(Arc<ChuyenTiepOpenai>, Vec<String>), String> {
    let khoa = ds_khoa(day_du.get("api_keys").unwrap_or(&Value::Null));
    if khoa.is_empty() {
        return Err("Chưa nhập khoá API nào (trường api_keys).".into());
    }
    let base_tho = day_du.get("base_url").and_then(Value::as_str).unwrap_or("");
    let base_url = (muc.chuan_hoa_base)(base_tho, muc.base_mac_dinh)
        .ok_or("base_url phải là http(s)://tên-máy, không kèm tài khoản hay mật khẩu.")?;
    let ncc = ChuyenTiepOpenai::khoi_tao(CauHinhChuyenTiep {
        id: muc.id.to_string(),
        ten: muc.ten.to_string(),
        tien_to: muc.id.to_string(),
        base_url,
        khoa: khoa.clone(),
        cho_phep_loopback: cau_hinh.cho_phep_loopback,
        timeout_doc: Duration::from_secs(cau_hinh.phan_hoi_toi_da_giay),
        toi_da_bytes: cau_hinh.phan_hoi_toi_da_bytes(),
        toi_da_mb: cau_hinh.phan_hoi_toi_da_mb,
        phan_loai: muc.phan_loai,
        header_them: muc
            .truong_proxy_token
            .and_then(|t| day_du.get(t).and_then(Value::as_str))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| vec![("X-Proxy-Token".to_string(), t.to_string())])
            .unwrap_or_default(),
        kha_nang: muc.kha_nang.to_vec(),
        doi_id_model: muc.doi_id_model,
        goi_y_chan_vung: muc.goi_y_chan_vung,
        video: muc.video,
        nhan_model: muc.nhan_model,
    });
    Ok((ncc, khoa))
}

/// Nhà cung cấp vừa dựng và phần cấu hình ghi đè.
pub type NhaMoi = (Arc<dyn NhaCungCapChat>, Map<String, Value>);

/// Kết quả kiểm từng khoá lúc cài, dạng giao diện đang đọc (`ket_qua_tung_khoa`).
pub struct KetQuaKiem {
    pub tung_khoa: Vec<Value>,
    /// Nhà cung cấp dựng từ các khoá được giữ, kèm phần cấu hình phải ghi đè trước khi lưu; hoặc câu lỗi khi không khoá nào gọi được.
    pub kq: Result<NhaMoi, String>,
}

/// Gọi thật bằng từng khoá. Khoá MỚI không gọi được thì bỏ; khoá đã lưu (trong `cu`) thì giữ, vì có thể nó chỉ đang hết
/// hạn mức hay mạng chập chờn, và chủ máy không còn chỗ nào khác giữ nó. Không khoá nào gọi được thì lỗi, không lưu gì.
pub async fn kiem(cau_hinh: &CauHinh, id: &str, cu: &Map<String, Value>, day_du: &Map<String, Value>, khoa_tu_go: &[String]) -> KetQuaKiem {
    if id == anh_ai::ID {
        return anh_ai::kiem(cau_hinh, cu, day_du, khoa_tu_go).await;
    }
    if id == viettel_ai::ID {
        return viettel_ai::kiem(cau_hinh, cu, day_du).await;
    }
    if id == google_flow::ID {
        return google_flow::kiem(cau_hinh, day_du);
    }
    let khoa_cu = ds_khoa(cu.get("api_keys").unwrap_or(&Value::Null));
    let mut tung_khoa = Vec::new();
    let kq = async {
        let muc = tim_muc(id).ok_or("Module này chưa có bản Rust.")?;
        let (ncc, khoa) = dung(muc, cau_hinh, day_du)?;
        let mut tot = Vec::new();
        let mut co_khoa_chay = false;
        for k in khoa {
            let kq = ncc.kiem_khoa(&k).await;
            let ok = kq["ok"] == Value::Bool(true);
            co_khoa_chay |= ok;
            if ok || khoa_cu.contains(&k) {
                tot.push(k);
            }
            tung_khoa.push(kq);
        }
        if !co_khoa_chay {
            return Err(format!("Không khoá {} nào gọi được. Xem lý do ở từng khoá.", muc.ten));
        }
        let mut giu = day_du.clone();
        giu.insert("api_keys".into(), serde_json::json!(tot));
        Ok((dung(muc, cau_hinh, &giu)?.0 as Arc<dyn NhaCungCapChat>, Map::from_iter([("api_keys".to_string(), serde_json::json!(tot))])))
    }
    .await;
    KetQuaKiem { tung_khoa, kq }
}

pub fn dang_ky_tat_ca(cau_hinh: &CauHinh, bo_giai_ma: &dyn BoGiaiMaKhoa, so: &SoNhaCungCap) {
    for id in BANG.iter().map(|m| m.id).chain([anh_ai::ID, viettel_ai::ID, google_flow::ID]) {
        if !kho::co_cau_hinh_module(&cau_hinh.data_dir, id) {
            continue;
        }
        let kq = CauHinhGhep::doc(cau_hinh, bo_giai_ma, id).and_then(|c| match tim_muc(id) {
            Some(muc) => dung(muc, cau_hinh, &c.day_du()).map(|(n, _)| n as Arc<dyn NhaCungCapChat>),
            None if id == viettel_ai::ID => viettel_ai::tu_dia(cau_hinh, &c.day_du()),
            None if id == google_flow::ID => google_flow::tu_dia(cau_hinh, &c.day_du()),
            None => anh_ai::tu_dia(cau_hinh, &c.day_du()),
        });
        match kq {
            Ok(ncc) => so.dang_ky(ncc),
            Err(e) => tracing::warn!(module = id, loi = %e, "bỏ qua module dựng sẵn"),
        }
    }
}

#[cfg(test)]
mod thu {
    use super::*;

    #[test]
    fn base_gemini_khong_nhan_tai_khoan_mat_khau() {
        let mac_dinh = "https://generativelanguage.googleapis.com/v1beta/openai";
        assert_eq!(chuan_hoa_base_gemini("https://user:pass@proxy.example", mac_dinh), None);
        assert_eq!(chuan_hoa_base_gemini("https://user@proxy.example", mac_dinh), None);
        assert_eq!(
            chuan_hoa_base_gemini("https://proxy.example", mac_dinh).as_deref(),
            Some("https://proxy.example/v1beta/openai")
        );
    }
}
