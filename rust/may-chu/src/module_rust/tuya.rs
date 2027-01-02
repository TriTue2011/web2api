//! tuya — thiết bị Tuya qua đám mây và thẳng trong mạng nhà (bản Rust của `modules/tuya`).
//!
//! Luật an toàn theo CẤU TRÚC (mã ngành của Tuya), không theo tên thiết bị:
//! - điều khiển mặc định tắt (`cho_phep_dieu_khien`), và chỉ có ở ngành thuộc nhóm điều khiển được trong [`NGANH`];
//! - khoá cửa, két, bếp, bình nóng lạnh, ngành lạ: không bao giờ có hành động;
//! - ngành do đám mây báo thắng ngành tự khai cho đường mạng nhà. Đã nối đám mây mà chưa hỏi được lần nào thì coi là chưa rõ.
//!
//! Khác bản Python, có chủ ý:
//! - giá trị có hệ số (`scale`) được đổi ra số thật: 253 với hệ số 1 là 25,3 °C, cả lúc đọc lẫn lúc đặt;
//! - thiết bị có cả hai đường thì lệnh đi trong mạng nhà trước, không nối được mới qua đám mây;
//! - mất Internet mà trước đó đã biết ngành từ đám mây thì đường mạng nhà vẫn điều khiển được;
//! - hỏi nhiều thiết bị cùng lúc và giữ đệm, vì lõi có đường chỉ chờ 3 giây và Tuya tính tiền theo lượt gọi;
//! - điều khiển đang tắt thì không khai hành động, thay vì khai rồi từ chối lúc bấm.

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use futures_util::stream;
use reqwest::Method;
use serde_json::{Map, Value, json};

use super::tuya_lan::{self, CONG_MAC_DINH, DiaChiLan, LoiLan};
use super::tuya_may::{TuyaMay, ma_hop_le};
use super::{BoiCanh, BoxFuture, ModuleRust, doc_mang, sach, dia_chi_ip_nha};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const TRANG_TOI_DA: usize = 25;
const SONG_SONG: usize = 8;
const DEM_DANH_SACH: Duration = Duration::from_secs(60);
const DEM_TRANG_THAI: Duration = Duration::from_secs(10);
/// Hạn chung cho cả lượt đọc trạng thái, ngắn hơn hạn 3 giây của lõi.
const HAN_DOC_TRANG_THAI: Duration = Duration::from_millis(2700);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Nhom {
    Doc,
    /// Đèn, quạt, điều hoà: dùng ngay, không đợi quản trị xác nhận.
    Ngay,
    Ghi,
    Cam,
}

impl Nhom {
    fn ghi_duoc(self) -> bool {
        matches!(self, Self::Ngay | Self::Ghi)
    }
}

/// Mã ngành Tuya → tên và nhóm. Bảng đóng do Tuya đặt mã; ngành không có ở đây thì không điều khiển được.
const NGANH: &[(&str, &str, Nhom)] = &[
    ("videolock", "Khoá cửa video", Nhom::Cam),
    ("jtmspro", "Khoá cửa", Nhom::Cam),
    ("ms", "Khoá cửa", Nhom::Cam),
    ("mk", "Ổ khoá", Nhom::Cam),
    ("bxx", "Két an toàn", Nhom::Cam),
    ("rs", "Bình nóng lạnh", Nhom::Cam),
    ("dcl", "Bếp từ", Nhom::Cam),
    ("kx", "Lò nướng", Nhom::Cam),
    ("kg", "Công tắc", Nhom::Ghi),
    ("cz", "Ổ cắm", Nhom::Ghi),
    ("pc", "Ổ cắm dài", Nhom::Ghi),
    ("dj", "Đèn", Nhom::Ngay),
    ("dd", "Dây đèn", Nhom::Ngay),
    ("fwd", "Đèn không khí", Nhom::Ngay),
    ("xdd", "Đèn trần", Nhom::Ngay),
    ("dc", "Dây đèn", Nhom::Ngay),
    ("wk", "Điều nhiệt", Nhom::Ghi),
    ("ktkzq", "Điều hoà", Nhom::Ngay),
    ("ks", "Quạt", Nhom::Ngay),
    ("fs", "Quạt", Nhom::Ngay),
    ("cl", "Rèm cửa", Nhom::Ghi),
    ("clkg", "Công tắc rèm", Nhom::Ghi),
    ("wsdcg", "Cảm biến nhiệt ẩm", Nhom::Doc),
    ("ldcg", "Cảm biến ánh sáng", Nhom::Doc),
    ("pir", "Cảm biến chuyển động", Nhom::Doc),
    ("mcs", "Cảm biến cửa", Nhom::Doc),
    ("sj", "Cảm biến nước", Nhom::Doc),
    ("ywbj", "Báo khói", Nhom::Doc),
    ("rqbj", "Báo gas", Nhom::Doc),
    ("sp", "Camera", Nhom::Doc),
    ("ipc", "Camera", Nhom::Doc),
    ("qt", "Cảm biến khác", Nhom::Doc),
    ("wg2", "Cổng kết nối", Nhom::Doc),
];

fn tra_nganh(ma: &str) -> (&'static str, Nhom) {
    NGANH.iter().find(|(m, ..)| *m == ma).map_or(("Thiết bị Tuya", Nhom::Cam), |(_, ten, nhom)| (ten, *nhom))
}

/// Một điểm dữ liệu của thiết bị theo đặc tả Tuya.
#[derive(Clone, Default)]
struct Diem {
    ma: String,
    kieu: String,
    /// Số điểm trong giao thức mạng nhà; không phải thiết bị nào cũng được khai.
    dp: Option<String>,
    he_so: i32,
    don_vi: Option<String>,
    bien: Option<(f64, f64)>,
    lua_chon: Vec<Value>,
}

