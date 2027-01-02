//! mqtt — thiết bị nhà thẳng từ máy chủ MQTT, không cần Home Assistant (bản Rust của `modules/mqtt`).
//!
//! Thiết bị tự khai mình là gì theo chuẩn khám phá của Home Assistant (Zigbee2MQTT, Tasmota, ESPHome…); camera Frigate nhận theo
//! chủ đề; chủ đề chưa rõ thì hiện nguyên tên để xem.
//!
//! An toàn: chủ đề nhận lệnh và chữ gửi đi chỉ lấy từ bản tự khai, không ghép từ chữ người gọi. Điều khiển mặc định tắt. Khoá
//! cửa, báo động, còi, van, bình nóng lạnh không bao giờ điều khiển được ở đây, phân theo loại khai báo chứ không theo tên.
//!
//! Khác bản Python, có chủ ý:
//! - hiểu tên trường viết tắt, `~` và bản khai gộp cả thiết bị; bản cũ bỏ sót các thiết bị khai kiểu này;
//! - tính giá trị theo mẫu của thiết bị, nên cảm biến hiện «25.3» chứ không hiện cả khối JSON;
//! - rèm có mở, đóng, dừng, đặt vị trí; thêm độ sáng đèn, số, lựa chọn, nút bấm (bản cũ gửi «ON» cho mọi thứ);
//! - thiết bị báo mất kết nối thì trạng thái không hợp lệ và không nhận lệnh;
//! - máy chủ từ chối chủ đề nào thì nói ra; mã phiên ngẫu nhiên nên hai máy chủ không đá nhau.
//!
//! Chưa có: kết nối mã hoá (`mqtts`), điều hoà.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot};

use super::kho_tep::KhoTep;
use super::mqtt_day::{self, GIU_NOI, Goi, LoiNoi};
use super::{BoiCanh, BoxFuture, ModuleRust, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::quan_tri::tien_ich::bo_dau;
use crate::ssrf::kiem_va_phan_giai_url;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

/// Không dùng «#»: EMQX mặc định từ chối nó. Các bộ lọc này không chồng nhau nên mỗi tin chỉ về một lần.
const LOC: [&str; 6] = ["+", "+/+", "+/+/+", "+/+/+/+", "+/+/+/+/+", "+/+/+/+/+/+/#"];
/// Bản tự khai. Đăng ký riêng và trước hết: máy chủ đông chủ đề mà nhận mọi bộ lọc cùng lúc thì hàng chờ tràn, nó bỏ bớt tin và
/// bản khai mất theo (đo trên một máy chủ Mosquitto công khai: còn 9 trên 875 bản).
const LOC_KHAI: [&str; 2] = ["homeassistant/+/+/config", "homeassistant/+/+/+/config"];
const SO_LOC: usize = LOC.len() + LOC_KHAI.len();
const CHO_BAN_KHAI: Duration = Duration::from_secs(2);
const GOC_KHAI: &str = "homeassistant";
/// Trần cho chủ đề không thuộc thiết bị nào.
const CHU_DE_TOI_DA: usize = 5000;
const GIA_TRI_TOI_DA: usize = 8192;
const THUC_THE_TOI_DA: usize = 5000;
/// Số chủ đề hiện ra cho mỗi nhánh chưa nhận ra.
const THO_MOI_NHANH: usize = 40;

type Bang = Map<String, Value>;

fn khoa<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ───────────── Bản tự khai ─────────────

/// Tên viết tắt của chuẩn (homeassistant/components/mqtt/abbreviations.py), chỉ các trường dùng ở đây.
fn ten_day_du(k: &str) -> &str {
    match k {
        "avty" => "availability",
        "avty_mode" => "availability_mode",
        "avty_t" => "availability_topic",
        "avty_tpl" => "availability_template",
        "bri_cmd_t" => "brightness_command_topic",
        "bri_scl" => "brightness_scale",
        "cmd_t" => "command_topic",
        "cmd_tpl" => "command_template",
        "cmps" => "components",
        "curr_temp_t" => "current_temperature_topic",
        "curr_temp_tpl" => "current_temperature_template",
        "dev" => "device",
        "dev_cla" => "device_class",
        "ops" => "options",
        "p" => "platform",
        "pl_avail" => "payload_available",
        "pl_cls" => "payload_close",
        "pl_not_avail" => "payload_not_available",
        "pl_off" => "payload_off",
        "pl_on" => "payload_on",
        "pl_open" => "payload_open",
        "pl_prs" => "payload_press",
        "pl_stop" => "payload_stop",
        "pos_clsd" => "position_closed",
        "pos_open" => "position_open",
        "pos_t" => "position_topic",
        "pos_tpl" => "position_template",
        "ret" => "retain",
        "set_pos_t" => "set_position_topic",
        "set_pos_tpl" => "set_position_template",
        "stat_off" => "state_off",
        "stat_on" => "state_on",
        "stat_t" => "state_topic",
        "sup_clrm" => "supported_color_modes",
        "t" => "topic",
        "uniq_id" => "unique_id",
        "temp_unit" => "temperature_unit",
        "unit_of_meas" => "unit_of_measurement",
        "val_tpl" => "value_template",
        k => k,
    }
}

fn mo_rong(d: &Bang, goc: &str) -> Bang {
    d.iter()
        .map(|(k, v)| {
            let k = ten_day_du(k);
            let v = match v {
                Value::String(s) if !goc.is_empty() && k.ends_with("topic") => {
                    let s = s.strip_prefix('~').map_or_else(|| s.clone(), |c| format!("{goc}{c}"));
                    let s = s.strip_suffix('~').map(|c| format!("{c}{goc}")).unwrap_or(s);
                    json!(s)
                }
                Value::Object(o) if matches!(k, "availability" | "device") => Value::Object(mo_rong(o, goc)),
                Value::Array(a) if k == "availability" => a.iter().map(|x| x.as_object().map_or_else(|| x.clone(), |o| Value::Object(mo_rong(o, goc)))).collect(),
                v => v.clone(),
            };
            (k.to_string(), v)
        })
        .collect()
}

/// Chữ của một giá trị trong bản khai: thiết bị có khi khai `true` hoặc số thay cho chữ. `null` và vắng là không có.
fn chu(d: &Bang, k: &str) -> Option<String> {
    match d.get(k)? {
        Value::String(s) => Some(s.clone()),
        v @ (Value::Bool(_) | Value::Number(_)) => Some(v.to_string()),
        _ => None,
    }
}

/// Chủ đề dùng được để gửi hoặc nghe đích danh.
fn chu_de(d: &Bang, k: &str) -> Option<String> {
    chu(d, k).filter(|t| !t.is_empty() && t.len() <= 1024 && !t.contains(['#', '+', '\0']))
}

struct DocTu {
    chu_de: String,
    mau: Option<String>,
}

struct SanSang {
    doc: DocTu,
    co: String,
    khong: String,
}

enum Gui {
    Chu(String),
    /// Số trong khoảng `duoi..=tren` theo bước `buoc`.
    So { ten: &'static str, duoi: f64, tren: f64, buoc: f64, dang: DangSo },
    Chon { ds: Vec<String>, mau: Option<String> },
}

enum DangSo {
    /// Giá trị gửi = người dùng nhập × hệ số + lệch, làm tròn.
    Nguyen { he_so: f64, lech: f64 },
    DenJson { thang: f64 },
    Mau(Option<String>),
}

struct Lenh {
    ma: &'static str,
    mo_ta: &'static str,
    chu_de: String,
    gui: Gui,
}

struct ThucThe {
    ten_tb: String,
    ten: String,
    loai: String,
    lop: String,
    don_vi: Option<String>,
    doc: Option<DocTu>,
    bat: String,
    tat: String,
    san_sang: Vec<SanSang>,
    /// `all`, `any` hoặc theo tin mới nhất.
    che_do: String,
    lenh: Vec<Lenh>,
    mau_quat: Option<String>,
    giu: bool,
    /// Mã vật lý để lõi gộp mục trùng ở nguồn khác.
    ma_vat_ly: Option<String>,
}

/// Loại không bao giờ cho điều khiển ở đây.
fn cam_dieu_khien(loai: &str) -> bool {
    matches!(loai, "lock" | "alarm_control_panel" | "water_heater" | "valve" | "siren")
}

/// Hành động dùng được, lấy từ chính bản khai.
fn lenh_cua(loai: &str, d: &Bang) -> Vec<Lenh> {
    let mut ra = Vec::new();
    if cam_dieu_khien(loai) {
        return ra;
    }
    let nhan = chu_de(d, "command_topic");
    let mau = chu(d, "command_template");
    let so = |k: &str, md: f64| d.get(k).and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())).unwrap_or(md);
    // `null` trong bản khai nghĩa là thiết bị không làm được việc đó.
    let co = |k: &str, md: &str| if d.get(k) == Some(&Value::Null) { None } else { Some(chu(d, k).unwrap_or_else(|| md.into())) };
    let mut them = |ma, mo_ta, t: &Option<String>, c: Option<String>| {
        if let (Some(t), Some(c)) = (t, c) {
            ra.push(Lenh { ma, mo_ta, chu_de: t.clone(), gui: Gui::Chu(c) });
        }
    };
    let kieu = chu(d, "schema").unwrap_or_default();
    match loai {
        "light" if kieu == "json" => {
            them("bat", "Bật đèn", &nhan, Some(json!({"state": "ON"}).to_string()));
            them("tat", "Tắt đèn", &nhan, Some(json!({"state": "OFF"}).to_string()));
            let mau_den = d.get("supported_color_modes").and_then(Value::as_array).is_some_and(|a| a.iter().any(|m| m != "onoff"));
            if let Some(t) = nhan.filter(|_| mau_den || d.get("brightness") == Some(&json!(true))) {
                let dang = DangSo::DenJson { thang: so("brightness_scale", 255.0) };
                let gui = Gui::So { ten: "muc_sang", duoi: 1.0, tren: 100.0, buoc: 1.0, dang };
                ra.push(Lenh { ma: "chinh_sang", mo_ta: "Chỉnh độ sáng 1–100", chu_de: t, gui });
            }
        }
        // Đèn kiểu mẫu tự đặt khuôn lệnh riêng: không đoán.
        "light" if kieu == "template" => {}
        "switch" | "light" | "fan" | "humidifier" => {
            them("bat", "Bật", &nhan, co("payload_on", "ON"));
            them("tat", "Tắt", &nhan, co("payload_off", "OFF"));
            if let Some(t) = chu_de(d, "brightness_command_topic") {
                let dang = DangSo::Nguyen { he_so: so("brightness_scale", 255.0) / 100.0, lech: 0.0 };
                let gui = Gui::So { ten: "muc_sang", duoi: 1.0, tren: 100.0, buoc: 1.0, dang };
                ra.push(Lenh { ma: "chinh_sang", mo_ta: "Chỉnh độ sáng 1–100", chu_de: t, gui });
            }
        }
        "cover" => {
            them("mo", "Mở", &nhan, co("payload_open", "OPEN"));
            them("dong", "Đóng", &nhan, co("payload_close", "CLOSE"));
            them("dung", "Dừng", &nhan, co("payload_stop", "STOP"));
            if let Some(t) = chu_de(d, "set_position_topic").filter(|_| !d.contains_key("set_position_template")) {
                let (dong, mo) = (so("position_closed", 0.0), so("position_open", 100.0));
                let dang = DangSo::Nguyen { he_so: (mo - dong) / 100.0, lech: dong };
                let gui = Gui::So { ten: "muc", duoi: 0.0, tren: 100.0, buoc: 1.0, dang };
                ra.push(Lenh { ma: "dat_vi_tri", mo_ta: "Đặt vị trí, 100 là mở hết", chu_de: t, gui });
            }
        }
        "button" => them("nhan", "Nhấn", &nhan, co("payload_press", "PRESS")),
        "scene" => them("kich_hoat", "Kích hoạt cảnh", &nhan, co("payload_on", "ON")),
        "number" => {
            let (duoi, tren, buoc) = (so("min", 1.0), so("max", 100.0), so("step", 1.0));
            if let Some(t) = nhan.filter(|_| duoi < tren && buoc > 0.0) {
                let gui = Gui::So { ten: "gia_tri", duoi, tren, buoc, dang: DangSo::Mau(mau) };
                ra.push(Lenh { ma: "dat_so", mo_ta: "Đặt giá trị", chu_de: t, gui });
            }
        }
        "select" => {
            let ds = d.get("options").and_then(Value::as_array).cloned().unwrap_or_default();
            let ds: Vec<String> = ds.iter().filter_map(Value::as_str).take(200).map(String::from).collect();
            if let Some(t) = nhan.filter(|_| !ds.is_empty()) {
                ra.push(Lenh { ma: "chon", mo_ta: "Chọn", chu_de: t, gui: Gui::Chon { ds, mau } });
            }
        }
        _ => {}
    }
    ra
}

