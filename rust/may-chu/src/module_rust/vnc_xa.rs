//! Module `vnc-xa`: trình duyệt từ xa. Mỗi hồ sơ là một trình duyệt riêng do dịch vụ phụ `dich-vu/trinh-duyet` giữ, người dùng tự thao
//! tác trên màn hình noVNC. Module chỉ nối tới dịch vụ; vé, phiên xem và quyền nằm ở `crate::api_trinh_duyet`.

use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use super::dich_vu_phu::{DichVuPhu, cach_goi_noi_bo};
use super::{BoiCanh, BoxFuture, ModuleRust, TraVe, sach};

const TRAN_BYTE: usize = 256 * 1024;

/// Dịch vụ từ chối hoặc không gọi được. `ma` là mã trả cho người dùng.
pub struct LoiTrinhDuyet {
    pub ma: u16,
    pub cau: String,
}

/// Hồ sơ vừa mở.
pub struct HoSoMo {
    pub loai: String,
    /// `http://<tài khoản>:<mật khẩu>@máy:cổng` của màn hình: mang bí mật, không ghi nhật ký, không trả ra ngoài.
    pub dich: Zeroizing<String>,
}

pub struct VncXa {
    dv: DichVuPhu,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let dv = DichVuPhu::doc(bc, "dich_vu_url", "", "khoa_dich_vu")?.ok_or("Thiếu khoá dịch vụ (khoa_dich_vu).")?;
    Ok(Arc::new(VncXa { dv }))
}

impl VncXa {
    async fn goi(&self, pt: Method, duong: &str, than: Option<Value>, giay: u64) -> Result<Value, LoiTrinhDuyet> {
        let cach = cach_goi_noi_bo(Duration::from_secs(giay), TRAN_BYTE);
        let tra: TraVe = self
            .dv
            .gui(pt, duong, cach, |yc| if let Some(t) = &than { yc.json(t) } else { yc })
            .await
            .map_err(|e| LoiTrinhDuyet { ma: 502, cau: format!("Dịch vụ trình duyệt: {}.", e.cau()) })?;
        let v = tra.json();
        let cau = |mac_dinh: String| match sach(v["detail"].as_str().unwrap_or(""), 200) {
            s if s.is_empty() => mac_dinh,
            s => s,
        };
        match tra.ma {
            200 => Ok(v),
            401 | 403 => Err(LoiTrinhDuyet { ma: 502, cau: "Dịch vụ trình duyệt không nhận khoá; kiểm lại khoá đã đặt ở hai bên.".into() }),
            // Lỗi do chính yêu cầu (hồ sơ không có, đang mở, hết chỗ…): giữ mã và câu của dịch vụ để người dùng biết phải làm gì.
            ma @ (400 | 404 | 409 | 429 | 501) => Err(LoiTrinhDuyet { ma, cau: cau("Dịch vụ trình duyệt từ chối yêu cầu.".into()) }),
            ma => Err(LoiTrinhDuyet { ma: 502, cau: cau(format!("Dịch vụ trình duyệt trả mã {ma}.")) }),
        }
    }

    fn sai_khuon() -> LoiTrinhDuyet {
        LoiTrinhDuyet { ma: 502, cau: "Dịch vụ trình duyệt trả lời không đúng khuôn.".into() }
    }

    pub async fn danh_sach(&self) -> Result<Vec<Value>, LoiTrinhDuyet> {
        match self.goi(Method::GET, "/ho-so", None, 15).await? {
            Value::Array(ds) => Ok(ds),
            _ => Err(Self::sai_khuon()),
        }
    }

    /// Hồ sơ mới có tên hiển thị; mã do dịch vụ sinh ngẫu nhiên. Chọn Firefox vì chỉ hồ sơ Firefox đọc lại được cookie.
    pub async fn tao(&self, ten: &str) -> Result<String, LoiTrinhDuyet> {
        let v = self.goi(Method::POST, "/ho-so", Some(json!({"ten": ten, "loai": "firefox"})), 15).await?;
        v["ho_so"].as_str().map(str::to_string).ok_or_else(Self::sai_khuon)
    }

    pub async fn mo(&self, ho_so: &str, loai: &str, url: Option<&str>) -> Result<HoSoMo, LoiTrinhDuyet> {
        let mut than = json!({"ho_so": ho_so, "loai": loai});
        if let Some(u) = url {
            than["url"] = json!(u);
        }
        let v = self.goi(Method::POST, "/ho-so/mo", Some(than), 30).await?;
        match (v["ho_so"].as_str(), v["dich"].as_str()) {
            (Some(h), Some(d)) if h == ho_so => {
                Ok(HoSoMo { loai: v["loai"].as_str().unwrap_or(loai).to_string(), dich: Zeroizing::new(d.to_string()) })
            }
            _ => Err(Self::sai_khuon()),
        }
    }

    pub async fn dong(&self, ho_so: &str, giu_phien: bool) -> Result<(), LoiTrinhDuyet> {
        self.goi(Method::POST, &format!("/ho-so/{}/dong", ma_phan_tram(ho_so)), Some(json!({"giu_phien": giu_phien})), 15).await.map(|_| ())
    }

    /// Cookie của `mien` trong hồ sơ đã đóng, dạng `k1=v1; k2=v2`. Rỗng là hồ sơ chưa có cookie của tên miền này.
    pub async fn cookie(&self, ho_so: &str, mien: &str) -> Result<Zeroizing<String>, LoiTrinhDuyet> {
        let v = self.goi(Method::GET, &format!("/ho-so/{}/cookie?mien={}", ma_phan_tram(ho_so), ma_phan_tram(mien)), None, 15).await?;
        v["cookie"].as_str().map(|c| Zeroizing::new(c.trim().to_string())).ok_or_else(Self::sai_khuon)
    }
}


fn ma_phan_tram(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

impl ModuleRust for VncXa {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async { self.danh_sach().await.map(|_| Map::new()).map_err(|e| e.cau) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async {
            match self.danh_sach().await {
                Ok(ds) => json!({"ok": true, "ghi_chu": format!("{} hồ sơ, {} đang mở.", ds.len(), ds.iter().filter(|h| h["dang_mo"] == true).count())}),
                Err(e) => json!({"ok": false, "loi": e.cau}),
            }
        })
    }

    fn trinh_duyet(self: Arc<Self>) -> Option<Arc<VncXa>> {
        Some(self)
    }
}
