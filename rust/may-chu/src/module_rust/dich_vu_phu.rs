//! Gọi dịch vụ phụ trong `dich-vu/` (camera, rclone…): HTTP trong mạng nhà hoặc cùng máy, khoá Bearer, thân JSON, lỗi nằm ở
//! trường `loi`.

use std::time::Duration;

use reqwest::Method;
use serde_json::Value;

use super::{BoiCanh, CachGoi, LoiGoi, PhamVi, TraVe, goi_http, sach};

const KHOA_NGAN_NHAT: usize = 24;

/// Dịch vụ nội bộ do quản trị khai được phép nằm cùng máy, nên loopback luôn được nhận; địa chỉ Internet thì không bao giờ.
pub(super) fn cach_goi_noi_bo(het_gio: Duration, tran_byte: usize) -> CachGoi {
    CachGoi { cho_phep_loopback: true, pham_vi: PhamVi::MangNha, kiem_tls: true, het_gio, tran_byte }
}

/// Gốc `http(s)://máy[:cổng][/đường]` đã bỏ «/» cuối. Không nhận tài khoản trong URL: URL hay lọt ra nhật ký.
pub(super) fn doc_goc(s: &str) -> Result<String, &'static str> {
    let u = reqwest::Url::parse(s.trim()).map_err(|_| "phải có dạng http://máy:cổng")?;
    if !matches!(u.scheme(), "http" | "https") || !u.has_host() || u.query().is_some() || u.fragment().is_some() {
        return Err("phải có dạng http://máy:cổng");
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("không được chứa tài khoản hay mật khẩu");
    }
    Ok(u.as_str().trim_end_matches('/').to_string())
}

#[derive(Clone)]
pub(super) struct DichVuPhu {
    goc: String,
    khoa: String,
}

impl DichVuPhu {
    /// Chưa nhập khoá thì coi như không dùng dịch vụ phụ (địa chỉ có sẵn giá trị mặc định nên không nói lên điều gì).
    pub fn doc(bc: &BoiCanh<'_>, truong_goc: &str, goc_mac_dinh: &str, truong_khoa: &str) -> Result<Option<Self>, String> {
        let khoa = bc.chu(truong_khoa);
        if khoa.is_empty() {
            return Ok(None);
        }
        if khoa.len() < KHOA_NGAN_NHAT || !khoa.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(format!("Trường «{truong_khoa}» phải dài từ {KHOA_NGAN_NHAT} ký tự, chỉ gồm chữ không dấu, số và dấu câu."));
        }
        let goc = Some(bc.chu(truong_goc)).filter(|g| !g.is_empty()).unwrap_or(goc_mac_dinh);
        let goc = doc_goc(goc).map_err(|e| format!("Trường «{truong_goc}» {e}."))?;
        Ok(Some(Self { goc, khoa: khoa.into() }))
    }

    /// Một lượt gọi kèm khoá, trả nguyên mã trạng thái cho module tự hiểu.
    pub async fn gui(
        &self,
        pt: Method,
        duong: &str,
        cach: CachGoi,
        gan: impl FnOnce(reqwest::RequestBuilder) -> reqwest::RequestBuilder,
    ) -> Result<TraVe, LoiGoi> {
        goi_http(cach, pt, &format!("{}{duong}", self.goc), |yc| gan(yc.bearer_auth(&self.khoa))).await
    }

    pub async fn goi_tho(
        &self,
        pt: Method,
        duong: &str,
        cach: CachGoi,
        gan: impl FnOnce(reqwest::RequestBuilder) -> reqwest::RequestBuilder,
    ) -> Result<TraVe, String> {
        let tra = self
            .gui(pt, duong, cach, gan)
            .await
            .map_err(|e| format!("Dịch vụ phụ: {}.", e.cau()))?;
        if tra.ma == 200 {
            return Ok(tra);
        }
        let loi = sach(tra.json()["loi"].as_str().unwrap_or(""), 200);
        Err(match tra.ma {
            401 | 403 => "Dịch vụ phụ không nhận khoá; kiểm lại khoá đã đặt ở hai bên.".into(),
            _ if !loi.is_empty() => format!("Dịch vụ phụ báo: {loi}"),
            ma => format!("Dịch vụ phụ trả mã {ma}."),
        })
    }

    /// `POST` một lệnh; chỉ coi là xong khi dịch vụ trả `"ok": true`.
    pub async fn lenh(&self, duong: &str, than: &Value, cach: CachGoi) -> Result<Value, String> {
        let v = self.goi_tho(Method::POST, duong, cach, |yc| yc.json(than)).await?.json();
        if v["ok"] == Value::Bool(true) {
            return Ok(v);
        }
        let loi = v["loi"].as_str().or(v["error"].as_str()).filter(|l| !l.trim().is_empty());
        let loi = sach(loi.unwrap_or("phản hồi không đúng khuôn"), 200);
        Err(format!("Dịch vụ phụ báo: {loi}"))
    }
}