/// Một thực thể từ bản khai đã mở rộng tên. `None` khi không có gì để đọc hay điều khiển.
fn doc_thuc_the(loai: &str, d: &Bang, ma: &str) -> Option<ThucThe> {
    let ten_dev = d.get("device").and_then(Value::as_object).and_then(|v| chu(v, "name"));
    let ten = chu(d, "name").map(|t| sach(&t, 80)).filter(|t| !t.is_empty());
    let ten_tb = ten_dev.map(|t| sach(&t, 80)).filter(|t| !t.is_empty()).or_else(|| ten.clone())?;
    // Không tên là thực thể chính của thiết bị; gọi theo lớp đo cho dễ hiểu.
    let ten = ten.or_else(|| chu(d, "device_class").map(|t| sach(&t, 80))).unwrap_or_else(|| sach(ma, 80));
    let tu = |t: &str, m: &str| Some(DocTu { chu_de: chu_de(d, t)?, mau: chu(d, m).filter(|m| !m.trim().is_empty()) });
    let doc = match loai {
        "climate" => tu("current_temperature_topic", "current_temperature_template"),
        "light" if chu(d, "schema").as_deref() == Some("json") => tu("state_topic", "").map(|t| DocTu { mau: Some("{{ value_json.state }}".into()), ..t }),
        "light" => tu("state_topic", "state_value_template"),
        "cover" => tu("state_topic", "value_template").or_else(|| tu("position_topic", "position_template")),
        _ => tu("state_topic", "value_template"),
    };
    let mot = |o: &Bang, t: &str, m: &str| {
        Some(SanSang {
            doc: DocTu { chu_de: chu_de(o, t)?, mau: chu(o, m) },
            co: chu(o, "payload_available").unwrap_or_else(|| "online".into()),
            khong: chu(o, "payload_not_available").unwrap_or_else(|| "offline".into()),
        })
    };
    let ds = match d.get("availability") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_object).collect(),
        Some(Value::Object(o)) => vec![o],
        _ => Vec::new(),
    };
    let mut san_sang: Vec<SanSang> = ds.into_iter().filter_map(|o| mot(o, "topic", "value_template")).collect();
    san_sang.extend(mot(d, "availability_topic", "availability_template"));
    let lenh = lenh_cua(loai, d);
    if doc.is_none() && lenh.is_empty() {
        return None;
    }
    Some(ThucThe {
        ten_tb,
        ten,
        loai: sach(loai, 40),
        lop: chu(d, "device_class").map(|t| sach(&t, 40)).unwrap_or_default(),
        don_vi: chu(d, if loai == "climate" { "temperature_unit" } else { "unit_of_measurement" }).map(|t| sach(&t, 20)).filter(|t| !t.is_empty()),
        doc,
        bat: chu(d, "state_on").or_else(|| chu(d, "payload_on")).unwrap_or_else(|| "ON".into()),
        tat: chu(d, "state_off").or_else(|| chu(d, "payload_off")).unwrap_or_else(|| "OFF".into()),
        san_sang,
        che_do: chu(d, "availability_mode").unwrap_or_default(),
        lenh,
        mau_quat: if loai == "fan" { chu(d, "command_template") } else { None },
        giu: d.get("retain") == Some(&json!(true)),
        ma_vat_ly: chu(d, "unique_id").filter(|m| !m.is_empty()).map(|m| format!("mqtt:{loai}:{m}")),
    })
}

