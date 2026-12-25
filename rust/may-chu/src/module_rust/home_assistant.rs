//! home-assistant — thiết bị nhà qua REST API của Home Assistant (bản Rust của `modules/home-assistant`).
//!
//! Đọc `GET /api/states`, điều khiển `POST /api/services/<miền>/<dịch vụ>`, lấy khu vực qua `POST /api/template`.
//! - Miền và dịch vụ gửi đi lấy từ bảng [`hanh_dong_cua`], không ghép từ chữ người dùng. Miền chạy mã tuỳ ý (script, automation,
//!   shell_command…) không có trong bảng nên không điều khiển được, kể cả khi quản trị ghi vào «nhóm được điều khiển».
//! - Chỉ điều khiển thực thể Home Assistant đang liệt kê.
//! - Tên, đơn vị từ Home Assistant là dữ liệu không tin: bỏ ký tự điều khiển, cắt độ dài.
//!
//! Khác bản Python, có chủ ý:
//! - `/api/template` trả VĂN BẢN chứ không phải JSON `{"result"}`; bản Python đọc sai nên khu vực luôn trống;
//! - miền ngoài nhóm được phép thì không khai hành động nào, thay vì khai ra rồi từ chối lúc bấm;
//! - công tắc nằm chung máy với camera, báo động hay khoá (tắt ghi hình, tắt phát hiện…) là việc nguy hiểm, phải duyệt;
//! - thiết bị đang mất kết nối thì báo lỗi (Home Assistant trả 200 dù không làm gì);
//! - không lấy được danh sách thì báo lỗi, không trả danh sách rỗng như thể nhà không có thiết bị.
//!
//! Chưa có: khớp câu nói với thiết bị (`khop_nhanh.py`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;

use super::loa::{CachPhat, LenhNhac, Loa, LoaDangPhat};
use super::{BoiCanh, BoxFuture, CachGoi, LoiGoi, ModuleRust, PhamVi, TraVe, goi_http, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, parse_iso_utc_secs, unix_now_secs};

const SO_THUC_THE_TOI_DA: usize = 5000;
const DEM_TRANG_THAI: Duration = Duration::from_secs(20);
const DEM_KHU: Duration = Duration::from_secs(600);
const DEM_KHU_KHI_LOI: Duration = Duration::from_secs(60);
const NHOM_MAC_DINH: &str = "light,switch,fan,scene,media_player,input_boolean,climate";
/// Mỗi khu vực một dòng JSON `["tên khu", ["entity_id", …]]`; rồi mỗi máy an ninh một dòng `["entity_id", …]` gồm mọi thực thể của máy
/// đó, và một dòng `true` ở cuối để biết đã đọc hết. Mẫu cố định, không ghép chữ từ ngoài vào.
const MAU_KHU: &str = "{% for a in areas() %}{{ [area_name(a), area_entities(a) | list] | to_json }}\n{% endfor %}\
{% for m in ['camera', 'alarm_control_panel', 'lock'] %}{% for s in states[m] %}{% set d = device_id(s.entity_id) %}\
{% if d %}{{ device_entities(d) | list | to_json }}\n{% endif %}{% endfor %}{% endfor %}true\n";
/// Tích hợp phát YouTube/Zing trong Home Assistant (kho TriTue2011/youtube) và mẫu lấy mã cấu hình của nó.
const TICH_HOP_NHAC: &str = "tritue_youtube_player";
const MAU_TRINH_PHAT: &str =
    "{{ integration_entities('tritue_youtube_player') | map('config_entry_id') | reject('none') | unique | list | to_json }}";
/// Tích hợp giải xong luồng rồi mới trả lời.
const CHO_PHAT_NHAC: Duration = Duration::from_secs(100);
/// Bit «tua được» trong `supported_features` của `media_player`.
const TUA_DUOC: u64 = 2;

/// Tham số số học duy nhất của một hành động.
struct ThamSo {
    ten: &'static str,
    truong_ha: &'static str,
    /// `None`: biên lấy từ `min_temp`/`max_temp` của chính thiết bị.
    bien: Option<(f64, f64)>,
    nguyen: bool,
    /// Nhân với số này trước khi gửi (âm lượng 0–100 thành 0–1).
    he_so: f64,
}

