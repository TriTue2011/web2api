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
//! - công tắc nằm chung máy với camera, báo động, khoá, bình nóng lạnh hay van (tắt ghi hình, đun nhanh…) là việc nguy hiểm, phải duyệt;
//! - nút, ô số, ô chọn, ô chữ: quản trị phải tự ghi miền vào «nhóm được điều khiển», và mặc định là việc nguy hiểm;
//! - tham số lấy từ thuộc tính thật của từng thiết bị (chế độ máy lạnh, dải màu, danh sách chọn), không phải bảng ghi sẵn;
//! - thiết bị đang mất kết nối thì báo lỗi (Home Assistant trả 200 dù không làm gì);
//! - không lấy được danh sách thì báo lỗi, không trả danh sách rỗng như thể nhà không có thiết bị.
//!
//! Mỗi việc khai `sau_khi_lam` ([`sau_khi_lam`]) và trạng thái kèm các giá trị đặt được ([`gia_tri_dat`]), để trợ lý so với giá trị MONG
//! ĐỢI chứ không chỉ «có đổi hay không».
//! Khớp câu nói với thiết bị (`khop_nhanh.py`) nằm ở `khop_cau.rs`, dùng chung cho mọi module có thiết bị.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use reqwest::Method;
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::{client::generate_key, derive_accept_key};
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use super::loa::{CachPhat, LenhNhac, Loa, LoaDangPhat};
use super::{BoiCanh, BoxFuture, CachGoi, LoiGoi, ModuleRust, PhamVi, TraVe, goi_http, khach_http, sach};
use crate::quan_tri::thiet_bi::{self, NguonThucThe};
use crate::thoi_gian::{ghi_iso_utc_secs, parse_iso_utc_secs, unix_now_secs};

const SO_THUC_THE_TOI_DA: usize = 5_000;
const DEM_TRANG_THAI: Duration = Duration::from_secs(20);
/// Home Assistant trả lời xong lệnh không có nghĩa là thiết bị đã báo trạng thái mới: Zigbee, Z-Wave, Thread có khi trễ vài giây.
/// Trong ngần này sau một lệnh, bản đọc được có thể vẫn là trạng thái cũ nên không được giữ lâu.
const CHO_DOI: Duration = Duration::from_secs(10);
/// Khi liệt kê thiết bị thì không cần tải lại cả danh sách theo nhịp đọc trạng thái.
const DEM_CHO_DOI: Duration = Duration::from_secs(2);
/// Ngắn hơn nhịp đọc lại của trợ lý (400 ms); nhiều người hỏi cùng lúc vẫn chỉ một lượt.
const DEM_MOT: Duration = Duration::from_millis(300);
const CHO_DOC_MOT: Duration = Duration::from_secs(2);
const DEM_KHU: Duration = Duration::from_secs(600);
const DEM_KHU_KHI_LOI: Duration = Duration::from_secs(60);
/// Danh sách lộ diện của nhà nghìn thực thể chỉ khoảng trăm KB.
const TRAN_LO_DIEN: usize = 4 * 1024 * 1024;
const NHOM_MAC_DINH: &str = "light,switch,fan,scene,media_player,input_boolean,climate";
/// Tách thực thể đọc và ghi để áp dụng đúng mức rủi ro.
const DOC_AUTOMATION: &str = "w2a.doc_automation";
const GHI_AUTOMATION: &str = "w2a.ghi_automation";
/// Dùng chung cả khi module vừa được dựng lại.
static KHOA_AUTOMATION: Mutex<()> = Mutex::const_new(());
/// Bản trước và bản gửi đi; không có bản trước thì lùi bằng cách xoá.
type BanLui = (Option<Value>, Value);
/// Vị trí bản đang lùi, để nhận ra lệnh đã làm xong sau khi hết giờ chờ.
type SoLui = (Vec<BanLui>, Option<usize>);
/// Mỗi khu vực một dòng JSON `["tên khu", ["entity_id", …]]`; rồi mỗi máy an ninh (hay bình nóng lạnh, van) một dòng
/// `["entity_id", …]` gồm mọi thực thể của máy đó, một dòng `{"cam": […]}` gồm mọi thực thể chung máy với camera,
/// một dòng `{"nguoi": […]}` gồm mọi thực thể chung máy với điện thoại (`device_tracker` có `source_type` là `gps`),
/// một dòng `{"an": […]}` gồm các thực thể bị ẩn, và một dòng `true` ở cuối để biết đã đọc hết. Mẫu cố định, không ghép chữ từ ngoài vào.
const MAU_KHU: &str = "{% for a in areas() %}{{ [area_name(a), area_entities(a) | list] | to_json }}\n{% endfor %}\
{% for m in ['camera', 'alarm_control_panel', 'lock', 'water_heater', 'valve'] %}{% for s in states[m] %}{% set d = device_id(s.entity_id) %}\
{% if d %}{{ device_entities(d) | list | to_json }}\n{% endif %}{% endfor %}{% endfor %}\
{% set ns = namespace(ds=[]) %}{% for s in states.camera %}{% set d = device_id(s.entity_id) %}\
{% if d %}{% set ns.ds = ns.ds + (device_entities(d) | list) %}{% endif %}{% endfor %}{{ {'cam': ns.ds} | to_json }}\n\
{% set ns = namespace(ds=[]) %}{% for s in states.device_tracker %}{% if state_attr(s.entity_id, 'source_type') == 'gps' %}\
{% set d = device_id(s.entity_id) %}{% if d %}{% set ns.ds = ns.ds + (device_entities(d) | list) %}{% endif %}{% endif %}{% endfor %}\
{{ {'nguoi': ns.ds} | to_json }}\n\
{{ {'an': states | map(attribute='entity_id') | select('is_hidden_entity') | list} | to_json }}\ntrue\n";
/// Tích hợp phát YouTube/Zing trong Home Assistant (kho TriTue2011/youtube) và mẫu lấy mã cấu hình của nó.
const TICH_HOP_NHAC: &str = "tritue_youtube_player";
const MAU_TRINH_PHAT: &str =
    "{{ integration_entities('tritue_youtube_player') | map('config_entry_id') | reject('none') | unique | list | to_json }}";
/// Tích hợp giải xong luồng rồi mới trả lời.
const CHO_PHAT_NHAC: Duration = Duration::from_secs(100);
/// Chỉ liệt kê từng nấc số khi danh sách đủ ngắn.
const SO_NAC_TOI_DA: usize = 200;
/// Bit «tua được» trong `supported_features` của `media_player`.
const TUA_DUOC: u64 = 2;

/// Tham số duy nhất của một hành động.
struct ThamSo {
    ten: &'static str,
    truong_ha: &'static str,
    kieu: Kieu,
    /// Chỗ đọc giá trị đang có, để biết lệnh đã được làm đúng chưa.
    doc: Option<Doc>,
}

struct Doc {
    /// Thuộc tính Home Assistant; rỗng là chính trạng thái.
    o: &'static str,
    /// Nhân với số này thì ra đơn vị của tham số.
    he_so: f64,
    /// Trường của trạng thái trả ra mang giá trị này, và chữ gọi nó khi nói với người dùng.
    truong: &'static str,
    ten: &'static str,
}

/// Trường có sẵn của mọi trạng thái.
const GIA_TRI: &str = "gia_tri";

const fn doc(o: &'static str, he_so: f64, truong: &'static str, ten: &'static str) -> Option<Doc> {
    Some(Doc { o, he_so, truong, ten })
}

enum Kieu {
    /// `he_so`: nhân với số này trước khi gửi (âm lượng 0–100 thành 0–1).
    So { bien: Bien, he_so: f64 },
    /// Một trong danh sách ở thuộc tính này của thiết bị.
    Chon(&'static str),
    /// `#RRGGBB`.
    Mau,
    Chu,
}

enum Bien {
    /// Số nguyên trong khoảng cố định.
    San(i64, i64),
    /// Khoảng nằm ở hai thuộc tính này của thiết bị.
    Theo(&'static str, &'static str),
}

struct HanhDong {
    ma: &'static str,
    mo_ta: &'static str,
    dich_vu: &'static str,
    tham_so: Option<ThamSo>,
    /// Trường cố định gửi kèm.
    kem: Option<(&'static str, bool)>,
    /// Thiết bị có thuộc tính thế này thì làm được không.
    khi: fn(&Value) -> bool,
    /// Trạng thái sau khi làm xong. Rỗng: Home Assistant không cho biết.
    den: &'static [&'static str],
}

/// Giới hạn của tham số trên đúng một thiết bị.
enum Muc {
    So { duoi: f64, tren: f64, nguyen: bool, nac: Option<f64> },
    TocDo(Vec<i64>),
    Chon(Vec<String>),
    Mau,
    Chu(u64, u64),
}

const fn hd(ma: &'static str, mo_ta: &'static str, dich_vu: &'static str, den: &'static [&'static str]) -> HanhDong {
    HanhDong { ma, mo_ta, dich_vu, tham_so: None, kem: None, khi: |_| true, den }
}

const fn hd_ts(ma: &'static str, mo_ta: &'static str, dich_vu: &'static str, tham_so: ThamSo, khi: fn(&Value) -> bool) -> HanhDong {
    HanhDong { ma, mo_ta, dich_vu, tham_so: Some(tham_so), kem: None, khi, den: &[] }
}

const fn so_san(ten: &'static str, truong_ha: &'static str, bien: (i64, i64), he_so: f64, doc: Option<Doc>) -> ThamSo {
    ThamSo { ten, truong_ha, kieu: Kieu::So { bien: Bien::San(bien.0, bien.1), he_so }, doc }
}

const fn so_theo(ten: &'static str, truong_ha: &'static str, bien: (&'static str, &'static str), doc: Option<Doc>) -> ThamSo {
    ThamSo { ten, truong_ha, kieu: Kieu::So { bien: Bien::Theo(bien.0, bien.1), he_so: 1.0 }, doc }
}

const fn chon(ten: &'static str, truong_ha: &'static str, danh_sach: &'static str, doc: Option<Doc>) -> ThamSo {
    ThamSo { ten, truong_ha, kieu: Kieu::Chon(danh_sach), doc }
}

/// Bit trong `supported_features` (hằng `*EntityFeature` của từng miền trong mã Home Assistant).
fn co_bit(a: &Value, bit: u64) -> bool {
    a["supported_features"].as_u64().unwrap_or(0) & bit != 0
}

fn co_che_do_mau(a: &Value, che_do: &[&str]) -> bool {
    a["supported_color_modes"].as_array().into_iter().flatten().any(|m| m.as_str().is_some_and(|m| che_do.contains(&m)))
}

/// `HVACMode` của Home Assistant, trừ «off»: bật máy lạnh thì nó về chế độ dùng lần trước.
const MAY_LANH_CHAY: &[&str] = &["heat", "cool", "heat_cool", "auto", "dry", "fan_only"];

const DAT_NHIET_DO: HanhDong = hd_ts(
    "dat_nhiet_do",
    "Đặt nhiệt độ",
    "set_temperature",
    so_theo("muc", "temperature", ("min_temp", "max_temp"), doc("temperature", 1.0, "nhiet_do_dat", "nhiệt độ")),
    // Máy chỉ có quạt vẫn khai min_temp/max_temp. Bản cũ không khai `supported_features` thì cứ cho.
    |a| a["supported_features"].is_null() || co_bit(a, 1),
);

fn hanh_dong_cua(mien: &str) -> &'static [HanhDong] {
    match mien {
        "light" => {
            const DS: &[HanhDong] = &[
                hd("bat", "Bật đèn", "turn_on", &["on"]),
                hd("tat", "Tắt đèn", "turn_off", &["off"]),
                hd_ts(
                    "chinh_sang",
                    "Chỉnh độ sáng 0–100",
                    "turn_on",
                    so_san("muc_sang", "brightness_pct", (0, 100), 1.0, doc("brightness", 100.0 / 255.0, "do_sang", "độ sáng")),
                    // Đèn chỉ bật/tắt khai duy nhất chế độ «onoff»: chỉnh sáng không có tác dụng.
                    |a| !a["supported_color_modes"].as_array().is_some_and(|m| !m.is_empty() && m.iter().all(|m| m == "onoff")),
                ),
                hd_ts(
                    "dat_mau",
                    "Đặt màu đèn",
                    "turn_on",
                    // Đèn đổi màu qua hệ khác rồi báo lại lệch vài đơn vị nên không so được: không khai chỗ đọc.
                    ThamSo { ten: "mau", truong_ha: "rgb_color", kieu: Kieu::Mau, doc: None },
                    |a| co_che_do_mau(a, &["hs", "xy", "rgb", "rgbw", "rgbww"]),
                ),
                hd_ts(
                    "dat_nhiet_do_mau",
                    "Đặt nhiệt độ màu, số nhỏ là vàng ấm, số lớn là trắng lạnh",
                    "turn_on",
                    so_theo(
                        "do_k",
                        "color_temp_kelvin",
                        ("min_color_temp_kelvin", "max_color_temp_kelvin"),
                        doc("color_temp_kelvin", 1.0, "nhiet_do_mau", "nhiệt độ màu"),
                    ),
                    |a| co_che_do_mau(a, &["color_temp"]),
                ),
            ];
            DS
        }
        "switch" | "input_boolean" => {
            const DS: &[HanhDong] = &[hd("bat", "Bật", "turn_on", &["on"]), hd("tat", "Tắt", "turn_off", &["off"])];
            DS
        }
        "fan" => {
            const DS: &[HanhDong] = &[
                hd("bat", "Bật", "turn_on", &["on"]),
                hd("tat", "Tắt", "turn_off", &["off"]),
                hd_ts(
                    "dat_toc_do",
                    "Đặt tốc độ quạt 0–100",
                    "set_percentage",
                    so_san("muc", "percentage", (0, 100), 1.0, doc("percentage", 1.0, "toc_do", "tốc độ")),
                    |a| co_bit(a, 1),
                ),
                HanhDong { kem: Some(("oscillating", true)), khi: |a| co_bit(a, 2), ..hd("bat_quay", "Bật quay", "oscillate", &[]) },
                HanhDong { kem: Some(("oscillating", false)), khi: |a| co_bit(a, 2), ..hd("tat_quay", "Tắt quay", "oscillate", &[]) },
            ];
            DS
        }
        "scene" => {
            const DS: &[HanhDong] = &[hd("kich_hoat", "Kích hoạt cảnh", "turn_on", &[])];
            DS
        }
        "media_player" => {
            const DS: &[HanhDong] = &[
                // Tắt máy khác với dừng bài: thiếu việc này thì «tắt tivi» bị làm thành «Dừng».
                HanhDong { khi: |a| a["supported_features"].is_null() || co_bit(a, 128), ..hd("bat", "Bật", "turn_on", &["on", "idle", "playing", "paused", "buffering"]) },
                HanhDong { khi: |a| a["supported_features"].is_null() || co_bit(a, 256), ..hd("tat", "Tắt", "turn_off", &["off", "standby"]) },
                // Nhận bài (512) khác với phát tiếp (16384). Chưa khai khả năng là chưa biết, không phải bằng 0.
                HanhDong { khi: |a| a["supported_features"].is_null() || co_bit(a, 16384), ..hd("phat", "Phát", "media_play", &["playing", "buffering"]) },
                HanhDong { khi: |a| a["supported_features"].is_null() || co_bit(a, 1), ..hd("tam_dung", "Tạm dừng", "media_pause", &["paused"]) },
                HanhDong { khi: |a| a["supported_features"].is_null() || co_bit(a, 4096), ..hd("dung", "Dừng", "media_stop", &[]) },
                hd_ts(
                    "chinh_am_luong",
                    "Chỉnh âm lượng 0–100",
                    "volume_set",
                    so_san("muc", "volume_level", (0, 100), 0.01, doc("volume_level", 100.0, "am_luong", "âm lượng")),
                    |a| a["supported_features"].is_null() || co_bit(a, 4),
                ),
                hd_ts("tua", "Tua tới giây chọn", "media_seek", so_san("giay", "seek_position", (0, 86_400), 1.0, None), tua_duoc),
            ];
            DS
        }
        "climate" => {
            const DS: &[HanhDong] = &[
                DAT_NHIET_DO,
                HanhDong { khi: |a| co_bit(a, 256), ..hd("bat", "Bật", "turn_on", MAY_LANH_CHAY) },
                HanhDong { khi: |a| co_bit(a, 128), ..hd("tat", "Tắt", "turn_off", &["off"]) },
                hd_ts(
                    "chon_che_do",
                    "Chọn chế độ",
                    "set_hvac_mode",
                    chon("che_do", "hvac_mode", "hvac_modes", doc("", 1.0, GIA_TRI, "chế độ")),
                    |_| true,
                ),
                hd_ts(
                    "chon_quat",
                    "Chọn mức quạt",
                    "set_fan_mode",
                    chon("muc_quat", "fan_mode", "fan_modes", doc("fan_mode", 1.0, "muc_quat", "mức quạt")),
                    |a| co_bit(a, 8),
                ),
            ];
            DS
        }
        "cover" => {
            const DS: &[HanhDong] = &[
                HanhDong { khi: |a| !co_bit(a, 4), ..hd("mo", "Mở", "open_cover", &["open", "opening"]) },
                // Rèm biết vị trí thì đang hé cũng là «open»: khai trạng thái đích sẽ thành «vốn đã mở» dù nó vừa chạy tới hết.
                HanhDong { khi: |a| co_bit(a, 4), ..hd("mo", "Mở", "open_cover", &[]) },
                hd("dong", "Đóng", "close_cover", &["closed", "closing"]),
                hd("dung", "Dừng", "stop_cover", &[]),
                hd_ts(
                    "dat_vi_tri",
                    "Đặt vị trí, 100 là mở hết",
                    "set_cover_position",
                    so_san("muc", "position", (0, 100), 1.0, doc("current_position", 1.0, "vi_tri", "vị trí")),
                    |a| co_bit(a, 4),
                ),
            ];
            DS
        }
        "button" => {
            const DS: &[HanhDong] = &[hd("nhan", "Nhấn", "press", &[])];
            DS
        }
        "number" => {
            const DS: &[HanhDong] = &[hd_ts(
                "dat_so",
                "Đặt giá trị",
                "set_value",
                so_theo("gia_tri", "value", ("min", "max"), doc("", 1.0, GIA_TRI, "giá trị")),
                |_| true,
            )];
            DS
        }
        "select" => {
            const DS: &[HanhDong] = &[hd_ts(
                "chon",
                "Chọn",
                "select_option",
                chon("lua_chon", "option", "options", doc("", 1.0, GIA_TRI, "lựa chọn")),
                |_| true,
            )];
            DS
        }
        "text" => {
            const DS: &[HanhDong] = &[hd_ts(
                "dat_chu",
                "Đặt nội dung chữ",
                "set_value",
                ThamSo { ten: "chu", truong_ha: "value", kieu: Kieu::Chu, doc: doc("", 1.0, GIA_TRI, "nội dung") },
                // Ô mật khẩu: chữ đặt vào sẽ đi qua AI, nhật ký và phiếu duyệt.
                |a| !la_o_mat_khau(a),
            )];
            DS
        }
        "lock" => {
            const DS: &[HanhDong] =
                &[hd("khoa", "Khoá", "lock", &["locked", "locking"]), hd("mo_khoa", "Mở khoá", "unlock", &["unlocked", "unlocking"])];
            DS
        }
        "alarm_control_panel" => {
            const DS: &[HanhDong] = &[
                hd("kich_hoat", "Kích hoạt báo động", "alarm_arm_away", &["armed_away", "arming"]),
                hd("tat_che_do", "Tắt báo động", "alarm_disarm", &["disarmed"]),
            ];
            DS
        }
        "water_heater" => {
            const DS: &[HanhDong] = &[
                hd("bat", "Bật bình nóng lạnh", "turn_on", &[]),
                hd("tat", "Tắt bình nóng lạnh", "turn_off", &["off"]),
                DAT_NHIET_DO,
            ];
            DS
        }
        "valve" => {
            const DS: &[HanhDong] =
                &[hd("mo", "Mở van", "open_valve", &["open", "opening"]), hd("dong", "Đóng van", "close_valve", &["closed", "closing"])];
            DS
        }
        _ => &[],
    }
}

/// Cửa ra vào, không phải rèm.
pub(super) fn la_cua_ra_vao(device_class: &str) -> bool {
    matches!(device_class, "garage" | "gate" | "door")
}

/// Đồ thường ngày: chủ máy chốt dùng ngay, không xác nhận từng món (loại nguy hiểm đã bị `rui_ro` chặn trước).
pub(super) fn do_thuong(mien: &str) -> bool {
    matches!(mien, "light" | "fan" | "media_player" | "climate")
}

/// Mức rủi ro theo CẤU TRÚC (miền và `device_class`), không theo tên thiết bị.
fn rui_ro(mien: &str, device_class: &str, co_viec: bool) -> &'static str {
    match mien {
        // Cảnh có thể điều khiển cả khoá cửa hay bình nóng lạnh.
        "scene" | "lock" | "alarm_control_panel" | "water_heater" | "valve" => "nguy_hiem",
        "cover" if la_cua_ra_vao(device_class) => "nguy_hiem",
        // Không biết tải nối vào công tắc hay ổ cắm rời có phải bếp, bình nóng lạnh hay không.
        "switch" if co_viec => "nguy_hiem",
        // Nút, ô số, ô chọn, ô chữ điều khiển được BẤT CỨ thứ gì (cả bếp), mà Home Assistant không cho biết là thứ gì. Quản trị biết thì
        // tự hạ từng cái; chưa cho điều khiển thì chỉ là chỗ đọc.
        "button" | "number" | "select" | "text" if co_viec => "nguy_hiem",
        "button" | "number" | "select" | "text" => "doc",
        _ if hanh_dong_cua(mien).is_empty() => "doc",
        _ => "ghi",
    }
}

