//! nhin-nha — nhìn vật và người trong ảnh hoặc camera nhà, nhận người quen. Phần nặng (YOLO, dò mặt) ở dịch vụ phụ `dich-vu/nhin-nha`;
//! sổ khuôn mặt giữ ở máy chủ, mã hoá khi có khoá chính, không đường nào trả véc-tơ ra ngoài.
//!
//! Mọi hành động chỉ dành cho quản trị: ảnh camera và khuôn mặt là đồ riêng của cả nhà. Kết quả nhận người không điều khiển gì cả.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::Method;
use serde_json::{Map, Value, json};
use tokio::sync::Semaphore;

use super::cong_nha::CongNha;
use super::dich_vu_phu::{DichVuPhu, cach_goi_noi_bo};
use super::so_mat::{Mat, Muc, So, doc_ten};
use super::{BoiCanh, BoxFuture, ModuleRust, sach};
use crate::kho::{doc_tep_bi_mat_rel_json, ghi_tep_bi_mat_rel_json};
use crate::quan_tri::thiet_bi::{NguonThucThe, cac_hanh_dong_ho_tro};
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

/// Trần của dịch vụ phụ.
const TRAN_ANH_B64: usize = 14_000_000;
/// Lượt đầu dịch vụ phải nạp mô hình.
const HET_GIO: Duration = Duration::from_secs(60);

struct NhinNha {
    id: String,
    tien_to: String,
    dich_vu: DichVuPhu,
    nhan_mat: bool,
    muc: Muc,
    nha: CongNha,
    /// Mỗi lượt giữ một ảnh tới 10 MB trong RAM.
    cho: Semaphore,
}

fn nguong(bc: &BoiCanh<'_>, khoa: &str, mac_dinh: f64, tran: f64) -> Result<f64, String> {
    let so = match bc.cau_hinh.get(khoa) {
        Some(Value::Number(n)) => n.as_f64(),
        _ if bc.chu(khoa).is_empty() => Some(mac_dinh),
        _ => bc.chu(khoa).replace(',', ".").parse().ok(),
    };
    so.filter(|n| (10.0..=tran).contains(n)).ok_or_else(|| format!("Trường «{khoa}» phải là số từ 10 tới {tran}."))
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let dv = DichVuPhu::doc(bc, "dich_vu_url", "http://127.0.0.1:8703", "khoa_dich_vu")?;
    Ok(Arc::new(NhinNha {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        dich_vu: dv.ok_or("Chưa nhập khoá dịch vụ nhìn (khoa_dich_vu), giống NHINNHA_KHOA của dịch vụ.")?,
        nhan_mat: bc.dung("nhan_mat_bat", false)?,
        muc: Muc {
            co_the: nguong(bc, "nguong_co_the", 40.0, 95.0)?,
            chac: nguong(bc, "nguong_chac", 55.0, 99.0)?,
            mat_la_toi_da: bc.so("mat_la_toi_da", 50, 1..=1000)? as usize,
            mat_la_giu_giay: bc.so("mat_la_giu_ngay", 30, 1..=3650)? as f64 * 86_400.0,
        },
        nha: bc.nha.clone().ok_or("Module này phải chạy trong máy chủ.")?,
        cho: Semaphore::new(4),
    }))
}

/// «2 người, 1 con chó»: đếm theo tên, nhiều trước.
fn dem_ten(ds: &[Value]) -> String {
    let mut dem: Vec<(&str, usize)> = Vec::new();
    for ten in ds.iter().filter_map(|v| v["ten"].as_str()) {
        match dem.iter_mut().find(|d| d.0 == ten) {
            Some(d) => d.1 += 1,
            None => dem.push((ten, 1)),
        }
    }
    dem.sort_by_key(|d| std::cmp::Reverse(d.1));
    let chu: Vec<String> = dem.iter().map(|(t, n)| format!("{n} {t}")).collect();
    if chu.is_empty() { "không thấy gì".into() } else { chu.join(", ") }
}

