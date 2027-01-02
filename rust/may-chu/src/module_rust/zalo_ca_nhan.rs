//! zalo-ca-nhan — gửi và nhận tin bằng tài khoản Zalo cá nhân, qua dịch vụ phụ `dich-vu/zalo-ca-nhan`.
//!
//! Đây là API không chính thức, Zalo có thể khoá tài khoản. Chứng chỉ đăng nhập chỉ nằm ở dịch vụ phụ, module không bao giờ thấy.
//! Chỉ nhận tin của người trong danh sách cho phép; danh sách trống là không nhận ai.
//!
//! Khác bản Python, có chủ ý: máy chủ vừa khởi động lại thì bỏ qua tin cũ dịch vụ còn giữ, để lệnh đã làm (như «tắt đèn») không chạy
//! lần nữa; gửi nhiều tệp một lúc thì báo không hỗ trợ thay vì lặng lẽ chỉ gửi tệp đầu; tin bị cắt vì quá dài có dấu «…».

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{Map, Value, json};

use super::dich_vu_phu::{DichVuPhu, cach_goi_noi_bo};
use super::{BoiCanh, BoxFuture, LoiGoi, ModuleRust, doc_mang, kieu_chu, sach};
use crate::quan_tri::gui_ra::{KenhDich, KenhRaProvider};

/// Trần của cả dịch vụ lẫn cổng kênh vào.
const VAN_BAN_TOI_DA: usize = 4000;
const NHIP: Duration = Duration::from_secs(5);
const NGHI_TOI_DA: Duration = Duration::from_secs(120);
const TUOI_DICH: Duration = Duration::from_secs(30);

struct Dich {
    id: String,
    ten: String,
    nhom: bool,
}

#[derive(Default)]
struct TrangThai {
    dich: Vec<Dich>,
    dich_luc: Option<Instant>,
    /// Nhãn lần chạy của dịch vụ và số thứ tự tin cuối đã xem; `None` là chưa hỏi lần nào.
    da_xem: Option<(String, u64)>,
    /// Tin cuối trong đệm lúc đọc thành công lần đầu, nếu còn trang chưa đọc.
    loc_den: Option<u64>,
    so_loi: u32,
    loi: Option<&'static str>,
}

struct ZaloCaNhan {
    id: String,
    /// Mốc khởi động (mili giây unix): lượt đọc đầu chỉ bỏ tin trước mốc này, kể cả tin cùng giây nhưng trước lúc khởi động.
    khoi_dong: i64,
    /// `None` khi quản trị chưa bật: không gọi mạng, không có đích.
    dich_vu: Option<DichVuPhu>,
    cho_phep: Vec<String>,
    tt: Mutex<TrangThai>,
    bo_qua_nguoi_la: AtomicU64,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let dich_vu = DichVuPhu::doc(bc, "dich_vu_url", "http://127.0.0.1:8703", "khoa_dich_vu")?;
    let cho_phep = doc_mang(bc.cau_hinh.get("danh_sach_cho_phep"), "danh_sach_cho_phep")?
        .iter()
        .map(|v| v.as_str().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()))
        .collect::<Option<Vec<_>>>()
        .ok_or("Danh sách người gửi phải là các mã đặt trong ngoặc kép, ví dụ [\"1234567890\"].")?;
    let dich_vu = match bc.dung("bat", false)? {
        true => Some(dich_vu.ok_or("Bật kênh thì phải nhập khoá dịch vụ (khoa_dich_vu), giống ZALO_KHOA của dịch vụ.")?),
        false => None,
    };
    Ok(Arc::new(ZaloCaNhan { id: bc.id.into(), khoi_dong: chrono::Utc::now().timestamp_millis(), dich_vu, cho_phep, tt: Mutex::default(), bo_qua_nguoi_la: AtomicU64::new(0) }))
}

/// Chưa mở được kết nối tới dịch vụ.
const KHONG_NOI_DUOC: &str = "khong_noi_duoc_dich_vu";
/// Đã nối nhưng hết giờ, đứt giữa chừng hoặc trả lời không đọc được: tin có thể đã đi.
const MAT_KET_NOI: &str = "mat_ket_noi_dich_vu";
const CHUA_DANG_NHAP: &str = "chua_dang_nhap";
const HET_HAN_MUC: &str = "het_han_muc";