fn tua_duoc(attrs: &Value) -> bool {
    co_bit(attrs, TUA_DUOC)
}

/// Loa nhận bài gửi tới (`PLAY_MEDIA`). Chưa khai khả năng là chưa biết, không phải không nhận.
fn nhan_bai(attrs: &Value) -> bool {
    attrs["supported_features"].is_null() || co_bit(attrs, 512)
}

fn la_o_mat_khau(attrs: &Value) -> bool {
    attrs["mode"] == "password"
}

/// Số trong thuộc tính, hoặc trạng thái (Home Assistant viết trạng thái bằng chữ).
fn doc_so(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|v: &f64| v.is_finite())
}

/// Nấc tính từ cận dưới; chỉ chừa sai số biểu diễn số thực.
fn dung_nac(v: f64, duoi: f64, nac: f64) -> bool {
    let n = (v - duoi) / nac;
    // Sai số của hai số trước phép trừ cũng phải tính theo đơn vị nấc.
    let lon = n.abs().max(1.0).max(v.abs().max(duoi.abs()) / nac);
    n.is_finite() && (n - n.round()).abs() <= (8.0 * f64::EPSILON * lon).min(1e-7)
}

/// `None`: thiết bị không khai giới hạn nên không dùng được hành động.
fn muc_cua(t: &ThamSo, attrs: &Value) -> Option<Muc> {
    match &t.kieu {
        Kieu::So { bien: Bien::San(duoi, tren), .. } => {
            if t.truong_ha == "percentage" && !attrs["percentage_step"].is_null() {
                let nac = doc_so(&attrs["percentage_step"]).filter(|n| *n > 0.0 && *n <= 100.0)?;
                if nac > 1.0 {
                    // Home Assistant báo phần trăm nguyên, bỏ phần lẻ: ba nấc là 33, 66, 100.
                    let so_nac = (100.0 / nac).round() as i64;
                    return Some(Muc::TocDo((0..=so_nac).map(|i| i * 100 / so_nac).collect()));
                }
            }
            Some(Muc::So { duoi: *duoi as f64, tren: *tren as f64, nguyen: true, nac: None })
        }
        Kieu::So { bien: Bien::Theo(duoi, tren), .. } => {
            let (duoi, tren) = (doc_so(&attrs[*duoi])?, doc_so(&attrs[*tren])?);
            let nac = match t.truong_ha {
                "value" => Some(doc_so(&attrs["step"]).filter(|n| *n > 0.0)?),
                "temperature" if !attrs["target_temp_step"].is_null() => {
                    Some(doc_so(&attrs["target_temp_step"]).filter(|n| *n > 0.0)?)
                }
                _ => None,
            };
            let nguyen = t.truong_ha == "color_temp_kelvin"
                || nac.is_some_and(|n| [duoi, tren, n].iter().all(|v| v.fract() == 0.0));
            (duoi <= tren).then_some(Muc::So { duoi, tren, nguyen, nac })
        }
        Kieu::Chon(o) => {
            // Lựa chọn mà làm sạch xong khác đi thì gửi lại Home Assistant không nhận: bỏ hẳn.
            let ds = attrs[*o].as_array()?.iter().filter_map(Value::as_str).filter(|c| !c.is_empty() && sach(c, 100) == **c);
            let ds: Vec<String> = ds.map(String::from).collect();
            (!ds.is_empty()).then_some(Muc::Chon(ds))
        }
        Kieu::Mau => Some(Muc::Mau),
        Kieu::Chu => Some(Muc::Chu(attrs["min"].as_u64().unwrap_or(0), attrs["max"].as_u64().unwrap_or(255).min(255))),
    }
}

/// Hành động dùng được trên đúng thiết bị này, kèm giới hạn của tham số. Chỉ xét thuộc tính nêu KHẢ NĂNG, không xét giá trị đang có:
/// danh sách hành động đổi theo lúc bật tắt thì lần nào quản trị cũng phải xác nhận lại.
fn hanh_dong_duoc(mien: &str, attrs: &Value) -> Vec<(&'static HanhDong, Option<Muc>)> {
    hanh_dong_cua(mien)
        .iter()
        .filter(|h| (h.khi)(attrs))
        .filter_map(|h| match &h.tham_so {
            Some(t) => Some((h, Some(muc_cua(t, attrs)?))),
            None => Some((h, None)),
        })
        .collect()
}

/// Trạng thái phải thế nào sau khi làm, theo khuôn trợ lý đọc (`tro_ly/doc_lai.rs`). `None`: không có gì chắc để so.
fn sau_khi_lam(h: &HanhDong, muc: Option<&Muc>, attrs: &Value) -> Option<Value> {
    if let Some(("oscillating", quay)) = h.kem {
        return Some(json!({"quay": [if quay { "on" } else { "off" }]}));
    }
    let Some(t) = &h.tham_so else { return (!h.den.is_empty()).then(|| json!({GIA_TRI: h.den})) };
    let d = t.doc.as_ref()?;
    let mut so = json!({"tham_so": t.ten, "ten": d.ten});
    if let Some(Muc::So { tren, .. }) = muc {
        so["sai"] = json!(sai_so(t.truong_ha, attrs, *tren)?);
    } else if let Some(Muc::TocDo(_)) = muc {
        so["sai"] = json!(0.0);
    }
    Some(json!({d.truong: so}))
}

fn khai_hanh_dong(h: &HanhDong, muc: Option<Muc>, attrs: &Value) -> Value {
    let mut ra = json!({"hanh_dong": h.ma, "mo_ta": h.mo_ta});
    if let Some(s) = sau_khi_lam(h, muc.as_ref(), attrs) {
        ra["sau_khi_lam"] = s;
    }
    if let (Some(t), Some(muc)) = (&h.tham_so, muc) {
        let thuoc_tinh = match muc {
            Muc::So { duoi, tren, nguyen, nac } => {
                let so = |v: f64| if nguyen { json!(v as i64) } else { json!(v) };
                let mut p = json!({
                    "type": if nguyen { "integer" } else { "number" },
                    "minimum": so(duoi), "maximum": so(tren), "description": format!("Từ {duoi} đến {tren}"),
                });
                if let Some(nac) = nac {
                    p["description"] = json!(format!("Từ {duoi} đến {tren}, mỗi nấc {nac} tính từ {duoi}"));
                    // `multipleOf` tính từ 0, không phải từ cận dưới.
                    if dung_nac(duoi, 0.0, nac) {
                        p["multipleOf"] = so(nac);
                    } else if (tren - duoi) / nac < SO_NAC_TOI_DA as f64 {
                        // Làm tròn theo số chữ số thập phân thiết bị khai, cả ở các nấc giữa.
                        let so_le = |v: f64| v.to_string().split_once('.').map_or(0, |(_, le)| le.len());
                        let le = so_le(duoi).max(so_le(nac));
                        let n = (tren - duoi) / nac;
                        let khit = dung_nac(tren, duoi, nac);
                        let cuoi = if khit { n.round() } else { n.floor() } as usize;
                        let ds: Vec<Value> = (0..=cuoi)
                            .map(|i| {
                                if khit && i == cuoi {
                                    return so(tren);
                                }
                                let v = duoi + i as f64 * nac;
                                so(format!("{v:.le$}").parse().unwrap_or(v))
                            })
                            .collect();
                        p["enum"] = json!(ds);
                    }
                }
                p
            }
            Muc::TocDo(ds) => json!({
                "type": "integer", "minimum": 0, "maximum": 100, "enum": ds, "description": "Tốc độ quạt theo phần trăm",
            }),
            Muc::Chon(ds) => {
                // Tên chế độ là bộ cố định của Home Assistant (`HVACMode`); các danh sách khác do thiết bị đặt.
                let mo_ta = if t.truong_ha == "hvac_mode" {
                    "cool: lạnh, heat: sưởi, dry: hút ẩm, fan_only: chỉ quạt, auto và heat_cool: tự động, off: tắt"
                } else {
                    "Một trong các lựa chọn của thiết bị"
                };
                json!({"type": "string", "enum": ds, "description": mo_ta})
            }
            Muc::Mau => json!({"type": "string", "minLength": 7, "maxLength": 7, "description": "Mã màu #RRGGBB, ví dụ #FF0000 là đỏ"}),
            Muc::Chu(ngan, dai) => json!({"type": "string", "minLength": ngan, "maxLength": dai, "description": "Chữ cần đặt"}),
        };
        ra["tham_so"] = json!({
            "type": "object", "required": [t.ten], "additionalProperties": false, "properties": {t.ten: thuoc_tinh},
        });
    }
    ra
}