fn ke_nguoi(ds: &[Value]) -> String {
    let mut chu: Vec<String> = Vec::new();
    for m in ds {
        let ten = m["ten"].as_str().unwrap_or("");
        chu.push(match m["loai"].as_str().unwrap_or("") {
            "quen" => ten.into(),
            "co_the" => format!("có thể là {ten}"),
            "la" => "một người lạ".into(),
            "bo_qua" => "một người đã bỏ qua".into(),
            _ => "một khuôn mặt mờ".into(),
        });
    }
    if chu.is_empty() { "không thấy khuôn mặt nào".into() } else { chu.join(", ") }
}

fn mo_ta_camera(ds: Result<Vec<String>, String>) -> String {
    match ds {
        Err(e) => e,
        Ok(ds) if ds.is_empty() => "Chưa có camera nào chụp được: cài module Camera nhà và bật «cho AI xem».".into(),
        Ok(ds) => format!("Các camera chụp được: {}.", ds.join(", ")),
    }
}

/// Xếp hàng chờ lượt nhưng chỉ chờ tới hạn: quá hạn mới báo bận, để lượt xem khác không bị từ chối ngay khi bốn lượt đang bận chốc lát.
async fn lay_luot(cho: &Semaphore, han: Duration) -> Result<tokio::sync::SemaphorePermit<'_>, String> {
    match tokio::time::timeout(han, cho.acquire()).await {
        Ok(Ok(giu)) => Ok(giu),
        _ => Err("Đang có đủ lượt xem ảnh cùng lúc; thử lại sau ít giây.".to_string()),
    }
}

/// Lấy ảnh xong mới xếp hàng: lượt quét chỉ bị giữ trong lúc gọi dịch vụ, camera chậm hay ảnh sai không chiếm lượt của lượt đã sẵn sàng.
async fn lay_anh_roi_quet<A, T, P, PFut, C, CFut>(cho: &Semaphore, han: Duration, lay: P, quet: C) -> Result<T, String>
where
    P: FnOnce() -> PFut,
    PFut: Future<Output = Result<A, String>>,
    C: FnOnce(A) -> CFut,
    CFut: Future<Output = Result<T, String>>,
{
    let anh = lay().await?;
    let _giu = lay_luot(cho, han).await?;
    quet(anh).await
}

/// So tên không phân biệt hoa thường và dấu tiếng Việt.
fn khoa_ten(ten: &str) -> String {
    ten.to_lowercase().chars().filter_map(|c| Some(match c {
        'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ằ' | 'ắ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ầ' | 'ấ' | 'ẩ' | 'ẫ' | 'ậ' => 'a',
        'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ề' | 'ế' | 'ể' | 'ễ' | 'ệ' => 'e',
        'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' => 'i',
        'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ồ' | 'ố' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ờ' | 'ớ' | 'ở' | 'ỡ' | 'ợ' => 'o',
        'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ừ' | 'ứ' | 'ử' | 'ữ' | 'ự' => 'u',
        'ỳ' | 'ý' | 'ỷ' | 'ỹ' | 'ỵ' => 'y',
        'đ' => 'd',
        '\u{300}' | '\u{301}' | '\u{302}' | '\u{303}' | '\u{306}' | '\u{309}' | '\u{31b}' | '\u{323}' => return None,
        _ => c,
    })).collect()
}

impl NhinNha {
    fn tep(&self) -> String {
        format!("bi_mat/mo-dun/{}/so.json", self.id)
    }

    fn doc_so(&self) -> Result<So, String> {
        let st = &self.nha.0;
        match doc_tep_bi_mat_rel_json(&st.cau_hinh, &self.tep(), st.bo_giai_ma.as_ref())? {
            Some(v) => serde_json::from_value(v).map_err(|_| "Sổ khuôn mặt bị hỏng; giữ nguyên tệp, chưa ghi gì.".into()),
            None => Ok(So::default()),
        }
    }

    /// Đọc, sửa, dọn hạn rồi ghi trong một lượt khoá, không chờ mạng bên trong. Lúc cài lại có hai bản module cùng sống nên khoá chung.
    fn sua_so<R>(&self, f: impl FnOnce(&mut So, f64) -> Result<R, String>) -> Result<R, String> {
        static KHOA: Mutex<()> = Mutex::new(());
        let _giu = KHOA.lock().unwrap_or_else(PoisonError::into_inner);
        let luc = unix_now_secs() as f64;
        let cu = self.doc_so()?;
        let mut moi = cu.clone();
        let ra = f(&mut moi, luc)?;
        moi.don(&self.muc, luc);
        if moi != cu {
            let v = serde_json::to_value(&moi).map_err(|_| "Không ghi được sổ khuôn mặt.")?;
            ghi_tep_bi_mat_rel_json(&self.nha.0.cau_hinh, &self.tep(), &v, false).map_err(|e| e.to_string())?;
        }
        Ok(ra)
    }