/// Các thực thể trong một bản khai, theo mã riêng trong bản đó. Rỗng khi bản khai hỏng hoặc là lệnh gỡ (thân rỗng).
fn doc_ban_khai(chu_de: &str, than: &[u8]) -> Vec<(String, ThucThe)> {
    let phan: Vec<&str> = chu_de.split('/').collect();
    let (Some(loai), Some(ma)) = (phan.get(1), phan.get(phan.len().wrapping_sub(2))) else { return Vec::new() };
    let Ok(tho) = serde_json::from_slice::<Bang>(than) else { return Vec::new() };
    let goc = chu(&tho, "~").unwrap_or_default();
    let mut d = mo_rong(&tho, &goc);
    if *loai != "device" {
        return doc_thuc_the(loai, &d, ma).map(|t| (String::new(), t)).into_iter().collect();
    }
    let Some(Value::Object(cac)) = d.remove("components") else { return Vec::new() };
    cac.iter()
        .filter_map(|(k, c)| {
            let mut chung = d.clone();
            chung.remove("name");
            chung.extend(mo_rong(c.as_object()?, &goc));
            let loai = chu(&chung, "platform")?;
            Some((k.clone(), doc_thuc_the(&loai, &chung, k)?))
        })
        .collect()
}

fn la_so(v: &minijinja::Value) -> bool {
    v.to_string().trim().parse::<f64>().is_ok_and(f64::is_finite)
}

/// Tính một mẫu của thiết bị. Mẫu là dữ liệu không tin: không có hàm nào chạm ra ngoài, và bị cắt khi chạy quá lâu.
fn tinh_mau(mau: &str, bien: Value) -> Option<String> {
    let mut m = minijinja::Environment::new();
    m.set_fuel(Some(20_000));
    // Hai thứ Home Assistant thêm vào Jinja mà thiết bị hay dùng.
    m.add_filter("is_number", la_so);
    m.add_test("is_number", la_so);
    m.add_function("is_number", la_so);
    m.set_unknown_method_callback(|_, v, ten, ts| match (ten, ts) {
        ("get", [k]) => v.get_item(k),
        ("get", [k, md]) => v.get_item(k).map(|g| if g.is_undefined() { md.clone() } else { g }),
        _ => Err(minijinja::ErrorKind::UnknownMethod.into()),
    });
    let ra = m.render_str(mau, minijinja::Value::from(minijinja::value::Serde(&bien))).ok()?;
    Some(ra.trim().to_string())
}

fn tinh_gia_tri(tho: &str, mau: Option<&str>) -> Option<String> {
    let Some(mau) = mau else { return Some(tho.to_string()) };
    let mut bien = json!({"value": tho});
    if let Ok(j) = serde_json::from_str::<Value>(tho) {
        bien["value_json"] = j;
    }
    tinh_mau(mau, bien).filter(|v| !v.is_empty())
}

// ───────────── Sổ đang sống ─────────────

fn gioi_han_gia_tri(chu: &mut String) {
    if chu.len() > GIA_TRI_TOI_DA {
        chu.truncate(chu.floor_char_boundary(GIA_TRI_TOI_DA));
        chu.shrink_to_fit();
    }
}

enum ViecGui {
    Lenh(LenhGui),
    DangKy(Vec<String>),
}

struct LenhGui {
    chu_de: String,
    than: String,
    giu: bool,
    xong: oneshot::Sender<()>,
}

#[derive(Default)]
struct So {
    /// Chủ đề → (giá trị thô, giây Unix, số thứ tự tin, phiên).
    gia_tri: HashMap<String, (String, i64, u64, u64)>,
    tin: u64,
    phien: u64,
    /// (chủ đề khai, mã trong bản khai) → thực thể
    khai: BTreeMap<(String, String), Arc<ThucThe>>,
    /// Mã trần → nguồn sở hữu; rỗng nếu chưa xác định được chủ cũ.
    chu_ma: BTreeMap<String, String>,
    tep_chu_ma: Option<KhoTep<BTreeMap<String, String>>>,
    /// Chủ đề mà thiết bị đã khai cần tới.
    can: HashSet<String>,
    /// Chủ đề đã đăng ký đích danh trong phiên này.
    da_dang_ky: HashSet<String>,
    gui: Option<mpsc::UnboundedSender<ViecGui>>,
    loi: Option<String>,
    bi_tu_choi: usize,
}

fn ma_goc(ten_tb: &str, ten: &str) -> String {
    format!("{}_{}", manh_ma(ten_tb), manh_ma(ten))
}

impl So {
    fn ghi_chu_ma(&mut self, moi: BTreeMap<String, String>) {
        if moi.is_empty() {
            return;
        }
        if let Some(tep) = &self.tep_chu_ma {
            let du_phong = moi.clone();
            // Ghi kèm cả chủ mã mới chỉ giữ được trong bộ nhớ lúc kho hỏng; sổ trên đĩa có rồi thì theo sổ.
            let trong_nho = self.chu_ma.clone();
            match tep.sua(|ds| {
                for (ma, nguon) in trong_nho.into_iter().chain(moi) {
                    ds.entry(ma).or_insert(nguon);
                }
                ds.clone()
            }) {
                Ok(ds) => self.chu_ma = ds,
                Err(_) => {
                    // Kho không ghi được: giữ chủ mã trong bộ nhớ để thiết bị tên duy nhất vẫn giữ mã cũ, không thêm hậu tố.
                    for (ma, nguon) in du_phong {
                        self.chu_ma.entry(ma).or_insert(nguon);
                    }
                    tracing::warn!("Chưa lưu được nguồn sở hữu mã MQTT.");
                }
            }
        } else {
            self.chu_ma.extend(moi);
        }
    }
}

/// Chỉ đúng khi đã biết thiết bị còn nối trong phiên này; «chưa rõ» không phải còn sống.
fn con_song(t: &ThucThe, so: &So) -> bool {
    san_sang(t, so)
}

/// Cổng điều khiển: nối lại mà chưa rõ khả dụng vẫn cho điều khiển,
/// chỉ chặn khi phiên này đã có tin báo mất kết nối.
fn cho_dieu_khien(t: &ThucThe, so: &So) -> bool {
    kha_dung(t, so) != KhaDung::Mat
}

struct Mqtt {
    id: String,
    tien_to: String,
    may: String,
    cong: u16,
    user: String,
    mat_khau: String,
    dieu_khien: bool,
    cho_phep_loopback: bool,
    so: Mutex<So>,
}