struct HanhDong {
    ma: &'static str,
    mo_ta: &'static str,
    dich_vu: &'static str,
    tham_so: Option<ThamSo>,
}

const fn hd(ma: &'static str, mo_ta: &'static str, dich_vu: &'static str) -> HanhDong {
    HanhDong { ma, mo_ta, dich_vu, tham_so: None }
}

const DAT_NHIET_DO: HanhDong = HanhDong {
    ma: "dat_nhiet_do",
    mo_ta: "Đặt nhiệt độ",
    dich_vu: "set_temperature",
    tham_so: Some(ThamSo { ten: "muc", truong_ha: "temperature", bien: None, nguyen: false, he_so: 1.0 }),
};

fn hanh_dong_cua(mien: &str) -> &'static [HanhDong] {
    match mien {
        "light" => {
            const DS: &[HanhDong] = &[
                hd("bat", "Bật đèn", "turn_on"),
                hd("tat", "Tắt đèn", "turn_off"),
                HanhDong {
                    ma: "chinh_sang",
                    mo_ta: "Chỉnh độ sáng 0–100",
                    dich_vu: "turn_on",
                    tham_so: Some(ThamSo {
                        ten: "muc_sang",
                        truong_ha: "brightness_pct",
                        bien: Some((0.0, 100.0)),
                        nguyen: true,
                        he_so: 1.0,
                    }),
                },
            ];
            DS
        }
        "switch" | "fan" | "input_boolean" => {
            const DS: &[HanhDong] = &[hd("bat", "Bật", "turn_on"), hd("tat", "Tắt", "turn_off")];
            DS
        }
        "scene" => {
            const DS: &[HanhDong] = &[hd("kich_hoat", "Kích hoạt cảnh", "turn_on")];
            DS
        }
        "media_player" => {
            const DS: &[HanhDong] = &[
                hd("phat", "Phát", "media_play"),
                hd("tam_dung", "Tạm dừng", "media_pause"),
                hd("dung", "Dừng", "media_stop"),
                HanhDong {
                    ma: "chinh_am_luong",
                    mo_ta: "Chỉnh âm lượng 0–100",
                    dich_vu: "volume_set",
                    tham_so: Some(ThamSo {
                        ten: "muc",
                        truong_ha: "volume_level",
                        bien: Some((0.0, 100.0)),
                        nguyen: true,
                        he_so: 0.01,
                    }),
                },
                HanhDong {
                    ma: "tua",
                    mo_ta: "Tua tới giây chọn",
                    dich_vu: "media_seek",
                    tham_so: Some(ThamSo {
                        ten: "giay",
                        truong_ha: "seek_position",
                        bien: Some((0.0, 86_400.0)),
                        nguyen: true,
                        he_so: 1.0,
                    }),
                },
            ];
            DS
        }
        "climate" => {
            const DS: &[HanhDong] = &[DAT_NHIET_DO];
            DS
        }
        "cover" => {
            const DS: &[HanhDong] =
                &[hd("mo", "Mở", "open_cover"), hd("dong", "Đóng", "close_cover"), hd("dung", "Dừng", "stop_cover")];
            DS
        }
        "lock" => {
            const DS: &[HanhDong] = &[hd("khoa", "Khoá", "lock"), hd("mo_khoa", "Mở khoá", "unlock")];
            DS
        }
        "alarm_control_panel" => {
            const DS: &[HanhDong] = &[
                hd("kich_hoat", "Kích hoạt báo động", "alarm_arm_away"),
                hd("tat_che_do", "Tắt báo động", "alarm_disarm"),
            ];
            DS
        }
        "water_heater" => {
            const DS: &[HanhDong] = &[
                hd("bat", "Bật bình nóng lạnh", "turn_on"),
                hd("tat", "Tắt bình nóng lạnh", "turn_off"),
                DAT_NHIET_DO,
            ];
            DS
        }
        "valve" => {
            const DS: &[HanhDong] = &[hd("mo", "Mở van", "open_valve"), hd("dong", "Đóng van", "close_valve")];
            DS
        }
        _ => &[],
    }
}