    async fn mo_hinh(&self) -> Result<Value, String> {
        let v = self.dich_vu.goi_tho(Method::GET, "/suc-khoe", cach_goi_noi_bo(Duration::from_secs(10), 64 * 1024), |yc| yc).await?.json();
        if v["yolo"]["model"].is_string() { Ok(v) } else { Err("Địa chỉ này không phải dịch vụ nhìn.".into()) }
    }

    async fn camera_chup_duoc(&self) -> Result<Vec<Map<String, Value>>, String> {
        let ds = self.nha.thiet_bi().await.map_err(|_| "Không đọc được danh sách camera.")?.0;
        Ok(ds.into_iter().filter(|m| cac_hanh_dong_ho_tro(&m["tinh_nang"]).iter().any(|h| h == "chup")).collect())
    }

    async fn cac_camera(&self) -> String {
        // Đọc hỏng khác với chưa có camera: không khuyên cài module khi lỗi nằm ở việc đọc danh sách.
        let ds = self.camera_chup_duoc().await.map(|co| co.iter().map(|m| format!("{} ({})", m["id"].as_str().unwrap_or(""), m["ten"].as_str().unwrap_or(""))).collect());
        mo_ta_camera(ds)
    }

    /// Ảnh người dùng gửi, hoặc chụp ngay từ camera của nhà.
    async fn lay_anh(&self, ts: &Map<String, Value>) -> Result<String, String> {
        let chu = |k: &str| ts.get(k).and_then(Value::as_str).map_or("", str::trim);
        let (anh, cam) = (chu("anh_base64"), chu("camera"));
        let b64: String = match (anh.is_empty(), cam.is_empty()) {
            (false, true) => anh.rsplit("base64,").next().unwrap_or(anh).split_whitespace().collect(),
            (true, false) => {
                let v = self.nha.lam(&self.id, cam, "chup", &Map::new()).await;
                let v = match v {
                    Ok(v) => v,
                    Err(e) => return Err(format!("Không chụp được «{}»: {e}. {}", sach(cam, 80), self.cac_camera().await)),
                };
                v["trang_thai_moi"]["anh_base64"].as_str().ok_or("Thiết bị này không trả về ảnh.")?.to_string()
            }
            (true, true) => return Err(format!("Cần một ảnh hoặc mã camera. {}", self.cac_camera().await)),
            (false, false) => return Err("Chỉ gửi ảnh hoặc chọn camera, không cả hai.".into()),
        };
        if b64.len() > TRAN_ANH_B64 {
            return Err("Ảnh lớn quá 10 MB.".into());
        }
        STANDARD.decode(&b64).map_err(|_| "Ảnh không phải base64 hợp lệ.")?;
        Ok(b64)
    }

    async fn quet(&self, ts: &Map<String, Value>, nhan_mat: bool) -> Result<(Value, String), String> {
        lay_anh_roi_quet(
            &self.cho,
            HET_GIO,
            || async {
                let anh = tokio::time::timeout(HET_GIO, self.lay_anh(ts)).await.map_err(|_| "Quá hạn lấy ảnh.")??;
                // Lấy mốc khi đã nhận ảnh, trước khi quét.
                Ok::<_, String>((anh, ghi_iso_utc_secs(unix_now_secs())))
            },
            |(anh, luc)| async move {
                let than = json!({"anh_b64": anh, "nhan_mat": nhan_mat});
                let v = self.dich_vu.goi_tho(Method::POST, "/quet", cach_goi_noi_bo(HET_GIO, 4 * 1024 * 1024), |yc| yc.json(&than)).await.map_err(|e| {
                    if e.contains("anh_sai") { "Dịch vụ không đọc được ảnh này.".into() } else { e }
                })?.json();
                if v["vat_the"].is_array() && v["mat"].is_array() { Ok::<_, String>((v, luc)) } else { Err("Dịch vụ nhìn trả lời không đúng khuôn.".into()) }
            },
        )
        .await
    }