impl Diem {
    fn doc(v: &Value) -> Option<Self> {
        let ma = v["code"].as_str().filter(|m| ma_hop_le(m))?.to_string();
        let gt: Value = v["values"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
        let he_so = gt["scale"].as_i64().filter(|n| (0..=6).contains(n)).unwrap_or(0) as i32;
        let so = |k: &str| gt[k].as_f64().map(|n| n / 10_f64.powi(he_so));
        Some(Self {
            ma,
            kieu: v["type"].as_str().unwrap_or("").to_string(),
            dp: v["dp_id"].as_u64().map(|n| n.to_string()),
            he_so,
            don_vi: gt["unit"].as_str().map(|u| sach(u, 20)).filter(|u| !u.is_empty()),
            bien: so("min").zip(so("max")),
            lua_chon: gt["range"].as_array().cloned().unwrap_or_default(),
        })
    }

    /// Giá trị thô của Tuya → giá trị cho người đọc.
    fn hien(&self, tho: &Value) -> Value {
        match tho {
            Value::Bool(b) => json!(if *b { "on" } else { "off" }),
            Value::Number(n) if self.he_so > 0 => n.as_f64().map_or(Value::Null, |n| json!(n / 10_f64.powi(self.he_so))),
            Value::String(s) => json!(sach(s, 255)),
            Value::Object(_) | Value::Array(_) => Value::Null,
            v => v.clone(),
        }
    }

    /// Tên cho người đọc. Tuya chỉ cho mã điểm bằng tiếng Anh nên chỉ thay được dấu gạch.
    fn ten(&self) -> String {
        self.ma.replace('_', " ")
    }

    /// Hành động khai cho lõi: (mã, mô tả, lược đồ tham số, giá trị cố định).
    fn hanh_dong(&self) -> Vec<(String, String, Option<Value>, Option<bool>)> {
        let luoc_do = |mut t: Value| {
            t["description"] = json!("Giá trị");
            Some(json!({"type": "object", "required": ["gia_tri"], "additionalProperties": false, "properties": {"gia_tri": t}}))
        };
        let dat = |t: Value| {
            let don_vi = self.don_vi.as_ref().map(|d| format!(" ({d})")).unwrap_or_default();
            vec![(format!("dat_{}", self.ma), format!("Đặt {}{don_vi}", self.ten()), luoc_do(t), None)]
        };
        match self.kieu.as_str() {
            "Boolean" => [("bat", "Bật", true), ("tat", "Tắt", false)]
                .map(|(t, ten, gt)| (format!("{t}_{}", self.ma), format!("{ten} {}", self.ten()), None, Some(gt)))
                .to_vec(),
            // Không biết biên hay lựa chọn thì không cho đặt: gửi số bừa vào thiết bị thật là rủi ro.
            "Integer" | "Float" => self.bien.map_or_else(Vec::new, |(duoi, tren)| {
                let nguyen = self.kieu == "Integer" && self.he_so == 0;
                dat(if nguyen {
                    json!({"type": "integer", "minimum": duoi as i64, "maximum": tren as i64})
                } else {
                    json!({"type": "number", "minimum": duoi, "maximum": tren})
                })
            }),
            "Enum" if !self.lua_chon.is_empty() => dat(json!({"type": "string", "enum": self.lua_chon})),
            _ => Vec::new(),
        }
    }

    /// Kiểm lại ở đây vì đặc tả có thể đổi giữa lúc xin và lúc được duyệt. Trả giá trị thô để gửi thiết bị.
    fn gia_tri_gui(&self, v: &Value) -> Result<Value, String> {
        if self.kieu == "Enum" {
            return if self.lua_chon.contains(v) { Ok(v.clone()) } else { Err("Giá trị không nằm trong các lựa chọn của thiết bị.".into()) };
        }
        let n = v.as_f64().ok_or("«gia_tri» phải là số.")?;
        let (duoi, tren) = self.bien.ok_or("Thiết bị không cho biết khoảng giá trị.")?;
        if !(duoi..=tren).contains(&n) {
            return Err(format!("«gia_tri» phải từ {duoi} đến {tren}."));
        }
        let tho = n * 10_f64.powi(self.he_so);
        if self.kieu == "Float" {
            return Ok(json!(tho));
        }
        if (tho - tho.round()).abs() > 1e-6 {
            return Err(format!("«gia_tri» chỉ nhận tối đa {} chữ số lẻ.", self.he_so));
        }
        Ok(json!(tho.round() as i64))
    }
}

#[derive(Default)]
struct DacTa {
    ghi: Vec<Diem>,
    /// Điểm đầu tiên là giá trị chính của thiết bị.
    doc: Vec<Diem>,
}

#[derive(Clone)]
struct ThietBiMay {
    ma: String,
    ten: String,
    nganh: String,
    truc_tuyen: bool,
}

struct ThietBiLan {
    dia_chi: DiaChiLan,
    ten: String,
    nganh: String,
    khoa: String,
    diem: Option<Vec<Diem>>,
}

/// Bảng đệm nhỏ có hạn. Không giữ khoá qua điểm chờ mạng.
struct Dem<K, V>(Mutex<(HashMap<K, (Instant, V)>, HashMap<K, u64>)>);

impl<K: Eq + Hash, V: Clone> Dem<K, V> {
    fn moi() -> Self {
        Self(Mutex::new((HashMap::new(), HashMap::new())))
    }

    fn lay(&self, k: &K, han: Duration) -> Option<V> {
        let b = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        b.0.get(k).filter(|(luc, _)| luc.elapsed() < han).map(|(_, v)| v.clone())
    }