/// Mức rủi ro theo CẤU TRÚC (miền và `device_class`), không theo tên thiết bị.
fn rui_ro(mien: &str, device_class: &str) -> &'static str {
    match mien {
        "lock" | "alarm_control_panel" | "water_heater" | "valve" => "nguy_hiem",
        "cover" if matches!(device_class, "garage" | "gate" | "door") => "nguy_hiem",
        _ if hanh_dong_cua(mien).is_empty() => "doc",
        _ => "ghi",
    }
}

fn tua_duoc(attrs: &Value) -> bool {
    attrs["supported_features"].as_u64().unwrap_or(0) & TUA_DUOC != 0
}

/// Hành động dùng được trên đúng thiết bị này, kèm biên của tham số.
fn hanh_dong_duoc(mien: &str, attrs: &Value) -> Vec<(&'static HanhDong, Option<(f64, f64)>)> {
    // Đèn chỉ bật/tắt khai duy nhất chế độ «onoff»: chỉnh sáng không có tác dụng.
    let chi_bat_tat = attrs["supported_color_modes"]
        .as_array()
        .is_some_and(|a| !a.is_empty() && a.iter().all(|m| m == "onoff"));
    hanh_dong_cua(mien)
        .iter()
        .filter_map(|h| {
            let Some(t) = &h.tham_so else { return Some((h, None)) };
            if t.truong_ha == "brightness_pct" && chi_bat_tat || t.truong_ha == "seek_position" && !tua_duoc(attrs) {
                return None;
            }
            let bien = t.bien.or_else(|| Some((attrs["min_temp"].as_f64()?, attrs["max_temp"].as_f64()?)))?;
            Some((h, Some(bien)))
        })
        .collect()
}

fn khai_hanh_dong(h: &HanhDong, bien: Option<(f64, f64)>) -> Value {
    let mut ra = json!({"hanh_dong": h.ma, "mo_ta": h.mo_ta});
    if let (Some(t), Some((duoi, tren))) = (&h.tham_so, bien) {
        let mo_ta = format!("Từ {duoi} đến {tren}");
        let thuoc_tinh = if t.nguyen {
            json!({"type": "integer", "minimum": duoi as i64, "maximum": tren as i64, "description": mo_ta})
        } else {
            json!({"type": "number", "minimum": duoi, "maximum": tren, "description": mo_ta})
        };
        ra["tham_so"] = json!({
            "type": "object", "required": [t.ten], "additionalProperties": false, "properties": {t.ten: thuoc_tinh},
        });
    }
    ra
}

/// Thân gửi dịch vụ. Lõi đã kiểm theo lược đồ; kiểm lại ở đây vì biên có thể đổi giữa lúc xin và lúc được duyệt.
fn than_dich_vu(eid: &str, h: &HanhDong, bien: Option<(f64, f64)>, ts: &Map<String, Value>) -> Result<Value, String> {
    let mut than = json!({"entity_id": eid});
    let (Some(t), Some((duoi, tren))) = (&h.tham_so, bien) else {
        return if ts.is_empty() { Ok(than) } else { Err("Hành động này không nhận tham số.".into()) };
    };
    if ts.len() != 1 {
        return Err(format!("Cần đúng một tham số «{}».", t.ten));
    }
    let v = ts.get(t.ten).and_then(Value::as_f64).ok_or_else(|| format!("«{}» phải là số.", t.ten))?;
    if v < duoi || v > tren || (t.nguyen && v.fract() != 0.0) {
        return Err(format!("«{}» phải từ {duoi} đến {tren}.", t.ten));
    }
    than[t.truong_ha] = if t.nguyen && t.he_so == 1.0 { json!(v as i64) } else { json!(v * t.he_so) };
    Ok(than)
}

type Dem<T> = Mutex<Option<(Instant, Arc<T>)>>;