fn doc_mau(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// Thân gửi dịch vụ. Lõi đã kiểm theo lược đồ; kiểm lại ở đây vì giới hạn có thể đổi giữa lúc xin và lúc được duyệt.
fn than_dich_vu(eid: &str, h: &HanhDong, muc: Option<Muc>, ts: &Map<String, Value>) -> Result<Value, String> {
    let mut than = json!({"entity_id": eid});
    if let Some((k, v)) = h.kem {
        than[k] = json!(v);
    }
    let (Some(t), Some(muc)) = (&h.tham_so, muc) else {
        return if ts.is_empty() { Ok(than) } else { Err("Hành động này không nhận tham số.".into()) };
    };
    let v = ts.get(t.ten).filter(|_| ts.len() == 1).ok_or_else(|| format!("Cần đúng một tham số «{}».", t.ten))?;
    let chu = || v.as_str().ok_or_else(|| format!("«{}» phải là chữ.", t.ten));
    than[t.truong_ha] = match muc {
        Muc::So { duoi, tren, nguyen, nac } => {
            let v = v.as_f64().ok_or_else(|| format!("«{}» phải là số.", t.ten))?;
            if v < duoi || v > tren || (nguyen && v.fract() != 0.0) {
                return Err(format!("«{}» phải từ {duoi} đến {tren}.", t.ten));
            }
            if let Some(nac) = nac
                && !dung_nac(v, duoi, nac)
            {
                return Err(format!("«{}» phải đúng nấc {nac} tính từ {duoi}.", t.ten));
            }
            match t.kieu {
                Kieu::So { he_so, .. } if he_so != 1.0 => json!(v * he_so),
                _ if nguyen => json!(v as i64),
                _ => json!(v),
            }
        }
        Muc::TocDo(ds) => {
            let v = v.as_i64().filter(|v| ds.contains(v)).ok_or("Tốc độ không đúng nấc của quạt.")?;
            json!(v)
        }
        Muc::Chon(ds) => {
            let v = chu()?;
            json!(ds.iter().find(|d| *d == v).ok_or_else(|| format!("«{}» không có trong danh sách lựa chọn hiện tại.", t.ten))?)
        }
        Muc::Mau => json!(doc_mau(chu()?).ok_or_else(|| format!("«{}» phải là mã màu dạng #RRGGBB.", t.ten))?),
        Muc::Chu(ngan, dai) => {
            let v = chu()?;
            if !(ngan..=dai).contains(&(v.chars().count() as u64)) {
                return Err(format!("«{}» phải dài từ {ngan} đến {dai} ký tự.", t.ten));
            }
            json!(v)
        }
    };
    Ok(than)
}

/// Lệch tới mức này vẫn là làm đúng: thiết bị làm tròn theo nấc của nó. Chỉ dùng thuộc tính khả năng, vì nó nằm trong lời khai mà quản
/// trị đã xác nhận. `None`: không so được.
fn sai_so(truong_ha: &str, attrs: &Value, tren: f64) -> Option<f64> {
    let nac = |o: &str| doc_so(&attrs[o]).filter(|n| *n > 0.0);
    Some(match truong_ha {
        "temperature" => nac("target_temp_step").map_or(0.5, |n| n / 2.0),
        "value" => nac("step").map_or(0.0, |n| n / 2.0),
        "percentage" => 0.0,
        // Đèn nhận theo mired (một triệu chia cho độ K), số nguyên.
        "color_temp_kelvin" => (tren * tren / 1e6).ceil(),
        // Rèm dừng theo quán tính của động cơ.
        "position" => 5.0,
        _ => 1.0,
    })
}

/// Giá trị đang có của những thứ đặt được (nhiệt độ đặt, độ sáng, vị trí…), mỗi thứ một trường, theo đơn vị của tham số.
fn gia_tri_dat(mien: &str, s: &Value) -> Vec<(&'static str, Value)> {
    let attrs = &s["attributes"];
    let doc = |(h, muc): (&'static HanhDong, Option<Muc>)| {
        let d = h.tham_so.as_ref()?.doc.as_ref().filter(|d| d.truong != GIA_TRI)?;
        let tho = &attrs[d.o];
        let v = match muc {
            // Đèn tắt thì Home Assistant bỏ trống độ sáng.
            Some(Muc::So { .. }) if d.o == "brightness" && s["state"] == "off" => json!(0),
            Some(Muc::So { nguyen: true, .. } | Muc::TocDo(_)) => json!((doc_so(tho)? * d.he_so).round() as i64),
            Some(Muc::So { .. }) => json!(doc_so(tho)? * d.he_so),
            _ => json!(sach(tho.as_str()?, 255)),
        };
        Some((d.truong, v))
    };
    hanh_dong_duoc(mien, attrs).into_iter().filter_map(doc).collect()
}

/// Bản đã đọc và lúc nó HẾT hạn. Hạn tính lúc tải: tính lúc đọc thì bản tải ngay sau lệnh lại được giữ lâu.
type Dem<T> = Mutex<Option<(Instant, Arc<T>)>>;

/// Thực thể vừa nhận lệnh. Mỗi lệnh có khoá riêng, lượt đọc cũ không ghi vào bản của lệnh mới.
struct VuaLenh {
    luc: Instant,
    /// Lúc bắt đầu, hạn dùng và kết quả; đệm cả lượt hỏi hỏng để những người đang chờ không lần lượt hỏi lại.
    doc: Mutex<Option<(Instant, Instant, Option<Value>)>>,
}

/// Hai hạn của cùng một bản: đọc trạng thái và liệt kê thiết bị.
struct BanStates {
    bat_dau: Instant,
    doc_den: Instant,
    liet_ke_den: Instant,
    ds: Arc<Vec<Value>>,
}

struct HomeAssistant {
    id: String,
    tien_to: String,
    goc: String,
    token: String,
    nhom: Vec<String>,
    cach: CachGoi,
    dem_states: Mutex<Option<BanStates>>,
    /// Khoá là mã Home Assistant đã liệt kê, nhận lệnh trong [`CHO_DOI`] gần nhất.
    vua_lenh: Mutex<HashMap<String, Arc<VuaLenh>>>,
    /// Lượt hỏng hết hạn sớm hơn.
    dem_khu: Dem<Nha>,
    /// Thư mục riêng của tài khoản chạy máy chủ.
    ban_lui: Option<PathBuf>,
    /// Để đọc mức rủi ro quản trị đã đặt cho từng thiết bị.
    nha: Option<super::cong_nha::CongNha>,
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
        vua_lenh: Mutex::default(),
        dem_khu: Mutex::default(),
        ban_lui: std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute()).map(|p| p.join(".local/state"))
            })
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute()))
            .or_else(|| std::env::home_dir().filter(|p| p.is_absolute()).map(|p| p.join(".local/state")))
            .map(|p| p.join("w2a/home-assistant")),
        nha: bc.nha.clone(),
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

    async fn states(&self, doc_lai: bool) -> Result<Arc<Vec<Value>>, String> {
        self.states_co_moc(doc_lai).await.map(|(_, ds)| ds)
    }

    async fn states_co_moc(&self, doc_lai: bool) -> Result<(Instant, Arc<Vec<Value>>), String> {
        self.doc_states(doc_lai).await
    }

    /// Khoá giữ suốt lượt tải: nhiều người hỏi cùng lúc cũng chỉ một lượt tới Home Assistant.
    async fn doc_states(&self, doc_lai: bool) -> Result<(Instant, Arc<Vec<Value>>), String> {
        let mut dem = self.dem_states.lock().await;
        if let Some(ban) = &*dem
            && Instant::now() < (if doc_lai { ban.doc_den } else { ban.liet_ke_den })
        {
            return Ok((ban.bat_dau, ban.ds.clone()));
        }
        let vua_lenh = self.vua_lenh.lock().await.values().any(|v| v.luc.elapsed() < CHO_DOI);
        // Danh sách có thể chụp trạng thái cũ rồi trả sau lượt hỏi riêng.
        let bat_dau = Instant::now();
        let tho = self.goi(Method::GET, "/api/states", None).await?;
        let Ok(Value::Array(mut ds)) = serde_json::from_slice(&tho) else {
            return Err("Home Assistant trả danh sách thiết bị sai định dạng.".into());
        };
        ds.retain(|s| s["entity_id"].as_str().is_some_and(|e| e.contains('.')));
        // Quạt mất kết nối có thể thiếu nấc tốc độ. Giữ nấc đã biết, không mở rộng lược đồ lúc mất mạng.
        if let Some(cu) = &*dem {
            let nac: HashMap<&str, &Value> = cu.ds.iter().filter_map(|s| {
                let eid = s["entity_id"].as_str()?;
                let n = &s["attributes"]["percentage_step"];
                (eid.starts_with("fan.") && !n.is_null()).then_some((eid, n))
            }).collect();
            for s in &mut ds {
                if s["state"] == "unavailable"
                    && s["attributes"].is_object()
                    && s["attributes"]["percentage_step"].is_null()
                    && let Some(n) = s["entity_id"].as_str().and_then(|e| nac.get(e))
                {
                    s["attributes"]["percentage_step"] = (*n).clone();
                }
            }
        }
        let ds = Arc::new(ds);
        let luc = Instant::now();
        *dem = Some(BanStates {
            bat_dau,
            doc_den: luc + if vua_lenh { DEM_MOT } else { DEM_TRANG_THAI },
            liet_ke_den: luc + if vua_lenh { DEM_CHO_DOI } else { DEM_TRANG_THAI },
            ds: ds.clone(),
        });
        Ok((bat_dau, ds))
    }

    /// Gọi sau MỌI lệnh, kể cả lệnh báo lỗi: hết giờ chờ không có nghĩa là Home Assistant chưa làm.
    async fn da_ra_lenh(&self, eid: &str) {
        let mut vua = self.vua_lenh.lock().await;
        // Lệnh theo phiên có thể đổi nhiều loa mà không nêu mã từng loa.
        vua.retain(|ma, v| v.luc.elapsed() < CHO_DOI && !(eid == TICH_HOP_NHAC && ma.starts_with("media_player.")));
        vua.insert(eid.to_string(), Arc::new(VuaLenh { luc: Instant::now(), doc: Mutex::default() }));
        // Thả khoá này trước: `states_co_moc` giữ khoá danh sách rồi mới xin nó.
        drop(vua);
        // Bỏ hiệu lực bản cũ, chỉ giữ để tra nấc quạt khi mất kết nối.
        if let Some(ban) = self.dem_states.lock().await.as_mut() {
            ban.doc_den = Instant::now();
            ban.liet_ke_den = ban.doc_den;
        }
    }

    /// Trạng thái hỏi riêng của thực thể vừa nhận lệnh. `None`: không vừa nhận lệnh, hoặc hỏi không được (dùng danh sách).
    async fn vua_doi(&self, eid: &str) -> Option<Value> {
        let muc = self.vua_lenh.lock().await.get(eid).filter(|v| v.luc.elapsed() < CHO_DOI).cloned()?;
        let mut doc = muc.doc.lock().await;
        if !doc.as_ref().is_some_and(|(_, het_han, _)| Instant::now() < *het_han) {
            // Ghép vào đường dẫn được vì `eid` đã khớp khoá của bảng: mã Home Assistant liệt kê, không phải chữ người gọi gửi.
            let bat_dau = Instant::now();
            let s = self
                .goi_cho(CHO_DOC_MOT, Method::GET, &format!("/api/states/{eid}"), None)
                .await
                .ok()
                .and_then(|tho| serde_json::from_slice::<Value>(&tho).ok())
                .filter(|s| s["entity_id"] == eid);
            *doc = Some((bat_dau, Instant::now() + DEM_MOT, s));
        }
        // So lúc bắt đầu cả khi vừa nhận phản hồi: lượt hỏi riêng có thể chụp trước rồi trả sau danh sách.
        let (bat_dau, _, s) = doc.as_ref()?;
        if let Ok(dem) = self.dem_states.try_lock()
            && let Some(ban) = &*dem
            && ban.bat_dau > *bat_dau
            && let Some(moi) = ban.ds.iter().find(|s| s["entity_id"] == eid)
        {
            // Không để bản riêng cũ xuất hiện lại khi danh sách hết hạn.
            *doc = Some((ban.bat_dau, ban.doc_den, Some(moi.clone())));
            return (Instant::now() < ban.doc_den).then(|| moi.clone());
        }
        s.clone()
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
        let han = Duration::from_secs(3);
        let (khu, lo) = tokio::join!(tokio::time::timeout(han, goi), tokio::time::timeout(han, self.doc_lo_dien()));
        let (mut ds, mut giu) = match khu {
            Ok(Ok(tho)) => (doc_khu(&String::from_utf8_lossy(&tho)), DEM_KHU),
            kq => {
                let loi = kq.map_or_else(|_| "quá 3 giây".to_string(), |r| r.err().unwrap_or_default());
                tracing::warn!(loi = %loi, "home-assistant: không lấy được khu vực và danh sách máy an ninh");
                (dem.as_ref().map(|d| Nha { cu: true, ..(*d.1).clone() }).unwrap_or_default(), DEM_KHU_KHI_LOI)
            }
        };
        match lo.unwrap_or_else(|_| Err("quá 3 giây".into())) {
            Ok((lo, vat_ly)) => {
                ds.lo = lo_da_doc(lo);
                // Sổ hỏng/quá hạn: giữ bảng vật lý đọc lần trước.
                ds.vat_ly = vat_ly.unwrap_or_else(|| dem.as_ref().map(|d| d.1.vat_ly.clone()).unwrap_or_default());
            }
            Err(loi) => {
                tracing::warn!(loi = %loi, "home-assistant: không lấy được danh sách lộ diện");
                ds.lo = dem.as_ref().map(|d| d.1.lo.clone()).unwrap_or_default();
                ds.vat_ly = dem.as_ref().map(|d| d.1.vat_ly.clone()).unwrap_or_default();
                giu = DEM_KHU_KHI_LOI;
            }
        }
        let ds = Arc::new(ds);
        *dem = Some((Instant::now() + giu, ds.clone()));
        ds
    }

    /// Các thực thể chủ nhà cho trợ lý của Home Assistant thấy («Expose»). Home Assistant chỉ trả danh sách này qua WebSocket. Lỗi trả về
    /// không kèm nội dung khung tin: khung đầu chứa token.
    async fn doc_lo_dien(&self) -> Result<(HashSet<String>, Option<HashMap<String, String>>), String> {
        let hong = |_| "WebSocket đứt giữa chừng".to_string();
        let bat_dau = tokio::time::Instant::now();
        let (khach, url) = khach_http(self.cach, &format!("{}/api/websocket", self.goc)).await.map_err(|e| e.cau().to_string())?;
        let khoa = generate_key();
        let yc = khach.get(url).header("Connection", "Upgrade").header("Upgrade", "websocket");
        let tra = yc.header("Sec-WebSocket-Version", "13").header("Sec-WebSocket-Key", &khoa).send().await.map_err(|_| "không nối được WebSocket")?;
        let dung = tra.headers().get("sec-websocket-accept").is_some_and(|v| v.as_bytes() == derive_accept_key(khoa.as_bytes()).as_bytes());
        if tra.status().as_u16() != 101 || !dung {
            return Err(format!("WebSocket trả HTTP {}", tra.status().as_u16()));
        }
        let day = tra.upgrade().await.map_err(|_| "không nối được WebSocket")?;
        let tran = WebSocketConfig::default().max_message_size(Some(TRAN_LO_DIEN)).max_frame_size(Some(TRAN_LO_DIEN));
        let mut ws = WebSocketStream::from_raw_socket(day, Role::Client, Some(tran)).await;
        while let Some(tin) = ws.next().await {
            let Message::Text(chu) = tin.map_err(hong)? else { continue };
            let v: Value = serde_json::from_str(&chu).map_err(|_| "WebSocket trả sai định dạng")?;
            let gui = match v["type"].as_str() {
                Some("auth_required") => json!({"type": "auth", "access_token": self.token}),
                Some("auth_ok") => json!({"id": 1, "type": "homeassistant/expose_entity/list"}),
                Some("result") if v["id"] == 1 => {
                    let ds = v["result"]["exposed_entities"].as_object().ok_or("token không đọc được danh sách lộ diện (cần tài khoản quản trị)")?;
                    let lo: HashSet<String> = ds.iter().filter(|(_, t)| t["conversation"] == true).map(|(e, _)| e.clone()).collect();
                    // Sổ đăng ký để biết mã vật lý; hỏng thì vẫn trả danh sách lộ diện.
                    let doc_so = async {
                        ws.send(Message::text(json!({"id": 2, "type": "config/entity_registry/list"}).to_string())).await.map_err(hong)?;
                        // Nơi gọi chờ cả hàm 3 giây: sổ chậm phải thôi trước đó, kẻo mất luôn danh sách lộ diện đã có.
                        let han = (tokio::time::Instant::now() + Duration::from_secs(2)).min(bat_dau + Duration::from_millis(2700));
                        loop {
                            let tin = tokio::time::timeout_at(han, ws.next()).await.map_err(|_| "quá hạn đọc sổ đăng ký".to_string())?.ok_or("WebSocket đứt giữa chừng")?.map_err(hong)?;
                            let Message::Text(chu) = tin else { continue };
                            let v: Value = serde_json::from_str(&chu).map_err(|_| "WebSocket trả sai định dạng".to_string())?;
                            if v["id"] != 2 {
                                continue;
                            }
                            let ds = v["result"].as_array().ok_or("sổ đăng ký sai định dạng".to_string())?;
                            return Ok::<_, String>(ds.iter().filter(|d| d["platform"] == "mqtt").filter_map(|d| {
                                let ma = d["unique_id"].as_str().filter(|m| !m.is_empty())?;
                                let eid = d["entity_id"].as_str()?;
                                // Kèm loại: một máy hay dùng chung `unique_id` cho công tắc và cảm biến của nó.
                                Some((eid.to_string(), format!("mqtt:{}:{ma}", eid.split('.').next().unwrap_or(""))))
                            }).collect::<HashMap<String, String>>());
                        }
                    };
                    return Ok(match doc_so.await {
                        Ok(vat_ly) => (lo, Some(vat_ly)),
                        Err(_) => {
                            tracing::warn!("home-assistant: không đọc được sổ đăng ký thực thể");
                            (lo, None)
                        }
                    });
                }
                Some("auth_invalid") => return Err("token không được nhận".into()),
                _ => continue,
            };
            ws.send(Message::text(gui.to_string())).await.map_err(hong)?;
        }
        Err("WebSocket đứt giữa chừng".into())
    }

    fn hanh_dong(&self, mien: &str, attrs: &Value) -> Vec<(&'static HanhDong, Option<Muc>)> {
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
        let tinh_nang: Vec<Value> = self
            .hanh_dong(mien, attrs)
            .into_iter()
            .map(|(h, m)| {
                let mut viec = khai_hanh_dong(h, m, attrs);
                // Miền chung có thể điều khiển bất cứ tải nào, chỉ quản trị được gọi.
                if matches!(mien, "button" | "number" | "select" | "text") {
                    viec["chi_quan_tri"] = json!(true);
                }
                viec
            })
            .collect();
        let mut ra = json!({
            "lo_dien": (!nha.lo.is_empty()).then(|| !eid.is_empty() && nha.lo.contains(eid)),
            "id": format!("{}.{eid}", self.tien_to),
            "ten": ten.unwrap_or_else(|| sach(eid, 100)),
            "loai": mien,
            "khu": nha.khu.get(eid).cloned().unwrap_or_default(),
            "rui_ro_mac_dinh": match rui_ro(mien, attrs["device_class"].as_str().unwrap_or(""), !tinh_nang.is_empty()) {
                "ghi" if nha.la_an_ninh(mien, eid) => "nguy_hiem",
                r => r,
            },
            "tinh_nang": tinh_nang,
            "thuoc_tinh": thuoc_tinh,
            // Chưa đọc được máy nào là máy an ninh thì chưa biết đèn hay loa này có thuộc camera không.
            "dung_ngay": nha.ro && do_thuong(mien),
        });
        if let Some(ma) = nha.vat_ly.get(eid) {
            ra["ma_vat_ly"] = json!(ma);
        }
        // Người thắng camera: cảm biến của điện thoại lộ vị trí, thói quen.
        if nha.la_cua_nguoi(mien, eid) {
            ra["cung_may"] = json!("nguoi");
        } else if mien != "camera" && nha.cam.contains(eid) {
            ra["cung_may"] = json!("camera");
        }
        ra
    }

    fn khai_automation(&self, eid: &str) -> Value {
        let ghi = eid == GHI_AUTOMATION;
        let viec = |ma: &str, mo_ta: &str, cau_hinh: bool, can_id: bool| {
            let mut truong = json!({"id": {
                "type": "string", "minLength": 1, "maxLength": 128, "pattern": "^[A-Za-z0-9_-]+$",
            }});
            let mut can = Vec::new();
            if cau_hinh {
                truong["cau_hinh"] = json!({
                    "type": "object", "additionalProperties": true,
                    "description": "Trường ngoài năm trường được soạn phải giữ nguyên như bản đang có.",
                    "required": ["alias", "triggers", "conditions", "actions", "mode"],
                    "properties": {
                        "alias": {"type": "string", "minLength": 1, "maxLength": 100},
                        "triggers": {"type": "array", "minItems": 1, "items": {"type": "object"},
                            "description": "Kích hoạt theo trạng thái thực thể hoặc giờ cố định"},
                        "conditions": {"type": "array", "items": {"type": "object"},
                            "description": "Điều kiện trạng thái thực thể"},
                        "actions": {"type": "array", "minItems": 1, "items": {"type": "object"},
                            "description": "Dịch vụ được phép, target.entity_id và data nếu cần"},
                        "mode": {"type": "string", "enum": ["single", "restart", "queued", "parallel"]},
                    },
                });
                can.push("cau_hinh");
            }
            if ma == "luu_automation" {
                truong["phien_ban_goc"] = json!({
                    "type": "string",
                    "description": "Bắt buộc khi có id: chép nguyên phien_ban_goc mà soan_automation vừa trả. Tạo mới thì bỏ.",
                });
            }
            if can_id {
                can.push("id");
            }
            json!({
                "hanh_dong": ma, "mo_ta": mo_ta, "chi_quan_tri": true,
                "tham_so": {"type": "object", "additionalProperties": false, "properties": truong, "required": can},
            })
        };
        let tinh_nang = if ghi {
            [
                viec("luu_automation", "Lưu và đọc lại automation, sửa bản đang có thì soan_automation trước; bỏ id để tạo mới", true, false),
                viec("lui_automation", "Khôi phục automation trước lần lưu gần nhất", false, true),
            ]
        } else {
            [
                viec("xem_automation", "Xem danh sách automation hoặc cấu hình theo id", false, false),
                viec("soan_automation", "Kiểm tra bản nháp và xem phần khác, không ghi", true, false),
            ]
        };
        json!({
            "id": format!("{}.{eid}", self.tien_to),
            "ten": if ghi { "Ghi automation" } else { "Đọc automation" },
            "loai": "automation", "khu": "", "thuoc_tinh": {},
            "rui_ro_mac_dinh": if ghi { "ghi" } else { "doc" },
            "tinh_nang": tinh_nang,
        })
    }

    async fn doc_automation(&self, id: &str) -> Result<Option<Value>, String> {
        let duong = format!("/api/config/automation/config/{id}");
        let t = self.goi_tho(self.cach.het_gio, Method::GET, &duong, None).await?;
        match t.ma {
            404 => Ok(None),
            200 => {
                let mut v = t.json();
                let bang = v.as_object_mut().ok_or("Home Assistant trả cấu hình automation sai định dạng.")?;
                if let Some(ma) = bang.remove("id")
                    && ma != id
                {
                    return Err("Home Assistant trả sai mã automation.".into());
                }
                Ok(Some(v))
            }
            ma => Err(format!("Home Assistant trả HTTP {ma} khi đọc automation.")),
        }
    }

    fn tep_lui(&self, id: &str) -> Result<PathBuf, String> {
        let thu_muc = self.ban_lui.as_ref().ok_or("Chưa có thư mục riêng để giữ bản lùi automation.")?;
        // FNV-1a cố định để tên tệp không phụ thuộc phiên bản Rust.
        let mut bam = 0xcbf29ce484222325_u64;
        for phan in [self.id.as_str(), self.tien_to.as_str(), self.goc.as_str(), id] {
            for b in phan.bytes().chain([0xff]) {
                bam = (bam ^ u64::from(b)).wrapping_mul(0x100000001b3);
            }
        }
        Ok(thu_muc.join(format!("v1-{bam:016x}.json")))
    }

    fn doc_ban_lui(&self, id: &str) -> Result<SoLui, String> {
        let loi = "Không đọc được bản lùi automation.";
        let tep = self.tep_lui(id)?;
        let tho = match std::fs::read(&tep) {
            Ok(tho) => tho,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Tệp cũ dùng DefaultHasher: tìm theo nội dung, không đoán thuật toán cũ.
                let thu_muc = tep.parent().ok_or(loi)?;
                let ds = match std::fs::read_dir(thu_muc) {
                    Ok(ds) => ds,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), None)),
                    Err(_) => return Err(loi.into()),
                };
                for muc in ds {
                    let muc = muc.map_err(|_| loi)?;
                    let cu = muc.path();
                    if cu.extension().and_then(|s| s.to_str()) != Some("json")
                        || !cu.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
                            s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                        || !muc.file_type().map_err(|_| loi)?.is_file()
                    {
                        continue;
                    }
                    let tho = std::fs::read(&cu).map_err(|_| loi)?;
                    let Ok((module, tien_to, goc, ma, lui)) =
                        serde_json::from_slice::<(String, String, String, String, Vec<BanLui>)>(&tho)
                    else {
                        continue;
                    };
                    if module == self.id && tien_to == self.tien_to && goc == self.goc && ma == id {
                        std::fs::rename(&cu, &tep).map_err(|_| loi)?;
                        return Ok((lui, None));
                    }
                }
                return Ok((Vec::new(), None));
            }
            Err(_) => return Err(loi.into()),
        };
        let (module, tien_to, goc, ma, ds, dang_lui) =
            match serde_json::from_slice::<(String, String, String, String, Vec<BanLui>, Option<usize>)>(&tho) {
                Ok(so) => so,
                Err(_) => {
                    let (module, tien_to, goc, ma, ds): (String, String, String, String, Vec<BanLui>) =
                        serde_json::from_slice(&tho).map_err(|_| loi)?;
                    (module, tien_to, goc, ma, ds, None)
                }
            };
        if module != self.id || tien_to != self.tien_to || goc != self.goc || ma != id {
            return Err("Bản lùi không thuộc automation này.".into());
        }
        if dang_lui.is_some_and(|i| i >= ds.len()) {
            return Err(loi.into());
        }
        Ok((ds, dang_lui))
    }

    /// Thay tệp sau khi ghi đủ, không làm mất bản trước nếu ghi đĩa hỏng.
    fn giu_ban_lui(&self, id: &str, ds: &[BanLui], dang_lui: Option<usize>) -> Result<(), String> {
        fn ghi(tep: &Path, tho: &[u8]) -> std::io::Result<()> {
            #[cfg(unix)]
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

            let thu_muc = tep.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
            let mut tao = std::fs::DirBuilder::new();
            tao.recursive(true);
            #[cfg(unix)]
            tao.mode(0o700);
            tao.create(thu_muc)?;
            let thong_tin = std::fs::symlink_metadata(thu_muc)?;
            if !thong_tin.is_dir() {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            #[cfg(unix)]
            if thong_tin.permissions().mode() & 0o077 != 0 {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            let luc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| std::io::ErrorKind::InvalidInput)?;
            let tam = tep.with_extension(format!("{}.{}.tam", std::process::id(), luc.as_nanos()));
            let mut mo = std::fs::OpenOptions::new();
            mo.write(true).create_new(true);
            #[cfg(unix)]
            mo.mode(0o600);
            let mut f = mo.open(&tam)?;
            let kq = f.write_all(tho).and_then(|_| f.sync_all());
            drop(f);
            if let Err(e) = kq.and_then(|_| std::fs::rename(&tam, tep)) {
                let _ = std::fs::remove_file(&tam);
                return Err(e);
            }
            #[cfg(unix)]
            std::fs::File::open(thu_muc)?.sync_all()?;
            Ok(())
        }

        let tep = self.tep_lui(id)?;
        let loi = "Không giữ được bản lùi automation.";
        if ds.is_empty() {
            return match std::fs::remove_file(tep) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err("Không xoá được bản lùi automation.".into()),
            };
        }
        let tho = serde_json::to_vec(&(&self.id, &self.tien_to, &self.goc, id, ds, dang_lui)).map_err(|_| loi)?;
        ghi(&tep, &tho).map_err(|_| loi.into())
    }

    /// Chỉ bỏ trường phụ khỏi phần kiểm khi nó khớp nguyên bản đang có.
    fn phan_soan(cu: Option<&Value>, ban: &Value) -> Result<Value, String> {
        let mut phan = Map::new();
        for (k, v) in ban.as_object().ok_or("Bản nháp automation sai định dạng.")? {
            if matches!(k.as_str(), "alias" | "triggers" | "conditions" | "actions" | "mode") {
                phan.insert(k.clone(), v.clone());
            } else if matches!(k.as_str(), "trigger" | "condition" | "action" | "use_blueprint")
                || cu.and_then(|c| c.get(k)) != Some(v)
            {
                return Err("Không được thêm hoặc sửa trường phụ của automation.".into());
            }
        }
        Ok(Value::Object(phan))
    }

    /// Chỉ thay phần người gọi được soạn; giữ nguyên các trường khác của Home Assistant.
    fn ghep_automation(cu: &Value, ban: &Value) -> Result<Value, String> {
        let mut moi = cu.as_object().cloned().ok_or("Bản automation cũ sai định dạng.")?;
        if moi.contains_key("use_blueprint") {
            return Err("Không thể sửa automation dùng blueprint bằng bản nháp này.".into());
        }
        for k in ["trigger", "condition", "action"] {
            moi.remove(k);
        }
        moi.extend(ban.as_object().ok_or("Bản nháp automation sai định dạng.")?.clone());
        Ok(Value::Object(moi))
    }

    async fn kiem_automation(&self, ban: &Value) -> Result<(), String> {
        self.kiem_cau_hinh_automation( ban).await
    }

    async fn kiem_cau_hinh_automation(&self, v: &Value) -> Result<(), String> {
        let sai = "Cấu hình automation thiếu trường hoặc sai định dạng.";
        let bang = v.as_object().filter(|b| b.len() == 5).ok_or(sai)?;
        let triggers = v["triggers"].as_array().filter(|d| !d.is_empty()).ok_or("Cần ít nhất một trigger.")?;
        let conditions = v["conditions"].as_array().ok_or(sai)?;
        let actions = v["actions"].as_array().filter(|d| !d.is_empty()).ok_or("Cần ít nhất một action.")?;
        if !bang.contains_key("alias")
            || !v["alias"].as_str().is_some_and(|s| !s.trim().is_empty() && sach(s, 100) == s)
            || !matches!(v["mode"].as_str(), Some("single" | "restart" | "queued" | "parallel"))
        {
            return Err(sai.into());
        }
        // Chỉ nhận dữ liệu tĩnh, kể cả trong các trường lồng nhau.
        fn tinh(v: &Value) -> bool {
            match v {
                Value::String(s) => !s.contains(['{', '}']) && !s.chars().any(char::is_control),
                Value::Array(ds) => ds.iter().all(tinh),
                Value::Object(b) => b.values().all(tinh),
                _ => true,
            }
        }
        if !tinh(v) {
            return Err("Automation không nhận mẫu hoặc mã thực thi.".into());
        }
        // Không dùng danh sách cũ khi kiểm lại bản đã được duyệt.
        let tho = self.goi(Method::GET, "/api/states", None).await?;
        let ds: Vec<Value> = serde_json::from_slice(&tho).map_err(|_| "Không đọc được danh sách thực thể.")?;
        let tim = |ma: &Value| {
            let eid = ma.as_str().ok_or("Cần mã thực thể cụ thể.")?;
            let (mien, ten) = eid.split_once('.').ok_or("Mã thực thể không hợp lệ.")?;
            let dung = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            if !dung(mien) || !dung(ten) {
                return Err("Mã thực thể không hợp lệ.");
            }
            ds.iter().find(|s| s["entity_id"] == eid).ok_or("Không thấy thực thể trong Home Assistant.")
        };
        for t in triggers {
            let b = t.as_object().ok_or(sai)?;
            match t["trigger"].as_str() {
                Some("state") if b.keys().all(|k| matches!(k.as_str(), "trigger" | "entity_id" | "from" | "to")) => {
                    match &t["entity_id"] {
                        Value::Array(ds) => {
                            if ds.is_empty() {
                                return Err("Trigger cần ít nhất một thực thể.".into());
                            }
                            for ma in ds {
                                tim(ma)?;
                            }
                        }
                        ma => {
                            tim(ma)?;
                        }
                    }
                    for k in ["from", "to"] {
                        if b.get(k).is_some_and(|v| !v.is_string()) {
                            return Err(sai.into());
                        }
                    }
                }
                Some("time") if b.len() == 2 => {
                    let gio = t["at"].as_str().ok_or(sai)?;
                    let phan: Vec<&str> = gio.split(':').collect();
                    if !(2..=3).contains(&phan.len())
                        || !phan.iter().enumerate().all(|(i, p)| {
                            p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit())
                                && p.parse::<u8>().is_ok_and(|n| n < if i == 0 { 24 } else { 60 })
                        })
                    {
                        return Err("Giờ kích hoạt không hợp lệ.".into());
                    }
                }
                _ => return Err("Chỉ nhận trigger trạng thái hoặc giờ cố định.".into()),
            }
        }
        for c in conditions {
            if c["condition"] != "state" || !c["state"].is_string() || !c.as_object().is_some_and(|b| b.len() == 3) {
                return Err("Chỉ nhận điều kiện trạng thái thực thể.".into());
            }
            tim(&c["entity_id"])?;
        }
        let nha = self.khu_vuc().await;
        if !nha.ro {
            return Err("Chưa xác định được các thực thể chung máy với thiết bị nguy hiểm.".into());
        }
        for a in actions {
            let b = a.as_object().ok_or(sai)?;
            if !b.keys().all(|k| matches!(k.as_str(), "action" | "service" | "target" | "data"))
                || b.contains_key("action") == b.contains_key("service")
                || !a["target"].as_object().is_some_and(|b| b.len() == 1)
            {
                return Err("Action phải gọi một dịch vụ trên một thực thể cụ thể.".into());
            }
            let s = tim(&a["target"]["entity_id"])?;
            let eid = s["entity_id"].as_str().ok_or(sai)?;
            let (mien, _) = eid.split_once('.').ok_or(sai)?;
            let attrs = &s["attributes"];
            if rui_ro(mien, attrs["device_class"].as_str().unwrap_or(""), true) != "ghi"
                || nha.la_an_ninh(mien, eid)
            {
                return Err("Không cho phép thiết bị nguy hiểm trong automation.".into());
            }
            // Automation chạy không qua bước duyệt, nên chỉ điều khiển thứ mà lệnh trực tiếp cũng không phải duyệt.
            if let Some(nha) = &self.nha {
                let m = thiet_bi::lay_mot_thuc_the(&nha.0, &format!("{}.{eid}", self.tien_to)).await.map_err(|e| e.thong_diep)?;
                if m.is_none_or(|m| m.get("rui_ro").and_then(Value::as_str) != Some("ghi")) {
                    return Err(format!("«{eid}» chưa được quản trị xác nhận, hoặc đang ở mức phải duyệt hay chỉ xem, nên automation không được điều khiển."));
                }
            }
            let dich_vu = b.get("action").or_else(|| b.get("service")).and_then(Value::as_str).ok_or(sai)?;
            let rong = Map::new();
            let data = match b.get("data") {
                None => &rong,
                Some(d) => d.as_object().ok_or(sai)?,
            };
            // Dựng lại thân dịch vụ từ bảng hành động, không cho data đổi đích.
            // Loa chỉ khai phát, tạm dừng, dừng, âm lượng khi đang dùng được (loa Cast rảnh thì không), mà lịch chạy lúc khác:
            // không xét khả năng lúc này. Tua thì vẫn phải được loa hỗ trợ.
            let ung_vien = if matches!(dich_vu,
                "media_player.media_play" | "media_player.media_pause" | "media_player.media_stop" | "media_player.volume_set"
            ) {
                // Kiểm như mặt nạ chưa khai, nhưng giữ các thuộc tính thật còn lại để dựng tham số:
                // truyền Null có thể làm bảng hành động rỗng, còn mặt nạ hiện tại chỉ là ảnh chụp theo trạng thái.
                let mut a = attrs.clone();
                if let Some(o) = a.as_object_mut() {
                    o.remove("supported_features");
                }
                self.hanh_dong(mien, &a)
            } else {
                self.hanh_dong(mien, attrs)
            };
            let duoc = ung_vien.into_iter().any(|(h, muc)| {
                if dich_vu != format!("{mien}.{}", h.dich_vu) {
                    return false;
                }
                let mut ts = Map::new();
                if let Some(t) = &h.tham_so {
                    let Some(x) = data.get(t.truong_ha) else { return false };
                    let gia_tri = match t.kieu {
                        Kieu::So { he_so, .. } if he_so != 1.0 => {
                            let Some(n) = x.as_f64() else { return false };
                            // Chia số thực lệch ở chữ số cuối: 0.29 / 0.01 ra 28.999999999999996.
                            json!((n / he_so * 1e6).round() / 1e6)
                        }
                        Kieu::Mau => {
                            let Some(rgb) = x.as_array().filter(|d| d.len() == 3) else { return false };
                            let mut mau = String::from("#");
                            for kenh in rgb {
                                let Some(n) = kenh.as_u64().filter(|n| *n <= 255) else { return false };
                                mau.push_str(&format!("{n:02X}"));
                            }
                            json!(mau)
                        }
                        _ => x.clone(),
                    };
                    ts.insert(t.ten.into(), gia_tri);
                }
                let Ok(Value::Object(mut than)) = than_dich_vu(eid, h, muc, &ts) else { return false };
                than.remove("entity_id");
                than.len() == data.len() && than.iter().all(|(k, v)| {
                    data.get(k).is_some_and(|x| x == v || (x.as_f64().zip(v.as_f64()).is_some_and(|(x, v)| (x - v).abs() < 1e-9)))
                })
            });
            if !duoc {
                return Err("Dịch vụ hoặc tham số không được phép trên thực thể này.".into());
            }
        }
        Ok(())
    }

    /// Bản cũ không phải bản nháp. Chỉ kiểm lại đích và dịch vụ trước khi khôi phục nguyên bản.
    async fn kiem_ban_lui(&self, cu: &Value) -> Result<(), String> {
        let sai = "Không xác định được hành động an toàn của bản automation cũ.";
        if cu.get("use_blueprint").is_some() || (cu.get("actions").is_some() && cu.get("action").is_some()) {
            return Err(sai.into());
        }
        let ds = cu.get("actions").or_else(|| cu.get("action")).ok_or(sai)?;
        let ds = match ds {
            Value::Array(ds) => ds.as_slice(),
            Value::Object(_) => std::slice::from_ref(ds),
            _ => return Err(sai.into()),
        };
        let mut actions = Vec::new();
        for a in ds {
            let mut b = a.as_object().cloned().ok_or(sai)?;
            b.remove("alias");
            b.remove("enabled");
            b.remove("continue_on_error");
            if b.get("metadata").is_some_and(|v| v.as_object().is_some_and(Map::is_empty)) {
                b.remove("metadata");
            }
            if b.len() == 1 && b.contains_key("delay") {
                continue;
            }
            // Cấu hình cũ có thể đặt entity_id ngay trong data.
            if !b.contains_key("target")
                && let Some(data) = b.get_mut("data").and_then(Value::as_object_mut)
                && let Some(eid) = data.remove("entity_id")
            {
                b.insert("target".into(), json!({"entity_id": eid}));
            }
            let dich = b.get("target").and_then(|t| t.get("entity_id")).ok_or(sai)?;
            if let Some(ds) = dich.as_array() {
                if ds.is_empty() {
                    return Err(sai.into());
                }
                for eid in ds {
                    let mut a = Value::Object(b.clone());
                    a["target"]["entity_id"] = eid.clone();
                    actions.push(a);
                }
            } else {
                actions.push(Value::Object(b));
            }
        }
        if actions.is_empty() {
            return Ok(());
        }
        // Không áp khuôn trigger, điều kiện và trường phụ của bản nháp lên bản cũ.
        self.kiem_cau_hinh_automation(&json!({
            "alias": "Kiểm bản lùi", "mode": "single",
            "triggers": [{"trigger": "time", "at": "00:00"}],
            "conditions": [], "actions": actions,
        })).await
    }

    fn phien_ban_automation(id: &str, cu: &Value) -> String {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut bam = DefaultHasher::new();
        (id, cu).hash(&mut bam);
        format!("{:016x}", bam.finish())
    }

    /// Cờ trong lỗi cho biết yêu cầu chắc chắn bị từ chối trước khi ghi.
    async fn ghi_automation(&self, id: &str, ban: Option<&Value>) -> Result<(), (String, bool)> {
        let duong = format!("/api/config/automation/config/{id}");
        let pt = if ban.is_some() { Method::POST } else { Method::DELETE };
        let kq = self.goi_tho(self.cach.het_gio, pt, &duong, ban).await;
        self.da_ra_lenh(GHI_AUTOMATION).await;
        let t = kq.map_err(|e| (e, false))?;
        if !matches!(t.ma, 200 | 201 | 204) {
            let tu_choi = t.ma == 400;
            return Err((format!("Home Assistant từ chối ghi automation (HTTP {}).", t.ma), tu_choi));
        }
        let tra = t.json();
        if tra["success"] == false || tra["ok"] == false || !tra["error"].is_null() {
            return Err(("Home Assistant báo lỗi khi ghi automation.".into(), false));
        }
        let doc = self.doc_automation(id).await.map_err(|e| (format!("Chưa xác nhận được automation: {e}"), false))?;
        if doc.as_ref() != ban {
            return Err(("Đọc lại automation không khớp, chưa xác nhận được thay đổi.".into(), false));
        }
        Ok(())
    }

    async fn automation(&self, eid: &str, viec: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        let id = match ts.get("id") {
            None => None,
            Some(v) => Some(v.as_str().filter(|s| {
                !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            }).ok_or("Mã automation không hợp lệ.")?),
        };
        let co_ban = matches!(viec, "soan_automation" | "luu_automation");
        let phien_ban = ts.get("phien_ban_goc");
        if ts.len() != usize::from(id.is_some()) + usize::from(co_ban) + usize::from(phien_ban.is_some())
            || co_ban != ts.contains_key("cau_hinh")
            || phien_ban.is_some_and(|v| viec != "luu_automation" || id.is_none() || !v.is_string())
        {
            return Err("Tham số automation không hợp lệ.".into());
        }
        let khong_co = "Không thấy automation có mã này.";
        match (eid, viec) {
            (DOC_AUTOMATION, "xem_automation") => {
                // Xem theo mã đọc thẳng cấu hình của mã đó, không qua danh sách nên không vướng trần thực thể.
                if let Some(id) = id {
                    let cau_hinh = self.doc_automation(id).await?.ok_or(khong_co)?;
                    // Danh sách chỉ là phần phụ: dưới trần giữ nguyên như cũ, vượt trần lọc đúng mã này,
                    // không đọc được trạng thái thì để rỗng chứ không làm hỏng lệnh xem cấu hình.
                    let danh_sach = match self.doc_states(true).await {
                        Ok((_, ds)) => danh_sach_automation(&ds, &self.nhom, None)
                            .or_else(|_| danh_sach_automation(&ds, &self.nhom, Some(id)))
                            .unwrap_or_default(),
                        Err(_) => Vec::new(),
                    };
                    return Ok(json!({"ok": true, "danh_sach": danh_sach, "id": id, "cau_hinh": cau_hinh}));
                }
                let (_, ds) = self.doc_states(true).await?;
                let danh_sach = danh_sach_automation(&ds, &self.nhom, None)?;
                Ok(json!({"ok": true, "danh_sach": danh_sach}))
            }
            (DOC_AUTOMATION, "soan_automation") => {
                let cu = match id {
                    Some(id) => self.doc_automation(id).await?.ok_or(khong_co)?,
                    None => json!({}),
                };
                let ban = Self::phan_soan(id.map(|_| &cu), &ts["cau_hinh"])?;
                self.kiem_automation(&ban).await?;
                if id.is_some() {
                    self.kiem_ban_lui(&cu).await?;
                }
                let ban = Self::ghep_automation(&cu, &ban)?;
                let mut khac = Map::new();
                for v in [&cu, &ban] {
                    if let Some(b) = v.as_object() {
                        for k in b.keys() {
                            if cu.get(k) != ban.get(k) {
                                khac.insert(k.clone(), json!({"truoc": cu.get(k), "sau": ban.get(k)}));
                            }
                        }
                    }
                }
                let mut ra = json!({"ok": true, "id": id, "ban_nhap": ban, "khac": khac});
                if let Some(id) = id {
                    ra["phien_ban_goc"] = json!(Self::phien_ban_automation(id, &cu));
                }
                Ok(ra)
            }
            (GHI_AUTOMATION, "luu_automation") => {
                let _khoa = KHOA_AUTOMATION.lock().await;
                let cu = match id {
                    Some(id) => Some(self.doc_automation(id).await?.ok_or(khong_co)?),
                    None => None,
                };
                if let (Some(id), Some(cu)) = (id, &cu)
                    && phien_ban != Some(&json!(Self::phien_ban_automation(id, cu)))
                {
                    return Err("Automation đã đổi hoặc thiếu phiên bản gốc, cần soạn lại.".into());
                }
                let ban = Self::phan_soan(cu.as_ref(), &ts["cau_hinh"])?;
                self.kiem_automation(&ban).await?;
                let ma = match id {
                    Some(id) => id.to_string(),
                    None => {
                        let luc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                            .map_err(|_| "Không tạo được mã automation.")?;
                        let ma = format!("w2a_{}", luc.as_nanos());
                        if !self.doc_ban_lui(&ma)?.0.is_empty() || self.doc_automation(&ma).await?.is_some() {
                            return Err("Mã automation vừa tạo đã tồn tại.".into());
                        }
                        ma
                    }
                };
                let ban = match &cu {
                    Some(cu) => Self::ghep_automation(cu, &ban)?,
                    None => ban,
                };
                if cu.as_ref() == Some(&ban) {
                    return Ok(json!({"ok": true, "id": ma, "thay_doi": false}));
                }
                if let Some(cu) = &cu {
                    self.kiem_ban_lui(cu).await?;
                }
                // Giữ cả lượt chưa rõ kết quả: Home Assistant có thể ghi sau khi hết giờ chờ.
                let (mut lui, dang_lui) = self.doc_ban_lui(&ma)?;
                let truoc = lui.clone();
                if let Some(i) = dang_lui
                    && lui[i].0 == cu
                {
                    lui.drain(..=i);
                }
                let cap = (cu.clone(), ban.clone());
                lui.retain(|v| v != &cap);
                lui.push(cap);
                self.giu_ban_lui(&ma, &lui, None)?;
                // Đọc sát lúc gửi, sau cả lượt kiểm bản cũ và ghi đĩa.
                let doc = self.doc_automation(&ma).await;
                let ghi = if doc.as_ref().ok() != Some(&cu) {
                    let loi = doc.err().unwrap_or_else(|| "Automation đã đổi bên ngoài, không ghi đè.".into());
                    Err((loi, true))
                } else {
                    self.ghi_automation(&ma, Some(&ban)).await
                };
                if let Err((loi, tu_choi)) = ghi {
                    let mut ra = json!({"ok": false, "id": ma, "loi": loi});
                    if tu_choi && let Err(e) = self.giu_ban_lui(&ma, &truoc, dang_lui) {
                        ra["canh_bao"] = json!(e);
                    }
                    return Ok(ra);
                }
                let mut ra = json!({"ok": true, "id": ma, "thay_doi": true});
                if lui.len() > 1
                    && let Err(e) = self.giu_ban_lui(&ma, &lui[lui.len() - 1..], None)
                {
                    ra["canh_bao"] = json!(e);
                }
                Ok(ra)
            }
            (GHI_AUTOMATION, "lui_automation") => {
                let id = id.ok_or("Cần mã automation để lùi.")?;
                let _khoa = KHOA_AUTOMATION.lock().await;
                let (lui, dang_lui) = self.doc_ban_lui(id)?;
                if lui.is_empty() {
                    return Err("Không có bản automation để lùi.".into());
                }
                let hien_tai = self.doc_automation(id).await?;
                let da_doi = "Automation đã đổi bên ngoài, không ghi đè khi lùi.";
                let i = if let Some(i) = dang_lui
                    && hien_tai == lui[i].0
                {
                    // Lệnh trước đã áp dụng dù chưa nhận được xác nhận.
                    i
                } else {
                    let i = lui.iter().rposition(|(_, ban)| hien_tai.as_ref() == Some(ban)).ok_or(da_doi)?;
                    let (cu, da_ghi) = &lui[i];
                    if let Some(cu) = cu {
                        self.kiem_ban_lui(cu).await?;
                    }
                    // Kiểm sát lúc gửi, sau cả lượt hỏi trạng thái và máy an ninh.
                    if self.doc_automation(id).await?.as_ref() != Some(da_ghi) {
                        return Err(da_doi.into());
                    }
                    self.giu_ban_lui(id, &lui, Some(i))?;
                    self.ghi_automation(id, cu.as_ref()).await.map_err(|(e, _)| e)?;
                    i
                };
                // Lượt gửi sau bản vừa lùi vẫn có thể hoàn tất muộn.
                let mut ra = json!({"ok": true, "id": id});
                if let Err(e) = self.giu_ban_lui(id, &lui[i + 1..], None) {
                    ra["canh_bao"] = json!(e);
                }
                Ok(ra)
            }
            _ => Err("Hành động automation không thuộc nhóm này.".into()),
        }
    }

    async fn chay(&self, id: &str, hanh_dong: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        let khong_co = || "Không thấy thiết bị này trong Home Assistant.".to_string();
        let eid = self.eid(id).ok_or_else(khong_co)?;
        if matches!(eid, DOC_AUTOMATION | GHI_AUTOMATION) {
            return self.automation(eid, hanh_dong, ts).await;
        }
        let (mien, ma) = eid.split_once('.').ok_or_else(khong_co)?;
        if mien.is_empty() || ma.is_empty() || !eid.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.')) || ma.contains('.') {
            return Err(khong_co());
        }
        // Hỏi thẳng trước lệnh, không quyết định theo danh sách đệm.
        let t = self.goi_tho(CHO_DOC_MOT, Method::GET, &format!("/api/states/{eid}"), None).await?;
        let s = match t.ma {
            200 => t.json(),
            404 => return Err(khong_co()),
            ma => return Err(format!("Home Assistant trả HTTP {ma}.")),
        };
        if s["entity_id"] != eid || !s["state"].is_string() {
            return Err("Home Assistant trả trạng thái thiết bị sai định dạng.".into());
        }
        if s["state"] == "unavailable" {
            return Err("Thiết bị đang mất kết nối với Home Assistant.".into());
        }
        let (h, muc) = self
            .hanh_dong(mien, &s["attributes"])
            .into_iter()
            .find(|(h, _)| h.ma == hanh_dong)
            .ok_or("Thiết bị này không được phép hoặc không hỗ trợ hành động đó.")?;
        let than = than_dich_vu(eid, h, muc, ts)?;
        let kq = self.goi(Method::POST, &format!("/api/services/{mien}/{}", h.dich_vu), Some(&than)).await;
        self.da_ra_lenh(eid).await;
        kq.map(|_| json!({"ok": true}))
    }
}