    fn dat(&self, k: K, v: V) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).0.insert(k, (Instant::now(), v));
    }

    fn bo(&self, k: &K)
    where
        K: Clone,
    {
        let mut b = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        b.0.remove(k);
        *b.1.entry(k.clone()).or_default() += 1;
    }

    fn the_he(&self, k: &K) -> u64 {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).1.get(k).copied().unwrap_or(0)
    }

    fn dat_neu_the_he(&self, k: K, v: V, the_he: u64)
    where
        K: Clone,
    {
        let mut b = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if b.1.get(&k).copied().unwrap_or(0) == the_he {
            b.0.insert(k, (Instant::now(), v));
        }
    }
}

struct Tuya {
    id: String,
    tien_to: String,
    may: Option<Arc<TuyaMay>>,
    lan: BTreeMap<String, ThietBiLan>,
    dieu_khien: bool,
    danh_sach: Arc<Dem<(), Arc<Vec<ThietBiMay>>>>,
    /// Lượt hỏi danh sách đang chạy: nhiều người xem cùng lúc cũng chỉ một lượt.
    luot_danh_sach: Arc<tokio::sync::Mutex<()>>,
    dac_ta: Dem<String, Arc<DacTa>>,
    trang_thai: Dem<String, Value>,
    khoa_lan: Dem<String, String>,
    /// DP 1 của thiết bị chỉ nối mạng nhà có phải kiểu đúng/sai không, nhớ riêng
    /// vì đệm trạng thái bị xoá sau lệnh và bị ghi đè khi lần đọc hỏng.
    dp1_dung_sai: Dem<String, bool>,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let may = TuyaMay::tu_cau_hinh(bc)?;
    // Local key có thể chứa dấu phẩy: chỉ tách theo dòng.
    let khoa: Vec<String> = match bc.cau_hinh.get("local_key_lan") {
        Some(Value::String(s)) => s.lines().map(|d| d.trim().to_string()).filter(|d| !d.is_empty()).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).collect(),
        _ => Vec::new(),
    };
    let muc = doc_mang(bc.cau_hinh.get("thiet_bi_lan"), "thiet_bi_lan")?;
    if !khoa.is_empty() && khoa.len() != muc.len() {
        return Err(format!(
            "Có {} local key cho {} thiết bị trong mạng nhà; phải đủ và cùng thứ tự, hoặc bỏ trống hết để tự lấy qua đám mây.",
            khoa.len(),
            muc.len()
        ));
    }
    let mut lan = BTreeMap::new();
    for (i, m) in muc.iter().enumerate() {
        let ma = m["id"].as_str().map_or("", str::trim);
        if !ma_hop_le(ma) {
            return Err(format!("Thiết bị thứ {} trong «thiet_bi_lan» thiếu «id» hợp lệ.", i + 1));
        }
        let ip: IpAddr = m["ip"].as_str().and_then(|s| s.trim().parse().ok()).ok_or_else(|| format!("Thiết bị {ma}: «ip» phải là số IP."))?;
        if dia_chi_ip_nha(&ip.to_string(), CONG_MAC_DINH, bc.cho_phep_loopback).is_err() {
            return Err(format!("Thiết bị {ma}: «ip» phải là địa chỉ trong mạng nhà."));
        }
        let cong = match &m["cong"] {
            Value::Null => Some(CONG_MAC_DINH),
            v => v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()).and_then(|n| u16::try_from(n).ok()).filter(|n| *n > 0),
        };
        let ban = m["version"].as_str().or(m["phien_ban"].as_str()).unwrap_or("3.3").trim();
        if !matches!(ban, "3.1" | "3.3") {
            return Err(format!("Thiết bị {ma}: chưa hỗ trợ giao thức bản {}; dùng đường đám mây.", sach(ban, 10)));
        }
        // Khai theo dạng đặc tả Tuya: code, dp_id, type và values nếu có.
        let diem = match m.get("diem") {
            None => None,
            Some(v) => {
                let ds = v.as_array().ok_or_else(|| format!("Thiết bị {ma}: «diem» phải là mảng."))?;
                let mut ra = Vec::new();
                for v in ds {
                    let d = Diem::doc(v).filter(|d| d.dp.is_some() && !d.kieu.is_empty())
                        .ok_or_else(|| format!("Thiết bị {ma}: mỗi điểm phải có «code», «dp_id» và «type» hợp lệ."))?;
                    ra.push(d);
                }
                Some(ra)
            }
        };
        let tb = ThietBiLan {
            diem,
            dia_chi: DiaChiLan {
                ma: ma.into(),
                ip,
                cong: cong.ok_or_else(|| format!("Thiết bị {ma}: «cong» phải từ 1 đến 65535."))?,
                ban_33: ban == "3.3",
            },
            ten: m["ten"].as_str().map(|t| sach(t, 100)).filter(|t| !t.is_empty()).unwrap_or_else(|| ma.into()),
            nganh: m["nganh"].as_str().unwrap_or("").trim().into(),
            khoa: khoa.get(i).cloned().unwrap_or_default(),
        };
        if lan.insert(ma.to_string(), tb).is_some() {
            return Err(format!("Thiết bị {ma} bị khai hai lần."));
        }
    }
    if may.is_none() {
        if lan.is_empty() {
            return Err("Cần Access ID và Access Secret (đám mây), hoặc ít nhất một thiết bị trong mạng nhà.".into());
        }
        if khoa.is_empty() {
            return Err("Không nối đám mây thì phải nhập local key cho từng thiết bị trong mạng nhà.".into());
        }
    }
    Ok(Arc::new(Tuya {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        may: may.map(Arc::new),
        lan,
        dieu_khien: bc.chu("cho_phep_dieu_khien").eq_ignore_ascii_case("bat"),
        danh_sach: Arc::new(Dem::moi()),
        luot_danh_sach: Arc::default(),
        dac_ta: Dem::moi(),
        trang_thai: Dem::moi(),
        khoa_lan: Dem::moi(),
        dp1_dung_sai: Dem::moi(),
    }))
}

