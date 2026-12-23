//! khoa-cua — khoá cửa Tuya qua đám mây (bản Rust của `modules/khoa-cua`).
//!
//! Hàng rào: điều khiển mặc định tắt; mọi hành động đều `chi_quan_tri` (lõi chặn khoá khách, không cho cả vào hàng chờ);
//! mở và đóng cần `xac_nhan` mỗi lần; mở còn cần mã dùng một lần, sống 120 giây, do `chuan_bi_mo` cấp. Lõi ghi nhật ký ý định
//! kèm tên người gọi trước khi module chạm thiết bị, và ghi kết quả sau đó.
//!
//! Khác bản Python, có chủ ý:
//! - `lock_motor_state = true` là ĐANG MỞ theo tài liệu Tuya; bản Python hiểu ngược, tức báo «đã khoá» khi cửa đang mở;
//! - đọc nhật ký hỏng thì nói hỏng, không trả danh sách rỗng như thể không ai mở cửa;
//! - `lenh_mo` nhận thêm chữ «ve»: mở theo đường xin vé của Tuya, dành cho khoá không nhận lệnh thường;
//! - giờ mở cửa gần nhất không nằm trong trạng thái, vì khoá khách có quyền đọc thiết bị xem được trạng thái.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{Map, Value, json};

use super::tuya_may::{TuyaMay, ma_hop_le};
use super::{BoiCanh, BoxFuture, ModuleRust, sach};
use crate::crypto::so_bang_thoi_gian_hang;
use crate::kho::ghi_nguyen_tu_quyen;
use crate::kho_web::sinh_token;
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};


const MA_SONG: Duration = Duration::from_secs(120);
const DEM_TRANG_THAI: Duration = Duration::from_secs(10);
const SO_TEN_TOI_DA: usize = 500;

/// Cách mở theo mã của Tuya; mã lạ thì hiện nguyên mã.
const CACH_MO: [(&str, &str); 11] = [
    ("fingerprint", "vân tay"),
    ("face", "khuôn mặt"),
    ("password", "mật khẩu"),
    ("card", "thẻ từ"),
    ("key", "chìa cơ"),
    ("temporary", "mã tạm"),
    ("dynamic", "mã động"),
    ("hand", "bàn tay"),
    ("finger_vein", "tĩnh mạch ngón"),
    ("phone", "điện thoại"),
    ("app", "điện thoại"),
];

enum Lenh {
    ChuaKhai,
    Ve,
    Gui(Value),
}

impl Lenh {
    fn doc(bc: &BoiCanh<'_>, truong: &str, co_ve: bool) -> Result<Self, String> {
        let tho = bc.chu(truong);
        if tho.is_empty() {
            return Ok(Self::ChuaKhai);
        }
        if co_ve && tho.eq_ignore_ascii_case("ve") {
            return Ok(Self::Ve);
        }
        serde_json::from_str::<Value>(tho)
            .ok()
            .filter(|v| v.as_array().is_some_and(|a| !a.is_empty() && a.iter().all(|l| l["code"].is_string())))
            .map(Self::Gui)
            .ok_or_else(|| format!("«{truong}» phải là mảng JSON các lệnh, ví dụ [{{\"code\":\"…\",\"value\":true}}]."))
    }
}

struct KhoaCua {
    id: String,
    tien_to: String,
    may: TuyaMay,
    ma: String,
    diem_trang_thai: String,
    dieu_khien: bool,
    lenh_mo: Lenh,
    lenh_dong: Lenh,
    tep_ten: PathBuf,
    /// Mã xác nhận đang chờ; chỉ một mã sống tại một thời điểm.
    ma_mo: Mutex<Option<(String, Instant)>>,
    khoa_ten: Mutex<()>,
    dem: Mutex<Option<(Instant, Value)>>,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let may = TuyaMay::tu_cau_hinh(bc)?.ok_or("Cần Access ID và Access Secret của dự án Tuya.")?;
    let ma = bc.chu("ma_thiet_bi");
    if !ma_hop_le(ma) {
        return Err("Mã thiết bị khoá chỉ gồm chữ, số, «-», «_», tối đa 64 ký tự.".into());
    }
    let diem = bc.chu("ma_dp_trang_thai");
    Ok(Arc::new(KhoaCua {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        may,
        ma: ma.into(),
        diem_trang_thai: if diem.is_empty() { "lock_motor_state" } else { diem }.into(),
        dieu_khien: bc.chu("cho_phep_dieu_khien").eq_ignore_ascii_case("bat"),
        lenh_mo: Lenh::doc(bc, "lenh_mo", true)?,
        lenh_dong: Lenh::doc(bc, "lenh_dong", false)?,
        tep_ten: bc.thu_muc.join("so-ten.json"),
        ma_mo: Mutex::default(),
        khoa_ten: Mutex::default(),
        dem: Mutex::default(),
    }))
}