/// Một dòng trong danh sách thiết bị.
struct Dong {
    id: String,
    ten_tb: String,
    ten: String,
    loai: String,
    nguon: Nguon,
}

enum Nguon {
    Khai(Arc<ThucThe>),
    Tho(String),
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let dc = bc.chu("dia_chi");
    let dc = dc.strip_prefix("mqtt://").unwrap_or(dc).trim_end_matches('/');
    let sai = || "Địa chỉ phải có dạng tên-máy hoặc tên-máy:cổng, ví dụ 192.168.1.10:1883.".to_string();
    let u = reqwest::Url::parse(&format!("mqtt://{dc}")).map_err(|_| sai())?;
    let may = u.host_str().filter(|h| !h.is_empty()).ok_or_else(sai)?.to_string();
    if !u.username().is_empty() || u.password().is_some() || !u.path().is_empty() || u.query().is_some() || u.fragment().is_some() {
        return Err(sai());
    }
    let (user, mat_khau) = (bc.chu("nguoi_dung"), bc.cau_hinh.get("mat_khau").and_then(Value::as_str).unwrap_or(""));
    if user.len() > 1024 || mat_khau.len() > 1024 {
        return Err("Tài khoản hoặc mật khẩu quá dài.".into());
    }
    if user.is_empty() && !mat_khau.is_empty() {
        return Err("Có mật khẩu thì phải có tài khoản.".into());
    }
    let tep_chu_ma = KhoTep::<BTreeMap<String, String>>::moi(bc.thu_muc.join("chu_ma.json"));
    let mut chu_ma = tep_chu_ma.doc()?;
    // Sổ cũ chỉ biết tên từng trùng, không đủ căn cứ để nhận lại mã trần.
    let cu = KhoTep::<HashSet<String>>::moi(bc.thu_muc.join("ma_tung_trung.json")).doc()?;
    for ma in cu {
        chu_ma.entry(ma).or_default();
    }
    Ok(Arc::new(Mqtt {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        may,
        cong: u.port().unwrap_or(1883),
        user: user.into(),
        mat_khau: mat_khau.into(),
        dieu_khien: bc.dung("cho_phep_dieu_khien", false)?,
        cho_phep_loopback: bc.cho_phep_loopback,
        so: Mutex::new(So { chu_ma, tep_chu_ma: Some(tep_chu_ma), ..So::default() }),
    }))
}

impl Mqtt {
    /// Một phiên kết nối; chỉ trở về khi đứt.
    async fn phien(&self) -> Result<Infallible, LoiNoi> {
        let kiem = kiem_va_phan_giai_url(&format!("http://{}:{}", self.may, self.cong), self.cho_phep_loopback).await;
        let (_, _, _, ip) = kiem.map_err(|_| LoiNoi::mang("không phân giải được tên máy chủ MQTT, hoặc địa chỉ bị chặn"))?;
        let (mut r, mut w) = mqtt_day::noi(SocketAddr::new(ip, self.cong), &self.user, &self.mat_khau).await?;
        let dut = |_| LoiNoi::mang("máy chủ MQTT ngắt kết nối");
        {
            let mut so = khoa(&self.so);
            so.bi_tu_choi = 0;
            // Mở phiên trước khi nhận tin, kể cả tin tới trước xác nhận đăng ký.
            so.phien += 1;
            so.gia_tri.clear();
            so.da_dang_ky.clear();
        }
        w.write_all(&mqtt_day::goi_dang_ky(1, &LOC_KHAI)).await.map_err(dut)?;
        let (tx, mut rx) = mpsc::unbounded_channel::<ViecGui>();
        let cho: Mutex<HashMap<u16, oneshot::Sender<()>>> = Mutex::default();
        let nghe = async {
            loop {
                match mqtt_day::doc_goi(&mut r).await.map_err(LoiNoi::mang)? {
                    Goi::Tin { chu_de, than } => {
                        // Nghe đích danh chủ đề của thiết bị: máy chủ gửi lại số liệu đang giữ, khỏi phụ thuộc lượt nghe rộng.
                        let moi = self.nap(chu_de, than);
                        if !moi.is_empty() {
                            let _ = tx.send(ViecGui::DangKy(moi));
                        }
                    }
                    Goi::DaNhanLenh(ma) => {
                        if let Some(x) = khoa(&cho).remove(&ma) {
                            let _ = x.send(());
                        }
                    }
                    Goi::DaDangKy(ma, tu_choi) => {
                        let mut so = khoa(&self.so);
                        if ma <= 2 {
                            so.bi_tu_choi += tu_choi;
                        }
                        so.loi = None;
                        so.gui.get_or_insert_with(|| tx.clone());
                    }
                    Goi::Khac => {}
                }
            }
        };
        let gui = async {
            let mut ma = 2_u16;
            let mut nghe_rong = Some(Box::pin(tokio::time::sleep(CHO_BAN_KHAI)));
            loop {
                let viec = tokio::select! {
                    v = rx.recv() => v,
                    () = async { match nghe_rong.as_mut() { Some(h) => h.await, None => std::future::pending().await } } => {
                        nghe_rong = None;
                        w.write_all(&mqtt_day::goi_dang_ky(2, &LOC)).await.map_err(dut)?;
                        continue;
                    }
                    () = tokio::time::sleep(GIU_NOI / 2) => {
                        w.write_all(&mqtt_day::goi_hoi_tham()).await.map_err(dut)?;
                        continue;
                    }
                };
                // Không dùng lại mã còn lệnh chờ: xác nhận đến muộn sẽ đánh thức nhầm lệnh mới.
                ma = ma_goi_tiep(ma, &khoa(&cho)).ok_or_else(|| LoiNoi::mang("máy chủ MQTT hết mã gói trống"))?;
                let goi = match viec {
                    Some(ViecGui::DangKy(ds)) => mqtt_day::goi_dang_ky(ma, &ds),
                    Some(ViecGui::Lenh(l)) => {
                        khoa(&cho).insert(ma, l.xong);
                        mqtt_day::goi_lenh(ma, &l.chu_de, &l.than, l.giu)
                    }
                    None => std::future::pending().await,
                };
                w.write_all(&goi).await.map_err(dut)?;
            }
        };
        tokio::select! { kq = nghe => kq, kq = gui => kq }
    }