    async fn mat_trong_anh(&self, ts: &Map<String, Value>) -> Result<(Vec<Mat>, String), String> {
        let (mut v, luc) = self.quet(ts, true).await?;
        let mat = serde_json::from_value(v["mat"].take()).map_err(|_| "Dịch vụ nhìn trả lời không đúng khuôn.")?;
        Ok((mat, luc))
    }

    async fn nhan_trong_anh(&self, ts: &Map<String, Value>, ghi_so: bool) -> Result<(Vec<Value>, String), String> {
        let (mat, luc_chup) = self.mat_trong_anh(ts).await?;
        let cam = ts.get("camera").and_then(Value::as_str).map_or("", str::trim);
        let ds = if ghi_so {
            self.sua_so(|so, luc| Ok(so.nhan(mat, cam, &self.muc, luc)))?
        } else {
            // Đọc sổ sau khi quét, không trả mã mặt lạ từ bản sao không lưu.
            let mut ds = self.doc_so()?.nhan(mat, cam, &self.muc, unix_now_secs() as f64);
            for m in &mut ds {
                if let Some(m) = m.as_object_mut() {
                    m.remove("mat_la_id");
                }
            }
            ds
        };
        Ok((ds, luc_chup))
    }

    async fn tim_tren_camera(&self, cam: &str, ten: &str) -> Value {
        let mut ts = Map::new();
        ts.insert("camera".into(), json!(cam));
        let Ok((mut ds, luc)) = self.nhan_trong_anh(&ts, false).await else {
            return json!({"camera": cam, "ok": false, "loi": "không xem được"});
        };
        if !ten.is_empty() {
            ds.retain(|m| m["ten"].as_str().is_some_and(|t| khoa_ten(t) == ten));
        }
        let tom_tat = if !ten.is_empty() && ds.is_empty() { "không thấy người cần tìm".into() } else { ke_nguoi(&ds) };
        json!({"camera": cam, "ok": true, "luc_chup": luc, "tom_tat": tom_tat, "mat": ds})
    }

    async fn tim_nguoi(&self, ten: &str) -> Result<Value, String> {
        let ten = if ten.is_empty() {
            String::new()
        } else {
            let ten = khoa_ten(&doc_ten(ten)?);
            let nguoi = json!(self.doc_so()?.xem_nguoi());
            if ten.is_empty() || !nguoi.as_array().is_some_and(|ds| ds.iter().any(|m| m["ten"].as_str().is_some_and(|t| khoa_ten(t) == ten))) {
                return Err("Tên người cần tìm không có trong sổ khuôn mặt.".into());
            }
            ten
        };
        let camera = self.camera_chup_duoc().await?;
        let ds: Vec<&str> = camera.iter().filter_map(|m| m["id"].as_str()).filter(|id| !id.is_empty()).collect();
        if ds.is_empty() {
            return Err("Chưa có camera nào chụp được: cài module Camera nhà và bật «cho AI xem».".into());
        }
        // Bốn lượt cùng lấy camera tiếp theo, không chờ camera chậm hết hạn mới xem tiếp.
        let tiep = Mutex::new(ds.iter().copied().enumerate());
        let xem = async || {
            let mut ra = Vec::new();
            loop {
                let muc = tiep.lock().unwrap_or_else(PoisonError::into_inner).next();
                let Some((i, cam)) = muc else { break };
                ra.push((i, self.tim_tren_camera(cam, &ten).await));
            }
            ra
        };
        let (mut ra, b, c, d) = tokio::join!(xem(), xem(), xem(), xem());
        ra.extend(b);
        ra.extend(c);
        ra.extend(d);
        ra.sort_by_key(|m| m.0);
        Self::ket_qua_tim(ra.into_iter().map(|m| m.1).collect())
    }

    fn ket_qua_tim(ra: Vec<Value>) -> Result<Value, String> {
        let duoc = ra.iter().filter(|m| m["ok"] == true).count();
        if duoc == 0 {
            return Err("Không xem được camera nào.".into());
        }
        let mut v = json!({"ok": true, "camera": ra, "rieng_tu": true, "nguon_ngoai": true});
        if duoc < ra.len() {
            v["khong_day_du"] = json!(true);
        }
        Ok(v)
    }