impl Loa for HomeAssistant {
    fn ma_thiet_bi(&self, loa: &str) -> String {
        format!("{}.{loa}", self.tien_to)
    }

    fn xem<'a>(&'a self, loa: &'a str) -> BoxFuture<'a, Option<LoaDangPhat>> {
        Box::pin(async move {
            let ma = loa.strip_prefix("media_player.")?;
            if ma.is_empty() || !ma.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return None;
            }
            let t = self.goi_tho(CHO_DOC_MOT, Method::GET, &format!("/api/states/{loa}"), None).await.ok()?;
            if t.ma != 200 {
                return None;
            }
            let s = t.json();
            if s["entity_id"] != loa {
                return None;
            }
            let trang_thai = s["state"].as_str()?.to_string();
            let a = &s["attributes"];
            // Loa báo vị trí kèm lúc báo; đang phát thì vị trí bây giờ đã trôi thêm.
            let vi_tri = a["media_position"].as_f64().map(|v| {
                let luc = a["media_position_updated_at"].as_str().and_then(parse_iso_utc_secs);
                let troi = luc.filter(|_| trang_thai == "playing").map_or(0, |l| unix_now_secs().saturating_sub(l).max(0));
                v + troi as f64
            });
            Some(LoaDangPhat { trang_thai, vi_tri, tua_duoc: tua_duoc(a), nhan_bai: nhan_bai(a) })
        })
    }

    fn phat_nhac(&self, lenh: LenhNhac) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let ma = self.goi(Method::POST, "/api/template", Some(&json!({"template": MAU_TRINH_PHAT}))).await?;
            let ma = chon_trinh_phat(&ma)?;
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
            // Tích hợp tự chia lệnh cho các loa: bỏ cả đệm riêng của loa và đệm danh sách.
            self.da_ra_lenh(TICH_HOP_NHAC).await;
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