    /// Ghi một tin vào sổ; trả các chủ đề mà thiết bị vừa khai cần nghe.
    fn nap(&self, chu_de: String, than: Vec<u8>) -> Vec<String> {
        let mut can_nghe = Vec::new();
        if chu_de.len() > 1024 {
            return can_nghe;
        }
        if chu_de.starts_with("homeassistant/") && chu_de.ends_with("/config") {
            let moi = doc_ban_khai(&chu_de, &than);
            let mut so = khoa(&self.so);
            let truoc = so.khai.len();
            so.khai.retain(|(c, _), _| *c != chu_de);
            let cu = if so.khai.len() != truoc {
                let can = so.khai.values()
                    .flat_map(|t| t.doc.iter().chain(t.san_sang.iter().map(|s| &s.doc)))
                    .map(|d| d.chu_de.clone())
                    .collect();
                std::mem::replace(&mut so.can, can)
            } else {
                HashSet::new()
            };
            for (ma, t) in moi {
                if so.khai.len() < THUC_THE_TOI_DA && so.can.len() < THUC_THE_TOI_DA * 4 {
                    for d in t.doc.iter().chain(t.san_sang.iter().map(|s| &s.doc)) {
                        so.can.insert(d.chu_de.clone());
                        if so.da_dang_ky.insert(d.chu_de.clone()) {
                            can_nghe.push(d.chu_de.clone());
                        }
                    }
                    so.khai.insert((chu_de.clone(), ma), Arc::new(t));
                }
            }
            for c in cu {
                if !so.can.contains(&c) {
                    if so.gia_tri.len() > CHU_DE_TOI_DA {
                        // Chỉ cần xin lại tin lưu giữ khi đã bỏ giá trị vì vượt trần.
                        if so.gia_tri.remove(&c).is_some() {
                            so.da_dang_ky.remove(&c);
                        }
                    } else if let Some((chu, _, _, _)) = so.gia_tri.get_mut(&c) {
                        gioi_han_gia_tri(chu);
                    }
                }
            }
            return can_nghe;
        }
        // Ảnh và dữ liệu nhị phân không phải trạng thái.
        let Ok(mut chu) = String::from_utf8(than) else { return can_nghe };
        let mut so = khoa(&self.so);
        so.tin += 1;
        let can = so.can.contains(&chu_de);
        if so.gia_tri.len() < CHU_DE_TOI_DA || can || so.gia_tri.contains_key(&chu_de) {
            // Mẫu của thiết bị cần cả bản tin JSON.
            if !can {
                gioi_han_gia_tri(&mut chu);
            }
            let muc = (chu, unix_now_secs(), so.tin, so.phien);
            so.gia_tri.insert(chu_de, muc);
        }
        can_nghe
    }

    fn danh_sach(&self) -> Vec<Dong> {
        let mut so = khoa(&self.so);
        // (khoá gốc của mã, chủ đề phân biệt, dòng)
        let mut ds: Vec<(String, Dong)> = Vec::new();
        let mut da_dung: HashSet<&str> = HashSet::new();
        for ((c, ma), t) in &so.khai {
            da_dung.extend(t.doc.iter().chain(t.san_sang.iter().map(|s| &s.doc)).map(|d| d.chu_de.as_str()));
            da_dung.extend(t.lenh.iter().map(|l| l.chu_de.as_str()));
            let dong = Dong { id: String::new(), ten_tb: t.ten_tb.clone(), ten: t.ten.clone(), loai: t.loai.clone(), nguon: Nguon::Khai(t.clone()) };
            ds.push((format!("{c}#{ma}"), dong));
        }
        let mut tho: Vec<&String> = so.gia_tri.keys().filter(|c| !da_dung.contains(c.as_str())).collect();
        tho.sort_unstable();
        let mut dem: HashMap<&str, usize> = HashMap::new();
        for c in tho {
            let phan: Vec<&str> = c.split('/').collect();
            // Tầng cuối `set`/`get` là lệnh ai đó gửi đi, không phải trạng thái.
            if phan[0] == GOC_KHAI || matches!(phan.last(), Some(&"set" | &"get")) {
                continue;
            }
            let (ten_tb, ten, loai) = if phan[0] == "frigate" && phan.len() >= 3 {
                (format!("Camera {}", phan[1]), phan[2..].join("/"), "camera")
            } else {
                let n = dem.entry(phan[0]).or_default();
                *n += 1;
                if *n > THO_MOI_NHANH {
                    continue;
                }
                (phan[0].to_string(), c.clone(), "cam_bien")
            };
            ds.push((c.clone(), Dong { id: String::new(), ten_tb: sach(&ten_tb, 80), ten: sach(&ten, 80), loai: loai.into(), nguon: Nguon::Tho(c.clone()) }));
        }
        let ma: Vec<String> = ds.iter().map(|(_, d)| ma_goc(&d.ten_tb, &d.ten)).collect();
        let mut da_gap = HashSet::new();
        let mut trung = HashSet::new();
        for m in &ma {
            if !da_gap.insert(m) {
                trung.insert(m);
            }
        }
        let mut moi = BTreeMap::new();
        for ((nguon, _), m) in ds.iter().zip(&ma) {
            if !so.chu_ma.contains_key(m) {
                let chu = if trung.contains(m) { String::new() } else { format!("{:x}", Sha256::digest(nguon.as_bytes())) };
                moi.insert(m.clone(), chu);
            }
        }
        so.ghi_chu_ma(moi);
        ds.into_iter()
            .zip(&ma)
            .map(|((nguon, mut d), m)| {
                let chu = format!("{:x}", Sha256::digest(nguon.as_bytes()));
                let dung_chu = !trung.contains(m) && so.chu_ma.get(m) == Some(&chu);
                let duoi = if dung_chu { String::new() } else { format!("_{}", hex4(&nguon)) };
                d.id = format!("{}.{m}{duoi}", self.tien_to);
                d
            })
            .collect()
    }

    fn tim(&self, id: &str) -> Option<Dong> {
        self.danh_sach().into_iter().find(|d| d.id == id)
    }

    fn trang_thai_mot(&self, d: &Dong) -> Value {
        let so = khoa(&self.so);
        let noi = so.gui.is_some();
        let (doc, t) = match &d.nguon {
            Nguon::Tho(c) => (Some((c.as_str(), None)), None),
            Nguon::Khai(t) => (t.doc.as_ref().map(|x| (x.chu_de.as_str(), x.mau.as_deref())), Some(t)),
        };
        let tho = doc.and_then(|(c, m)| Some((so.gia_tri.get(c)?, m)));
        let gia_tri = tho.and_then(|(v, m)| tinh_gia_tri(&v.0, m)).map(|v| match t {
            Some(t) if v.eq_ignore_ascii_case(&t.bat) => "on".to_string(),
            Some(t) if v.eq_ignore_ascii_case(&t.tat) => "off".to_string(),
            _ => sach(&v, 255),
        });
        let loi = if !noi {
            Some("Đang mất kết nối với máy chủ MQTT.")
        } else if t.is_some_and(|t| !con_song(t, &so)) {
            Some("Thiết bị đang mất kết nối.")
        } else if doc.is_none() {
            Some("Thiết bị không báo trạng thái.")
        } else if tho.is_none() {
            Some("Chưa nhận được số liệu.")
        } else if gia_tri.is_none() {
            Some("Dữ liệu thiết bị gửi chưa có giá trị này.")
        } else {
            None
        };
        let mut ra = json!({
            "gia_tri": gia_tri,
            "don_vi": t.and_then(|t| t.don_vi.as_deref()),
            "luc": tho.map(|(v, _)| ghi_iso_utc_secs(v.1)),
            "hop_le": loi.is_none(),
            "mat_ket_noi": !noi || t.is_some_and(|t| !con_song(t, &so)),
        });
        if let Some(l) = loi {
            ra["loi"] = json!(l);
        }
        ra
    }