struct HomeAssistant {
    id: String,
    tien_to: String,
    goc: String,
    token: String,
    nhom: Vec<String>,
    cach: CachGoi,
    dem_states: Dem<Vec<Value>>,
    /// `Instant` là lúc HẾT hạn (lượt hỏng hết hạn sớm hơn).
    dem_khu: Dem<Nha>,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let goc = bc.chu("dia_chi").trim_end_matches('/');
    if goc.is_empty() {
        return Err("Chưa nhập địa chỉ Home Assistant (dia_chi).".into());
    }
    let hop_le = reqwest::Url::parse(goc).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.has_host()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
    });
    if !hop_le {
        return Err("Địa chỉ phải có dạng http(s)://tên-máy:cổng.".into());
    }
    let token = bc.chu("token");
    if token.is_empty() {
        return Err("Chưa nhập token truy cập (token).".into());
    }
    let kiem_tls = match bc.cau_hinh.get("kiem_chung_chi_tls") {
        Some(Value::Bool(b)) => *b,
        _ => !matches!(bc.chu("kiem_chung_chi_tls").to_lowercase().as_str(), "false" | "0" | "khong" | "không" | "no" | "off"),
    };
    let tach = |s: &str| s.split(',').map(|m| m.trim().to_lowercase()).filter(|m| !m.is_empty()).collect::<Vec<_>>();
    let mut nhom = tach(bc.chu("nhom_duoc_dieu_khien"));
    if nhom.is_empty() {
        nhom = tach(NHOM_MAC_DINH);
    }
    Ok(Arc::new(HomeAssistant {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        goc: goc.into(),
        token: token.into(),
        nhom,
        cach: CachGoi {
            cho_phep_loopback: bc.cho_phep_loopback,
            pham_vi: PhamVi::CaHai,
            kiem_tls,
            het_gio: Duration::from_secs(15),
            tran_byte: 8 * 1024 * 1024,
        },
        dem_states: Mutex::default(),
        dem_khu: Mutex::default(),
    }))
}

impl HomeAssistant {
    async fn goi(&self, pt: Method, duong: &str, than: Option<&Value>) -> Result<Vec<u8>, String> {
        self.goi_cho(self.cach.het_gio, pt, duong, than).await
    }

    async fn goi_cho(&self, het_gio: Duration, pt: Method, duong: &str, than: Option<&Value>) -> Result<Vec<u8>, String> {
        match self.goi_tho(het_gio, pt, duong, than).await? {
            t if matches!(t.ma, 200 | 201) => Ok(t.than),
            t => Err(format!("Home Assistant trả HTTP {}.", t.ma)),
        }
    }

    async fn goi_tho(&self, het_gio: Duration, pt: Method, duong: &str, than: Option<&Value>) -> Result<TraVe, String> {
        let url = format!("{}{duong}", self.goc);
        let gan = |yc: reqwest::RequestBuilder| {
            let yc = yc.bearer_auth(&self.token);
            match than {
                Some(t) => yc.json(t),
                None => yc,
            }
        };
        match goi_http(CachGoi { het_gio, ..self.cach }, pt, &url, gan).await {
            Ok(t) if t.ma == 401 => Err("Home Assistant không nhận token (401). Tạo token mới rồi cài lại.".into()),
            Ok(t) => Ok(t),
            Err(LoiGoi::KhongNoiDuoc) if self.goc.starts_with("https") && self.cach.kiem_tls => {
                Err("Không nối được Home Assistant. Nếu chứng chỉ tự ký, đặt «Kiểm chứng chỉ TLS» thành false.".into())
            }
            Err(e) => Err(format!("Không gọi được Home Assistant: {}.", e.cau())),
        }
    }

    /// Khoá giữ suốt lượt tải: nhiều người hỏi cùng lúc cũng chỉ một lượt tới Home Assistant.
    async fn states(&self) -> Result<Arc<Vec<Value>>, String> {
        let mut dem = self.dem_states.lock().await;
        if let Some((luc, ds)) = &*dem
            && luc.elapsed() < DEM_TRANG_THAI
        {
            return Ok(ds.clone());
        }
        let tho = self.goi(Method::GET, "/api/states", None).await?;
        let Ok(Value::Array(mut ds)) = serde_json::from_slice(&tho) else {
            return Err("Home Assistant trả danh sách thiết bị sai định dạng.".into());
        };
        ds.retain(|s| s["entity_id"].as_str().is_some_and(|e| e.contains('.')));
        if ds.len() > SO_THUC_THE_TOI_DA {
            tracing::warn!(so = ds.len(), tran = SO_THUC_THE_TOI_DA, "home-assistant: quá nhiều thực thể, bỏ phần dư");
            ds.truncate(SO_THUC_THE_TOI_DA);
        }
        let ds = Arc::new(ds);
        *dem = Some((Instant::now(), ds.clone()));
        Ok(ds)
    }