/// Danh sách automation trả ra. Trần chỉ áp cho danh sách; xem một automation theo mã thì lọc đúng mã đó,
/// nhà có quá trần thực thể vẫn xem được.
fn danh_sach_automation(ds: &[Value], nhom: &[String], id: Option<&str>) -> Result<Vec<Value>, String> {
    if id.is_none() {
        // Trần tính sau khi lọc miền cần dùng: nhóm điều khiển được và automation.
        let so_can_dung = ds.iter().filter(|s| {
            s["entity_id"].as_str().and_then(|e| e.split_once('.')).is_some_and(|(mien, _)| {
                mien == "automation" || nhom.iter().any(|n| n == mien)
            })
        }).take(SO_THUC_THE_TOI_DA + 1).count();
        if so_can_dung > SO_THUC_THE_TOI_DA {
            return Err(format!("Danh sách Home Assistant vượt giới hạn {SO_THUC_THE_TOI_DA} thực thể."));
        }
    }
    let danh_sach: Vec<Value> = ds.iter().filter_map(|s| {
        let ma = s["entity_id"].as_str()?.strip_prefix("automation.")?;
        let a = &s["attributes"];
        Some(json!({
            "ten": sach(a["friendly_name"].as_str().unwrap_or(ma), 100),
            "id": a["id"].as_str(), "trang_thai": sach(s["state"].as_str().unwrap_or("unknown"), 30),
        }))
    }).filter(|a| id.is_none_or(|id| a["id"].as_str() == Some(id))).take(SO_THUC_THE_TOI_DA + 1).collect();
    if id.is_none() && danh_sach.len() > SO_THUC_THE_TOI_DA {
        return Err(format!("Danh sách Home Assistant vượt giới hạn {SO_THUC_THE_TOI_DA} thực thể."));
    }
    Ok(danh_sach)
}

/// Đọc thành công mà không mục nào lộ diện thì ghi dấu mã rỗng (mã thực thể thật không bao giờ rỗng):
/// tập rỗng trần nghĩa là chưa đọc được lần nào, còn tập có dấu nghĩa là rỗng thật nên mọi mục đều không lộ diện.
fn lo_da_doc(mut lo: HashSet<String>) -> HashSet<String> {
    if lo.is_empty() {
        lo.insert(String::new());
    }
    lo
}

fn chon_trinh_phat(tho: &[u8]) -> Result<String, String> {
    let mut ds = serde_json::from_slice::<Vec<String>>(tho).unwrap_or_default();
    if ds.len() > 1 {
        return Err("Có nhiều cấu hình «TriTue YouTube Player», cần chọn một cấu hình bằng cách chỉ bật cấu hình muốn dùng trong mục Thiết bị và dịch vụ của Home Assistant.".into());
    }
    ds.pop().ok_or_else(|| "Home Assistant chưa cài tích hợp «TriTue YouTube Player» nên chưa phát ra loa được.".into())
}

#[cfg(test)]
#[test]
fn lo_rong_that_khac_chua_doc_duoc() {
    // Chưa đọc được: tập rỗng trần, `mo_ta` trả null và `khong_lo_dien` không ẩn mục nào theo danh sách này.
    assert!(HashSet::<String>::new().is_empty());
    // Đọc thành công rỗng thật: có dấu đã đọc, không chứa mã thật nào nên mọi mục là không lộ diện.
    let rong_that = lo_da_doc(HashSet::new());
    assert!(!rong_that.is_empty());
    assert!(!rong_that.contains("light.thu"));
    // Đọc thành công có mục: giữ nguyên, không thêm dấu.
    let co_muc = lo_da_doc(HashSet::from(["light.thu".to_string()]));
    assert_eq!(co_muc, HashSet::from(["light.thu".to_string()]));
}

#[cfg(test)]
#[test]
fn khong_tu_chon_cau_hinh_phat_nhac_dau_tien() {
    assert_eq!(chon_trinh_phat(br#"["thu_a"]"#).expect("một cấu hình"), "thu_a");
    for ds in [br#"["thu_a","thu_b"]"#, br#"["thu_b","thu_a"]"#] {
        assert!(chon_trinh_phat(ds).expect_err("phải chọn cấu hình").contains("cần chọn"));
    }
}

#[cfg(test)]
#[test]
fn xem_automation_theo_ma_khong_bi_tran_danh_sach() {
    let mut ds = vec![json!({"entity_id": "light.den", "state": "on", "attributes": {}}); SO_THUC_THE_TOI_DA + 1];
    ds.push(json!({"entity_id": "automation.chao", "state": "on", "attributes": {"id": "chao1", "friendly_name": "Chào"}}));
    let nhom = vec!["light".to_string()];
    assert!(danh_sach_automation(&ds, &nhom, None).is_err(), "danh sách vẫn bị trần");
    let mot = danh_sach_automation(&ds, &nhom, Some("chao1")).expect("xem theo mã không bị trần");
    assert_eq!(mot.len(), 1);
    assert_eq!(mot[0]["id"], "chao1");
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
    /// Mọi thực thể nằm chung máy với camera, báo động, khoá, bình nóng lạnh hay van.
    an_ninh: HashSet<String>,
    /// Mọi thực thể nằm chung máy với một camera.
    cam: HashSet<String>,
    /// Mọi thực thể nằm chung máy với một điện thoại (`device_tracker` GPS).
    nguoi: HashSet<String>,
    /// Thực thể Home Assistant đánh dấu ẩn: công tắc đã được bọc thành «đèn» (một bóng đèn, hai mục cùng tên), hàng trăm mục gửi tin.
    an: HashSet<String>,
    /// Thực thể lộ diện. Trống là chưa biết: để lõi theo mặc định từng loại.
    lo: HashSet<String>,
    /// Mã vật lý của thực thể MQTT: entity_id → «mqtt:<loại>:<unique_id>».
    vat_ly: HashMap<String, String>,
    /// Đã đọc trọn khu vực, máy an ninh và mục ẩn ít nhất một lần.
    ro: bool,
    /// Lượt đọc mới nhất hỏng, đang dùng bản cũ: mục thêm sau bản đó chưa biết thuộc máy nào.
    cu: bool,
}

impl Nha {
    /// Chủ của mục là điện thoại của một người, hoặc chưa biết chắc (chưa đọc được, hay đang dùng bản cũ).
    fn la_cua_nguoi(&self, mien: &str, eid: &str) -> bool {
        self.nguoi.contains(eid) || ((!self.ro || (self.cu && !self.cam.contains(eid))) && matches!(mien, "sensor" | "binary_sensor" | "switch"))
    }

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
        } else if let Ok(mut m) = serde_json::from_str::<HashMap<String, HashSet<String>>>(dong) {
            ra.an.extend(m.remove("an").unwrap_or_default());
            ra.cam.extend(m.remove("cam").unwrap_or_default());
            ra.nguoi.extend(m.remove("nguoi").unwrap_or_default());
        } else if dong.trim() == "true" {
            ra.ro = true;
        }
    }
    ra
}

#[cfg(test)]
mod thu_mau_khu {
    use super::{MAU_KHU, Nha};

    #[test]
    fn dang_dung_ban_cu_thi_muc_la_dong_thanh_cua_nguoi() {
        let moi = Nha { ro: true, ..Nha::default() };
        assert!(!moi.la_cua_nguoi("sensor", "sensor.moi"));
        let cu = Nha { cu: true, ..moi };
        assert!(cu.la_cua_nguoi("sensor", "sensor.moi") && !cu.la_cua_nguoi("light", "light.den"));
    }

    /// `device_tracker` của bộ định tuyến không phải điện thoại: chỉ GPS mới tính là người, kẻo tivi chung máy bị đóng oan.
    #[test]
    fn device_tracker_phai_la_gps() {
        assert!(MAU_KHU.contains("states.device_tracker"), "{MAU_KHU}");
        assert!(MAU_KHU.contains("state_attr(s.entity_id, 'source_type') == 'gps'"), "{MAU_KHU}");
        assert!(MAU_KHU.contains("{'cam':"), "{MAU_KHU}");
        assert!(MAU_KHU.contains("{'nguoi':"), "{MAU_KHU}");
    }
}

/// Trạng thái có nghĩa: thiết bị còn nối và đã báo giá trị.
fn doc_duoc(gia_tri: &str) -> bool {
    !matches!(gia_tri, "" | "unavailable" | "unknown" | "none")
}

fn doc_trang_thai(s: &Value) -> Value {
    let mien = s["entity_id"].as_str().and_then(|e| e.split('.').next()).unwrap_or("");
    let gia_tri = s["state"].as_str().unwrap_or("");
    let don_vi = s["attributes"]["unit_of_measurement"].as_str().map(|d| sach(d, 20));
    let luc = s["last_updated"].as_str().map_or_else(|| ghi_iso_utc_secs(unix_now_secs()), |l| sach(l, 40));
    let an = mien == "text" && la_o_mat_khau(&s["attributes"]);
    let mut ra = json!({
        "gia_tri": if an { "đã ẩn".to_string() } else { sach(gia_tri, 255) },
        "don_vi": don_vi,
        "luc": luc,
        "hop_le": doc_duoc(gia_tri),
        "mat_ket_noi": gia_tri == "unavailable",
    });
    for (truong, v) in gia_tri_dat(mien, s) {
        ra[truong] = v;
    }
    if mien == "fan"
        && let Some(quay) = s["attributes"]["oscillating"].as_bool()
    {
        ra["quay"] = json!(if quay { "on" } else { "off" });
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

    fn khong_lo_dien(&self) -> BoxFuture<'_, BTreeSet<String>> {
        Box::pin(async move {
            let nha = self.khu_vuc().await;
            nha.vat_ly.iter()
                .filter(|(eid, _)| nha.an.contains(*eid) || (!nha.lo.is_empty() && !nha.lo.contains(*eid)))
                .map(|(_, ma)| ma.clone())
                .collect()
        })
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let (ds, khu) = tokio::join!(self.states(false), self.khu_vuc());
            let mut ra: Vec<Value> = ds?.iter()
                .filter(|s| !matches!(s["entity_id"].as_str(), Some(DOC_AUTOMATION | GHI_AUTOMATION)))
                .filter(|s| s["entity_id"].as_str().is_none_or(|e| !khu.an.contains(e)))
                .map(|s| self.mo_ta(s, &khu))
                .collect();
            ra.push(self.khai_automation(DOC_AUTOMATION));
            ra.push(self.khai_automation(GHI_AUTOMATION));
            Ok(ra)
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            if let [id] = ids.as_slice()
                && let Some(eid) = self.eid(id)
                && let Some(s) = self.vua_doi(eid).await
            {
                return Ok(BTreeMap::from([(id.clone(), doc_trang_thai(&s))]));
            }
            let (bat_dau, ds) = self.states_co_moc(true).await?;
            let bang: HashMap<&str, &Value> = ds.iter().filter_map(|s| Some((s["entity_id"].as_str()?, s))).collect();
            let mut ra = BTreeMap::new();
            let vua = self.vua_lenh.lock().await;
            for id in ids {
                let Some(eid) = self.eid(&id) else { continue };
                if matches!(eid, DOC_AUTOMATION | GHI_AUTOMATION) {
                    ra.insert(id, json!({
                        "gia_tri": "sẵn sàng", "hop_le": true, "mat_ket_noi": false,
                        "luc": ghi_iso_utc_secs(unix_now_secs()),
                    }));
                    continue;
                }
                // So lúc bắt đầu hai lượt tải, không chờ lượt hỏi riêng đang chạy.
                if let Some(muc) = vua.get(eid)
                    && let Ok(doc) = muc.doc.try_lock()
                    && let Some((bat_dau_rieng, _, Some(s))) = &*doc
                    && *bat_dau_rieng >= bat_dau
                {
                    ra.insert(id, doc_trang_thai(s));
                } else if let Some(s) = bang.get(eid) {
                    ra.insert(id, doc_trang_thai(s));
                }
            }
            Ok(ra)
        })
    }

    fn thuc_hien(&self, id: String, hanh_dong: String, tham_so: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            Ok(match self.chay(&id, &hanh_dong, &tham_so).await {
                Ok(ra) => ra,
                Err(e) => json!({"ok": false, "loi": e}),
            })
        })
    }
}

#[cfg(test)]
mod kiem_doc_lai {
    use super::*;
    use axum::{Json, Router, routing::get};

    async fn nha_gia_kiem_loa(app: Router) -> HomeAssistant {
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
        tokio::spawn(async move { axum::serve(nghe, app).await });
        HomeAssistant {
            id: "home-assistant".into(),
            tien_to: "home_assistant".into(),
            goc,
            token: "token-gia".into(),
            nhom: vec!["media_player".into()],
            cach: CachGoi {
                cho_phep_loopback: true,
                pham_vi: PhamVi::CaHai,
                kiem_tls: true,
                het_gio: Duration::from_secs(15),
                tran_byte: 8 * 1024 * 1024,
            },
            dem_states: Mutex::default(),
            vua_lenh: Mutex::default(),
            dem_khu: Mutex::default(),
            ban_lui: None,
            nha: None,
        }
    }

    #[tokio::test]
    async fn loa_sau_hon_nam_nghin_den_van_co_trang_thai_va_vi_tri() {
        let mut ds: Vec<Value> = (0..5_001)
            .map(|i| json!({"entity_id": format!("light.thu_{i}"), "state": "off", "attributes": {}}))
            .collect();
        let loa = json!({
            "entity_id": "media_player.thu", "state": "paused",
            "attributes": {"media_position": 37.5, "supported_features": 4}
        });
        ds.push(loa.clone());
        let app = Router::new()
            .route("/api/states", get(move || async move { Json(ds) }))
            .route("/api/states/media_player.thu", get(move || async move { Json(loa) }));
        let ha = nha_gia_kiem_loa(app).await;
        let (_, ds) = ha.states_co_moc(true).await.expect("đọc đủ danh sách");
        assert_eq!(ds.len(), 5_002);
        let tt = Loa::xem(&ha, "media_player.thu").await.expect("có loa");
        assert_eq!(tt.trang_thai, "paused");
        assert_eq!(tt.vi_tri, Some(37.5));
        let ra = ha.automation(DOC_AUTOMATION, "xem_automation", &Map::new()).await.expect("không vượt trần automation");
        assert_eq!(ra["danh_sach"], json!([]));
    }

    #[tokio::test]
    async fn xem_automation_tu_choi_nam_nghin_le_mot_automation() {
        let ds: Vec<Value> = (0..5_001)
            .map(|i| json!({
                "entity_id": format!("automation.thu_{i}"), "state": "on",
                "attributes": {"id": format!("thu_{i}")}
            }))
            .collect();
        let app = Router::new().route("/api/states", get(move || async move { Json(ds) }));
        let ha = nha_gia_kiem_loa(app).await;
        let loi = ha.automation(DOC_AUTOMATION, "xem_automation", &Map::new())
            .await.expect_err("không trả danh sách thiếu");
        assert_eq!(loi, "Danh sách Home Assistant vượt giới hạn 5000 thực thể.");

        // Xem theo mã đọc thẳng cấu hình của mã đó: instance này không có /api/states.
        let app = Router::new().route("/api/config/automation/config/thu_5000", get(|| async {
            Json(json!({
                "alias": "Thu 5000", "mode": "single",
                "triggers": [], "conditions": [], "actions": [],
            }))
        }));
        let ha = nha_gia_kiem_loa(app).await;
        let ts = json!({"id": "thu_5000"});
        let ra = ha.automation(DOC_AUTOMATION, "xem_automation", ts.as_object().expect("tham số"))
            .await.expect("đọc thẳng cấu hình theo mã");
        assert_eq!(ra["danh_sach"], json!([]));
        assert_eq!(ra["id"], "thu_5000");
        assert_eq!(ra["cau_hinh"]["alias"], "Thu 5000");
    }