fn mo_ta_ma(ma: &str) -> String {
    let (cach, so) = ma.split_once('#').unwrap_or((ma, ""));
    let ten = CACH_MO.iter().find(|(c, _)| *c == cach).map_or(cach, |(_, t)| t);
    format!("{ten} số {so}")
}

impl KhoaCua {
    async fn doc_khoa(&self) -> Result<&'static str, String> {
        let v = self.may.goi(Method::GET, &format!("/v2.0/cloud/thing/{}/shadow/properties", self.ma), None).await?;
        let diem = v["properties"].as_array().into_iter().flatten().find(|p| p["code"] == json!(self.diem_trang_thai));
        match diem.map(|p| &p["value"]) {
            Some(Value::Bool(true)) => Ok("mo"),
            Some(Value::Bool(false)) => Ok("khoa"),
            Some(_) => Err(format!("điểm «{}» không phải kiểu đúng/sai", self.diem_trang_thai)),
            None => Err(format!("khoá không có điểm «{}»", self.diem_trang_thai)),
        }
    }

    async fn trang_thai_khoa(&self) -> Value {
        let cu = self.dem.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some((luc, v)) = cu
            && luc.elapsed() < DEM_TRANG_THAI
        {
            return v;
        }
        let luc = ghi_iso_utc_secs(unix_now_secs());
        let v = match self.doc_khoa().await {
            Ok(gt) => json!({"gia_tri": gt, "hop_le": true, "luc": luc}),
            Err(e) => json!({"gia_tri": "chua_ro", "hop_le": false, "mat_ket_noi": true, "luc": luc, "loi": format!("Không đọc được: {e}")}),
        };
        *self.dem.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), v.clone()));
        v
    }

    fn doc_so_ten(&self) -> Result<Map<String, Value>, String> {
        match std::fs::read(&self.tep_ten) {
            Ok(b) => serde_json::from_slice(&b).map_err(|_| "Sổ tên bị hỏng, không đọc được.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
            Err(_) => Err("Không đọc được sổ tên.".into()),
        }
    }

    fn sua_so_ten(&self, sua: impl FnOnce(&mut Map<String, Value>) -> Result<(), String>) -> Result<Value, String> {
        let _giu = self.khoa_ten.lock().unwrap_or_else(PoisonError::into_inner);
        let mut so = self.doc_so_ten()?;
        sua(&mut so)?;
        ghi_nguyen_tu_quyen(&self.tep_ten, Value::Object(so).to_string().as_bytes(), 0o600).map_err(|_| "Không ghi được sổ tên.")?;
        Ok(json!({"ok": true}))
    }

    async fn nhat_ky(&self, so_ngay: u64) -> Result<Value, String> {
        let nay = unix_now_secs() * 1000;
        let tu = nay - so_ngay as i64 * 86_400_000;
        let duong = format!("/v1.0/devices/{}/door-lock/open-logs?end_time={nay}&page_no=1&page_size=50&start_time={tu}", self.ma);
        let v = self.may.goi(Method::GET, &duong, None).await?;
        let so_ten = self.doc_so_ten()?;
        let mut muc: Vec<(i64, String, Value)> = Vec::new();
        for l in v["logs"].as_array().into_iter().flatten() {
            let cach = l["status"]["code"].as_str().unwrap_or("").trim_start_matches("unlock_");
            let so = match &l["status"]["value"] {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => continue,
            };
            let Some(ms) = l["time"].as_i64().or_else(|| l["update_time"].as_i64()).filter(|_| !cach.is_empty()) else { continue };
            let ma = sach(&format!("{cach}#{so}"), 64);
            // Tuya có lúc ghi một lần mở thành hai dòng cách nhau vài giây.
            if muc.iter().any(|(m, k, _)| *k == ma && (m - ms).abs() < 5000) {
                continue;
            }
            let ten_tuya = [&l["unlock_name"], &l["nick_name"]].into_iter().find_map(|t| t.as_str().filter(|t| !t.is_empty()));
            let ten = ten_tuya.or_else(|| so_ten.get(&ma)?["ten"].as_str()).map(|t| sach(t, 40));
            let dong = json!({"ma": ma, "ten": ten, "hien_thi": mo_ta_ma(&ma), "luc": ghi_iso_utc_secs(ms / 1000)});
            muc.push((ms, ma, dong));
        }
        muc.sort_by_key(|m| std::cmp::Reverse(m.0));
        let muc: Vec<Value> = muc.into_iter().map(|m| m.2).collect();
        Ok(json!({"ok": true, "so_ngay": so_ngay, "muc": muc}))
    }

    /// Mã đúng hay sai đều bị huỷ sau một lần thử.
    fn dung_ma(&self, thu: &str) -> Result<(), String> {
        let giu = self.ma_mo.lock().unwrap_or_else(PoisonError::into_inner).take();
        match giu {
            Some((ma, den)) if so_bang_thoi_gian_hang(ma.as_bytes(), thu.as_bytes()) => {
                if Instant::now() < den { Ok(()) } else { Err("Mã xác nhận đã hết hạn; gọi lại «chuan_bi_mo».".into()) }
            }
            _ => Err("Mã xác nhận không đúng; gọi lại «chuan_bi_mo», mỗi mã chỉ dùng một lần.".into()),
        }
    }

    async fn gui(&self, lenh: &Lenh, truong: &str) -> Result<Value, String> {
        let kq = match lenh {
            Lenh::ChuaKhai => return Err(format!("Chưa khai «{truong}» trong cấu hình.")),
            Lenh::Gui(l) => {
                let duong = format!("/v1.0/iot-03/devices/{}/commands", self.ma);
                self.may.goi(Method::POST, &duong, Some(&json!({"commands": l}))).await
            }
            Lenh::Ve => self.mo_bang_ve().await,
        };
        // Kể cả khi hỏng: lệnh có thể đã tới khoá, lượt xem kế tiếp phải hỏi lại.
        *self.dem.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if kq? == json!(false) {
            return Err("Tuya không xác nhận lệnh; xem lại trạng thái khoá.".into());
        }
        // Tuya nhận lệnh chưa có nghĩa then đã chạy, nên không báo trạng thái mới ở đây.
        Ok(json!({"ok": true, "thong_bao": "Tuya đã nhận lệnh; xem trạng thái khoá để biết cửa đã đổi chưa."}))
    }

    async fn mo_bang_ve(&self) -> Result<Value, String> {
        let goc = format!("/v1.0/devices/{}/door-lock", self.ma);
        let ve = self.may.goi(Method::POST, &format!("{goc}/password-ticket"), None).await?;
        let ve = ve["ticket_id"].as_str().ok_or("Tuya không cấp vé mở khoá.")?;
        self.may.goi(Method::POST, &format!("{goc}/password-free/open-door"), Some(&json!({"ticket_id": ve}))).await
    }

    async fn chay(&self, id: &str, hanh_dong: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        let chu = |k: &str| ts.get(k).and_then(Value::as_str).map_or("", str::trim);
        let duoi = id.strip_prefix(&self.tien_to).and_then(|d| d.strip_prefix('.')).unwrap_or("");
        match (duoi, hanh_dong) {
            ("khoa_chinh", _) if !self.dieu_khien => Err("Điều khiển khoá đang tắt trong cấu hình module.".into()),
            ("khoa_chinh", "chuan_bi_mo") => {
                let ma = sinh_token();
                *self.ma_mo.lock().unwrap_or_else(PoisonError::into_inner) = Some((ma.clone(), Instant::now() + MA_SONG));
                Ok(json!({"ok": true, "ma_xac_nhan": ma, "het_han_giay": MA_SONG.as_secs()}))
            }
            ("khoa_chinh", "mo_khoa") => {
                self.dung_ma(chu("ma_xac_nhan"))?;
                self.gui(&self.lenh_mo, "lenh_mo").await
            }
            ("khoa_chinh", "dong_khoa") => self.gui(&self.lenh_dong, "lenh_dong").await,
            ("nhat_ky", "xem_nhat_ky") => {
                self.nhat_ky(ts.get("so_ngay").and_then(Value::as_u64).unwrap_or(2).clamp(1, 30)).await
            }
            ("nhat_ky", "dat_ten_ma") => {
                let (ma, ten) = (sach(chu("ma"), 64), sach(chu("ten"), 40));
                if !ma.contains('#') || ten.is_empty() {
                    return Err("«ma» phải có dạng «cách#số» và «ten» không được trống.".into());
                }
                self.sua_so_ten(|so| {
                    if so.len() >= SO_TEN_TOI_DA && !so.contains_key(&ma) {
                        return Err("Sổ tên đã đầy.".into());
                    }
                    so.insert(ma, json!({"ten": ten}));
                    Ok(())
                })
            }
            ("nhat_ky", "xoa_ten_ma") => self.sua_so_ten(|so| {
                so.remove(&sach(chu("ma"), 64));
                Ok(())
            }),
            _ => Err("Khoá cửa không có hành động này.".into()),
        }
    }
}

