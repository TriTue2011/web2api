//! adguard — thống kê và công tắc bảo vệ của AdGuard Home (bản Rust của `modules/adguard`).
//!
//! Đọc `/control/status`, `/control/stats`, `/control/filtering/status`, `/control/clients`; tắt/bật bằng
//! `POST /control/protection`. Không đọc nhật ký truy vấn thô. Chỉ gọi địa chỉ trong mạng nhà vì mỗi lượt đều kèm mật khẩu.
//!
//! Khác bản Python, có chủ ý:
//! - AdGuard không trả lời thì số liệu báo «không hợp lệ» kèm lý do, không giữ số cũ như thể còn đúng;
//! - đang tạm tắt thì cho biết còn bao nhiêu giây sẽ tự bật lại;
//! - bốn lượt đọc chạy cùng lúc; nhập được cả địa chỉ `https://`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;

use super::{BoiCanh, BoxFuture, CachGoi, ModuleRust, PhamVi, goi_http, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const CONG_MAC_DINH: u16 = 3000;
const TAT_TOI_DA_GIAY: u64 = 86_400;
/// Đang hỏng thì hỏi lại sau chừng này, để trang thiết bị không phải chờ hết giờ ở mỗi lượt xem.
const DEM_KHI_LOI: Duration = Duration::from_secs(10);

/// (mã, tên, đơn vị)
const SO_LIEU: [(&str, &str, Option<&str>); 5] = [
    ("tong_truy_van", "Tổng truy vấn DNS", None),
    ("so_bi_chan", "Số truy vấn bị chặn", None),
    ("ti_le_chan", "Tỉ lệ chặn", Some("%")),
    ("thoi_gian_xu_ly_trung_binh", "Thời gian xử lý trung bình", Some("giây")),
    ("so_bo_loc_dang_bat", "Số bộ lọc đang bật", None),
];

struct ThongKe {
    luc: String,
    bao_ve: bool,
    tu_bat_lai_sau_giay: Option<u64>,
    /// Cùng thứ tự với [`SO_LIEU`].
    so_lieu: [Value; SO_LIEU.len()],
    top_mien: Value,
    top_may: Value,
}

type KetQuaDoc = Result<Arc<ThongKe>, String>;

struct AdGuard {
    id: String,
    tien_to: String,
    goc: String,
    tai_khoan: String,
    mat_khau: String,
    gioi_han_top: usize,
    tat_mac_dinh: u64,
    chu_ky: Duration,
    cach: CachGoi,
    /// `Instant` là lúc HẾT hạn.
    dem: Mutex<Option<(Instant, KetQuaDoc)>>,
}

/// `máy[:cổng]` hoặc `http(s)://máy[:cổng]`; không nêu giao thức thì là HTTP cổng 3000 như AdGuard Home mặc định.
fn doc_dia_chi(s: &str) -> Result<String, String> {
    let sai = || "Địa chỉ phải có dạng máy:cổng hoặc http(s)://máy:cổng.".to_string();
    let co_giao_thuc = s.contains("://");
    let day_du = if co_giao_thuc { s.to_string() } else { format!("http://{s}") };
    let mut u = reqwest::Url::parse(&day_du).map_err(|_| sai())?;
    let chi_goc = matches!(u.scheme(), "http" | "https")
        && u.has_host()
        && u.path() == "/"
        && u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none()
        && u.fragment().is_none();
    if !chi_goc {
        return Err(sai());
    }
    // `Url` coi cổng 80 của http là «không nêu cổng», nên phải nhìn chữ người dùng gõ.
    if !co_giao_thuc && u.port().is_none() && !s.trim_end_matches('/').ends_with(":80") {
        u.set_port(Some(CONG_MAC_DINH)).map_err(|()| sai())?;
    }
    Ok(u.as_str().trim_end_matches('/').to_string())
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    for (truong, ten) in [("dia_chi", "địa chỉ AdGuard"), ("tai_khoan", "tài khoản"), ("mat_khau", "mật khẩu")] {
        if bc.chu(truong).is_empty() {
            return Err(format!("Chưa nhập {ten} ({truong})."));
        }
    }
    Ok(Arc::new(AdGuard {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        goc: doc_dia_chi(bc.chu("dia_chi"))?,
        tai_khoan: bc.chu("tai_khoan").into(),
        // Không cắt khoảng trắng: có thể là một phần của mật khẩu.
        mat_khau: bc.cau_hinh.get("mat_khau").and_then(Value::as_str).unwrap_or("").into(),
        gioi_han_top: bc.so("gioi_han_top", 10, 1..=50)? as usize,
        tat_mac_dinh: bc.so("thoi_gian_tat_mac_dinh_giay", 300, 30..=TAT_TOI_DA_GIAY)?,
        chu_ky: Duration::from_secs(bc.so("chu_ky_giay", 30, 10..=3600)?),
        cach: CachGoi {
            cho_phep_loopback: bc.cho_phep_loopback,
            pham_vi: PhamVi::MangNha,
            kiem_tls: true,
            // Lõi chờ mỗi nguồn thiết bị 5 giây.
            het_gio: Duration::from_secs(4),
            tran_byte: 4 * 1024 * 1024,
        },
        dem: Mutex::default(),
    }))
}

/// `[{"tên": số}, …]` thành các cặp giảm dần, bỏ mục sai khuôn.
fn top(v: &Value, gioi_han: usize) -> Vec<(String, u64)> {
    let mut ra: Vec<(String, u64)> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter_map(|o| o.iter().next())
        // Số đếm phải là số nguyên không âm; số âm hay thập phân là mục sai khuôn, bỏ hẳn.
        .filter_map(|(k, n)| Some((sach(k, 64), n.as_u64()?)))
        .filter(|(k, _)| !k.is_empty())
        .collect();
    ra.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    ra.truncate(gioi_han);
    ra
}

/// IP → tên máy khách mà AdGuard biết: máy tự phát hiện (`auto_clients`) và máy khai tay (`clients`, có nhiều `ids`).
fn ten_may(v: &Value) -> HashMap<String, String> {
    let mut ra = HashMap::new();
    for c in v["auto_clients"].as_array().into_iter().flatten() {
        ra.insert(c["ip"].as_str().unwrap_or("").to_string(), sach(c["name"].as_str().unwrap_or(""), 64));
    }
    for c in v["clients"].as_array().into_iter().flatten() {
        for id in c["ids"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            ra.insert(id.to_string(), sach(c["name"].as_str().unwrap_or(""), 64));
        }
    }
    ra.retain(|_, ten| !ten.is_empty());
    ra
}

impl AdGuard {
    async fn goi(&self, duong: &str, than: Option<&Value>) -> Result<Value, String> {
        let url = format!("{}/control/{duong}", self.goc);
        let pt = if than.is_some() { Method::POST } else { Method::GET };
        let gan = |yc: reqwest::RequestBuilder| {
            let yc = yc.basic_auth(&self.tai_khoan, Some(&self.mat_khau));
            match than {
                Some(t) => yc.json(t),
                None => yc,
            }
        };
        match goi_http(self.cach, pt, &url, gan).await {
            Ok(t) if t.ma == 200 && than.is_some() => Ok(Value::Null),
            Ok(t) if t.ma == 200 => {
                let v = t.json();
                if v.is_object() { Ok(v) } else { Err("Địa chỉ này trả lời không giống AdGuard Home.".into()) }
            }
            Ok(t) if matches!(t.ma, 401 | 403) => Err("AdGuard không nhận tài khoản hoặc mật khẩu.".into()),
            Ok(t) if t.ma == 429 => Err("AdGuard tạm khoá đăng nhập vì sai nhiều lần; chờ ít phút.".into()),
            Ok(t) => Err(format!("AdGuard trả HTTP {}.", t.ma)),
            Err(e) => Err(format!("Không gọi được AdGuard: {}.", e.cau())),
        }
    }

    async fn trang_thai_bao_ve(&self) -> Result<(bool, Option<u64>), String> {
        let v = self.goi("status", None).await?;
        let bat = v["protection_enabled"].as_bool().ok_or("Địa chỉ này trả lời không giống AdGuard Home.")?;
        // Mili giây; 0 khi đang bật hoặc tắt vô thời hạn.
        let con = v["protection_disabled_duration"].as_f64().filter(|n| !bat && *n > 0.0).map(|n| (n / 1000.0).ceil() as u64);
        Ok((bat, con))
    }

    async fn doc(&self) -> Result<ThongKe, String> {
        let (bao_ve, tk, loc, may) = tokio::join!(
            self.trang_thai_bao_ve(),
            self.goi("stats", None),
            self.goi("filtering/status", None),
            self.goi("clients", None),
        );
        let ((bao_ve, tu_bat_lai_sau_giay), tk, loc) = (bao_ve?, tk?, loc?);
        // Tên máy khách chỉ để dễ đọc: không lấy được thì hiện IP.
        let ten = ten_may(&may.unwrap_or(Value::Null));
        let so = |k: &str| tk[k].as_f64().ok_or_else(|| format!("AdGuard không trả số liệu «{k}»."));
        let (tong, chan) = (so("num_dns_queries")?, so("num_blocked_filtering")?);
        let ti_le = if tong > 0.0 { (chan / tong * 10_000.0).round() / 100.0 } else { 0.0 };
        let bo_loc = loc["filters"].as_array().map_or(0, |a| a.iter().filter(|f| f["enabled"] == json!(true)).count());
        let mien = top(&tk["top_blocked_domains"], self.gioi_han_top);
        let khach = top(&tk["top_clients"], self.gioi_han_top);
        Ok(ThongKe {
            luc: ghi_iso_utc_secs(unix_now_secs()),
            bao_ve,
            tu_bat_lai_sau_giay,
            so_lieu: [
                json!(tong as u64),
                json!(chan as u64),
                json!(ti_le),
                json!(so("avg_processing_time")?),
                json!(bo_loc),
            ],
            top_mien: mien.into_iter().map(|(t, n)| json!({"mien": t, "so_lan": n})).collect(),
            top_may: khach
                .into_iter()
                .map(|(t, n)| json!({"may_khach": ten.get(&t).unwrap_or(&t), "so_lan": n}))
                .collect(),
        })
    }

    /// Khoá giữ suốt lượt đọc: nhiều người xem cùng lúc cũng chỉ một lượt tới AdGuard.
    async fn thong_ke(&self) -> Result<Arc<ThongKe>, String> {
        let mut dem = self.dem.lock().await;
        if let Some((het_han, kq)) = &*dem
            && Instant::now() < *het_han
        {
            return kq.clone();
        }
        let kq = self.doc().await.map(Arc::new);
        // Đệm không sống qua mốc AdGuard tự bật lại.
        let giu = match &kq {
            Ok(t) if !t.bao_ve && t.tu_bat_lai_sau_giay.is_some_and(|g| g > 0) => self.chu_ky.min(Duration::from_secs(t.tu_bat_lai_sau_giay.unwrap_or(0))),
            Ok(_) => self.chu_ky,
            Err(_) => DEM_KHI_LOI,
        };
        *dem = Some((Instant::now() + giu, kq.clone()));
        kq
    }

    async fn dat_bao_ve(&self, ts: &Map<String, Value>) -> Result<Value, String> {
        let bat = ts.get("bat").and_then(Value::as_bool).ok_or("Tham số «bat» phải là true hoặc false.")?;
        let giay = match ts.get("thoi_gian_giay") {
            None | Some(Value::Null) => self.tat_mac_dinh,
            Some(v) => v
                .as_u64()
                .filter(|n| *n <= TAT_TOI_DA_GIAY)
                .ok_or_else(|| format!("«thoi_gian_giay» phải là số nguyên từ 0 đến {TAT_TOI_DA_GIAY}."))?,
        };
        let than = if bat { json!({"enabled": true}) } else { json!({"enabled": false, "duration": giay * 1000}) };
        self.goi("protection", Some(&than)).await?;
        *self.dem.lock().await = None;
        // AdGuard bản cũ nhận lệnh mà không làm gì: hỏi lại rồi mới báo xong.
        if self.trang_thai_bao_ve().await?.0 != bat {
            return Err("AdGuard nhận lệnh nhưng trạng thái bảo vệ không đổi.".into());
        }
        let (gia_tri, luc) = (if bat { "bat" } else { "tat" }, ghi_iso_utc_secs(unix_now_secs()));
        Ok(json!({"ok": true, "trang_thai_moi": {"gia_tri": gia_tri, "don_vi": null, "luc": luc, "hop_le": true}}))
    }

    fn ma(&self, id: &str) -> String {
        format!("{}.{id}", self.tien_to)
    }
}

impl ModuleRust for AdGuard {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move { self.trang_thai_bao_ve().await.map(|_| Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            match self.trang_thai_bao_ve().await {
                Ok(_) => json!({"ok": true}),
                Err(e) => json!({"ok": false, "loi": e}),
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for AdGuard {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    /// Danh sách cố định nên luôn có, kể cả khi AdGuard đang tắt; số liệu hợp lệ hay không xem ở trạng thái.
    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let mut ds: Vec<Value> = SO_LIEU
                .iter()
                .map(|(id, ten, _)| {
                    json!({"id": self.ma(id), "ten": ten, "loai": "cam_bien", "thuoc_tinh": {}, "tinh_nang": [],
                           "rui_ro_mac_dinh": "doc"})
                })
                .collect();
            let tk = self.thong_ke().await.ok();
            let thuoc_tinh = tk.map_or_else(
                || json!({}),
                |t| json!({"top_mien_bi_chan": t.top_mien, "top_may_khach": t.top_may, "tu_bat_lai_sau_giay": t.tu_bat_lai_sau_giay}),
            );
            ds.push(json!({
                "id": self.ma("bao_ve"),
                "ten": "Bảo vệ AdGuard Home",
                "loai": "cong_tac",
                "thuoc_tinh": thuoc_tinh,
                "rui_ro_mac_dinh": "nguy_hiem",
                "tinh_nang": [{
                    "hanh_dong": "bao_ve",
                    "mo_ta": format!("Bật hoặc tắt bảo vệ. Tắt mà không nêu thời gian thì tự bật lại sau {} giây.", self.tat_mac_dinh),
                    "tham_so": {
                        "type": "object", "required": ["bat"], "additionalProperties": false,
                        "properties": {
                            "bat": {"type": "boolean", "description": "true: bật, false: tắt"},
                            "thoi_gian_giay": {"type": "integer", "minimum": 0, "maximum": TAT_TOI_DA_GIAY,
                                "description": "Chỉ dùng khi tắt: số giây tới lúc tự bật lại; 0 là tắt hẳn"},
                        },
                    },
                }],
            }));
            Ok(ds)
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let tk = self.thong_ke().await;
            let mut bang = BTreeMap::new();
            match &tk {
                Ok(t) => {
                    let mut dat = |id: &str, gia_tri: Value, don_vi: Option<&str>| {
                        bang.insert(self.ma(id), json!({"gia_tri": gia_tri, "don_vi": don_vi, "luc": t.luc, "hop_le": true}));
                    };
                    for ((id, _, don_vi), gia_tri) in SO_LIEU.iter().zip(&t.so_lieu) {
                        dat(id, gia_tri.clone(), *don_vi);
                    }
                    dat("bao_ve", json!(if t.bao_ve { "bat" } else { "tat" }), None);
                }
                Err(e) => {
                    for id in SO_LIEU.iter().map(|(id, ..)| *id).chain(["bao_ve"]) {
                        let tt = json!({"gia_tri": null, "don_vi": null, "luc": null, "hop_le": false, "mat_ket_noi": true, "loi": e});
                        bang.insert(self.ma(id), tt);
                    }
                }
            }
            bang.retain(|id, _| ids.contains(id));
            Ok(bang)
        })
    }

    fn thuc_hien(&self, id: String, hanh_dong: String, tham_so: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            if id != self.ma("bao_ve") || hanh_dong != "bao_ve" {
                return Ok(json!({"ok": false, "loi": "Thiết bị này không có hành động đó."}));
            }
            Ok(self.dat_bao_ve(&tham_so).await.unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dia_chi_giu_dung_cong_nguoi_dung_go() {
        for (vao, ra) in [
            ("192.168.1.2", "http://192.168.1.2:3000"),
            ("192.168.1.2:80", "http://192.168.1.2"),
            ("adguard.lan:8080", "http://adguard.lan:8080"),
            ("[fd00::1]", "http://[fd00::1]:3000"),
            ("https://dns.lan", "https://dns.lan"),
            ("http://192.168.1.2/", "http://192.168.1.2"),
        ] {
            assert_eq!(doc_dia_chi(vao).as_deref(), Ok(ra), "{vao}");
        }
        for sai in ["", "a:b@192.168.1.2", "192.168.1.2/control", "ftp://192.168.1.2", "192.168.1.2:99999", "fd00::1"] {
            assert!(doc_dia_chi(sai).is_err(), "{sai}");
        }
    }

    #[test]
    fn top_bo_so_am_va_so_thap_phan() {
        let v = json!([{"a.example": 3}, {"b.example": -1}, {"c.example": 1.5}, {"d.example": 2}]);
        assert_eq!(top(&v, 10), [("a.example".to_string(), 3), ("d.example".to_string(), 2)]);
    }

    #[tokio::test]
    async fn dem_khong_song_qua_moc_tu_bat_lai() {
        let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
        let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
        let lan = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let app = axum::Router::new().fallback(move |uri: axum::http::Uri| {
            let lan = lan.clone();
            async move {
                // Lượt hỏi trạng thái đầu: đang tắt, còn 1 giây; các lượt sau: đã bật.
                let bat = uri.path() == "/control/status" && lan.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0;
                axum::Json(json!({"protection_enabled": bat, "protection_disabled_duration": if bat { 0 } else { 1000 },
                    "num_dns_queries": 1, "num_blocked_filtering": 0, "avg_processing_time": 0.0}))
            }
        });
        tokio::spawn(async move { axum::serve(nghe, app).await });
        let ag = AdGuard {
            id: "adguard".into(),
            tien_to: "adguard".into(),
            goc,
            tai_khoan: "gia".into(),
            mat_khau: String::new(),
            gioi_han_top: 10,
            tat_mac_dinh: 300,
            chu_ky: Duration::from_secs(30),
            cach: CachGoi { cho_phep_loopback: true, pham_vi: PhamVi::MangNha, kiem_tls: true, het_gio: Duration::from_secs(4), tran_byte: 1 << 20 },
            dem: Mutex::default(),
        };
        assert!(!ag.thong_ke().await.expect("lượt đầu").bao_ve);
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(ag.thong_ke().await.expect("lượt sau").bao_ve, "quá mốc thì phải hỏi lại");
    }
}