    #[tokio::test]
    async fn xem_automation_theo_ma_nha_qua_tran_van_co_muc_trong_danh_sach() {
        let ds: Vec<Value> = (0..5_001)
            .map(|i| json!({
                "entity_id": format!("automation.thu_{i}"), "state": "on",
                "attributes": {"id": format!("thu_{i}"), "friendly_name": format!("Thu {i}")}
            }))
            .collect();
        let app = Router::new()
            .route("/api/states", get(move || async move { Json(ds) }))
            .route("/api/config/automation/config/thu_5000", get(|| async {
                Json(json!({
                    "alias": "Thu 5000", "mode": "single",
                    "triggers": [], "conditions": [], "actions": [],
                }))
            }));
        let ha = nha_gia_kiem_loa(app).await;
        let ts = json!({"id": "thu_5000"});
        let ra = ha.automation(DOC_AUTOMATION, "xem_automation", ts.as_object().expect("tham số"))
            .await.expect("xem theo mã khi nhà quá trần");
        assert_eq!(ra["cau_hinh"]["alias"], "Thu 5000");
        assert_eq!(ra["danh_sach"], json!([{"id": "thu_5000", "ten": "Thu 5000", "trang_thai": "on"}]));
    }

    #[tokio::test]
    async fn loa_chi_khai_am_luong_van_soan_luu_sua_va_lui_lich_dung_duoc() {
        let cu = json!({
            "alias": "Lịch thử", "mode": "single",
            "triggers": [{"trigger": "time", "at": "18:00"}],
            "conditions": [],
            "actions": [{"action": "media_player.media_pause", "target": {"entity_id": "media_player.thu"}}]
        });
        let lich = Arc::new(Mutex::new(cu.clone()));
        let doc = lich.clone();
        let ghi = lich.clone();
        let app = Router::new()
            .route("/api/states", get(|| async {
                Json(json!([{
                    "entity_id": "media_player.thu", "state": "playing",
                    "attributes": {"supported_features": 4}
                }]))
            }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }))
            .route("/api/config/automation/config/thu", get(move || {
                let doc = doc.clone();
                async move { Json(doc.lock().await.clone()) }
            }).post(move |Json(ban): Json<Value>| {
                let ghi = ghi.clone();
                async move {
                    *ghi.lock().await = ban;
                    Json(json!({"result": "ok"}))
                }
            }));
        let mut ha = nha_gia_kiem_loa(app).await;
        let thu_muc = std::env::temp_dir().join(format!("w2a-lich-loa-{}", std::process::id()));
        ha.ban_lui = Some(thu_muc.clone());
        let mut moi = cu.clone();
        moi["actions"][0]["action"] = json!("media_player.media_stop");
        moi["triggers"][0]["at"] = json!("19:00");
        let ts = json!({"id": "thu", "cau_hinh": moi});
        let nhap = ha.automation(DOC_AUTOMATION, "soan_automation", ts.as_object().expect("tham số"))
            .await.expect("soạn lịch dừng và kiểm lịch tạm dừng");
        let ts = json!({"id": "thu", "cau_hinh": nhap["ban_nhap"], "phien_ban_goc": nhap["phien_ban_goc"]});
        let ra = ha.automation(GHI_AUTOMATION, "luu_automation", ts.as_object().expect("tham số"))
            .await.expect("lưu lịch");
        assert_eq!(ra["ok"], true, "{ra}");
        assert_eq!(*lich.lock().await, moi);
        let ts = json!({"id": "thu"});
        let ra = ha.automation(GHI_AUTOMATION, "lui_automation", ts.as_object().expect("tham số"))
            .await.expect("lùi lịch");
        assert_eq!(ra["ok"], true, "{ra}");
        assert_eq!(*lich.lock().await, cu);
        std::fs::remove_dir_all(thu_muc).expect("dọn bản lùi");
    }
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::sync::Notify;
    use tokio::time::{sleep, timeout};

    #[tokio::test]
    async fn vuot_gioi_han_thuc_the_bao_loi_nhung_van_dieu_khien_rieng_duoc() {
        // Cảm biến ngoài nhóm không tính vào trần: automation và đèn ở cuối vẫn thấy và điều khiển được.
        let mut ds: Vec<Value> = (0..5_000).map(|i| json!({"entity_id": format!("sensor.thu_{i}"), "state": "0"})).collect();
        let den = json!({"entity_id": "light.cuoi", "state": "off", "attributes": {}});
        ds.push(den.clone());
        ds.push(json!({"entity_id": "automation.cuoi", "state": "on", "attributes": {"id": "cuoi", "friendly_name": "Cuối"}}));
        let app = Router::new()
            .route("/api/states", get(move || async move { Json(ds) }))
            .route("/api/states/light.cuoi", get(move || async move { Json(den) }))
            .route("/api/services/light/turn_on", axum::routing::post(|| async { Json(json!([])) }));
        let ha = may_gia(app).await;
        let xem = ha.chay("gia.w2a.doc_automation", "xem_automation", &Map::new()).await.expect("cảm biến ngoài nhóm không gây lỗi");
        assert_eq!(xem["danh_sach"][0]["id"], "cuoi", "{xem}");
        let kq = ha.chay("gia.light.cuoi", "bat", &Map::new()).await.expect("hỏi riêng đèn cuối");
        assert_eq!(kq["ok"], true);

        // Phần sau lọc miền cần dùng vượt trần thì vẫn báo lỗi rõ, nhưng hỏi riêng vẫn điều khiển được.
        let mut ds: Vec<Value> =
            (0..=5_000).map(|i| json!({"entity_id": format!("light.thu_{i}"), "state": "off", "attributes": {}})).collect();
        let den = json!({"entity_id": "light.cuoi", "state": "off", "attributes": {}});
        ds.push(den.clone());
        let app = Router::new()
            .route("/api/states", get(move || async move { Json(ds) }))
            .route("/api/states/light.cuoi", get(move || async move { Json(den) }))
            .route("/api/services/light/turn_on", axum::routing::post(|| async { Json(json!([])) }));
        let ha = may_gia(app).await;
        let loi = ha.chay("gia.w2a.doc_automation", "xem_automation", &Map::new()).await.expect_err("vượt giới hạn");
        assert!(loi.contains("vượt giới hạn 5000 thực thể"), "{loi}");
        let kq = ha.chay("gia.light.cuoi", "bat", &Map::new()).await.expect("hỏi riêng đèn cuối");
        assert_eq!(kq["ok"], true);
    }

    async fn may_gia(app: Router) -> HomeAssistant {
        let nghe = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.expect("mở cổng");
        // Hỏi danh sách lộ diện là việc đọc riêng, không tính vào đường cấu hình automation mà các bài thử đếm.
        let app = app.route("/api/websocket", get(|| async { axum::http::StatusCode::NOT_FOUND }));
        let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
        tokio::spawn(async move { axum::serve(nghe, app).await });
        HomeAssistant {
            id: "gia".into(),
            tien_to: "gia".into(),
            goc,
            token: "gia".into(),
            nhom: vec!["light".into()],
            cach: CachGoi {
                cho_phep_loopback: true,
                pham_vi: PhamVi::CaHai,
                kiem_tls: true,
                het_gio: Duration::from_secs(3),
                tran_byte: 1024 * 1024,
            },
            dem_states: Mutex::default(),
            vua_lenh: Mutex::default(),
            dem_khu: Mutex::default(),
            ban_lui: Some(std::env::temp_dir().join(format!(
                "w2a-ha-gia-{}-{}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("giờ").as_nanos(),
            ))),
            nha: None,
        }
    }

    #[tokio::test]
    async fn phat_nhac_chi_gui_khi_co_mot_cau_hinh() {
        use axum::routing::post;

        for ds in [json!(["thu_a"]), json!(["thu_a", "thu_b"]), json!(["thu_b", "thu_a"])] {
            let mot = ds.as_array().expect("danh sách").len() == 1;
            let lenh = Arc::new(Mutex::new(Vec::<Value>::new()));
            let ghi = lenh.clone();
            let app = Router::new()
                .route("/api/template", post(move || {
                    let ds = ds.clone();
                    async move { Json(ds) }
                }))
                .route(&format!("/api/services/{TICH_HOP_NHAC}/stop_session"), post(move |Json(v): Json<Value>| {
                    let ghi = ghi.clone();
                    async move {
                        ghi.lock().await.push(v);
                        Json(json!([]))
                    }
                }));
            let ha = may_gia(app).await;
            let ra = ha.phat_nhac(LenhNhac::Dung { phien: "phien_thu".into() }).await;
            if mot {
                ra.expect("gửi đúng cấu hình");
                assert_eq!(*lenh.lock().await, vec![json!({"entry_id": "thu_a", "session_id": "phien_thu"})]);
            } else {
                assert!(ra.expect_err("phải chọn cấu hình").contains("cần chọn một cấu hình"));
                assert!(lenh.lock().await.is_empty());
            }
        }
    }

    fn ban_gia(ten: &str) -> Value {
        json!({
            "alias": ten, "mode": "single",
            "triggers": [{"trigger": "state", "entity_id": "light.a", "to": "off"}],
            "conditions": [],
            "actions": [{"action": "light.turn_on", "target": {"entity_id": "light.a"}}],
        })
    }

    async fn lam_automation(ha: &HomeAssistant, eid: &str, viec: &str, ts: Value) -> Value {
        ha.thuc_hien(format!("gia.{eid}"), viec.into(), ts.as_object().expect("tham số").clone()).await.expect("gọi module")
    }

    fn kem_phien_ban(mut ts: Value, cu: &Value) -> Value {
        ts["phien_ban_goc"] = json!(HomeAssistant::phien_ban_automation("a", cu));
        ts
    }

    #[tokio::test]
    async fn automation_loa_khong_xet_kha_nang_luc_soan_tru_tua() {
        let app = Router::new()
            .route("/api/states", get(|| async {
                Json(json!([
                    {"entity_id": "media_player.bat", "state": "on", "attributes": {"supported_features": 4}},
                    {"entity_id": "media_player.tat", "state": "off", "attributes": {"supported_features": 4}},
                    {"entity_id": "media_player.khong", "state": "off", "attributes": {"supported_features": 0}},
                    {"entity_id": "media_player.thieu", "state": "off", "attributes": {}},
                    {"entity_id": "media_player.dung", "state": "on", "attributes": {"supported_features": 1}}
                ]))
            }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }));
        let mut ha = may_gia(app).await;
        ha.nhom = vec!["media_player".into()];
        for ma in ["bat", "tat", "khong", "thieu", "dung"] {
            let mut ban = ban_gia("Lịch thử");
            ban["triggers"] = json!([{"trigger": "time", "at": "18:00"}]);
            for (dich_vu, data, duoc) in [
                ("media_pause", json!({}), true),
                ("media_stop", json!({}), true),
                ("media_seek", json!({"seek_position": 5}), false),
                ("play_media", json!({"media_content_id": "x", "media_content_type": "music"}), false),
            ] {
                ban["actions"] = json!([{
                    "action": format!("media_player.{dich_vu}"), "target": {"entity_id": format!("media_player.{ma}")}, "data": data
                }]);
                let ra = lam_automation(&ha, DOC_AUTOMATION, "soan_automation", json!({"cau_hinh": ban})).await;
                assert_eq!(ra["ok"], duoc, "{ma} {dich_vu}: {ra}");
            }
        }
    }

    #[tokio::test]
    async fn automation_sua_lenh_dung_cu_thanh_chinh_am_luong() {
        let mut cu = ban_gia("Lịch thử");
        cu["triggers"] = json!([{"trigger": "time", "at": "18:00"}]);
        cu["actions"] = json!([{"action": "media_player.media_stop", "target": {"entity_id": "media_player.a"}}]);
        let mut moi = cu.clone();
        moi["actions"] = json!([{
            "action": "media_player.volume_set", "target": {"entity_id": "media_player.a"}, "data": {"volume_level": 0.5}
        }]);
        let ban = Arc::new(Mutex::new(cu.clone()));
        let (doc, ghi) = (ban.clone(), ban.clone());
        let app = Router::new()
            .route("/api/states", get(|| async {
                Json(json!([
                    {"entity_id": "media_player.a", "state": "on", "attributes": {"supported_features": 4}},
                    {"entity_id": "automation.a", "state": "on", "attributes": {"id": "a"}}
                ]))
            }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }))
            .route("/api/config/automation/config/a", get(move || {
                let doc = doc.clone();
                async move { Json(doc.lock().await.clone()) }
            }).post(move |Json(v): Json<Value>| {
                let ghi = ghi.clone();
                async move {
                    *ghi.lock().await = v;
                    Json(json!({"result": "ok"}))
                }
            }));
        let mut ha = may_gia(app).await;
        ha.nhom = vec!["media_player".into()];
        let ts = json!({"id": "a", "cau_hinh": moi});
        let soan = lam_automation(&ha, DOC_AUTOMATION, "soan_automation", ts).await;
        assert_eq!(soan["ok"], true, "{soan}");
        let luu = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", json!({
            "id": "a", "cau_hinh": soan["ban_nhap"], "phien_ban_goc": soan["phien_ban_goc"]
        })).await;
        assert_eq!(luu["ok"], true, "{luu}");
        assert_eq!(*ban.lock().await, moi);
        let lui = lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": "a"})).await;
        assert_eq!(lui["ok"], true, "{lui}");
        assert_eq!(*ban.lock().await, cu);
    }

    #[tokio::test]
    async fn automation_xem_soan_luu_doc_lai_va_lui() {
        use axum::http::StatusCode;
        use axum::response::IntoResponse;

        let cu = ban_gia("Bản cũ");
        let moi = ban_gia("Bản mới");
        let ban = Arc::new(Mutex::new(cu.clone()));
        let ghi = Arc::new(AtomicUsize::new(0));
        let doc = Arc::new(AtomicUsize::new(0));
        let tu_choi = Arc::new(AtomicBool::new(false));
        let bo_ghi = Arc::new(AtomicBool::new(false));
        let (b, d) = (ban.clone(), doc.clone());
        let (g, dem, loi, bo) = (ban.clone(), ghi.clone(), tu_choi.clone(), bo_ghi.clone());
        let app = Router::new()
            .route("/api/states", get(|| async {
                Json(json!([
                    {"entity_id": "light.a", "state": "on", "attributes": {}},
                    {"entity_id": "automation.a", "state": "on", "attributes": {"id": "a", "friendly_name": "Bản cũ"}},
                ]))
            }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }))
            .route("/api/config/automation/config/a", get(move || {
                let b = b.clone();
                d.fetch_add(1, Ordering::SeqCst);
                async move {
                    let mut v = b.lock().await.clone();
                    v["id"] = json!("a");
                    Json(v)
                }
            }).post(move |Json(v): Json<Value>| {
                let g = g.clone();
                dem.fetch_add(1, Ordering::SeqCst);
                let loi = loi.load(Ordering::SeqCst);
                let bo = bo.load(Ordering::SeqCst);
                async move {
                    if loi {
                        return StatusCode::BAD_REQUEST.into_response();
                    }
                    if !bo {
                        *g.lock().await = v;
                    }
                    Json(json!({"result": "ok"})).into_response()
                }
            }));
        let ha = may_gia(app).await;
        let ds = ha.thuc_the().await.expect("lời khai");
        for (eid, rui_ro, viec) in [
            (DOC_AUTOMATION, "doc", ["xem_automation", "soan_automation"]),
            (GHI_AUTOMATION, "ghi", ["luu_automation", "lui_automation"]),
        ] {
            let muc = ds.iter().find(|v| v["id"] == format!("gia.{eid}")).expect("nhóm automation");
            assert_eq!(muc["rui_ro_mac_dinh"], rui_ro);
            for (i, ma) in viec.iter().enumerate() {
                assert_eq!(muc["tinh_nang"][i]["hanh_dong"], *ma);
                assert_eq!(muc["tinh_nang"][i]["chi_quan_tri"], true);
                assert_eq!(muc["tinh_nang"][i]["tham_so"]["properties"].get("phien_ban_goc").is_some(), *ma == "luu_automation");
            }
        }
        let xem = lam_automation(&ha, DOC_AUTOMATION, "xem_automation", json!({"id": "a"})).await;
        assert_eq!(xem["danh_sach"][0], json!({"id": "a", "ten": "Bản cũ", "trang_thai": "on"}));
        assert_eq!(xem["cau_hinh"], cu);
        let ts = json!({"id": "a", "cau_hinh": moi});
        let nhap = lam_automation(&ha, DOC_AUTOMATION, "soan_automation", ts.clone()).await;
        assert_eq!(nhap["ban_nhap"], moi);
        assert_eq!(nhap["khac"], json!({"alias": {"truoc": "Bản cũ", "sau": "Bản mới"}}));
        let mut ts = ts;
        ts["phien_ban_goc"] = nhap["phien_ban_goc"].clone();
        assert_eq!(lam_automation(&ha, DOC_AUTOMATION, "luu_automation", ts.clone()).await["ok"], false);
        assert_eq!(lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": "a"})).await["ok"], false);
        assert_eq!(ghi.load(Ordering::SeqCst), 0);
        let truoc = doc.load(Ordering::SeqCst);
        let luu = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", ts.clone()).await;
        assert_eq!(luu["ok"], true, "{luu}");
        assert_eq!(doc.load(Ordering::SeqCst), truoc + 3, "đọc bản cũ, kiểm sát lúc ghi và đọc lại sau ghi");
        assert_eq!(*ban.lock().await, moi);
        let lui = lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": "a"})).await;
        assert_eq!(lui["ok"], true, "{lui}");
        assert_eq!(*ban.lock().await, cu);
        assert_eq!(ghi.load(Ordering::SeqCst), 2);

        tu_choi.store(true, Ordering::SeqCst);
        let loi = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", ts.clone()).await;
        assert_eq!(loi["ok"], false);
        assert!(loi["loi"].as_str().expect("lỗi").contains("400"));
        tu_choi.store(false, Ordering::SeqCst);
        bo_ghi.store(true, Ordering::SeqCst);
        let loi = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", ts).await;
        assert_eq!(loi["ok"], false, "HTTP 200 nhưng bản đọc lại vẫn cũ");
        assert_eq!(*ban.lock().await, cu);
    }

    #[tokio::test]
    async fn automation_tao_moi_roi_lui_thi_xoa() {
        use axum::http::{StatusCode, Uri};
        use axum::response::IntoResponse;

        let ban = Arc::new(Mutex::new(HashMap::<String, Value>::new()));
        let kho = ban.clone();
        let app = Router::new()
            .route("/api/states", get(|| async {
                Json(json!([{"entity_id": "light.a", "state": "on", "attributes": {}}]))
            }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }))
            .fallback(move |pt: Method, uri: Uri, than: axum::body::Bytes| {
                let kho = kho.clone();
                async move {
                    let id = uri.path().strip_prefix("/api/config/automation/config/").expect("đường cấu hình");
                    assert!(!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')));
                    let mut kho = kho.lock().await;
                    match pt {
                        Method::GET => match kho.get(id) {
                            Some(v) => Json(v.clone()).into_response(),
                            None => StatusCode::NOT_FOUND.into_response(),
                        },
                        Method::POST => {
                            kho.insert(id.into(), serde_json::from_slice(&than).expect("bản mới"));
                            Json(json!({"result": "ok"})).into_response()
                        }
                        Method::DELETE => {
                            kho.remove(id).expect("đã tạo");
                            StatusCode::NO_CONTENT.into_response()
                        }
                        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
                    }
                }
            });
        let ha = may_gia(app).await;
        let mut moi = ban_gia("Bản mới");
        moi["triggers"][0]["entity_id"] = json!(["light.a"]);
        let luu = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", json!({"cau_hinh": moi})).await;
        assert_eq!(luu["ok"], true, "{luu}");
        let id = luu["id"].as_str().expect("mã tự sinh");
        assert_eq!(ban.lock().await.get(id), Some(&moi));
        let lui = lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": id})).await;
        assert_eq!(lui["ok"], true, "{lui}");
        assert!(ban.lock().await.is_empty());
    }

    #[tokio::test]
    async fn automation_giu_truong_phu_va_lui_ban_cu_sau_khi_dung_lai() {
        let cu = json!({
            "alias": "Bản cũ", "description": "Mô tả thử", "variables": {"muc": 2},
            "trigger": [{"platform": "time", "at": "08:00:00"}],
            "condition": [{"condition": "template", "value_template": "{{ true }}"}],
            "action": [
                {"delay": "00:00:01"},
                {"service": "light.turn_on", "metadata": {}, "data": {"entity_id": "light.a"}},
                {"service": "light.turn_off", "target": {"entity_id": "light.a"}}
            ],
            "mode": "single"
        });
        let ban = Arc::new(Mutex::new(cu.clone()));
        let doc = ban.clone();
        let ghi = ban.clone();
        let app = Router::new()
            .route("/api/states", get(|| async { Json(json!([{"entity_id": "light.a", "attributes": {}}])) }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }))
            .route("/api/config/automation/config/a", get(move || {
                let doc = doc.clone();
                async move { Json(doc.lock().await.clone()) }
            }).post(move |Json(v): Json<Value>| {
                let ghi = ghi.clone();
                async move {
                    *ghi.lock().await = v;
                    Json(json!({"result": "ok"}))
                }
            }));
        let ha = may_gia(app).await;
        let ts = json!({"id": "a", "cau_hinh": ban_gia("Bản mới")});
        let nhap = lam_automation(&ha, DOC_AUTOMATION, "soan_automation", ts.clone()).await;
        assert_eq!(nhap["ok"], true, "{nhap}");
        for k in ["description", "variables"] {
            assert_eq!(nhap["ban_nhap"][k], cu[k]);
            assert!(nhap["khac"].get(k).is_none());
        }
        for k in ["trigger", "condition", "action"] {
            assert!(nhap["ban_nhap"].get(k).is_none());
        }
        assert_eq!(*ban.lock().await, cu);
        for (k, v) in [("variables", json!({"muc": 3})), ("truong_la", json!(true))] {
            let mut sai = nhap["ban_nhap"].clone();
            sai[k] = v;
            let ra = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", kem_phien_ban(json!({"id": "a", "cau_hinh": sai}), &cu)).await;
            assert_eq!(ra["ok"], false, "{k}");
            assert_eq!(*ban.lock().await, cu);
        }
        let luu = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", json!({"id": "a", "cau_hinh": nhap["ban_nhap"], "phien_ban_goc": nhap["phien_ban_goc"]})).await;
        assert_eq!(luu["ok"], true, "{luu}");
        assert_eq!(*ban.lock().await, nhap["ban_nhap"]);

        let goc = ha.goc.clone();
        let thu_muc = ha.ban_lui.clone();
        drop(ha);
        let mut ha = may_gia(Router::new()).await;
        ha.goc = goc;
        ha.ban_lui = thu_muc;
        let lui = lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": "a"})).await;
        assert_eq!(lui["ok"], true, "{lui}");
        assert_eq!(*ban.lock().await, cu);
        assert_eq!(lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": "a"})).await["ok"], false);
        std::fs::remove_dir(ha.ban_lui.as_ref().expect("thư mục")).expect("dọn bản lùi");
    }

    #[tokio::test]
    async fn automation_ghi_hong_khong_mat_ban_lui_va_ghi_muon_van_lui_duoc() {
        use axum::http::StatusCode;
        use axum::response::IntoResponse;

        for ghi_muon in [false, true] {
            let cu = ban_gia("Bản đầu");
            let mot = ban_gia("Bản một");
            let hai = ban_gia("Bản hai");
            let ban = Arc::new(Mutex::new(cu.clone()));
            let hong = Arc::new(AtomicBool::new(false));
            let (doc, ghi, loi) = (ban.clone(), ban.clone(), hong.clone());
            let app = Router::new()
                .route("/api/states", get(|| async { Json(json!([{"entity_id": "light.a", "attributes": {}}])) }))
                .route("/api/template", axum::routing::post(|| async { "true\n" }))
                .route("/api/config/automation/config/a", get(move || {
                    let doc = doc.clone();
                    async move { Json(doc.lock().await.clone()) }
                }).post(move |Json(v): Json<Value>| {
                    let ghi = ghi.clone();
                    let hong = loi.load(Ordering::SeqCst);
                    async move {
                        if hong {
                            return StatusCode::GATEWAY_TIMEOUT.into_response();
                        }
                        *ghi.lock().await = v;
                        Json(json!({"result": "ok"})).into_response()
                    }
                }));
            let ha = may_gia(app).await;
            let luu = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", kem_phien_ban(json!({"id": "a", "cau_hinh": mot}), &cu)).await;
            assert_eq!(luu["ok"], true, "{luu}");
            hong.store(true, Ordering::SeqCst);
            let loi = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", kem_phien_ban(json!({"id": "a", "cau_hinh": hai}), &mot)).await;
            assert_eq!(loi["ok"], false);
            assert_eq!(*ban.lock().await, mot);
            if ghi_muon {
                *ban.lock().await = hai.clone();
            }
            hong.store(false, Ordering::SeqCst);
            let lui = lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": "a"})).await;
            assert_eq!(lui["ok"], true, "{lui}");
            assert_eq!(*ban.lock().await, if ghi_muon { mot.clone() } else { cu });
            if !ghi_muon {
                // Lượt ghi hết giờ chỉ hoàn tất sau khi đã lùi bản một.
                *ban.lock().await = hai;
                let lui = lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": "a"})).await;
                assert_eq!(lui["ok"], true, "{lui}");
                assert_eq!(*ban.lock().await, mot);
            }
            std::fs::remove_dir(ha.ban_lui.as_ref().expect("thư mục")).expect("dọn bản lùi");
        }
    }

    #[tokio::test]
    async fn automation_tao_chua_xac_nhan_tra_ma_de_lui_sau_khi_dung_lai() {
        use axum::http::{StatusCode, Uri};
        use axum::response::IntoResponse;

        let ban = Arc::new(Mutex::new(HashMap::<String, Value>::new()));
        let kho = ban.clone();
        let hong = Arc::new(AtomicBool::new(true));
        let loi = hong.clone();
        let app = Router::new()
            .route("/api/states", get(|| async { Json(json!([{"entity_id": "light.a", "attributes": {}}])) }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }))
            .fallback(move |pt: Method, uri: Uri, than: axum::body::Bytes| {
                let kho = kho.clone();
                let loi = loi.clone();
                async move {
                    let id = uri.path().strip_prefix("/api/config/automation/config/").expect("đường cấu hình");
                    let mut kho = kho.lock().await;
                    match pt {
                        Method::GET if kho.contains_key(id) && loi.load(Ordering::SeqCst) => {
                            StatusCode::GATEWAY_TIMEOUT.into_response()
                        }
                        Method::GET => match kho.get(id) {
                            Some(v) => Json(v.clone()).into_response(),
                            None => StatusCode::NOT_FOUND.into_response(),
                        },
                        Method::POST => {
                            kho.insert(id.into(), serde_json::from_slice(&than).expect("bản mới"));
                            Json(json!({"result": "ok"})).into_response()
                        }
                        Method::DELETE => {
                            kho.remove(id).expect("đã tạo");
                            StatusCode::NO_CONTENT.into_response()
                        }
                        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
                    }
                }
            });
        let ha = may_gia(app).await;
        let moi = ban_gia("Bản thử");
        let luu = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", json!({"cau_hinh": moi})).await;
        assert_eq!(luu["ok"], false);
        let id = luu["id"].as_str().expect("mã cần để lùi");
        assert_eq!(ban.lock().await.get(id), Some(&moi));
        let goc = ha.goc.clone();
        let thu_muc = ha.ban_lui.clone();
        drop(ha);
        hong.store(false, Ordering::SeqCst);
        let mut ha = may_gia(Router::new()).await;
        ha.goc = goc;
        ha.ban_lui = thu_muc;
        let lui = lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": id})).await;
        assert_eq!(lui["ok"], true, "{lui}");
        assert!(ban.lock().await.is_empty());
        std::fs::remove_dir(ha.ban_lui.as_ref().expect("thư mục")).expect("dọn bản lùi");
    }

    #[tokio::test]
    async fn automation_khong_ghi_de_ban_doi_trong_luc_kiem() {
        let ban = Arc::new(Mutex::new(ban_gia("Bản đầu")));
        let ghi = Arc::new(AtomicUsize::new(0));
        let (doc, doi, dem) = (ban.clone(), ban.clone(), ghi.clone());
        let app = Router::new()
            .route("/api/states", get(move || {
                let doi = doi.clone();
                async move {
                    *doi.lock().await = ban_gia("Bản ngoài");
                    Json(json!([{"entity_id": "light.a", "attributes": {}}]))
                }
            }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }))
            .route("/api/config/automation/config/a", get(move || {
                let doc = doc.clone();
                async move { Json(doc.lock().await.clone()) }
            }).post(move || {
                dem.fetch_add(1, Ordering::SeqCst);
                async { Json(json!({"result": "ok"})) }
            }));
        let ha = may_gia(app).await;
        let ts = kem_phien_ban(json!({"id": "a", "cau_hinh": ban_gia("Bản mới")}), &ban_gia("Bản đầu"));
        let ra = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", ts).await;
        assert_eq!(ra["ok"], false, "{ra}");
        assert!(ra["loi"].as_str().expect("lỗi").contains("đổi bên ngoài"));
        assert_eq!(ghi.load(Ordering::SeqCst), 0);
        assert_eq!(*ban.lock().await, ban_gia("Bản ngoài"));
        assert!(ha.doc_ban_lui("a").expect("đọc bản lùi").0.is_empty());
        std::fs::remove_dir(ha.ban_lui.as_ref().expect("thư mục")).expect("dọn bản lùi");
    }

    #[tokio::test]
    async fn automation_lui_het_gio_roi_doc_lai_thay_da_xong() {
        use axum::http::StatusCode;

        let cu = ban_gia("Bản đầu");
        let ban = Arc::new(Mutex::new(cu.clone()));
        let ghi = Arc::new(AtomicUsize::new(0));
        let (doc, doi, dem) = (ban.clone(), ban.clone(), ghi.clone());
        let app = Router::new()
            .route("/api/states", get(|| async { Json(json!([{"entity_id": "light.a", "attributes": {}}])) }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }))
            .route("/api/config/automation/config/a", get(move || {
                let doc = doc.clone();
                async move { Json(doc.lock().await.clone()) }
            }).post(move |Json(v): Json<Value>| {
                let doi = doi.clone();
                let lan = dem.fetch_add(1, Ordering::SeqCst);
                async move {
                    *doi.lock().await = v;
                    if lan == 0 { StatusCode::NO_CONTENT } else { StatusCode::GATEWAY_TIMEOUT }
                }
            }));
        let ha = may_gia(app).await;
        let ts = kem_phien_ban(json!({"id": "a", "cau_hinh": ban_gia("Bản mới")}), &ban_gia("Bản đầu"));
        assert_eq!(lam_automation(&ha, GHI_AUTOMATION, "luu_automation", ts).await["ok"], true);
        let lui = lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": "a"})).await;
        assert_eq!(lui["ok"], false);
        assert_eq!(*ban.lock().await, cu);
        let lui = lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": "a"})).await;
        assert_eq!(lui["ok"], true, "{lui}");
        assert_eq!(ghi.load(Ordering::SeqCst), 2, "không gửi lại lệnh đã áp dụng");
        assert!(ha.doc_ban_lui("a").expect("đọc bản lùi").0.is_empty());
        std::fs::remove_dir(ha.ban_lui.as_ref().expect("thư mục")).expect("dọn bản lùi");
    }

    #[tokio::test]
    async fn automation_da_ghi_thi_loi_don_ban_lui_chi_la_canh_bao() {
        let ban = Arc::new(Mutex::new(ban_gia("Bản đầu")));
        let tep = Arc::new(Mutex::new(None::<PathBuf>));
        let (doc, doi, pha) = (ban.clone(), ban.clone(), tep.clone());
        let app = Router::new()
            .route("/api/states", get(|| async { Json(json!([{"entity_id": "light.a", "attributes": {}}])) }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }))
            .route("/api/config/automation/config/a", get(move || {
                let doc = doc.clone();
                async move { Json(doc.lock().await.clone()) }
            }).post(move |Json(v): Json<Value>| {
                let (doi, pha) = (doi.clone(), pha.clone());
                async move {
                    *doi.lock().await = v;
                    if let Some(tep) = pha.lock().await.take() {
                        std::fs::remove_file(&tep).expect("bỏ tệp giả");
                        std::fs::create_dir(&tep).expect("chặn dọn tệp");
                    }
                    Json(json!({"result": "ok"}))
                }
            }));
        let ha = may_gia(app).await;
        let mot = ban_gia("Bản một");
        let hai = ban_gia("Bản hai");
        let ts = kem_phien_ban(json!({"id": "a", "cau_hinh": mot}), &ban_gia("Bản đầu"));
        assert_eq!(lam_automation(&ha, GHI_AUTOMATION, "luu_automation", ts).await["ok"], true);
        let duong = ha.tep_lui("a").expect("đường bản lùi");
        *tep.lock().await = Some(duong.clone());
        let ts = kem_phien_ban(json!({"id": "a", "cau_hinh": hai}), &mot);
        let ra = lam_automation(&ha, GHI_AUTOMATION, "luu_automation", ts).await;
        assert_eq!(ra["ok"], true, "{ra}");
        assert_eq!(ra["id"], "a");
        assert!(ra["canh_bao"].is_string());
        assert_eq!(*ban.lock().await, hai);
        std::fs::remove_dir(&duong).expect("bỏ chặn");
        ha.giu_ban_lui("a", &[(Some(mot.clone()), hai)], None).expect("giữ lại bản thử");
        *tep.lock().await = Some(duong.clone());
        let ra = lam_automation(&ha, GHI_AUTOMATION, "lui_automation", json!({"id": "a"})).await;
        assert_eq!(ra["ok"], true, "{ra}");
        assert_eq!(ra["id"], "a");
        assert!(ra["canh_bao"].is_string());
        assert_eq!(*ban.lock().await, mot);
        std::fs::remove_dir(duong).expect("bỏ chặn");
        std::fs::remove_dir(ha.ban_lui.as_ref().expect("thư mục")).expect("dọn bản lùi");
    }

    #[tokio::test]
    async fn automation_doc_duoc_tep_lui_ten_cu_khong_phu_thuoc_ham_bam_cu() {
        let ha = may_gia(Router::new()).await;
        let thu_muc = ha.ban_lui.as_ref().expect("thư mục");
        std::fs::create_dir(thu_muc).expect("tạo thư mục");
        let cu = thu_muc.join("0123456789abcdef.json");
        let ds = vec![(Some(ban_gia("Bản đầu")), ban_gia("Bản mới"))];
        let tho = serde_json::to_vec(&(&ha.id, &ha.tien_to, &ha.goc, "a", &ds)).expect("bản cũ");
        std::fs::write(&cu, tho).expect("ghi tệp cũ");
        assert!(ha.doc_ban_lui("b").expect("mã khác").0.is_empty());
        assert!(cu.is_file());
        assert_eq!(ha.doc_ban_lui("a").expect("đọc tệp cũ"), (ds.clone(), None));
        assert!(!cu.exists());
        let moi = ha.tep_lui("a").expect("tên mới");
        assert!(moi.file_name().expect("tên").to_string_lossy().starts_with("v1-"));
        assert_eq!(ha.doc_ban_lui("a").expect("đọc tệp mới"), (ds, None));
        std::fs::remove_file(moi).expect("dọn tệp");
        std::fs::remove_dir(thu_muc).expect("dọn thư mục");
    }

    #[tokio::test]
    async fn automation_khong_ghi_khi_chua_ro_may_an_ninh() {
        let ghi = Arc::new(AtomicUsize::new(0));
        let dem = ghi.clone();
        let app = Router::new()
            .route("/api/states", get(|| async { Json(json!([{"entity_id": "light.a", "attributes": {}}])) }))
            .route("/api/template", axum::routing::post(|| async { axum::http::StatusCode::BAD_GATEWAY }))
            .fallback(move || {
                dem.fetch_add(1, Ordering::SeqCst);
                async { Json(json!({})) }
            });
        let ha = may_gia(app).await;
        for (eid, viec) in [(DOC_AUTOMATION, "soan_automation"), (GHI_AUTOMATION, "luu_automation")] {
            let ra = lam_automation(&ha, eid, viec, json!({"cau_hinh": ban_gia("Bản thử")})).await;
            assert_eq!(ra["ok"], false, "{viec}");
        }
        assert_eq!(ghi.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn automation_kiem_lai_thuc_the_dich_vu_va_dich_dieu_khien() {
        let ghi = Arc::new(AtomicUsize::new(0));
        let dem = ghi.clone();
        let app = Router::new()
            .route("/api/states", get(|| async {
                Json(json!([
                    {"entity_id": "light.a", "attributes": {}},
                    {"entity_id": "fan.b", "attributes": {}},
                    {"entity_id": "lock.c", "attributes": {}},
                    {"entity_id": "switch.d", "attributes": {}},
                    {"entity_id": "water_heater.e", "attributes": {}},
                    {"entity_id": "alarm_control_panel.f", "attributes": {}},
                    {"entity_id": "media_player.g", "state": "on", "attributes": {"supported_features": 4}},
                ]))
            }))
            .route("/api/template", axum::routing::post(|| async { "true\n" }))
            .fallback(move || {
                dem.fetch_add(1, Ordering::SeqCst);
                async { Json(json!({})) }
            });
        let mut ha = may_gia(app).await;
        ha.nhom.extend(["lock", "switch", "water_heater", "alarm_control_panel", "media_player"].map(String::from));
        let ban = ban_gia("Bản thử");
        let dung = lam_automation(&ha, DOC_AUTOMATION, "soan_automation", json!({"cau_hinh": ban})).await;
        assert_eq!(dung["ok"], true, "{dung}");
        for muc in 0..=100 {
            let mut v = ban.clone();
            let am: f64 = format!("0.{muc:02}").parse().expect("số");
            v["actions"][0] = json!({"action": "media_player.volume_set", "target": {"entity_id": "media_player.g"}, "data": {"volume_level": if muc == 100 { 1.0 } else { am }}});
            let dung = lam_automation(&ha, DOC_AUTOMATION, "soan_automation", json!({"cau_hinh": v})).await;
            assert_eq!(dung["ok"], true, "{muc}: {dung}");
        }
        // Loa đang rảnh không khai tạm dừng (bit 1), nhưng lúc automation chạy thì có bài.
        let mut dung_loa = ban.clone();
        dung_loa["actions"][0] = json!({"action": "media_player.media_pause", "target": {"entity_id": "media_player.g"}});
        let dung = lam_automation(&ha, DOC_AUTOMATION, "soan_automation", json!({"cau_hinh": dung_loa})).await;
        assert_eq!(dung["ok"], true, "{dung}");
        ha.kiem_ban_lui(&dung_loa).await.expect("bản cũ có tạm dừng vẫn sửa và lùi được");
        let mut nhieu = ban.clone();
        nhieu["triggers"][0]["entity_id"] = json!(["light.a", "fan.b"]);
        let dung = lam_automation(&ha, DOC_AUTOMATION, "soan_automation", json!({"cau_hinh": nhieu})).await;
        assert_eq!(dung["ok"], true, "{dung}");
        assert_eq!(dung["ban_nhap"], nhieu);
        let mut sai = Vec::new();
        for ds in [json!([]), json!(["light.a", "light.la"]), json!(["light.a", 1])] {
            let mut v = ban.clone();
            v["triggers"][0]["entity_id"] = ds;
            sai.push(v);
        }
        for (ma, dich_vu) in [
            ("light.la", "light.turn_on"),
            ("fan.b", "fan.turn_on"),
            ("lock.c", "lock.unlock"),
            ("switch.d", "switch.turn_on"),
            ("water_heater.e", "water_heater.turn_on"),
            ("alarm_control_panel.f", "alarm_control_panel.alarm_disarm"),
            ("light.a", "script.turn_on"),
            ("light.a", "light.toggle"),
        ] {
            let mut v = ban.clone();
            v["actions"][0] = json!({"action": dich_vu, "target": {"entity_id": ma}});
            sai.push(v);
        }
        for (k, gia_tri) in [
            ("triggers", json!([])),
            ("triggers", json!([{"trigger": "state", "entity_id": "light.la"}])),
            ("conditions", json!([{"condition": "state", "entity_id": "light.la", "state": "on"}])),
            ("actions", json!([{"action": "light.turn_on", "target": {"entity_id": "light.a"}, "data": {"entity_id": "lock.c"}}])),
            ("actions", json!([{"action": "light.turn_on", "target": {"entity_id": "light.a", "area_id": "a"}}])),
            ("actions", json!([{"action": "light.turn_on", "target": {"entity_id": "{{ x }}"}}])),
            ("actions", json!([{"choose": [{"sequence": [{"action": "lock.unlock"}]}]}])),
        ] {
            let mut v = ban.clone();
            v[k] = gia_tri;
            sai.push(v);
        }
        for k in ["alias", "triggers", "conditions", "actions", "mode"] {
            let mut v = ban.clone();
            v.as_object_mut().expect("bản").remove(k);
            sai.push(v);
        }
        for v in sai {
            for (eid, viec) in [(DOC_AUTOMATION, "soan_automation"), (GHI_AUTOMATION, "luu_automation")] {
                let ra = lam_automation(&ha, eid, viec, json!({"cau_hinh": v})).await;
                assert_eq!(ra["ok"], false, "{viec}: {v}");
            }
        }
        for id in ["", "../a", "a/b", "a?b", "a%2Fb", "a.b"] {
            let ra = lam_automation(&ha, DOC_AUTOMATION, "xem_automation", json!({"id": id})).await;
            assert_eq!(ra["ok"], false);
        }
        assert_eq!(ghi.load(Ordering::SeqCst), 0, "không chạm đường cấu hình khi đầu vào sai");
    }

    #[test]
    fn lua_chon_da_doi_khong_lo_nhan_trong_loi() {
        let attrs = json!({"options": ["nhãn riêng giả"]});
        let (h, muc) = hanh_dong_duoc("select", &attrs).into_iter().next().expect("có ô chọn");
        let ts = Map::from_iter([("lua_chon".into(), json!("nhãn cũ giả"))]);
        let loi = than_dich_vu("select.a", h, muc, &ts).expect_err("lựa chọn đã hết");
        assert!(!loi.contains("nhãn riêng giả") && !loi.contains("nhãn cũ giả"), "{loi}");
    }

    #[tokio::test]
    async fn lenh_nhac_bo_ban_doc_rieng_truoc_lenh() {
        use axum::routing::post;

        let doi = Arc::new(AtomicBool::new(false));
        let doc = doi.clone();
        let app = Router::new()
            .route(
                "/api/states",
                get(move || {
                    let moi = doc.load(Ordering::SeqCst);
                    async move {
                        Json(json!([{"entity_id": "media_player.a", "state": if moi { "idle" } else { "playing" }, "attributes": {}}]))
                    }
                }),
            )
            .route(
                "/api/states/media_player.a",
                get(|| async { Json(json!({"entity_id": "media_player.a", "state": "playing", "attributes": {}})) }),
            )
            .route("/api/template", post(|| async { Json(json!(["gia"])) }))
            .route(
                "/api/services/tritue_youtube_player/stop_session",
                post(move || {
                    doi.store(true, Ordering::SeqCst);
                    async { Json(json!([])) }
                }),
            );
        let ha = may_gia(app).await;
        let ids = || vec!["gia.media_player.a".to_string()];
        ha.da_ra_lenh("media_player.a").await;
        assert_eq!(ha.trang_thai(ids()).await.expect("đọc riêng")["gia.media_player.a"]["gia_tri"], "playing");
        ha.phat_nhac(LenhNhac::Dung { phien: "gia".into() }).await.expect("dừng phiên");
        assert_eq!(ha.trang_thai(ids()).await.expect("đọc sau lệnh")["gia.media_player.a"]["gia_tri"], "idle");
    }

    #[tokio::test]
    async fn xem_loa_khi_danh_sach_vuot_tran() {
        let loa = json!({"entity_id": "media_player.a", "state": "playing", "attributes": {"media_position": 12.5}});
        let mut ds = vec![loa.clone()];
        ds.extend((0..=SO_THUC_THE_TOI_DA).map(|i| {
            json!({"entity_id": format!("light.thu_{i}"), "state": "off", "attributes": {}})
        }));
        let app = Router::new()
            .route("/api/states", get(move || {
                let ds = ds.clone();
                async move { Json(ds) }
            }))
            .route("/api/states/media_player.a", get(move || {
                let loa = loa.clone();
                async move { Json(loa) }
            }));
        let mut ha = may_gia(app).await;
        ha.nhom = vec!["light".into(), "media_player".into()];
        let ra = lam_automation(&ha, DOC_AUTOMATION, "xem_automation", json!({})).await;
        assert_eq!(ra["ok"], false, "{ra}");
        assert!(ra["loi"].as_str().expect("lỗi vượt trần").contains("vượt giới hạn"));
        let loa = ha.xem("media_player.a").await.expect("đọc riêng loa");
        assert_eq!(loa.trang_thai, "playing");
        assert_eq!(loa.vi_tri, Some(12.5));
    }

    #[tokio::test]
    async fn doc_nhieu_ma_va_xem_loa_khong_giu_ban_cu_hai_giay() {
        let doi = Arc::new(AtomicBool::new(false));
        let da_doi = doi.clone();
        let app = Router::new().route(
            "/api/states",
            get(move || {
                let moi = da_doi.load(Ordering::SeqCst);
                async move {
                    Json(json!([
                        {"entity_id": "light.a", "state": if moi { "on" } else { "off" }, "attributes": {}},
                        {"entity_id": "media_player.b", "state": if moi { "playing" } else { "idle" }, "attributes": {}},
                    ]))
                }
            }),
        );
        let doc_loa = doi.clone();
        let app = app.route("/api/states/media_player.b", get(move || {
            let moi = doc_loa.load(Ordering::SeqCst);
            async move {
                Json(json!({"entity_id": "media_player.b", "state": if moi { "playing" } else { "idle" }, "attributes": {}}))
            }
        }));
        let ha = may_gia(app).await;
        let ids = || vec!["gia.light.a".to_string(), "gia.media_player.b".to_string()];
        ha.da_ra_lenh("light.a").await;
        assert_eq!(ha.trang_thai(ids()).await.expect("đọc")["gia.light.a"]["gia_tri"], "off");
        doi.store(true, Ordering::SeqCst);
        sleep(Duration::from_millis(400)).await;
        assert_eq!(ha.trang_thai(ids()).await.expect("đọc lại")["gia.light.a"]["gia_tri"], "on");

        doi.store(false, Ordering::SeqCst);
        ha.da_ra_lenh(TICH_HOP_NHAC).await;
        assert_eq!(ha.xem("media_player.b").await.expect("loa").trang_thai, "idle");
        doi.store(true, Ordering::SeqCst);
        sleep(Duration::from_millis(400)).await;
        assert_eq!(ha.xem("media_player.b").await.expect("đọc lại loa").trang_thai, "playing");
    }

    #[tokio::test]
    async fn doc_rieng_khong_lui_ve_ban_cu_sau_khi_doc_nhieu_ma() {
        let doi = Arc::new(AtomicBool::new(false));
        let doc = doi.clone();
        let doc_chung = doi.clone();
        let app = Router::new()
            .route(
                "/api/states/light.a",
                get(move || {
                    let moi = doc.load(Ordering::SeqCst);
                    async move { Json(json!({"entity_id": "light.a", "state": if moi { "on" } else { "off" }, "attributes": {}})) }
                }),
            )
            .route(
                "/api/states",
                get(move || {
                    let moi = doc_chung.load(Ordering::SeqCst);
                    async move {
                        Json(json!([
                            {"entity_id": "light.a", "state": if moi { "on" } else { "off" }, "attributes": {}},
                            {"entity_id": "light.b", "state": "off", "attributes": {}},
                        ]))
                    }
                }),
            );
        let ha = may_gia(app).await;
        let mot = || vec!["gia.light.a".to_string()];
        ha.da_ra_lenh("light.a").await;
        assert_eq!(ha.trang_thai(mot()).await.expect("đọc riêng")["gia.light.a"]["gia_tri"], "off");
        doi.store(true, Ordering::SeqCst);
        let hai = vec!["gia.light.a".to_string(), "gia.light.b".to_string()];
        assert_eq!(ha.trang_thai(hai).await.expect("đọc chung")["gia.light.a"]["gia_tri"], "on");
        assert_eq!(ha.trang_thai(mot()).await.expect("đọc lại riêng")["gia.light.a"]["gia_tri"], "on");
    }

    #[tokio::test]
    async fn doc_nhieu_ma_khong_lui_ve_ban_cu_sau_khi_doc_rieng() {
        let app = Router::new()
            .route(
                "/api/states",
                get(|| async {
                    Json(json!([
                        {"entity_id": "light.a", "state": "off", "attributes": {}},
                        {"entity_id": "light.b", "state": "off", "attributes": {}},
                    ]))
                }),
            )
            .route(
                "/api/states/light.a",
                get(|| async { Json(json!({"entity_id": "light.a", "state": "on", "attributes": {}})) }),
            );
        let ha = may_gia(app).await;
        let hai = || vec!["gia.light.a".to_string(), "gia.light.b".to_string()];
        ha.da_ra_lenh("light.a").await;
        assert_eq!(ha.trang_thai(hai()).await.expect("đọc chung")["gia.light.a"]["gia_tri"], "off");
        let mot = vec!["gia.light.a".to_string()];
        assert_eq!(ha.trang_thai(mot).await.expect("đọc riêng")["gia.light.a"]["gia_tri"], "on");
        let ds = ha.trang_thai(hai()).await.expect("đọc lại chung");
        assert_eq!(ds["gia.light.a"]["gia_tri"], "on");
        assert_eq!(ds["gia.light.b"]["gia_tri"], "off");
    }

    #[tokio::test]
    async fn danh_sach_tai_cham_van_dung_chung_mot_luot() {
        let so_lan = Arc::new(AtomicUsize::new(0));
        let dem = so_lan.clone();
        let app = Router::new().route(
            "/api/states",
            get(move || {
                dem.fetch_add(1, Ordering::SeqCst);
                async {
                    sleep(Duration::from_millis(400)).await;
                    Json(json!([
                        {"entity_id": "light.a", "state": "on", "attributes": {}},
                        {"entity_id": "light.b", "state": "off", "attributes": {}},
                    ]))
                }
            }),
        );
        let ha = may_gia(app).await;
        ha.da_ra_lenh("light.a").await;
        let cung_luc = (0..4).map(|_| ha.trang_thai(vec!["gia.light.a".into(), "gia.light.b".into()]));
        for ds in futures_util::future::join_all(cung_luc).await {
            assert_eq!(ds.expect("đọc chung")["gia.light.a"]["gia_tri"], "on");
        }
        assert_eq!(so_lan.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn quat_mat_ket_noi_khong_doi_loi_khai_toc_do() {
        let so_lan = Arc::new(AtomicUsize::new(0));
        let app = Router::new().route(
            "/api/states",
            get(move || {
                let lan = so_lan.fetch_add(1, Ordering::SeqCst);
                async move {
                    let mut a = json!({"supported_features": 1});
                    let tt = match lan {
                        1 | 2 => "unavailable",
                        _ => {
                            a["percentage_step"] = if lan == 4 { json!(25) } else { json!(33.3) };
                            "on"
                        }
                    };
                    Json(json!([{"entity_id": "fan.a", "state": tt, "attributes": a}]))
                }
            }),
        )
        // Nấc hợp lệ và quạt có khai tốc độ: lệnh chỉ còn bị từ chối vì mất kết nối.
        .route("/api/states/fan.a", get(|| async {
            Json(json!({"entity_id": "fan.a", "state": "unavailable", "attributes": {"supported_features": 1, "percentage_step": 33.3}}))
        }));
        let mut ha = may_gia(app).await;
        ha.nhom = vec!["fan".into()];
        let nha = Nha::default();
        let ds = ha.states(false).await.expect("đọc quạt");
        let khai = ha.mo_ta(&ds[0], &nha);
        assert_eq!(khai["tinh_nang"][2]["tham_so"]["properties"]["muc"]["enum"], json!([0, 33, 66, 100]));
        for lan in 1..=3 {
            ha.da_ra_lenh("fan.a").await;
            let ds = ha.states(false).await.expect("đọc lại quạt");
            assert_eq!(ha.mo_ta(&ds[0], &nha)["tinh_nang"], khai["tinh_nang"], "lượt {lan}");
            if lan < 3 {
                assert_eq!(ds[0]["state"], "unavailable");
                let ts = Map::from_iter([("muc".into(), json!(33))]);
                let loi = ha.chay("gia.fan.a", "dat_toc_do", &ts).await.expect_err("quạt mất kết nối");
                assert!(loi.contains("mất kết nối"), "{loi}");
            }
        }
        ha.da_ra_lenh("fan.a").await;
        let ds = ha.states(false).await.expect("quạt đổi nấc");
        let moi = ha.mo_ta(&ds[0], &nha);
        assert_eq!(moi["tinh_nang"][2]["tham_so"]["properties"]["muc"]["enum"], json!([0, 25, 50, 75, 100]));
    }

    #[tokio::test]
    async fn ban_rieng_chup_truoc_tra_sau_khong_de_len_danh_sach() {
        let da_chup = Arc::new(Notify::new());
        let cho_tra = Arc::new(Notify::new());
        let (bao, cho) = (da_chup.clone(), cho_tra.clone());
        let app = Router::new()
            .route(
                "/api/states/light.a",
                get(move || {
                    let (bao, cho) = (bao.clone(), cho.clone());
                    async move {
                        let s = json!({"entity_id": "light.a", "state": "off", "attributes": {}});
                        bao.notify_one();
                        cho.notified().await;
                        Json(s)
                    }
                }),
            )
            .route(
                "/api/states",
                get(|| async {
                    Json(json!([
                        {"entity_id": "light.a", "state": "on", "attributes": {}},
                        {"entity_id": "light.b", "state": "off", "attributes": {}},
                    ]))
                }),
            );
        let ha = Arc::new(may_gia(app).await);
        ha.da_ra_lenh("light.a").await;
        let mot = || vec!["gia.light.a".to_string()];
        let hai = || vec!["gia.light.a".to_string(), "gia.light.b".to_string()];
        let doc = ha.clone();
        let rieng = tokio::spawn(async move { doc.trang_thai(mot()).await });
        timeout(Duration::from_secs(1), da_chup.notified()).await.expect("đã chụp bản riêng");
        assert_eq!(ha.trang_thai(hai()).await.expect("đọc chung")["gia.light.a"]["gia_tri"], "on");
        cho_tra.notify_one();
        let ds = rieng.await.expect("lượt riêng").expect("đọc riêng");
        assert_eq!(ds["gia.light.a"]["gia_tri"], "on");
        assert_eq!(ha.trang_thai(mot()).await.expect("đọc lại riêng")["gia.light.a"]["gia_tri"], "on");
        assert_eq!(ha.trang_thai(hai()).await.expect("đọc lại chung")["gia.light.a"]["gia_tri"], "on");
    }

    #[tokio::test]
    async fn danh_sach_chup_truoc_tra_sau_khong_de_len_ban_rieng() {
        let da_chup = Arc::new(Notify::new());
        let cho_tra = Arc::new(Notify::new());
        let (bao, cho) = (da_chup.clone(), cho_tra.clone());
        let app = Router::new()
            .route(
                "/api/states",
                get(move || {
                    let (bao, cho) = (bao.clone(), cho.clone());
                    async move {
                        let ds = json!([{"entity_id": "light.a", "state": "off", "attributes": {}}]);
                        bao.notify_one();
                        cho.notified().await;
                        Json(ds)
                    }
                }),
            )
            .route(
                "/api/states/light.a",
                get(|| async { Json(json!({"entity_id": "light.a", "state": "on", "attributes": {}})) }),
            );
        let ha = Arc::new(may_gia(app).await);
        ha.da_ra_lenh("light.a").await;
        let doc = ha.clone();
        let chung = tokio::spawn(async move { doc.states(true).await });
        timeout(Duration::from_secs(1), da_chup.notified()).await.expect("đã chụp danh sách");
        let mot = || vec!["gia.light.a".to_string()];
        assert_eq!(ha.trang_thai(mot()).await.expect("đọc riêng")["gia.light.a"]["gia_tri"], "on");
        cho_tra.notify_one();
        assert_eq!(chung.await.expect("lượt chung").expect("danh sách")[0]["state"], "off");
        assert_eq!(ha.trang_thai(mot()).await.expect("đọc lại riêng")["gia.light.a"]["gia_tri"], "on");
        let hai = vec!["gia.light.a".to_string(), "gia.light.b".to_string()];
        assert_eq!(ha.trang_thai(hai).await.expect("đọc lại chung")["gia.light.a"]["gia_tri"], "on");
    }

    #[tokio::test]
    async fn hoi_rieng_cham_khong_chan_nha_va_khong_hoi_don_khi_loi() {
        let bat_dau = Arc::new(Notify::new());
        let cho_tra = Arc::new(Notify::new());
        let so_lan = Arc::new(AtomicUsize::new(0));
        let (bao, cho, dem) = (bat_dau.clone(), cho_tra.clone(), so_lan.clone());
        let app = Router::new()
            .route("/api/states", get(|| async { Json(json!([{"entity_id": "light.b", "state": "on", "attributes": {}}])) }))
            .route(
                "/api/states/light.a",
                get(move || {
                    let (bao, cho, dem) = (bao.clone(), cho.clone(), dem.clone());
                    async move {
                        if dem.fetch_add(1, Ordering::SeqCst) == 0 {
                            bao.notify_one();
                            cho.notified().await;
                        }
                        axum::http::StatusCode::GATEWAY_TIMEOUT
                    }
                }),
            );
        let ha = Arc::new(may_gia(app).await);
        ha.da_ra_lenh("light.a").await;
        let doc = ha.clone();
        let dau = tokio::spawn(async move { doc.vua_doi("light.a").await });
        timeout(Duration::from_secs(1), bat_dau.notified()).await.expect("đã hỏi riêng");
        timeout(Duration::from_millis(500), async {
            ha.da_ra_lenh("light.b").await;
            let ds = ha.states(true).await.expect("đọc danh sách");
            assert_eq!(ds[0]["state"], "on");
        })
        .await
        .expect("không chờ lượt hỏi thiết bị khác");
        cho_tra.notify_one();
        assert!(dau.await.expect("lượt đầu").is_none());
        let cung_luc = (0..10).map(|_| ha.vua_doi("light.a"));
        assert!(futures_util::future::join_all(cung_luc).await.iter().all(Option::is_none));
        assert_eq!(so_lan.load(Ordering::SeqCst), 1, "dùng chung cả lượt hỏi hỏng");
        sleep(Duration::from_millis(400)).await;
        assert!(ha.vua_doi("light.a").await.is_none());
        assert_eq!(so_lan.load(Ordering::SeqCst), 2, "hết đệm thì hỏi lại");
    }
}