    /// Khu vực và máy an ninh. Không lấy được thì dùng lần đọc trước; chưa đọc được lần nào thì khu vực để trống.
    async fn khu_vuc(&self) -> Arc<Nha> {
        let mut dem = self.dem_khu.lock().await;
        if let Some((het_han, ds)) = &*dem
            && Instant::now() < *het_han
        {
            return ds.clone();
        }
        let than = json!({"template": MAU_KHU});
        let goi = self.goi(Method::POST, "/api/template", Some(&than));
        let (ds, giu) = match tokio::time::timeout(Duration::from_secs(3), goi).await {
            Ok(Ok(tho)) => (doc_khu(&String::from_utf8_lossy(&tho)), DEM_KHU),
            kq => {
                let loi = kq.map_or_else(|_| "quá 3 giây".to_string(), |r| r.err().unwrap_or_default());
                tracing::warn!(loi = %loi, "home-assistant: không lấy được khu vực và danh sách máy an ninh");
                (dem.as_ref().map(|d| (*d.1).clone()).unwrap_or_default(), DEM_KHU_KHI_LOI)
            }
        };
        let ds = Arc::new(ds);
        *dem = Some((Instant::now() + giu, ds.clone()));
        ds
    }

    fn hanh_dong(&self, mien: &str, attrs: &Value) -> Vec<(&'static HanhDong, Option<(f64, f64)>)> {
        if self.nhom.iter().any(|n| n == mien) { hanh_dong_duoc(mien, attrs) } else { Vec::new() }
    }

    fn eid<'a>(&self, id: &'a str) -> Option<&'a str> {
        id.strip_prefix(&self.tien_to)?.strip_prefix('.')
    }

    fn mo_ta(&self, s: &Value, nha: &Nha) -> Value {
        let eid = s["entity_id"].as_str().unwrap_or("");
        let mien = eid.split('.').next().unwrap_or("");
        let attrs = &s["attributes"];
        let mut thuoc_tinh = Map::new();
        for (k, dai) in [("device_class", 40), ("unit_of_measurement", 20)] {
            if let Some(v) = attrs[k].as_str().map(|v| sach(v, dai)).filter(|v| !v.is_empty()) {
                thuoc_tinh.insert(k.into(), json!(v));
            }
        }
        let ten = attrs["friendly_name"].as_str().map(|t| sach(t, 100)).filter(|t| !t.is_empty());
        json!({
            "id": format!("{}.{eid}", self.tien_to),
            "ten": ten.unwrap_or_else(|| sach(eid, 100)),
            "loai": mien,
            "khu": nha.khu.get(eid).cloned().unwrap_or_default(),
            "tinh_nang": self.hanh_dong(mien, attrs).into_iter().map(|(h, b)| khai_hanh_dong(h, b)).collect::<Vec<_>>(),
            "rui_ro_mac_dinh": match rui_ro(mien, attrs["device_class"].as_str().unwrap_or("")) {
                "ghi" if nha.la_an_ninh(mien, eid) => "nguy_hiem",
                r => r,
            },
            "thuoc_tinh": thuoc_tinh,
        })
    }

    async fn chay(&self, id: &str, hanh_dong: &str, ts: &Map<String, Value>) -> Result<(), String> {
        let khong_co = || "Không thấy thiết bị này trong Home Assistant.".to_string();
        let eid = self.eid(id).ok_or_else(khong_co)?;
        let ds = self.states().await?;
        let s = ds.iter().find(|s| s["entity_id"] == eid).ok_or_else(khong_co)?;
        let mien = eid.split('.').next().unwrap_or("");
        let (h, bien) = self
            .hanh_dong(mien, &s["attributes"])
            .into_iter()
            .find(|(h, _)| h.ma == hanh_dong)
            .ok_or("Thiết bị này không được phép hoặc không hỗ trợ hành động đó.")?;
        if s["state"] == "unavailable" {
            return Err("Thiết bị đang mất kết nối với Home Assistant.".into());
        }
        let than = than_dich_vu(eid, h, bien, ts)?;
        self.goi(Method::POST, &format!("/api/services/{mien}/{}", h.dich_vu), Some(&than)).await?;
        // Trạng thái vừa đổi: lượt xem kế tiếp phải hỏi lại.
        *self.dem_states.lock().await = None;
        Ok(())
    }
}