    async fn lam(&self, viec: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        let chu = |k: &str| ts.get(k).and_then(Value::as_str).map_or("", str::trim);
        // Tắt nhận người thì chỉ còn xem vật và xoá dữ liệu.
        if !self.nhan_mat && !matches!(viec, "quet" | "mo_hinh" | "xoa_nguoi" | "xoa_mat_la" | "xoa_tat_ca") {
            return Err("Chưa bật nhận diện khuôn mặt (nhan_mat_bat) trong cấu hình.".into());
        }
        match viec {
            "quet" => {
                let (v, _) = self.quet(ts, false).await?;
                let ds = v["vat_the"].as_array().cloned().unwrap_or_default();
                Ok(json!({"ok": true, "tom_tat": dem_ten(&ds), "vat_the": ds, "nguon_ngoai": true}))
            }
            "mo_hinh" => {
                let v = self.mo_hinh().await?;
                Ok(json!({"ok": true, "yolo": v["yolo"], "khuon_mat": v["khuon_mat"]}))
            }
            "nhan_mat" => {
                let (ds, _) = self.nhan_trong_anh(ts, true).await?;
                Ok(json!({"ok": true, "tom_tat": ke_nguoi(&ds), "mat": ds, "rieng_tu": true, "nguon_ngoai": true}))
            }
            "tim_nguoi" => self.tim_nguoi(chu("ten")).await,
            "day_mat" => {
                let ten = doc_ten(chu("ten"))?;
                let (mat, _) = self.mat_trong_anh(ts).await?;
                self.sua_so(|so, luc| so.day(&ten, mat, &self.muc, luc))
            }
            "danh_sach_nguoi" => Ok(json!({"ok": true, "nguoi": self.doc_so()?.xem_nguoi()})),
            "danh_sach_mat_la" => Ok(json!({"ok": true, "mat_la": self.sua_so(|so, luc| { so.don(&self.muc, luc); Ok(so.xem_mat_la()) })?})),
            "su_kien" => Ok(json!({"ok": true, "su_kien": self.doc_so()?.xem_su_kien()})),
            "doi_ten" => {
                let ten = doc_ten(chu("ten"))?;
                self.sua_so(|so, _| so.doi_ten(chu("nguoi"), &ten))
            }
            "dat_ten_mat_la" => {
                let ten = doc_ten(chu("ten"))?;
                self.sua_so(|so, luc| so.dat_ten_mat_la(chu("mat_la_id"), &ten, luc))
            }
            "bo_qua_mat_la" => self.sua_so(|so, _| so.bo_qua(chu("mat_la_id"))),
            "xoa_nguoi" => self.sua_so(|so, _| so.xoa_nguoi(chu("nguoi"))),
            "xoa_mat_la" => self.sua_so(|so, _| so.xoa_mat_la(chu("mat_la_id"))),
            "xoa_tat_ca" => self.sua_so(|so, _| {
                *so = So::default();
                Ok(json!({"ok": true}))
            }),
            _ => Err("Thiết bị này không có hành động đó.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tim_nguoi_phan_biet_khong_xem_duoc_va_khong_thay_nguoi() {
        let hong = json!({"camera": "gia.hong", "ok": false, "loi": "không xem được"});
        let tot = json!({"camera": "gia.tot", "ok": true, "mat": []});
        assert!(NhinNha::ket_qua_tim(vec![hong.clone(), hong.clone()]).is_err());
        let v = NhinNha::ket_qua_tim(vec![hong.clone(), tot.clone()]).expect("xem được một camera");
        assert_eq!(v["ok"], true);
        assert_eq!(v["khong_day_du"], true);
        assert_eq!(v["camera"], json!([hong, tot]));
        let v = NhinNha::ket_qua_tim(vec![tot]).expect("xem được hết");
        assert_eq!(v["ok"], true);
        assert!(v.get("khong_day_du").is_none());
    }

    #[test]
    fn loi_doc_camera_khong_bien_thanh_chua_co_camera() {
        assert_eq!(mo_ta_camera(Err("Không đọc được danh sách camera.".into())), "Không đọc được danh sách camera.");
        assert!(mo_ta_camera(Ok(Vec::new())).contains("Chưa có camera"));
        assert!(mo_ta_camera(Ok(vec!["cam.cong (Cổng)".into()])).contains("cam.cong"));
    }

    #[tokio::test]
    async fn het_luot_xem_anh_thi_xep_hang_co_han_roi_moi_bao_ban() {
        let cho = Semaphore::new(1);
        let giu = lay_luot(&cho, Duration::from_secs(1)).await.expect("lượt đầu");
        // Chờ quá hạn ngắn mà lượt chưa được nhả thì mới báo bận.
        assert_eq!(
            lay_luot(&cho, Duration::from_millis(10)).await.unwrap_err(),
            "Đang có đủ lượt xem ảnh cùng lúc; thử lại sau ít giây."
        );
        // Lượt đang giữ được nhả kịp trong hạn chờ thì lượt xếp hàng chạy tiếp.
        let nha = async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            drop(giu);
        };
        let ((), luot) = tokio::join!(nha, lay_luot(&cho, Duration::from_secs(1)));
        assert!(luot.is_ok());
    }

    #[tokio::test]
    async fn lay_anh_xong_moi_xep_hang_luot_quet() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let cho = Semaphore::new(1);
        let giu = lay_luot(&cho, Duration::from_secs(1)).await.expect("lượt đầu");
        let da_lay = Arc::new(AtomicBool::new(false));
        let danh_dau = da_lay.clone();
        let viec = lay_anh_roi_quet(
            &cho,
            Duration::from_secs(1),
            || async move {
                danh_dau.store(true, Ordering::SeqCst);
                Ok::<_, String>(())
            },
            |()| async { Ok::<_, String>(7) },
        );
        tokio::pin!(viec);
        // Lượt quét đang bị giữ mà phần lấy ảnh vẫn chạy xong, chỉ phần quét phải chờ.
        assert!(tokio::time::timeout(Duration::from_millis(10), &mut viec).await.is_err());
        assert!(da_lay.load(Ordering::SeqCst), "lấy ảnh không chờ lượt quét");
        drop(giu);
        assert_eq!(viec.await.expect("quét xong"), 7);
    }
}