/// Dịch vụ chưa đưa tin cho Zalo và gửi lại sau có ích. Dịch vụ kiểm đăng nhập và nhịp gửi TRƯỚC khi gọi Zalo.
fn chua_toi_zalo(ma: &str) -> bool {
    [KHONG_NOI_DUOC, CHUA_DANG_NHAP, HET_HAN_MUC].contains(&ma)
}

impl ZaloCaNhan {
    fn khoa(&self) -> MutexGuard<'_, TrangThai> {
        self.tt.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn goi(&self, pt: Method, duong: &str, than: Option<&Value>) -> Result<Value, &'static str> {
        let dv = self.dich_vu.as_ref().ok_or("chua_bat")?;
        let cach = cach_goi_noi_bo(Duration::from_secs(if than.is_some() { 60 } else { 20 }), 2 << 20);
        let tra = dv.gui(pt, duong, cach, |yc| match than {
            Some(t) => yc.json(t),
            None => yc,
        }).await.map_err(|e| match e {
            LoiGoi::DiaChi | LoiGoi::KhongNoiDuoc => KHONG_NOI_DUOC,
            _ => MAT_KET_NOI,
        })?;
        let v = tra.json();
        match tra.ma {
            200 if v["ok"] == true => Ok(v),
            401 => Err("sai_khoa"),
            409 => Err(CHUA_DANG_NHAP),
            429 => Err(HET_HAN_MUC),
            400 => Err("noi_dung_sai"),
            500.. => Err("may_chu_loi"),
            _ => Err("phan_hoi_sai"),
        }
    }

    async fn lam_moi_dich(&self) -> Result<(), &'static str> {
        let v = self.goi(Method::GET, "/hop-thoai", None).await?;
        let ds = v["hop_thoai"].as_array().ok_or("phan_hoi_sai")?;
        let dich = ds.iter().filter_map(|h| {
            let id = chu(&h["thread_id"]).filter(|i| i.len() <= 64)?;
            let ten = Some(sach(h["ten"].as_str().unwrap_or(""), 100)).filter(|t| !t.is_empty()).unwrap_or_else(|| id.clone());
            Some(Dich { id, ten, nhom: h["loai"] == 1 })
        }).collect();
        let mut t = self.khoa();
        (t.dich, t.dich_luc) = (dich, Some(Instant::now()));
        Ok(())
    }

    /// Dịch vụ đánh số tin từ 1 mỗi lần chạy, nên số thứ tự chỉ có nghĩa kèm nhãn lần chạy.
    async fn tin_moi(&self) -> Result<Vec<Value>, &'static str> {
        let (da_xem, mut loc_den) = {
            let t = self.khoa();
            (t.da_xem.clone(), t.loc_den)
        };
        let tu = da_xem.as_ref().map_or(0, |d| d.1);
        let mut v = self.goi(Method::GET, &format!("/tin-moi?tu={tu}"), None).await?;
        let nhan = |v: &Value| chu(&v["phien"]).unwrap_or_default();
        let den = |v: &Value| v["tu_moi"].as_u64().ok_or("phan_hoi_sai");
        if let Some((phien, _)) = da_xem {
            if nhan(&v) != phien || den(&v)? < tu {
                v = self.goi(Method::GET, "/tin-moi?tu=0", None).await?;
                loc_den = None;
            }
        } else {
            loc_den = Some(den(&v)?);
        }
        let phien = nhan(&v);
        let tin = v["tin"].as_array().map_or(&[][..], Vec::as_slice);
        // Mỗi lượt dịch vụ trả tối đa 100 tin: chỉ tính là đã xem tới tin cuối thật sự nhận được.
        let toi = tin.iter().filter_map(|t| t["seq"].as_u64()).max().map_or_else(|| den(&v), Ok)?;
        let ra = tin.iter()
            .filter(|t| loc_den.is_none_or(|m| t["seq"].as_u64().is_some_and(|n| n > m)
                || t["luc"].as_str().is_none()
                || sau_khoi_dong(t["luc"].as_str(), self.khoi_dong)))
            .filter_map(|t| self.chuan_hoa(t, &phien))
            .collect();
        let mut t = self.khoa();
        t.da_xem = Some((phien, toi));
        t.loc_den = loc_den.filter(|m| toi < *m);
        Ok(ra)
    }

    fn chuan_hoa(&self, t: &Value, phien: &str) -> Option<Value> {
        let nguoi = chu(&t["nguoi_gui"])?;
        if !self.cho_phep.contains(&nguoi) {
            self.bo_qua_nguoi_la.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let noi = chu(&t["thread_id"]).filter(|n| n.len() <= 64)?;
        let van_ban: String = t["van_ban"].as_str()?.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
        let van_ban: String = van_ban.trim().chars().take(VAN_BAN_TOI_DA).collect();
        (!van_ban.is_empty()).then(|| json!({
            "id_tin": format!("{noi}:{phien}:{}", t["seq"]), "nguoi_gui": nguoi, "noi_gui": noi, "la_nhom": t["loai"] == 1,
            "ten_tu_khai": sach(t["ten_tu_khai"].as_str().unwrap_or(""), 60), "van_ban": van_ban, "luc": t["luc"],
        }))
    }

    /// Lỗi kèm: có chắc tin chưa đi và gửi lại có ích không.
    async fn gui(&self, id: &str, noi_dung: &Value) -> Result<(), (&'static str, bool)> {
        let tim = || self.khoa().dich.iter().find(|d| d.id == id).map(|d| d.nhom);
        let nhom = match tim() {
            Some(n) => n,
            None => {
                // Chưa tới bước gửi nên mất kết nối ở đây vẫn là chắc chưa gửi.
                self.lam_moi_dich().await.map_err(|ma| (ma, chua_toi_zalo(ma) || ma == MAT_KET_NOI))?;
                tim().ok_or(("dich_sai", false))?
            }
        };
        let tep = noi_dung["_tep"].as_array().map_or(&[][..], Vec::as_slice);
        if tep.len() > 1 {
            return Err(("chi_gui_mot_tep", false));
        }
        let kieu = kieu_chu::tach(noi_dung["van_ban"].as_str().unwrap_or(""), VAN_BAN_TOI_DA, 1).pop().unwrap_or_default();
        let van_ban = &kieu.chu;
        if van_ban.is_empty() && tep.is_empty() {
            return Err(("noi_dung_sai", false));
        }
        let mut than = json!({"thread_id": id, "loai": i32::from(nhom), "van_ban": van_ban});
        if kieu.co_kieu() {
            than["kieu_chu"] = kieu.zalo_ca_nhan();
        }
        if let Some(t) = tep.first() {
            than["tep"] = json!({"ten": sach(t["ten"].as_str().unwrap_or("tep"), 100), "kieu": t["kieu"].as_str().unwrap_or("application/octet-stream"), "du_lieu_base64": t["du_lieu"]});
        }
        // Không tự gửi lại: đứt giữa chừng thì tin có thể đã tới nơi.
        self.goi(Method::POST, "/gui-tin", Some(&than)).await.map(|_| ()).map_err(|ma| (ma, chua_toi_zalo(ma)))
    }
}