impl Loa for HomeAssistant {
    fn ma_thiet_bi(&self, loa: &str) -> String {
        format!("{}.{loa}", self.tien_to)
    }

    fn xem<'a>(&'a self, loa: &'a str) -> BoxFuture<'a, Option<LoaDangPhat>> {
        Box::pin(async move {
            let ds = self.states().await.ok()?;
            let s = ds.iter().find(|s| s["entity_id"] == loa)?;
            let trang_thai = s["state"].as_str()?.to_string();
            let a = &s["attributes"];
            // Loa báo vị trí kèm lúc báo; đang phát thì vị trí bây giờ đã trôi thêm.
            let vi_tri = a["media_position"].as_f64().map(|v| {
                let luc = a["media_position_updated_at"].as_str().and_then(parse_iso_utc_secs);
                let troi = luc.filter(|_| trang_thai == "playing").map_or(0, |l| unix_now_secs().saturating_sub(l).max(0));
                v + troi as f64
            });
            Some(LoaDangPhat { trang_thai, vi_tri, tua_duoc: tua_duoc(a) })
        })
    }

    fn phat_nhac(&self, lenh: LenhNhac) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let ma = self.goi(Method::POST, "/api/template", Some(&json!({"template": MAU_TRINH_PHAT}))).await?;
            let ma = serde_json::from_slice::<Vec<String>>(&ma).ok().and_then(|ds| ds.into_iter().next());
            let ma = ma.ok_or("Home Assistant chưa cài tích hợp «TriTue YouTube Player» nên chưa phát ra loa được.")?;
            let (dich_vu, mut than) = match lenh {
                LenhNhac::Phat { nguon, bai, loa, phien, them_loa, playlist, cach } => {
                    let mut than = kem_cach(json!({"source": nguon, "target": bai, "entity_id": loa, "join": them_loa}), &cach);
                    for (khoa, v) in [("session_id", phien), ("playlist_id", playlist)] {
                        if let Some(v) = v {
                            than[khoa] = json!(v);
                        }
                    }
                    ("play_on_players", than)
                }
                LenhNhac::TronPlaylist { playlist, loa, cach } => {
                    ("play_playlist", kem_cach(json!({"playlist_code": playlist, "entity_id": loa, "shuffle": true}), &cach))
                }
                LenhNhac::HangDoiChung { loa, tron, cach } => {
                    let mut than = kem_cach(json!({"entity_id": loa}), &cach);
                    if let Some(t) = tron {
                        than["shuffle"] = json!(t);
                    }
                    ("play_queue", than)
                }
                LenhNhac::ChinhLech { loa, mili_giay } => ("set_sync_adjust", json!({"entity_id": loa, "adjust_ms": mili_giay})),
                LenhNhac::ChuyenBai { phien, buoc } => ("skip", json!({"session_id": phien, "step": buoc})),
                LenhNhac::Dung { phien } => ("stop_session", json!({"session_id": phien})),
                LenhNhac::BoLoa(loa) => ("remove_players", json!({"entity_id": loa})),
            };
            than["entry_id"] = json!(ma);
            let kq = self.goi_cho(CHO_PHAT_NHAC, Method::POST, &format!("/api/services/{TICH_HOP_NHAC}/{dich_vu}"), Some(&than)).await;
            *self.dem_states.lock().await = None;
            kq.map(drop)
        })
    }

    fn hang_doi(&self, doi: Option<Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let pt = if doi.is_some() { Method::POST } else { Method::GET };
            let t = self.goi_tho(self.cach.het_gio, pt, &format!("/api/{TICH_HOP_NHAC}/queue"), doi.as_ref()).await?;
            let v = t.json();
            match (t.ma, v["error"].as_str()) {
                (200, _) if v["queue"].is_object() => Ok(v),
                (400, Some("item_not_found")) => Err("Bài này không còn trong hàng đợi chung.".into()),
                (400, Some("queue_full")) => Err("Hàng đợi chung đã đầy, xoá bớt bài rồi thêm lại.".into()),
                (400, Some(e)) => Err(format!("Hàng đợi chung không nhận yêu cầu này ({}).", sach(e, 60))),
                (404, _) => Err("Tích hợp «TriTue YouTube Player» trong Home Assistant là bản cũ, chưa có hàng đợi chung.".into()),
                (ma, _) => Err(format!("Home Assistant trả HTTP {ma} khi hỏi hàng đợi chung.")),
            }
        })
    }
}