/// Một thiết bị sau khi gộp hai đường.
struct ThietBi<'a> {
    ma: &'a str,
    ten: &'a str,
    nganh: &'a str,
    may: Option<&'a ThietBiMay>,
    lan: Option<&'a ThietBiLan>,
    dac_ta: Option<Arc<DacTa>>,
}

impl Tuya {
    async fn hoi_danh_sach(may: &TuyaMay) -> Result<Vec<ThietBiMay>, String> {
        let mut ra = Vec::new();
        let mut moc = String::new();
        for _ in 0..TRANG_TOI_DA {
            let dau = if moc.is_empty() { String::new() } else { format!("last_row_key={moc}&") };
            let v = may.goi(Method::GET, &format!("/v2.0/cloud/thing/device?{dau}page_size=20"), None).await?;
            for t in v["list"].as_array().into_iter().flatten() {
                let Some(ma) = t["id"].as_str().filter(|m| ma_hop_le(m)) else { continue };
                ra.push(ThietBiMay {
                    ma: ma.into(),
                    ten: t["name"].as_str().map(|n| sach(n, 100)).filter(|n| !n.is_empty()).unwrap_or_else(|| ma.into()),
                    nganh: t["category"].as_str().unwrap_or("").into(),
                    truc_tuyen: t["is_online"] == json!(true),
                });
            }
            moc = v["last_row_key"].as_str().unwrap_or("").to_string();
            if moc.is_empty() {
                break;
            }
        }
        if !moc.is_empty() {
            // Chạm trần trang vẫn dùng phần đã tải được, chỉ cảnh báo danh sách chưa đủ.
            tracing::warn!("tuya: danh sách thiết bị bị cắt ở {} thiết bị (chạm trần trang)", ra.len());
        }
        Ok(ra)
    }

    /// Đường mạng nhà dùng ngay danh sách đã xác nhận; đường đám mây chờ làm mới.
    async fn ds_may(&self, dung_lan: bool) -> Result<Arc<Vec<ThietBiMay>>, String> {
        let Some(may) = &self.may else { return Ok(Arc::default()) };
        if let Some(d) = self.danh_sach.lay(&(), DEM_DANH_SACH) {
            return Ok(d);
        }
        if dung_lan && let Some(cu) = self.danh_sach.lay(&(), Duration::MAX) {
            // Không để đám mây giữ lượt đọc hay điều khiển trong nhà.
            if let Ok(luot) = self.luot_danh_sach.clone().try_lock_owned() {
                let may = may.clone();
                let dem = self.danh_sach.clone();
                tokio::spawn(async move {
                    let _luot = luot;
                    if dem.lay(&(), DEM_DANH_SACH).is_none() {
                        match Self::hoi_danh_sach(&may).await {
                            Ok(ds) => dem.dat((), Arc::new(ds)),
                            Err(_) => tracing::warn!("tuya: không làm mới được danh sách thiết bị"),
                        }
                    }
                });
            }
            return Ok(cu);
        }
        self.ds_may_moi().await
    }

    /// Chờ danh sách mới thay vì dùng danh sách cũ, cho thiết bị chỉ có đường đám mây.
    async fn ds_may_moi(&self) -> Result<Arc<Vec<ThietBiMay>>, String> {
        let Some(may) = &self.may else { return Ok(Arc::default()) };
        let _luot = self.luot_danh_sach.lock().await;
        if let Some(d) = self.danh_sach.lay(&(), DEM_DANH_SACH) {
            return Ok(d);
        }
        match Self::hoi_danh_sach(may).await {
            Ok(d) => {
                let d = Arc::new(d);
                self.danh_sach.dat((), d.clone());
                Ok(d)
            }
            Err(e) => {
                tracing::warn!(loi = %e, "tuya: không lấy được danh sách thiết bị");
                self.danh_sach.lay(&(), Duration::MAX).ok_or(e)
            }
        }
    }

    /// Đặc tả không đổi trong đời thiết bị. Hỏi hỏng thì KHÔNG đệm, kẻo thiết bị mất hành động tới lúc khởi động lại.
    async fn lay_dac_ta(&self, ma: &str) -> Option<Arc<DacTa>> {
        let khoa = ma.to_string();
        if let Some(d) = self.dac_ta.lay(&khoa, Duration::MAX) {
            return Some(d);
        }
        let may = self.may.as_ref()?;
        let v = may.goi(Method::GET, &format!("/v1.0/devices/{ma}/specifications"), None).await.ok()?;
        let doc = |k: &str| v[k].as_array().into_iter().flatten().filter_map(Diem::doc).collect::<Vec<_>>();
        let (mut ghi, doc) = (doc("functions"), doc("status"));
        for g in &mut ghi {
            if g.dp.is_none() {
                g.dp = doc.iter().find(|d| d.ma == g.ma).and_then(|d| d.dp.clone());
            }
        }
        let d = Arc::new(DacTa { ghi, doc });
        self.dac_ta.dat(khoa, d.clone());
        Some(d)
    }