    async fn chay(&self, id: &str, hanh_dong: &str, ts: &Bang) -> Result<(), String> {
        if !self.dieu_khien {
            return Err("Điều khiển đang tắt: bật «Cho phép điều khiển» trong cấu hình module.".into());
        }
        let Some(Dong { nguon: Nguon::Khai(t), .. }) = self.tim(id) else {
            return Err("Không thấy thiết bị này, hoặc thiết bị chỉ đọc được.".into());
        };
        let l = t.lenh.iter().find(|l| l.ma == hanh_dong).ok_or("Thiết bị này không hỗ trợ hành động đó.")?;
        let than = than_lenh(&l.gui, ts)?;
        let than = match (&t.mau_quat, l.ma) {
            (Some(mau), "bat" | "tat") => tinh_mau(mau, json!({"value": than}))
                .filter(|v| !v.is_empty())
                .ok_or("Không dựng được lệnh theo mẫu của thiết bị.")?,
            _ => than,
        };
        let gui = {
            let so = khoa(&self.so);
            if !cho_dieu_khien(&t, &so) {
                return Err("Thiết bị đang mất kết nối.".into());
            }
            so.gui.clone().ok_or("Đang mất kết nối với máy chủ MQTT.")?
        };
        let (xong, cho) = oneshot::channel();
        let lenh = LenhGui { chu_de: l.chu_de.clone(), than, giu: t.giu, xong };
        // Không gửi lại khi chưa rõ: lệnh có thể đã tới thiết bị.
        match tokio::time::timeout(Duration::from_secs(10), async { gui.send(ViecGui::Lenh(lenh)).ok()?; cho.await.ok() }).await {
            Ok(Some(())) => Ok(()),
            _ => Err("Máy chủ MQTT không xác nhận đã nhận lệnh; xem lại trạng thái thiết bị trước khi thử lại.".into()),
        }
    }

    /// Nghe tới khi có tin đầu tiên rồi thêm một nhịp cho đủ các bản khai, tối đa 5 giây.
    async fn nghe_thu(&self) -> Result<(), String> {
        let du = async {
            let bat_dau = Instant::now();
            loop {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let so = khoa(&self.so);
                if so.gui.is_some() && (so.tin > 0 || !so.khai.is_empty() || so.bi_tu_choi == SO_LOC) || bat_dau.elapsed() > Duration::from_secs(5) {
                    return;
                }
            }
        };
        tokio::select! {
            Err(e) = self.phien() => return Err(format!("Không dùng được máy chủ MQTT: {}.", e.cau)),
            () = du => {}
        }
        let mut so = khoa(&self.so);
        // Kết nối thử đã đóng.
        let da_noi = so.gui.take().is_some();
        if !da_noi {
            return Err("Không dùng được máy chủ MQTT: máy chủ không trả lời yêu cầu đăng ký.".into());
        }
        if so.bi_tu_choi == SO_LOC {
            return Err("Đăng nhập được nhưng máy chủ MQTT không cho tài khoản này đọc chủ đề nào. Cấp quyền đọc rồi lưu lại.".into());
        }
        Ok(())
    }
}

fn manh_ma(s: &str) -> String {
    let s: String = bo_dau(s).chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(80).collect();
    let s = s.trim_matches('_');
    if s.is_empty() { "tb".into() } else { s.into() }
}

fn hex4(s: &str) -> String {
    Sha256::digest(s.as_bytes())[..4].iter().map(|b| format!("{b:02x}")).collect()
}

/// Mã gói kế tiếp chưa có lệnh đang chờ xác nhận; hết mã trống thì `None` để đóng phiên thay vì ghi đè lệnh cũ.
fn ma_goi_tiep(mut ma: u16, cho: &HashMap<u16, oneshot::Sender<()>>) -> Option<u16> {
    for _ in 3..=u16::MAX {
        ma = ma.checked_add(1).unwrap_or(3);
        if !cho.contains_key(&ma) {
            return Some(ma);
        }
    }
    None
}

#[cfg(test)]
#[test]
fn ma_goi_khong_de_len_lenh_dang_cho() {
    let (gui, _nhan) = oneshot::channel();
    let cho = HashMap::from([(3, gui)]);
    assert_eq!(ma_goi_tiep(2, &cho), Some(4));
    assert_eq!(ma_goi_tiep(u16::MAX, &HashMap::new()), Some(3));
}

/// Khả dụng của thiết bị trong phiên hiện tại.
#[derive(Clone, Copy, PartialEq)]
enum KhaDung {
    Con,
    Mat,
    ChuaRo,
}

/// Xét khả dụng chỉ bằng tin của phiên hiện tại; không có chủ đề khả dụng thì giữ hành vi cũ là còn.
fn kha_dung(t: &ThucThe, so: &So) -> KhaDung {
    if t.san_sang.is_empty() {
        return KhaDung::Con;
    }
    let mut ds: Vec<(u64, bool)> = Vec::new();
    for s in &t.san_sang {
        let Some(v) = so.gia_tri.get(&s.doc.chu_de) else { continue };
        // Tin của phiên trước không còn chứng minh được gì sau khi nối lại.
        if v.3 != so.phien {
            continue;
        }
        let Some(g) = tinh_gia_tri(&v.0, s.doc.mau.as_deref()) else { continue };
        if g == s.co || g == s.khong {
            ds.push((v.2, g == s.co));
        }
    }
    match t.che_do.as_str() {
        // Một tin mất là mất; đủ mọi tin còn mới là còn, thiếu tin là chưa rõ.
        "all" if ds.iter().any(|d| !d.1) => KhaDung::Mat,
        "all" if ds.len() == t.san_sang.len() => KhaDung::Con,
        // Một tin còn là còn; đủ mọi tin mất mới là mất, thiếu tin là chưa rõ.
        "any" if ds.iter().any(|d| d.1) => KhaDung::Con,
        "any" if ds.len() == t.san_sang.len() => KhaDung::Mat,
        "all" | "any" => KhaDung::ChuaRo,
        // Chế độ còn lại lấy tin mới nhất trong phiên; chưa có tin là chưa rõ.
        _ => match ds.iter().max() {
            Some(d) if d.1 => KhaDung::Con,
            Some(_) => KhaDung::Mat,
            None => KhaDung::ChuaRo,
        },
    }
}

/// Thiết bị đã biết còn nối không; chưa rõ thì chưa coi là còn.
fn san_sang(t: &ThucThe, so: &So) -> bool {
    kha_dung(t, so) == KhaDung::Con
}

/// Chữ gửi đi. Lõi đã kiểm theo lược đồ; kiểm lại vì bản khai có thể đổi giữa lúc xin và lúc được duyệt.
fn than_lenh(g: &Gui, ts: &Bang) -> Result<String, String> {
    let hong = || "Không dựng được lệnh theo mẫu của thiết bị.".to_string();
    match g {
        Gui::Chu(c) => ts.is_empty().then(|| c.clone()).ok_or_else(|| "Hành động này không nhận tham số.".into()),
        Gui::So { ten, duoi, tren, buoc, dang } => {
            let v = ts.get(*ten).and_then(Value::as_f64).ok_or_else(|| format!("Thiếu tham số «{ten}»."))?;
            if ts.len() != 1 || !(*duoi..=*tren).contains(&v) {
                return Err(format!("«{ten}» phải từ {duoi} đến {tren}."));
            }
            // Về đúng nấc thiết bị nhận, và bỏ phần lẻ do phép tính số thực.
            let v = (((v - duoi) / buoc).round() * buoc + duoi).min(*tren);
            let v = (v * 1e6).round() / 1e6;
            let so = if v.fract() == 0.0 { json!(v as i64) } else { json!(v) };
            match dang {
                DangSo::Nguyen { he_so, lech } => Ok(((v * he_so + lech).round() as i64).to_string()),
                DangSo::DenJson { thang } => Ok(json!({"state": "ON", "brightness": (v * thang / 100.0).round() as i64}).to_string()),
                DangSo::Mau(None) => Ok(so.to_string()),
                DangSo::Mau(Some(m)) => tinh_mau(m, json!({"value": so})).ok_or_else(hong),
            }
        }
        Gui::Chon { ds, mau } => {
            let v = ts.get("lua_chon").and_then(Value::as_str).filter(|v| ts.len() == 1 && ds.iter().any(|d| d == v));
            let v = v.ok_or("«lua_chon» không có trong danh sách của thiết bị.")?;
            mau.as_ref().map_or_else(|| Ok(v.to_string()), |m| tinh_mau(m, json!({"value": v})).ok_or_else(hong))
        }
    }
}