fn kem_cach(mut than: Value, cach: &CachPhat) -> Value {
    if let Some(m) = cach.am_luong {
        than["volume_level"] = json!(m);
    }
    if let Some(h) = cach.co_hinh {
        than["mode"] = json!(if h { "video" } else { "audio" });
    }
    than
}

/// Điều Home Assistant biết về chỗ đặt và máy chứa từng thực thể.
#[derive(Clone, Default)]
struct Nha {
    khu: HashMap<String, String>,
    /// Mọi thực thể nằm chung máy với camera, báo động hay khoá.
    an_ninh: HashSet<String>,
    /// Đã đọc trọn danh sách trên ít nhất một lần.
    ro: bool,
}

impl Nha {
    /// Công tắc «ghi hình» của camera trông y như công tắc đèn; chỉ biết nó thuộc camera nhờ hỏi chung máy với ai. Chưa hỏi được thì
    /// coi mọi công tắc là nguy hiểm.
    fn la_an_ninh(&self, mien: &str, eid: &str) -> bool {
        self.an_ninh.contains(eid) || (!self.ro && mien == "switch")
    }
}

fn doc_khu(van_ban: &str) -> Nha {
    let mut ra = Nha::default();
    for dong in van_ban.lines() {
        if let Ok((ten, ds)) = serde_json::from_str::<(Option<String>, Vec<String>)>(dong) {
            let Some(ten) = ten.map(|t| sach(&t, 60)) else { continue };
            ra.khu.extend(ds.into_iter().map(|e| (e, ten.clone())));
        } else if let Ok(ds) = serde_json::from_str::<Vec<String>>(dong) {
            ra.an_ninh.extend(ds);
        } else if dong.trim() == "true" {
            ra.ro = true;
        }
    }
    ra
}

impl ModuleRust for HomeAssistant {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move { self.goi(Method::GET, "/api/", None).await.map(|_| Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            match self.kiem().await {
                Ok(_) => json!({"ok": true, "dia_chi": self.goc}),
                Err(e) => json!({"ok": false, "loi": e}),
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }

    fn loa(self: Arc<Self>) -> Option<Arc<dyn Loa>> {
        Some(self)
    }
}

impl NguonThucThe for HomeAssistant {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let (ds, khu) = tokio::join!(self.states(), self.khu_vuc());
            Ok(ds?.iter().map(|s| self.mo_ta(s, &khu)).collect())
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let ds = self.states().await?;
            let bang: HashMap<&str, &Value> = ds.iter().filter_map(|s| Some((s["entity_id"].as_str()?, s))).collect();
            let mut ra = BTreeMap::new();
            for id in ids {
                let Some(s) = self.eid(&id).and_then(|e| bang.get(e)) else { continue };
                let gia_tri = s["state"].as_str().unwrap_or("");
                let don_vi = s["attributes"]["unit_of_measurement"].as_str().map(|d| sach(d, 20));
                let luc = s["last_updated"].as_str().map_or_else(|| ghi_iso_utc_secs(unix_now_secs()), |l| sach(l, 40));
                let tt = json!({
                    "gia_tri": sach(gia_tri, 255),
                    "don_vi": don_vi,
                    "luc": luc,
                    "hop_le": !matches!(gia_tri, "" | "unavailable" | "unknown" | "none"),
                    "mat_ket_noi": gia_tri == "unavailable",
                });
                ra.insert(id, tt);
            }
            Ok(ra)
        })
    }

    fn thuc_hien(&self, id: String, hanh_dong: String, tham_so: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            Ok(match self.chay(&id, &hanh_dong, &tham_so).await {
                Ok(()) => json!({"ok": true}),
                Err(e) => json!({"ok": false, "loi": e}),
            })
        })
    }
}