    async fn gop<'a>(&'a self, ds: &'a Result<Arc<Vec<ThietBiMay>>, String>, ma: &'a str) -> Option<ThietBi<'a>> {
        let lan = self.lan.get(ma);
        let may = ds.as_ref().ok().and_then(|d| d.iter().find(|t| t.ma == ma));
        let (ten, nganh) = match (may, lan) {
            (Some(m), _) => (m.ten.as_str(), m.nganh.as_str()),
            // Chưa hỏi được đám mây lần nào: ngành tự khai chưa được xác nhận nên coi là chưa rõ.
            (None, Some(l)) => (l.ten.as_str(), if ds.is_ok() { l.nganh.as_str() } else { "" }),
            (None, None) => return None,
        };
        let dac_ta = if may.is_some() {
            self.lay_dac_ta(ma).await
        } else {
            lan.and_then(|l| l.diem.as_ref()).map(|ds| Arc::new(DacTa { ghi: ds.clone(), doc: ds.clone() }))
        };
        Some(ThietBi { ma, ten, nganh, may, lan, dac_ta })
    }

    /// Mọi điểm được phép ghi. Một cửa duy nhất quyết việc này, dùng cả lúc khai lẫn lúc thực hiện.
    fn diem_ghi(&self, tb: &ThietBi<'_>) -> Vec<Diem> {
        if !self.dieu_khien || !tra_nganh(tb.nganh).1.ghi_duoc() {
            return Vec::new();
        }
        if let Some(d) = &tb.dac_ta {
            return d.ghi.clone();
        }
        // Chỉ nối mạng nhà và cấu hình cũ không khai «diem»: lần đọc gần nhất thấy
        // DP 1 là đúng/sai thì cho bật, tắt qua DP 1 như trước. Kiểu DP 1 nhớ riêng
        // nên nút không mất khi đệm trạng thái bị xoá sau lệnh hay lần đọc hỏng.
        if tb.may.is_none()
            && tb.lan.is_some()
            && self.dp1_dung_sai.lay(&tb.ma.to_string(), Duration::MAX) == Some(true)
        {
            return vec![Diem { ma: "cong_tac".into(), kieu: "Boolean".into(), dp: Some("1".into()), ..Diem::default() }];
        }
        Vec::new()
    }

    async fn khoa_cua(&self, l: &ThietBiLan) -> Option<String> {
        if !l.khoa.is_empty() {
            return Some(l.khoa.clone());
        }
        let ma = &l.dia_chi.ma;
        if let Some(k) = self.khoa_lan.lay(ma, Duration::MAX) {
            return Some(k);
        }
        let v = self.may.as_ref()?.goi(Method::GET, &format!("/v1.0/devices/{ma}"), None).await.ok()?;
        let k = v["local_key"].as_str().filter(|k| !k.is_empty())?.to_string();
        self.khoa_lan.dat(ma.clone(), k.clone());
        Some(k)
    }

    async fn doc_lan(&self, tb: &ThietBi<'_>, l: &ThietBiLan) -> Result<Value, String> {
        let khoa = self.khoa_cua(l).await.ok_or("chưa có local key")?;
        let dps = tuya_lan::hoi(&l.dia_chi, &khoa).await.map_err(|e| {
            if e == LoiLan::SaiKhoa {
                self.khoa_lan.bo(&l.dia_chi.ma);
            }
            e.cau().to_string()
        })?;
        let chinh = chon_diem_lan(tb.may.is_some(), tb.dac_ta.as_deref(), |dp| dps.contains_key(dp))?;
        if let Some(d) = chinh
            && let Some(dp) = &d.dp
        {
            return Ok(tot(d, dps.get(dp).ok_or("chưa rõ điểm trạng thái chính")?));
        }
        let tho = dps.get("1").ok_or("chưa rõ điểm trạng thái chính")?;
        if tb.dac_ta.is_none() {
            self.dp1_dung_sai.dat(tb.ma.to_string(), tho.is_boolean());
        }
        if tb.may.is_some() && tb.dac_ta.is_none() && tho.is_number() {
            return Err("chưa lấy được đặc tả, chưa rõ hệ số số đo".into());
        }
        Ok(tot(&Diem::default(), tho))
    }

    async fn doc_may(&self, tb: &ThietBi<'_>) -> Result<Value, String> {
        let (Some(may), Some(m)) = (&self.may, tb.may) else { return Err("không có trên đám mây".into()) };
        if !m.truc_tuyen {
            return Err("thiết bị đang ngoại tuyến".into());
        }
        let dac_ta = tb.dac_ta.as_ref().ok_or("chưa lấy được đặc tả, chưa rõ hệ số số đo")?;
        let v = may.goi(Method::GET, &format!("/v2.0/cloud/thing/{}/shadow/properties", tb.ma), None).await?;
        let ds = v["properties"].as_array().filter(|ds| !ds.is_empty()).ok_or("thiết bị không trả thuộc tính")?;
        let diem_dau = dac_ta.doc.first().ok_or("chưa rõ điểm trạng thái chính")?;
        let diem_mac_dinh = Diem::default();
        // Đặc tả có thể khai điểm khác thuộc tính thiết bị thật trả về (khoá cửa trả
        // lock_motor_state trong khi đặc tả ghi switch_led): còn điểm đặc tả nào khớp
        // thuộc tính thì dùng điểm đó; chỉ một thuộc tính không phải số thì đó là trạng thái chính.
        let (diem, p) = if let Some(p) = ds.iter().find(|p| p["code"] == diem_dau.ma) {
            (diem_dau, p)
        } else if let Some(d) = dac_ta.doc.iter().find(|d| ds.iter().any(|p| p["code"] == d.ma)) {
            (d, ds.iter().find(|p| p["code"] == d.ma).ok_or("chưa rõ điểm trạng thái chính")?)
        } else if ds.len() == 1 && !ds[0]["value"].is_number() {
            (&diem_mac_dinh, &ds[0])
        } else {
            return Err("chưa rõ điểm trạng thái chính".into());
        };
        Ok(tot(diem, &p["value"]))
    }

    async fn doc_trang_thai(&self, tb: &ThietBi<'_>) -> Value {
        let khoa = tb.ma.to_string();
        if let Some(v) = self.trang_thai.lay(&khoa, DEM_TRANG_THAI) {
            return v;
        }
        let the_he = self.trang_thai.the_he(&khoa);
        let lan = match tb.lan {
            Some(l) => self.doc_lan(tb, l).await,
            None => Err(String::new()),
        };
        let mut truc_tuyen = tb.may.is_some_and(|m| m.truc_tuyen);
        let kq = match lan {
            Err(_) if tb.may.is_some() => {
                // Danh sách có thể vừa được làm mới trong lúc đọc mạng nhà.
                let mut ds = self.danh_sach.lay(&(), DEM_DANH_SACH);
                if !truc_tuyen && ds.is_none() {
                    let _luot = self.luot_danh_sach.lock().await;
                    ds = self.danh_sach.lay(&(), DEM_DANH_SACH);
                }
                match ds {
                    Some(ds) => {
                        let may = ds.iter().find(|m| m.ma == tb.ma);
                        truc_tuyen = may.is_some_and(|m| m.truc_tuyen);
                        let tb_moi = ThietBi { may, dac_ta: tb.dac_ta.clone(), ..*tb };
                        self.doc_may(&tb_moi).await
                    }
                    None => self.doc_may(tb).await,
                }
            }
            kq => kq,
        };
        // Cờ ngoại tuyến có thể thuộc danh sách cũ khi làm mới chưa xong hoặc bị lỗi.
        let dem = tb.may.is_none() || (tb.dac_ta.is_some() && (kq.is_ok() || truc_tuyen));
        let v = kq.unwrap_or_else(|e| json!({"gia_tri": null, "don_vi": null, "luc": null, "hop_le": false, "mat_ket_noi": true, "loi": format!("Không đọc được: {e}.")}));
        if dem {
            self.trang_thai.dat_neu_the_he(khoa, v.clone(), the_he);
        }
        v
    }

    fn ma<'a>(&self, id: &'a str) -> Option<&'a str> {
        id.strip_prefix(&self.tien_to)?.strip_prefix('.')
    }

    async fn chay(&self, id: &str, hanh_dong: &str, ts: &Map<String, Value>) -> Result<(), String> {
        let khong_co = || "Không thấy thiết bị này trong Tuya.".to_string();
        let ma = self.ma(id).ok_or_else(khong_co)?;
        let ds = self.ds_may(self.lan.contains_key(ma)).await;
        let tb = self.gop(&ds, ma).await.ok_or_else(khong_co)?;
        let diem = self.diem_ghi(&tb);
        let (d, co_dinh) = diem
            .iter()
            .find_map(|d| d.hanh_dong().into_iter().find(|h| h.0 == hanh_dong).map(|h| (d, h.3)))
            .ok_or("Thiết bị này không được phép hoặc không hỗ trợ hành động đó.")?;
        let gia_tri = match co_dinh {
            Some(b) => json!(b),
            None => d.gia_tri_gui(ts.get("gia_tri").unwrap_or(&Value::Null))?,
        };
        let kq = self.gui_lenh(&tb, d, &gia_tri).await;
        // Kể cả khi hỏng: không rõ thiết bị đã nhận chưa, lượt xem kế tiếp phải hỏi lại.
        self.trang_thai.bo(&tb.ma.to_string());
        kq
    }

    async fn gui_lenh(&self, tb: &ThietBi<'_>, d: &Diem, gia_tri: &Value) -> Result<(), String> {
        if let (Some(l), Some(dp)) = (tb.lan, &d.dp)
            && let Some(khoa) = self.khoa_cua(l).await
        {
            match tuya_lan::dat(&l.dia_chi, &khoa, dp, gia_tri).await {
                Ok(()) => return Ok(()),
                // Hai lỗi này chắc chắn thiết bị chưa làm gì, nên đi đường đám mây là an toàn.
                Err(LoiLan::KhongNoiDuoc | LoiLan::SaiKhoa) if tb.may.is_some() => {}
                Err(e) => return Err(format!("Không điều khiển được: {}.", e.cau())),
            }
        }
        let (Some(may), Some(_)) = (&self.may, tb.may) else {
            return Err("Không điều khiển được: chưa có local key cho thiết bị này.".into());
        };
        // Đã chuyển sang đám mây thì chờ lượt làm mới và tìm lại thiết bị.
        let ds = self.ds_may(false).await?;
        let m = ds.iter().find(|m| m.ma == tb.ma).ok_or("Không thấy thiết bị này trong Tuya.")?;
        if !tra_nganh(&m.nganh).1.ghi_duoc() {
            return Err("Thiết bị này không được phép hoặc không hỗ trợ hành động đó.".into());
        }
        if !m.truc_tuyen {
            return Err("Thiết bị đang ngoại tuyến.".into());
        }
        let than = json!({"commands": [{"code": d.ma, "value": gia_tri}]});
        let v = may.goi(Method::POST, &format!("/v1.0/iot-03/devices/{}/commands", tb.ma), Some(&than)).await?;
        if v == json!(false) { Err("Tuya không xác nhận lệnh.".into()) } else { Ok(()) }
    }

    async fn doc_nhom(&self, ids: &[String], dung_lan: bool, ra: &mut BTreeMap<String, Value>) {
        if ids.is_empty() {
            return;
        }
        let ds = &self.ds_may(dung_lan).await;
        let mut viec: Vec<BoxFuture<'_, Option<(String, Value)>>> = Vec::new();
        for id in ids {
            viec.push(Box::pin(async move {
                let tb = self.gop(ds, self.ma(id)?).await?;
                Some((id.clone(), self.doc_trang_thai(&tb).await))
            }));
        }
        let mut cac = stream::iter(viec).buffer_unordered(SONG_SONG);
        while let Some(kq) = cac.next().await {
            if let Some((id, v)) = kq {
                ra.insert(id, v);
            }
        }
    }

    /// Mã mọi thiết bị, mỗi thiết bị một lần dù có ở cả hai đường.
    fn moi_ma<'a>(&'a self, ds: &'a Result<Arc<Vec<ThietBiMay>>, String>) -> Vec<&'a str> {
        let may: Vec<&str> = ds.iter().flat_map(|d| d.iter()).map(|t| t.ma.as_str()).collect();
        let chi_lan = self.lan.keys().map(String::as_str).filter(|m| !may.contains(m));
        may.iter().copied().chain(chi_lan).collect()
    }
}