fn chu(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

impl ModuleRust for ZaloCaNhan {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            if self.dich_vu.is_none() {
                return Ok(Map::new());
            }
            match self.goi(Method::GET, "/suc-khoe", None).await {
                Ok(_) => Ok(Map::new()),
                Err("sai_khoa") => Err("Dịch vụ Zalo cá nhân không nhận khoá; kiểm lại khoá đã đặt ở hai bên.".into()),
                Err(ma) => Err(format!("Chưa dùng được dịch vụ Zalo cá nhân ({ma}). Kiểm lại dịch vụ đang chạy và địa chỉ.")),
            }
        })
    }

    /// Không gọi mạng: sức khoẻ được hỏi thường xuyên, vòng hỏi tin đã biết dịch vụ còn sống hay không.
    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let t = self.khoa();
            json!({"ok": t.loi.is_none(), "bat": self.dich_vu.is_some(), "so_dich": t.dich.len(), "loi_cuoi": t.loi,
                "bo_qua_nguoi_la": self.bo_qua_nguoi_la.load(Ordering::Relaxed)})
        })
    }

    fn kenh_ra(self: Arc<Self>) -> Option<Arc<dyn KenhRaProvider>> {
        Some(self)
    }

    fn hoi_vong(&self) -> Option<BoxFuture<'_, (Vec<Value>, Duration)>> {
        self.dich_vu.as_ref()?;
        Some(Box::pin(async move {
            let cu = self.khoa().dich_luc.is_none_or(|l| l.elapsed() >= TUOI_DICH);
            let dich = if cu { self.lam_moi_dich().await } else { Ok(()) };
            // Không cho phép ai thì khỏi đọc tin của họ.
            let tin = if self.cho_phep.is_empty() { Ok(Vec::new()) } else { self.tin_moi().await };
            let mut t = self.khoa();
            t.loi = tin.as_ref().err().copied().or(dich.err());
            t.so_loi = if t.loi.is_some() { t.so_loi + 1 } else { 0 };
            (tin.unwrap_or_default(), (NHIP * 2_u32.pow(t.so_loi.min(5))).min(NGHI_TOI_DA))
        }))
    }
}