impl ModuleRust for KhoaCua {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move { self.doc_khoa().await.map(|_| Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            match self.may.kiem().await {
                Ok(()) => json!({"ok": true, "dieu_khien": self.dieu_khien}),
                Err(e) => json!({"ok": false, "loi": e}),
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for KhoaCua {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        let hd = |ma: &str, mo_ta: &str, bat_buoc: &[&str], truong: Value| {
            json!({"hanh_dong": ma, "mo_ta": mo_ta, "chi_quan_tri": true,
                "tham_so": {"type": "object", "required": bat_buoc, "additionalProperties": false, "properties": truong}})
        };
        // Quản trị có hạ mức rủi ro của cả ổ khoá thì mở và đóng vẫn phải xác nhận từng lần.
        let nguy_hiem = |mut h: Value| {
            h["rui_ro"] = json!("nguy_hiem");
            h
        };
        let ma = json!({"type": "string", "minLength": 3, "maxLength": 64, "description": "Mã trong nhật ký, ví dụ fingerprint#11."});
        let khoa = if self.dieu_khien {
            json!([
                hd("chuan_bi_mo", "Lấy mã xác nhận dùng một lần cho lần mở kế tiếp (sống 120 giây)", &[], json!({})),
                nguy_hiem(hd("mo_khoa", "Mở khoá cửa", &["ma_xac_nhan"],
                    json!({"ma_xac_nhan": {"type": "string", "minLength": 16, "maxLength": 128, "bi_mat": true, "lay_tu": "chuan_bi_mo"}}))),
                nguy_hiem(hd("dong_khoa", "Khoá cửa lại", &[], json!({}))),
            ])
        } else {
            json!([])
        };
        let nhat_ky = json!([
            hd("xem_nhat_ky", "Xem ai mở cửa gần đây", &[], json!({"so_ngay": {"type": "integer", "minimum": 1, "maximum": 30}})),
            hd("dat_ten_ma", "Đặt tên người cho một mã mở", &["ma", "ten"],
                json!({"ma": ma, "ten": {"type": "string", "minLength": 1, "maxLength": 40}})),
            hd("xoa_ten_ma", "Xoá tên đã đặt cho một mã mở", &["ma"], json!({"ma": ma})),
        ]);
        let ds = vec![
            json!({"id": format!("{}.khoa_chinh", self.tien_to), "ten": "Khoá cửa chính", "loai": "khoa_cua", "khu": "cong_vao",
                "tinh_nang": khoa, "rui_ro_mac_dinh": "nguy_hiem"}),
            json!({"id": format!("{}.nhat_ky", self.tien_to), "ten": "Nhật ký khoá cửa", "loai": "cam_bien", "khu": "cong_vao",
                "tinh_nang": nhat_ky, "rui_ro_mac_dinh": "doc"}),
        ];
        Box::pin(std::future::ready(Ok(ds)))
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let mut ra = BTreeMap::new();
            for id in ids {
                let v = match id.strip_prefix(&self.tien_to) {
                    Some(".khoa_chinh") => self.trang_thai_khoa().await,
                    Some(".nhat_ky") => json!({"gia_tri": "Bấm để xem", "hop_le": true}),
                    _ => continue,
                };
                ra.insert(id, v);
            }
            Ok(ra)
        })
    }

    fn thuc_hien(&self, id: String, hanh_dong: String, tham_so: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            Ok(self.chay(&id, &hanh_dong, &tham_so).await.unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}