/// Điểm đầu tiên của đặc tả mà thiết bị thật sự trả về, để dùng đúng hệ số của điểm ấy.
fn diem_doc_co<'a>(d: &'a DacTa, co: impl Fn(&str) -> bool) -> Option<&'a Diem> {
    d.doc.iter().find(|p| p.dp.as_deref().is_some_and(|dp| co(dp)))
}

/// Chọn điểm trạng thái chính khi đọc mạng nhà, phân biệt nguồn đặc tả mà `gop` đã bảo đảm:
/// có đám mây thì đặc tả là của đám mây, chọn điểm đầu tiên thiết bị thật trả về; không có
/// đám mây mà vẫn có đặc tả thì đó là `diem` khai tay, thứ tự là ý định của người khai nên
/// chỉ xét điểm đầu, thiếu điểm ấy thì báo chưa rõ chứ không nâng điểm phụ hay DP 1 lên.
/// Không có đặc tả thì trả `None` để đường DP 1 cũ xử lý tiếp.
fn chon_diem_lan<'a>(co_dam_may: bool, dac_ta: Option<&'a DacTa>, co: impl Fn(&str) -> bool) -> Result<Option<&'a Diem>, String> {
    let Some(d) = dac_ta else { return Ok(None) };
    if co_dam_may {
        return Ok(diem_doc_co(d, co));
    }
    d.doc
        .first()
        .filter(|p| p.dp.as_deref().is_some_and(|dp| co(dp)))
        .map(Some)
        .ok_or_else(|| "chưa rõ điểm trạng thái chính".to_string())
}