/// Xét tới mili giây; mốc sai định dạng không chứng minh được tin đã cũ.
fn sau_khoi_dong(luc: Option<&str>, khoi_dong: i64) -> bool {
    luc.is_some_and(|s| chrono::DateTime::parse_from_rfc3339(s)
        .map_or(true, |luc| luc.timestamp_millis() >= khoi_dong))
}

impl KenhRaProvider for ZaloCaNhan {
    fn id(&self) -> &str {
        &self.id
    }

    fn kenh_ra(&self) -> Result<Vec<KenhDich>, String> {
        Ok(self.khoa().dich.iter().map(|d| KenhDich { kenh_id: d.id.clone(), ten: Some(d.ten.clone()) }).collect())
    }

    fn gui_tin(&self, dich: KenhDich, noi_dung: Value) -> crate::quan_tri::gui_ra::BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            Ok(match self.gui(&dich.kenh_id, &noi_dung).await {
                Ok(()) => json!({"ok": true}),
                Err((ma, chac_chua_gui)) => {
                    tracing::warn!(ma, "zalo-ca-nhan: gửi không thành công");
                    json!({"ok": false, "ma": ma, "chac_chua_gui": chac_chua_gui})
                }
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dich_vu_hong_luc_khoi_dong_van_giao_tin_moi_dung_mot_lan() {
        use axum::http::{StatusCode, Uri};
        use axum::{Json, Router};

        let luot = Arc::new(AtomicU64::new(0));
        let app = Router::new().fallback(move |u: Uri| {
            let luot = luot.clone();
            async move {
                if luot.fetch_add(1, Ordering::Relaxed) == 0 {
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"ok": false})));
                }
                let tin = if u.query() == Some("tu=2") {
                    json!([])
                } else {
                    json!([
                        {"seq": 1, "nguoi_gui": "gia", "thread_id": "thu", "van_ban": "cũ", "luc": "2026-12-30T06:31:03.999Z"},
                        {"seq": 2, "nguoi_gui": "gia", "thread_id": "thu", "van_ban": "mới", "luc": "2026-12-30T06:31:05.123Z"}
                    ])
                };
                (StatusCode::OK, Json(json!({"ok": true, "phien": "thu", "tu_moi": 2, "tin": tin})))
            }
        });
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
        tokio::spawn(async move { axum::serve(nghe, app).await });
        let ch = json!({"dich_vu_url": goc, "khoa_dich_vu": "khoa-gia-chi-de-thu-aaaaaaaaaaaaaa"});
        let bc = BoiCanh {
            id: "zalo-ca-nhan", tien_to: "zalo", cau_hinh: ch.as_object().expect("cấu hình"),
            cho_phep_loopback: true, thu_muc: "/x".into(), nha: None,
        };
        let zalo = ZaloCaNhan {
            id: bc.id.into(),
            khoi_dong: chrono::DateTime::parse_from_rfc3339("2026-12-30T06:31:04.900Z").expect("mốc").timestamp_millis(),
            dich_vu: DichVuPhu::doc(&bc, "dich_vu_url", &goc, "khoa_dich_vu").expect("dịch vụ"),
            cho_phep: vec!["gia".into()],
            tt: Mutex::default(),
            bo_qua_nguoi_la: AtomicU64::new(0),
        };
        assert_eq!(zalo.tin_moi().await, Err("may_chu_loi"));
        let tin = zalo.tin_moi().await.expect("đọc lại");
        assert_eq!(tin.len(), 1);
        assert_eq!(tin[0]["van_ban"], "mới");
        assert_eq!(tin[0]["luc"], "2026-12-30T06:31:05.123Z");
        assert!(zalo.tin_moi().await.expect("lượt kế").is_empty());
    }

    #[tokio::test]
    async fn luot_dau_khong_bo_tin_thieu_hoac_sai_moc_nhan() {
        use axum::{Json, Router, http::Uri};

        let app = Router::new().fallback(|u: Uri| async move {
            if u.path() == "/hop-thoai" {
                return Json(json!({"ok": true, "hop_thoai": []}));
            }
            let tin = if u.query() == Some("tu=0") {
                json!([
                    {"seq": 1, "nguoi_gui": "gia", "thread_id": "thu", "van_ban": "thiếu"},
                    {"seq": 2, "nguoi_gui": "gia", "thread_id": "thu", "van_ban": "sai", "luc": "sai"},
                    {"seq": 3, "nguoi_gui": "gia", "thread_id": "thu", "van_ban": "cũ", "luc": "2000-01-01T00:00:00.000Z"}
                ])
            } else {
                json!([])
            };
            Json(json!({"ok": true, "phien": "thu", "tu_moi": 3, "tin": tin}))
        });
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
        tokio::spawn(async move { axum::serve(nghe, app).await });
        let ch = json!({"bat": true, "dich_vu_url": goc, "khoa_dich_vu": "khoa-gia-chi-de-thu-aaaaaaaaaaaaaa",
            "danh_sach_cho_phep": ["gia"]});
        let bc = BoiCanh {
            id: "zalo-ca-nhan", tien_to: "zalo", cau_hinh: ch.as_object().expect("cấu hình"),
            cho_phep_loopback: true, thu_muc: "/x".into(), nha: None,
        };
        let zalo = dung(&bc).expect("dựng");
        let tin = zalo.hoi_vong().expect("hỏi").await.0;
        assert_eq!(tin.len(), 2);
        assert_eq!(tin[0]["id_tin"], "thu:thu:1");
        assert_eq!(tin[1]["id_tin"], "thu:thu:2");
        assert!(zalo.hoi_vong().expect("lượt kế").await.0.is_empty());
    }

    #[tokio::test]
    async fn phuc_hoi_doc_het_cac_trang_va_loc_tin_cu_tren_tung_trang() {
        use axum::http::{StatusCode, Uri};
        use axum::{Json, Router};

        let luot = Arc::new(AtomicU64::new(0));
        let app = Router::new().fallback(move |u: Uri| {
            let luot = luot.clone();
            async move {
                if u.path() == "/hop-thoai" {
                    return (StatusCode::OK, Json(json!({"ok": true, "hop_thoai": []})));
                }
                if luot.fetch_add(1, Ordering::Relaxed) == 0 {
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"ok": false})));
                }
                let tu = u.query().and_then(|q| q.strip_prefix("tu=")).expect("con trỏ").parse::<u64>().expect("số");
                let tin: Vec<Value> = (tu + 1..=103).take(100).map(|seq| {
                    let luc = if seq <= 101 { "2000-01-01T00:00:00.000Z" } else { "2099-01-01T00:00:00.000Z" };
                    json!({"seq": seq, "nguoi_gui": "gia", "thread_id": "thu", "van_ban": "thử", "luc": luc})
                }).collect();
                (StatusCode::OK, Json(json!({"ok": true, "phien": "thu", "tu_moi": 103, "tin": tin})))
            }
        });
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
        tokio::spawn(async move { axum::serve(nghe, app).await });
        let ch = json!({"bat": true, "dich_vu_url": goc, "khoa_dich_vu": "khoa-gia-chi-de-thu-aaaaaaaaaaaaaa",
            "danh_sach_cho_phep": ["gia"]});
        let bc = BoiCanh {
            id: "zalo-ca-nhan", tien_to: "zalo", cau_hinh: ch.as_object().expect("cấu hình"),
            cho_phep_loopback: true, thu_muc: "/x".into(), nha: None,
        };
        let zalo = dung(&bc).expect("dựng");
        assert!(zalo.hoi_vong().expect("hỏi").await.0.is_empty());
        assert_eq!(zalo.suc_khoe().await["loi_cuoi"], "may_chu_loi");
        assert!(zalo.hoi_vong().expect("trang đầu").await.0.is_empty());
        let tin = zalo.hoi_vong().expect("trang sau").await.0;
        assert_eq!(tin.len(), 2);
        assert_eq!(tin[0]["id_tin"], "thu:thu:102");
        assert_eq!(tin[1]["id_tin"], "thu:thu:103");
        assert!(zalo.hoi_vong().expect("lượt kế").await.0.is_empty());
    }

    #[test]
    fn tin_cung_giay_truoc_khoi_dong_van_la_tin_cu() {
        let moc = chrono::DateTime::parse_from_rfc3339("2026-12-30T06:31:04.900Z").expect("mốc").timestamp_millis();
        assert!(!sau_khoi_dong(Some("2026-12-30T06:31:04.100Z"), moc));
        assert!(sau_khoi_dong(Some("2026-12-30T06:31:04.900Z"), moc));
        assert!(sau_khoi_dong(Some("2026-12-30T06:31:04.950Z"), moc));
        assert!(!sau_khoi_dong(None, moc));
    }
}