fn khai_lenh(l: &Lenh) -> Value {
    let mut ra = json!({"hanh_dong": l.ma, "mo_ta": l.mo_ta});
    let (ten, tham_so) = match &l.gui {
        Gui::Chu(_) => return ra,
        Gui::So { ten, duoi, tren, buoc, .. } => {
            let mo_ta = format!("Từ {duoi} đến {tren}");
            if [duoi, tren, buoc].iter().all(|v| v.fract() == 0.0) {
                (*ten, json!({"type": "integer", "minimum": *duoi as i64, "maximum": *tren as i64, "description": mo_ta}))
            } else {
                (*ten, json!({"type": "number", "minimum": duoi, "maximum": tren, "description": mo_ta}))
            }
        }
        Gui::Chon { ds, .. } => ("lua_chon", json!({"type": "string", "enum": ds, "description": "Một trong các lựa chọn của thiết bị"})),
    };
    ra["tham_so"] = json!({"type": "object", "required": [ten], "additionalProperties": false, "properties": {ten: tham_so}});
    ra
}

impl ModuleRust for Mqtt {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move { self.nghe_thu().await.map(|()| Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let so = khoa(&self.so);
            let tb: HashSet<&str> = so.khai.values().map(|t| t.ten_tb.as_str()).collect();
            let mut ra = json!({"ok": so.gui.is_some(), "so_thiet_bi": tb.len(), "so_thuc_the": so.khai.len(), "so_chu_de": so.gia_tri.len()});
            if so.gui.is_none() {
                ra["loi"] = json!(format!("Chưa kết nối được: {}.", so.loi.as_deref().unwrap_or("đang nối tới máy chủ MQTT")));
            } else if so.bi_tu_choi > 0 {
                ra["ghi_chu"] = json!(format!("Máy chủ MQTT từ chối {} trên {} nhóm chủ đề nên có thể thiếu thiết bị; kiểm lại quyền đọc của tài khoản.", so.bi_tu_choi, SO_LOC));
            }
            ra
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }

    fn chay_nen(&self) -> Option<BoxFuture<'_, ()>> {
        Some(Box::pin(async move {
            let mut nghi = 5;
            loop {
                let bat_dau = Instant::now();
                let Err(e) = self.phien().await;
                tracing::warn!(loi = %e.cau, "mqtt: đứt kết nối");
                {
                    let mut so = khoa(&self.so);
                    so.gui = None;
                    so.loi = Some(e.cau);
                }
                if bat_dau.elapsed() > Duration::from_secs(60) {
                    nghi = 5;
                }
                // Sai mật khẩu thì thử thưa hẳn, kẻo bị máy chủ khoá địa chỉ.
                tokio::time::sleep(Duration::from_secs(if e.tu_choi { 600 } else { nghi })).await;
                nghi = (nghi * 2).min(120);
            }
        }))
    }
}