fn tot(d: &Diem, tho: &Value) -> Value {
    json!({"gia_tri": d.hien(tho), "don_vi": d.don_vi, "luc": ghi_iso_utc_secs(unix_now_secs()), "hop_le": true})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tuya_lan(nganh: &str) -> Tuya {
        let mut lan = BTreeMap::new();
        lan.insert("tb1".to_string(), ThietBiLan {
            dia_chi: DiaChiLan { ma: "tb1".into(), ip: "10.0.0.2".parse().unwrap(), cong: 6668, ban_33: true },
            ten: "Đèn giả".into(),
            nganh: nganh.into(),
            khoa: "khoa-gia".into(),
            diem: None,
        });
        Tuya {
            id: "tuya".into(),
            tien_to: "tuya".into(),
            may: None,
            lan,
            dieu_khien: true,
            danh_sach: Arc::new(Dem::moi()),
            luot_danh_sach: Arc::default(),
            dac_ta: Dem::moi(),
            trang_thai: Dem::moi(),
            khoa_lan: Dem::moi(),
            dp1_dung_sai: Dem::moi(),
        }
    }

    #[test]
    fn lan_khong_dac_ta_dp1_dung_sai_thi_co_nut_bat_tat() {
        let t = tuya_lan("dj");
        t.dp1_dung_sai.dat("tb1".into(), true);
        let tb = ThietBi { ma: "tb1", ten: "Đèn giả", nganh: "dj", may: None, lan: t.lan.get("tb1"), dac_ta: None };
        let d = t.diem_ghi(&tb);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].dp.as_deref(), Some("1"));
        assert_eq!(d[0].hanh_dong().iter().map(|h| h.0.as_str()).collect::<Vec<_>>(), ["bat_cong_tac", "tat_cong_tac"]);
        // Ngành nguy hiểm vẫn không có hành động, kể cả khi DP 1 là đúng/sai.
        let khoa = tuya_lan("ms");
        khoa.dp1_dung_sai.dat("tb1".into(), true);
        let tb = ThietBi { ma: "tb1", ten: "Khoá giả", nganh: "ms", may: None, lan: khoa.lan.get("tb1"), dac_ta: None };
        assert!(khoa.diem_ghi(&tb).is_empty());
    }

    #[test]
    fn lan_dp1_dung_sai_van_co_nut_sau_khi_xoa_dem_trang_thai() {
        let t = tuya_lan("dj");
        t.dp1_dung_sai.dat("tb1".into(), true);
        // Sau lệnh đệm trạng thái bị xoá, lần đọc hỏng cũng ghi đè đệm.
        t.trang_thai.dat("tb1".into(), json!({"gia_tri": null, "hop_le": false}));
        let tb = ThietBi { ma: "tb1", ten: "Đèn giả", nganh: "dj", may: None, lan: t.lan.get("tb1"), dac_ta: None };
        assert_eq!(t.diem_ghi(&tb).len(), 1, "nút bật tắt không mất khi đệm trạng thái bị xoá");
        // DP 1 đổi sang kiểu khác thì thôi cho điều khiển qua DP 1.
        t.dp1_dung_sai.dat("tb1".into(), false);
        assert!(t.diem_ghi(&tb).is_empty());
    }

    #[test]
    fn doc_lan_chon_diem_dau_tien_thiet_bi_co_tra() {
        let diem = |ma: &str, dp: &str, he_so: i32| Diem { ma: ma.into(), kieu: "Integer".into(), dp: Some(dp.into()), he_so, ..Diem::default() };
        let d = DacTa { ghi: Vec::new(), doc: vec![diem("a", "20", 1), diem("b", "22", 2)] };
        let chon = diem_doc_co(&d, |dp| dp == "22").expect("điểm thiết bị có trả");
        assert_eq!((chon.ma.as_str(), chon.he_so), ("b", 2));
        assert_eq!(tot(chon, &json!(250))["gia_tri"], json!(2.5), "dùng hệ số của điểm đã chọn");
    }

    #[test]
    fn doc_lan_phan_biet_dac_ta_dam_may_va_diem_khai_tay() {
        let diem = |ma: &str, dp: &str, he_so: i32| Diem { ma: ma.into(), kieu: "Integer".into(), dp: Some(dp.into()), he_so, ..Diem::default() };
        let d = DacTa { ghi: Vec::new(), doc: vec![diem("chinh", "21", 1), diem("phu", "22", 2)] };
        // Đặc tả đám mây: thiếu điểm đầu thì chọn điểm đầu tiên thiết bị thật trả, đúng hệ số của điểm ấy.
        let chon = chon_diem_lan(true, Some(&d), |dp| dp == "22").expect("đặc tả đám mây").expect("điểm thiết bị có trả");
        assert_eq!((chon.ma.as_str(), chon.he_so), ("phu", 2));
        assert_eq!(tot(chon, &json!(500))["gia_tri"], json!(5.0), "dùng hệ số của điểm phụ đã chọn");
        // Điểm khai tay: chỉ trả điểm phụ (kể cả khi có DP 1) thì chưa rõ điểm chính, không nâng điểm phụ lên.
        let loi = match chon_diem_lan(false, Some(&d), |dp| dp == "22" || dp == "1") {
            Ok(_) => panic!("điểm phụ khai tay không được thành điểm chính"),
            Err(e) => e,
        };
        assert_eq!(loi, "chưa rõ điểm trạng thái chính");
        // Điểm khai tay trả đủ điểm đầu thì lấy điểm đầu, đúng hệ số của nó.
        let chon = chon_diem_lan(false, Some(&d), |dp| dp == "21" || dp == "22").expect("điểm khai tay").expect("điểm đầu");
        assert_eq!((chon.ma.as_str(), chon.he_so), ("chinh", 1));
        // Không có đặc tả thì để đường DP 1 cũ xử lý tiếp.
        assert!(matches!(chon_diem_lan(false, None, |_| true), Ok(None)));
    }
}