impl ModuleRust for NhinNha {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async {
            self.mo_hinh().await?;
            if self.nhan_mat {
                let st = &self.nha.0;
                st.xac_thuc_web.ghi_nhat_ky(st, "nhin-nha", "canh_bao", "Lưu cấu hình có bật nhận diện khuôn mặt", BTreeMap::new());
            }
            Ok(Map::new())
        })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async {
            match self.mo_hinh().await {
                Ok(_) => json!({"ok": true, "nhan_mat_bat": self.nhan_mat}),
                Err(e) => json!({"ok": false, "loi": e, "nhan_mat_bat": self.nhan_mat}),
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for NhinNha {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let chu = |mo_ta: &str| json!({"type": "string", "minLength": 1, "maxLength": 200, "description": mo_ta});
        let (ten, nguoi, la) = (chu("Tên người, tối đa 60 ký tự"), chu("Mã hoặc tên người trong sổ"), chu("Mã khuôn mặt lạ, xem ở «danh_sach_mat_la»"));
        let anh = [
            ("camera", chu("Mã thiết bị camera để chụp ngay, ví dụ cam.cong")),
            ("anh_base64", json!({"type": "string", "maxLength": TRAN_ANH_B64, "bi_mat": true, "description": "Hoặc một ảnh JPEG, PNG mã base64"})),
        ];
        let hd = |viec: &str, mo_ta: &str, thuoc: &[(&str, Value)], can: &[&str]| {
            let thuoc: Map<String, Value> = thuoc.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect();
            json!({"hanh_dong": viec, "mo_ta": mo_ta, "chi_quan_tri": true,
                "tham_so": {"type": "object", "required": can, "additionalProperties": false, "properties": thuoc}})
        };
        let muc = |ma: &str, ten: &str, rui_ro: &str, tn: Value| json!({"id": format!("{}.{ma}", self.tien_to), "ten": ten, "loai": "cam_bien", "rui_ro_mac_dinh": rui_ro, "tinh_nang": tn});
        let mut ds = vec![muc("mat", "Mắt nhà", "doc", json!([
            hd("quet", "Trong ảnh hoặc camera đang có những gì", &anh, &[]),
            hd("mo_hinh", "Dịch vụ đang dùng mô hình nào", &[], &[]),
        ]))];
        if self.nhan_mat {
            let day = [anh[0].clone(), anh[1].clone(), ("ten", ten.clone())];
            let tim = [("ten", json!({"type": "string", "maxLength": 60, "bi_mat": true, "description": "Tên người trong sổ, để trống là mọi người"}))];
            let mut tim = hd("tim_nguoi", "Ai đang ở đâu: xem một lần mọi camera của nhà", &tim, &[]);
            tim["rui_ro"] = json!("doc");
            ds.push(muc("nhan_dien", "Nhận người quen", "ghi", json!([
                hd("nhan_mat", "Trong ảnh hoặc camera đang có ai", &anh, &[]),
                tim,
            ])));
            ds.push(muc("so_mat", "Sổ khuôn mặt", "ghi", json!([
                hd("danh_sach_nguoi", "Những người đã dạy", &[], &[]),
                hd("day_mat", "Dạy khuôn mặt một người từ ảnh chỉ có người đó", &day, &["ten"]),
                hd("doi_ten", "Đổi tên một người", &[("nguoi", nguoi.clone()), ("ten", ten.clone())], &["nguoi", "ten"]),
                hd("danh_sach_mat_la", "Những khuôn mặt lạ đã thấy", &[], &[]),
                hd("dat_ten_mat_la", "Khuôn mặt lạ này là ai", &[("mat_la_id", la.clone()), ("ten", ten)], &["mat_la_id", "ten"]),
                hd("bo_qua_mat_la", "Không báo khuôn mặt lạ này nữa", &[("mat_la_id", la.clone())], &["mat_la_id"]),
                hd("su_kien", "Các lần nhận mặt gần đây", &[], &[]),
            ])));
        }
        // Xoá luôn làm được, kể cả khi đã tắt nhận người.
        let xoa = |viec: &str, mo_ta: &str, thuoc: &[(&str, Value)], can: &[&str]| {
            let mut h = hd(viec, mo_ta, thuoc, can);
            // Quản trị hạ mức thiết bị cũng không bỏ được bước đồng ý từng lần.
            h["rui_ro"] = json!("nguy_hiem");
            h
        };
        ds.push(muc("xoa_mat", "Sổ khuôn mặt: xoá", "nguy_hiem", json!([
            xoa("xoa_nguoi", "Xoá một người cùng mọi dữ liệu khuôn mặt của họ", &[("nguoi", nguoi)], &["nguoi"]),
            xoa("xoa_mat_la", "Xoá khuôn mặt lạ, để trống mã là xoá hết", &[("mat_la_id", la)], &[]),
            xoa("xoa_tat_ca", "Xoá toàn bộ sổ khuôn mặt", &[], &[]),
        ])));
        Box::pin(async move { Ok(ds) })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let luc = ghi_iso_utc_secs(unix_now_secs());
            let san = json!({"gia_tri": "san_sang", "don_vi": null, "luc": luc, "hop_le": true});
            let so = || match self.doc_so() {
                Ok(so) => json!({"gia_tri": so.nguoi.len(), "don_vi": "người đã dạy", "luc": luc, "hop_le": true, "so_mat_la": so.so_mat_la()}),
                Err(e) => json!({"gia_tri": null, "don_vi": null, "luc": null, "hop_le": false, "loi": e}),
            };
            let mot = |i: String| {
                let tt = match i.strip_prefix(&self.tien_to)? {
                    ".so_mat" if self.nhan_mat => so(),
                    ".mat" | ".xoa_mat" => san.clone(),
                    ".nhan_dien" if self.nhan_mat => san.clone(),
                    _ => return None,
                };
                Some((i, tt))
            };
            Ok(ids.into_iter().filter_map(mot).collect())
        })
    }

    fn thuc_hien(&self, _: String, viec: String, ts: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { Ok(self.lam(&viec, &ts).await.unwrap_or_else(|e| json!({"ok": false, "loi": e}))) })
    }
}