impl NguonThucThe for Mqtt {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let ds = self.danh_sach();
            {
                let so = khoa(&self.so);
                // Chưa nghe được gì thì báo hỏng; danh sách rỗng sẽ bị hiểu là nhà không có thiết bị.
                if ds.is_empty() && so.gui.is_none() {
                    return Err(format!("Chưa kết nối được máy chủ MQTT: {}.", so.loi.as_deref().unwrap_or("đang nối")));
                }
            }
            Ok(ds
                .iter()
                .map(|d| {
                    let (mut thuoc_tinh, mut tinh_nang, mut rui_ro) = (Map::new(), Vec::new(), "doc");
                    if let Nguon::Khai(t) = &d.nguon {
                        for (k, v) in [("device_class", Some(&t.lop)), ("don_vi", t.don_vi.as_ref())] {
                            if let Some(v) = v.filter(|v| !v.is_empty()) {
                                thuoc_tinh.insert(k.into(), json!(v));
                            }
                        }
                        if self.dieu_khien {
                            tinh_nang = t.lenh.iter().map(khai_lenh).collect();
                        }
                        if cam_dieu_khien(&t.loai) || (t.loai == "cover" && matches!(t.lop.as_str(), "garage" | "gate" | "door")) {
                            rui_ro = "nguy_hiem";
                        } else if !tinh_nang.is_empty() {
                            rui_ro = "ghi";
                        }
                    }
                    let ten = if d.ten == d.ten_tb { d.ten.clone() } else { format!("{} — {}", d.ten_tb, d.ten) };
                    let mut muc = json!({"id": d.id, "ten": ten, "loai": d.loai, "tinh_nang": tinh_nang, "rui_ro_mac_dinh": rui_ro, "thuoc_tinh": thuoc_tinh,
                        "dung_ngay": super::home_assistant::do_thuong(&d.loai)});
                    if let Nguon::Khai(t) = &d.nguon
                        && let Some(ma) = &t.ma_vat_ly
                    {
                        muc["ma_vat_ly"] = json!(ma);
                    }
                    muc
                })
                .collect())
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let can: HashSet<&String> = ids.iter().collect();
            Ok(self.danh_sach().into_iter().filter(|d| can.contains(&d.id)).map(|d| (d.id.clone(), self.trang_thai_mot(&d))).collect())
        })
    }

    fn thuc_hien(&self, id: String, hanh_dong: String, tham_so: Bang) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            Ok(match self.chay(&id, &hanh_dong, &tham_so).await {
                Ok(()) => json!({"ok": true}),
                Err(e) => json!({"ok": false, "loi": e}),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn khai(chu_de: &str, v: Value) -> Vec<(String, ThucThe)> {
        doc_ban_khai(chu_de, v.to_string().as_bytes())
    }

    #[test]
    fn doc_ban_khai_viet_tat_va_gop() {
        // Kiểu Tasmota/ESPHome: viết tắt và `~`.
        let ds = khai("homeassistant/switch/a/config", json!({"~": "nha/o1", "name": "Ổ 1", "cmd_t": "~/cmd", "stat_t": "~/stat", "avty_t": "~/lwt",
            "pl_avail": "Co", "pl_not_avail": "Mat", "dev": {"name": "Ổ cắm bếp"}}));
        let t = &ds[0].1;
        assert_eq!((t.ten_tb.as_str(), t.lenh[0].chu_de.as_str(), t.doc.as_ref().unwrap().chu_de.as_str()), ("Ổ cắm bếp", "nha/o1/cmd", "nha/o1/stat"));
        assert_eq!((t.san_sang[0].doc.chu_de.as_str(), t.san_sang[0].khong.as_str()), ("nha/o1/lwt", "Mat"));
        // Một bản khai cho cả thiết bị.
        let ds = khai("homeassistant/device/x/config", json!({"dev": {"name": "Cảm biến"}, "stat_t": "x/st", "cmps": {
            "t": {"p": "sensor", "dev_cla": "temperature", "val_tpl": "{{ value_json.t }}"}, "khong": {"p": "sensor", "stat_t": "#"}, "hong": 3}}));
        assert_eq!(ds.len(), 1);
        assert_eq!((ds[0].0.as_str(), ds[0].1.ten.as_str()), ("t", "temperature"));
        for hong in ["", "[]", "{", "null", "{\"name\":\"x\"}"] {
            assert!(doc_ban_khai("homeassistant/sensor/a/config", hong.as_bytes()).is_empty());
        }
        assert!(doc_ban_khai("homeassistant/config", b"{}").is_empty());
    }

    #[test]
    fn noi_lai_chua_ro_kha_dung_van_dieu_khien_duoc() {
        let ds = khai("homeassistant/switch/a/config", json!({"name": "Ổ 1", "cmd_t": "nha/o1/cmd", "stat_t": "nha/o1/stat",
            "avty_t": "nha/o1/lwt", "dev": {"name": "Ổ cắm bếp"}}));
        let t = &ds[0].1;
        // Phiên mới, thiết bị chỉ phát tin khả dụng không lưu giữ nên chưa nghe lại:
        // chưa rõ nên chưa coi là còn sống, nhưng cổng điều khiển vẫn mở.
        let mut so = So { phien: 2, ..So::default() };
        assert!(!con_song(t, &so));
        assert!(cho_dieu_khien(t, &so));
        // Tin báo mất của phiên trước cũng không chứng minh được gì cho phiên này.
        so.gia_tri.insert("nha/o1/lwt".into(), ("offline".into(), 0, 1, 1));
        assert!(!con_song(t, &so));
        assert!(cho_dieu_khien(t, &so));
        // Chỉ tin báo mất trong chính phiên này mới đóng cổng điều khiển.
        so.gia_tri.insert("nha/o1/lwt".into(), ("offline".into(), 0, 2, 2));
        assert!(!con_song(t, &so));
        assert!(!cho_dieu_khien(t, &so));
        // Tin còn trong phiên này thì mới coi là còn sống.
        so.gia_tri.insert("nha/o1/lwt".into(), ("online".into(), 0, 3, 2));
        assert!(con_song(t, &so));
        assert!(cho_dieu_khien(t, &so));
    }

    #[test]
    fn kho_khong_ghi_duoc_thiet_bi_ten_duy_nhat_giu_ma_cu() {
        let ds = khai("homeassistant/switch/a/config", json!({"name": "Ổ 1", "cmd_t": "nha/o1/cmd", "stat_t": "nha/o1/stat",
            "dev": {"name": "Ổ cắm bếp"}}));
        let (ma, t) = ds.into_iter().next().unwrap();
        // Đường kho là một thư mục: đọc/ghi sổ chủ mã đều hỏng.
        let goc = std::env::temp_dir().join(format!("mqtt-chu-ma-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&goc);
        std::fs::create_dir_all(&goc).unwrap();
        let m = Mqtt {
            id: "thu".into(),
            tien_to: "mqtt".into(),
            may: "localhost".into(),
            cong: 1883,
            user: String::new(),
            mat_khau: String::new(),
            dieu_khien: false,
            cho_phep_loopback: false,
            so: Mutex::new(So {
                khai: BTreeMap::from([(("homeassistant/switch/a/config".to_string(), ma), Arc::new(t))]),
                tep_chu_ma: Some(KhoTep::moi(goc.clone())),
                ..So::default()
            }),
        };
        let danh_sach = m.danh_sach();
        assert_eq!(danh_sach.len(), 1);
        assert_eq!(danh_sach[0].id, format!("mqtt.{}", ma_goc("Ổ cắm bếp", "Ổ 1")));
        let _ = std::fs::remove_dir_all(goc);
    }

    #[test]
    fn ma_vat_ly_tu_unique_id_va_uniq_id() {
        for khai_ma in [json!({"name": "Ổ", "stat_t": "a/st", "unique_id": "abc"}), json!({"name": "Ổ", "stat_t": "a/st", "uniq_id": "abc"})] {
            let ds = khai("homeassistant/switch/a/config", khai_ma);
            assert_eq!(ds[0].1.ma_vat_ly.as_deref(), Some("mqtt:switch:abc"));
        }
        let ds = khai("homeassistant/switch/a/config", json!({"name": "Ổ", "stat_t": "a/st"}));
        assert_eq!(ds[0].1.ma_vat_ly, None);
    }

    #[test]
    fn lenh_theo_loai_va_loai_cam() {
        for loai in ["lock", "alarm_control_panel", "water_heater", "valve", "siren", "text", "la"] {
            assert!(lenh_cua(loai, json!({"command_topic": "a"}).as_object().unwrap()).is_empty(), "{loai}");
        }
        let gui = |loai: &str, d: Value, ma: &str, ts: Value| {
            let ds = lenh_cua(loai, d.as_object().unwrap());
            let l = ds.iter().find(|l| l.ma == ma)?;
            than_lenh(&l.gui, ts.as_object().unwrap()).ok()
        };
        let c = json!({"command_topic": "a", "payload_stop": null, "set_position_topic": "b", "position_open": 0, "position_closed": 100});
        assert_eq!(gui("cover", c.clone(), "mo", json!({})).as_deref(), Some("OPEN"));
        assert_eq!(gui("cover", c.clone(), "dung", json!({})), None);
        assert_eq!(gui("cover", c, "dat_vi_tri", json!({"muc": 30})).as_deref(), Some("70"));
        assert_eq!(gui("switch", json!({"command_topic": "a", "payload_off": false}), "tat", json!({})).as_deref(), Some("false"));
        let d = json!({"command_topic": "a", "schema": "json", "brightness": true, "brightness_scale": 254});
        assert_eq!(gui("light", d.clone(), "chinh_sang", json!({"muc_sang": 50})).as_deref(), Some(r#"{"brightness":127,"state":"ON"}"#));
        assert_eq!(gui("light", d, "chinh_sang", json!({"muc_sang": 0})), None);
        let n = json!({"command_topic": "a", "min": 5, "max": 30, "step": 0.1, "command_template": "{\"t\": {{ value }}}"});
        assert_eq!(gui("number", n.clone(), "dat_so", json!({"gia_tri": 20.3})).as_deref(), Some("{\"t\": 20.3}"));
        assert_eq!(gui("number", n, "dat_so", json!({"gia_tri": 31})), None);
        let s = json!({"command_topic": "a", "options": ["cao", "thấp"]});
        assert_eq!(gui("select", s.clone(), "chon", json!({"lua_chon": "thấp"})).as_deref(), Some("thấp"));
        assert_eq!(gui("select", s, "chon", json!({"lua_chon": "x"})), None);
        // Chủ đề có dấu đại diện không gửi được.
        assert!(lenh_cua("switch", json!({"command_topic": "nha/#"}).as_object().unwrap()).is_empty());
    }

    #[test]
    fn mau_tinh_gia_tri() {
        let j = r#"{"t":25.349,"a":{"b":true},"s":"x"}"#;
        for (mau, mong) in [
            ("{{ value_json.t }}", Some("25.349")),
            ("{{ value_json.t | round(1) }}", Some("25.3")),
            ("{{ value_json['a'].b }}", Some("True")),
            ("{% if value_json.s == 'x' %}ON{% else %}OFF{% endif %}", Some("ON")),
            ("{% if value_json.t | is_number and not is_number('x') and value_json.t is is_number %}1{% endif %}", Some("1")),
            ("{{ value_json.get('thieu', 5) }}{{ value_json.a.get('b') }}", Some("5True")),
            ("{{ value_json.thieu }}", None),
            ("{{ value_json.thieu | default('') }}", None),
            ("{{ value_json.thieu.sau }}", None),
            ("{{ as_timestamp(value) }}", None),
            ("{% for i in range(9999) %}{% for k in range(9999) %}x{% endfor %}{% endfor %}", None),
        ] {
            assert_eq!(tinh_gia_tri(j, Some(mau)).as_deref(), mong, "{mau}");
        }
        assert_eq!(tinh_gia_tri("không phải json", Some("{{ value_json.t }}")), None);
        assert_eq!(tinh_gia_tri("12", Some("{{ value | int / 10 }}")).as_deref(), Some("1.2"));
    }
}