impl ModuleRust for Tuya {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            if let Some(may) = &self.may {
                let ds = Self::hoi_danh_sach(may).await?;
                self.danh_sach.dat((), Arc::new(ds));
                return Ok(Map::new());
            }
            // Chỉ có mạng nhà: ít nhất một thiết bị phải trả lời. Không đòi tất cả vì có cái đang rút điện.
            let mut loi = String::new();
            for l in self.lan.values() {
                match tuya_lan::hoi(&l.dia_chi, &l.khoa).await {
                    Ok(_) => return Ok(Map::new()),
                    Err(e) => loi = format!("Không thiết bị nào trả lời; «{}»: {}.", l.ten, e.cau()),
                }
            }
            Err(loi)
        })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            match &self.may {
                None => json!({"ok": true, "so_thiet_bi_lan": self.lan.len()}),
                Some(may) => match may.kiem().await {
                    Ok(()) => json!({"ok": true, "so_thiet_bi_lan": self.lan.len()}),
                    Err(e) => json!({"ok": false, "loi": e}),
                },
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for Tuya {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            // Liệt kê không được chặn bước tìm thiết bị trong nhà khi mất Internet.
            let ds = self.ds_may(!self.lan.is_empty()).await;
            if self.lan.is_empty() {
                ds.as_ref().map_err(Clone::clone)?;
            }
            let ds = &ds;
            let mut viec: Vec<BoxFuture<'_, Option<ThietBi<'_>>>> = Vec::new();
            for ma in self.moi_ma(ds) {
                viec.push(Box::pin(self.gop(ds, ma)));
            }
            let cac: Vec<Option<ThietBi<'_>>> = stream::iter(viec).buffered(SONG_SONG).collect().await;
            Ok(cac
                .into_iter()
                .flatten()
                .map(|tb| {
                    let (loai, nhom) = tra_nganh(tb.nganh);
                    let tinh_nang: Vec<Value> = self
                        .diem_ghi(&tb)
                        .iter()
                        .flat_map(Diem::hanh_dong)
                        .map(|(ma, mo_ta, luoc_do, _)| match luoc_do {
                            Some(l) => json!({"hanh_dong": ma, "mo_ta": mo_ta, "tham_so": l}),
                            None => json!({"hanh_dong": ma, "mo_ta": mo_ta}),
                        })
                        .collect();
                    json!({
                        "id": format!("{}.{}", self.tien_to, tb.ma), "ten": tb.ten, "loai": loai, "tinh_nang": tinh_nang,
                        "rui_ro_mac_dinh": match nhom { Nhom::Doc => "doc", Nhom::Ngay | Nhom::Ghi => "ghi", Nhom::Cam => "nguy_hiem" },
                        "dung_ngay": nhom == Nhom::Ngay,
                        "thuoc_tinh": {"trong_mang_nha": tb.lan.is_some(), "dam_may": tb.may.is_some()},
                    })
                })
                .collect())
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let (lan, may): (Vec<_>, Vec<_>) = ids.into_iter()
                .partition(|id| self.ma(id).is_some_and(|ma| self.lan.contains_key(ma)));
            let mut ra = BTreeMap::new();
            let mut tren_may = BTreeMap::new();
            // Cả hai nhánh cùng hạn vì thiết bị trong nhà cũng có thể phải hỏi đám mây.
            // Giữ kết quả đã đọc, phần chưa xong báo chưa rõ và không ghi đệm.
            let _ = tokio::time::timeout(HAN_DOC_TRANG_THAI, async {
                tokio::join!(self.doc_nhom(&lan, true, &mut ra), self.doc_nhom(&may, false, &mut tren_may));
            }).await;
            ra.extend(tren_may);
            for id in lan.into_iter().chain(may) {
                ra.entry(id).or_insert_with(|| {
                    json!({"gia_tri": null, "don_vi": null, "luc": null, "hop_le": false, "mat_ket_noi": true, "loi": "Đám mây Tuya chưa trả lời"})
                });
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
