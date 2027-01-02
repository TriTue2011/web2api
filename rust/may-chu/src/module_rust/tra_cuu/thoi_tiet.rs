//! Thời tiết từ Open-Meteo, không cần khoá.
//!
//! Chỉ gửi đi tên nơi (để tìm) hoặc toạ độ đã làm tròn. Toạ độ người dùng gõ có thể là chỗ ở nên chỉ giữ một số lẻ (khoảng 11 km).
//! Toạ độ do danh mục địa danh trả về là của nơi công cộng, giữ hai số lẻ: làm tròn thô hơn thì sai độ cao, ở Sa Pa đo được lệch
//! 1.000 m và gần 6 °C.

use std::time::Duration;

use reqwest::{Method, Url};
use serde_json::{Value, json};

use super::super::{BoiCanh, CachGoi, PhamVi, goi_http};
use super::{khuon, mot_dong};
use crate::so_chu::{co_cum, tach_tu, tach_tu_dau};

pub(super) struct ThoiTiet {
    cach: CachGoi,
    dia_danh: String,
    du_bao: String,
    mac_dinh: String,
}

struct Noi {
    ten: String,
    vi_do: String,
    kinh_do: String,
}

/// Mã thời tiết WMO 4677 mà Open-Meteo dùng.
fn troi(ma: Option<i64>) -> &'static str {
    match ma {
        Some(0) => "trời quang",
        Some(1) => "ít mây",
        Some(2) => "mây rải rác",
        Some(3) => "nhiều mây",
        Some(45 | 48) => "sương mù",
        Some(51 | 53 | 55) => "mưa phùn",
        Some(56 | 57) => "mưa phùn băng giá",
        Some(61) => "mưa nhẹ",
        Some(63) => "mưa vừa",
        Some(65) => "mưa to",
        Some(66 | 67) => "mưa băng giá",
        Some(71 | 73 | 75 | 77) => "tuyết",
        Some(80) => "mưa rào nhẹ",
        Some(81) => "mưa rào",
        Some(82) => "mưa rào rất to",
        Some(85 | 86) => "mưa tuyết",
        Some(95) => "dông",
        Some(96 | 99) => "dông kèm mưa đá",
        _ => "chưa rõ",
    }
}

fn cap_so(s: &str) -> Option<(f64, f64)> {
    let (a, b) = s.split_once(',')?;
    Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))
}

fn toa_do(s: &str) -> Option<(f64, f64)> {
    cap_so(s).filter(|(a, b)| a.abs() <= 90.0 && b.abs() <= 180.0)
}

/// Không gửi chuỗi giống toạ độ sang nguồn địa danh khi chưa đọc được cả cặp.
fn giong_toa_do(s: &str) -> bool {
    // Một chữ đứng riêng có thể là hậu tố hướng, không ngăn cách hai địa danh.
    static TU: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(|| regex::Regex::new(r"\p{L}{2,}").ok());
    s.contains('°') || TU.as_ref().is_none_or(|tu| tu.split(s).any(|phan| {
        phan.split(|c: char| !c.is_numeric()).filter(|p| !p.is_empty()).take(2).count() == 2
    }))
}

/// Số làm tròn để đọc (không ra «-0»); nguồn không có thì «?».
fn tron(v: &Value) -> String {
    v.as_f64().map_or_else(|| "?".into(), |x| format!("{:.0}", x.round() + 0.0))
}

impl ThoiTiet {
    pub fn moi(bc: &BoiCanh<'_>) -> Self {
        Self {
            cach: CachGoi {
                cho_phep_loopback: bc.cho_phep_loopback,
                pham_vi: PhamVi::Internet,
                kiem_tls: true,
                het_gio: Duration::from_secs(12),
                tran_byte: 1 << 20,
            },
            dia_danh: bc.goc("https://geocoding-api.open-meteo.com"),
            du_bao: bc.goc("https://api.open-meteo.com"),
            mac_dinh: bc.chu("noi_thoi_tiet").to_string(),
        }
    }

    async fn goi(&self, goc: &str, duong: &str, hoi: &[(&str, &str)]) -> Result<Value, String> {
        let url = Url::parse_with_params(&format!("{goc}{duong}"), hoi).map_err(|_| "Địa chỉ nguồn thời tiết không hợp lệ.")?;
        let gan = |y: reqwest::RequestBuilder| y.header("user-agent", concat!("web2api/", env!("CARGO_PKG_VERSION")));
        let t = tokio::time::timeout(self.cach.het_gio, goi_http(self.cach, Method::GET, url.as_str(), gan))
            .await
            .map_err(|_| "Nguồn thời tiết không trả lời kịp.")?
            .map_err(|e| format!("Không hỏi được nguồn thời tiết: {}.", e.cau()))?;
        match t.ma {
            200 => Ok(t.json()),
            429 => Err("Nguồn thời tiết đang giới hạn số lượt hỏi, thử lại sau.".into()),
            ma => Err(format!("Nguồn thời tiết trả lời HTTP {ma}.")),
        }
    }

    async fn tim_ten(&self, ten: &str) -> Result<Vec<Value>, String> {
        let v = self.goi(&self.dia_danh, "/v1/search", &[("name", ten), ("count", "10"), ("language", "vi"), ("format", "json")]).await?;
        // Không thấy nơi nào thì nguồn bỏ hẳn trường `results`.
        match v.get("results") {
            Some(Value::Array(ds)) => Ok(ds.clone()),
            None if v.is_object() && v.get("error").is_none() => Ok(Vec::new()),
            _ => Err("Nguồn địa danh trả dữ liệu không đúng dạng.".into()),
        }
    }

    async fn danh_sach(&self, hoi: &str) -> Result<Vec<Value>, String> {
        if giong_toa_do(hoi) {
            return Err("Toạ độ không hợp lệ: hãy nhập vĩ độ và kinh độ dạng hai số cách nhau bằng dấu phẩy.".into());
        }
        let hoi = hoi.trim_end_matches(|c: char| c == ',' || c.is_whitespace());
        if hoi.is_empty() {
            return Err("Chưa có tên nơi cần tìm.".into());
        }
        let mut ds = self.tim_ten(hoi).await?;
        if let Some((dau, vung)) = hoi.split_once(',') {
            let vung: Vec<_> = vung.split(',').map(|s| (s.trim(), tach_tu_dau(s))).filter(|(_, v)| !v.is_empty()).collect();
            if vung.is_empty() {
                return self.tim_ten(dau.trim()).await;
            }
            let dung_vung = |r: &Value| vung.iter().all(|(chu, v)| {
                r["country_code"].as_str().is_some_and(|ma| ma.eq_ignore_ascii_case(chu))
                    || r["country"].as_str().is_some_and(|t| tach_tu(t).concat() == tach_tu(chu).concat())
                    || ["admin1", "admin2", "admin3", "admin4"].iter().any(|k| r[*k].as_str().is_some_and(|t| co_cum(t, v)))
            });
            ds.retain(dung_vung);
            // Nguồn có thể đòi tên tỉnh đúng từng chữ: tìm lại bằng phần đầu.
            if ds.is_empty() {
                ds = self.tim_ten(dau.trim()).await?;
                ds.retain(dung_vung);
            }
        }
        Ok(ds)
    }

    /// Nơi khớp nhất và những nơi khác trùng tên.
    async fn tim_noi(&self, hoi: &str) -> Result<(Noi, Vec<String>), String> {
        if cap_so(hoi).is_some() {
            let (a, b) = toa_do(hoi).ok_or("Toạ độ không hợp lệ: vĩ độ từ -90 đến 90, kinh độ từ -180 đến 180.")?;
            return Ok((Noi { ten: "toạ độ đã cho".into(), vi_do: format!("{a:.1}"), kinh_do: format!("{b:.1}") }, Vec::new()));
        }
        Self::chon_noi(self.danh_sach(hoi).await?)
    }

    fn chon_noi(ds: Vec<Value>) -> Result<(Noi, Vec<String>), String> {
        let ten = |r: &Value| {
            let mut p: Vec<String> = Vec::new();
            for k in ["name", "admin2", "admin1", "country"] {
                let t = mot_dong(r[k].as_str().unwrap_or(""), 60);
                if !t.is_empty() && !p.contains(&t) {
                    p.push(t);
                }
            }
            p.join(", ")
        };
        let dau = ds.iter().find_map(|r| {
            let (a, b) = (r["latitude"].as_f64()?, r["longitude"].as_f64()?);
            Some(Noi { ten: ten(r), vi_do: format!("{a:.2}"), kinh_do: format!("{b:.2}") })
        });
        let dau = dau.ok_or("Không thấy nơi này trong danh mục địa danh. Thử tên khác, hoặc tên tỉnh, thành phố gần nhất; đừng lấy nơi trùng tên ở tỉnh khác.")?;
        let mut khac: Vec<String> = Vec::new();
        for r in &ds {
            let t = ten(r);
            if t != dau.ten && !khac.contains(&t) && khac.len() < 3 {
                khac.push(t);
            }
        }
        Ok((dau, khac))
    }

    pub async fn kiem(&self) -> Result<(), String> {
        if self.mac_dinh.is_empty() {
            return Ok(());
        }
        if cap_so(&self.mac_dinh).is_some() || giong_toa_do(&self.mac_dinh) {
            return self.tim_noi(&self.mac_dinh).await.map(|_| ());
        }
        // Nguồn lỗi không cản cài các công cụ khác; khi xem sẽ hỏi lại và báo lỗi.
        match self.danh_sach(&self.mac_dinh).await {
            Ok(ds) => Self::chon_noi(ds).map(|_| ()),
            Err(_) => Ok(()),
        }
    }

    pub async fn xem(&self, noi: &str, so_ngay: usize, so_lieu: bool) -> Result<Value, String> {
        let hoi = if noi.is_empty() { self.mac_dinh.as_str() } else { noi };
        if hoi.is_empty() {
            return Err("Chưa biết xem thời tiết ở đâu: hãy hỏi người dùng tên nơi, hoặc đặt «Nơi xem thời tiết» trong cài đặt module.".into());
        }
        let (mut cho, mut khac) = self.tim_noi(hoi).await?;
        if noi.is_empty() {
            // Nơi mặc định thường là nơi ở: không đưa tên cho AI bên ngoài hay vào nhóm chat.
            (cho.ten, khac) = ("nơi mặc định".into(), Vec::new());
        }
        // Lượt đầu xin đúng số ngày người gọi xin; dãy theo giờ thiếu mốc thì xin bù ở dưới.
        let ngay = so_ngay.to_string();
        let mut hoi_du_bao = vec![
            ("latitude", cho.vi_do.as_str()),
            ("longitude", cho.kinh_do.as_str()),
            ("current", "temperature_2m,relative_humidity_2m,apparent_temperature,precipitation,weather_code,wind_speed_10m,wind_gusts_10m"),
            ("daily", "weather_code,temperature_2m_max,temperature_2m_min,precipitation_sum,precipitation_probability_max,snowfall_sum,wind_gusts_10m_max"),
            ("forecast_days", ngay.as_str()),
            ("timezone", "auto"),
        ];
        if so_lieu {
            hoi_du_bao.push(("hourly", "temperature_2m,weather_code,precipitation_probability"));
        }
        let mut v = self.goi(&self.du_bao, "/v1/forecast", &hoi_du_bao).await?;
        if so_lieu && so_ngay < 16 {
            // Chỉ xin bù khi nguồn có trả theo giờ nhưng từ giờ hiện tại chưa đủ 24 mốc;
            // nguồn không trả theo giờ thì giữ nguyên, phần theo ngày vẫn đúng số ngày đã xin.
            let moc = v["current"]["time"].as_str().and_then(|t| t.get(..13)).map(str::to_string);
            let con_thieu = moc.as_deref().and_then(|moc| {
                let ds = v["hourly"]["time"].as_array()?;
                ds.iter().position(|t| t.as_str().is_some_and(|t| t.get(..13) == Some(moc)))
                    .map(|dau| ds.len() - dau < 24)
            }).unwrap_or(false);
            if con_thieu {
                let ngay_them = (so_ngay + 1).to_string();
                let mut hoi_them = hoi_du_bao.clone();
                for cap in &mut hoi_them {
                    if cap.0 == "forecast_days" {
                        cap.1 = ngay_them.as_str();
                    }
                }
                // Lượt bù hỏng thì giữ dãy giờ của lượt đầu, không hỏng cả lượt xem.
                if let Ok(v2) = self.goi(&self.du_bao, "/v1/forecast", &hoi_them).await
                    && v2["hourly"]["time"].as_array().is_some_and(|a| {
                        a.len() > v["hourly"]["time"].as_array().map_or(0, Vec::len)
                    })
                {
                    v["hourly"] = v2["hourly"].clone();
                }
            }
        }
        let (n, d) = (&v["current"], &v["daily"]);
        // Không đòi `snowfall_sum`: vắng thì coi như không tuyết, fixture cũ không có trường này.
        let du_mang = ["weather_code", "temperature_2m_max", "temperature_2m_min", "precipitation_sum", "precipitation_probability_max", "wind_gusts_10m_max"]
            .iter()
            .all(|k| d[*k].as_array().is_some_and(|a| a.len() >= so_ngay));
        let ds = d["time"].as_array().filter(|ds| !ds.is_empty() && ds.len() >= so_ngay && du_mang && n["temperature_2m"].is_number()).ok_or("Nguồn thời tiết trả dữ liệu không đúng dạng hoặc thiếu ngày dự báo.")?;
        let mut muc = vec![(
            format!("Bây giờ: {}, {}°C, cảm giác {}°C", troi(n["weather_code"].as_i64()), tron(&n["temperature_2m"]), tron(&n["apparent_temperature"])),
            format!("Độ ẩm {}%, gió {} km/h, giật {} km/h", tron(&n["relative_humidity_2m"]), tron(&n["wind_speed_10m"]), tron(&n["wind_gusts_10m"])),
        )];
        // Theo giờ của nơi đang xem: ghi rõ ngày nào là «ngày mai», người đọc (và AI) khỏi tự tính nhầm.
        let nay = n["time"].as_str().and_then(|t| chrono::NaiveDate::parse_from_str(t.get(..10)?, "%Y-%m-%d").ok());
        for (i, t) in ds.iter().take(so_ngay).enumerate() {
            let t = t.as_str().and_then(|t| chrono::NaiveDate::parse_from_str(t, "%Y-%m-%d").ok()).ok_or("Nguồn thời tiết trả dữ liệu không đúng dạng.")?;
            let goi = match nay.map(|n| (t - n).num_days()) {
                Some(0) => "Hôm nay ",
                Some(1) => "Ngày mai ",
                Some(2) => "Ngày kia ",
                _ => "",
            };
            let ma = d["weather_code"][i].as_i64();
            // Mã đại diện cả ngày có thể là dông dù trong ngày có tuyết.
            let co_tuyet = d["snowfall_sum"][i].as_f64().is_some_and(|n| n > 0.0);
            let (kha_nang, luong) = if co_tuyet || matches!(ma, Some(71 | 73 | 75 | 77 | 85 | 86)) {
                ("Khả năng có giáng thuỷ", "lượng giáng thuỷ")
            } else {
                ("Khả năng mưa", "lượng mưa")
            };
            muc.push((
                format!("{goi}{}: {}, {}–{}°C", t.format("%d/%m"), troi(ma), tron(&d["temperature_2m_min"][i]), tron(&d["temperature_2m_max"][i])),
                format!("{kha_nang} {}%, {luong} {} mm, gió giật {} km/h", tron(&d["precipitation_probability_max"][i]), tron(&d["precipitation_sum"][i]), tron(&d["wind_gusts_10m_max"][i])),
            ));
        }
        let mut ra = json!({"ok": true, "noi": cho.ten, "trinh_bay": khuon(&format!("🌤️ THỜI TIẾT {}", cho.ten.to_uppercase()), &muc, ""),
            "luc": n["time"].as_str().map(|t| mot_dong(t, 20)), "nguon": "Open-Meteo.com", "nguon_ngoai": true});
        if !khac.is_empty() {
            ra["noi_khac"] = json!(khac);
            ra["ghi_chu"] = json!("Có nơi khác trùng tên: nói rõ đang xem nơi nào, và hỏi lại nếu người dùng có thể muốn nơi kia.");
        }
        if so_lieu {
            // Số nguồn không có thì null, không điền 0 và không bỏ cả dòng.
            let so = |v: &Value| if v.is_number() { v.clone() } else { Value::Null };
            let h = &v["hourly"];
            let moc = n["time"].as_str().and_then(|t| t.get(..13));
            let bat_dau = moc.and_then(|moc| h["time"].as_array()?.iter().position(|t| t.as_str().is_some_and(|t| t.get(..13) == Some(moc))));
            let gio: Vec<Value> = match (h["time"].as_array(), bat_dau) {
                (Some(ds_gio), Some(dau)) => ds_gio.iter().skip(dau).take(24).enumerate().map(|(j, t)| json!({
                    "luc": t.as_str(), "ma": so(&h["weather_code"][dau + j]),
                    "nhiet": so(&h["temperature_2m"][dau + j]), "mua": so(&h["precipitation_probability"][dau + j])})).collect(),
                _ => Vec::new(),
            };
            let ngay_ds: Vec<Value> = ds.iter().take(so_ngay).enumerate().map(|(i, t)| json!({
                "ngay": t.as_str(), "ma": so(&d["weather_code"][i]), "chu": troi(d["weather_code"][i].as_i64()),
                "thap": so(&d["temperature_2m_min"][i]), "cao": so(&d["temperature_2m_max"][i]),
                "mua": so(&d["precipitation_probability_max"][i])})).collect();
            ra["du_lieu"] = json!({
                "bay_gio": {"ma": so(&n["weather_code"]), "chu": troi(n["weather_code"].as_i64()),
                    "nhiet": so(&n["temperature_2m"]), "cam_giac": so(&n["apparent_temperature"]),
                    "am": so(&n["relative_humidity_2m"]), "gio": so(&n["wind_speed_10m"]), "mua": so(&n["precipitation"])},
                "gio": gio, "ngay": ngay_ds});
        }
        Ok(ra)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_toa_do_va_lam_tron() {
        assert_eq!(toa_do("1.25, -2.75"), Some((1.25, -2.75)));
        for s in ["Đà Lạt, Lâm Đồng", "91, 10", "10", "nan, 5"] {
            assert_eq!(toa_do(s), None, "{s}");
        }
        assert_eq!([tron(&json!(-0.4)), tron(&json!(19.6)), tron(&Value::Null)], ["0", "20", "?"]);
    }

    async fn nguon_gia() -> (ThoiTiet, tokio::task::JoinHandle<()>) {
        use axum::{Json, Router, routing::get};
        let may = tokio::net::TcpListener::bind(("localhost", 0)).await.expect("máy giả");
        let goc = format!("http://{}", may.local_addr().expect("địa chỉ máy giả"));
        let app = Router::new()
            .route("/v1/search", get(|u: axum::http::Uri| async move {
                let u = Url::parse(&format!("http://nguon.example{u}")).expect("yêu cầu tìm");
                if u.query_pairs().any(|(k, v)| k == "name" && v == "Thành phố mã") {
                    return Json(json!({"results": [
                        {"name": "Thành phố mã", "admin1": "Tỉnh thử", "country": "Nước khác", "country_code": "XY", "latitude": 11, "longitude": 12},
                        {"name": "Thành phố mã", "admin1": "Tỉnh khác", "country": "Nước thử", "country_code": "XZ", "latitude": 13, "longitude": 14},
                        {"name": "Thành phố mã", "admin1": "Tỉnh thử", "country": "Nước thử", "country_code": "XZ", "latitude": 15, "longitude": 16}
                    ]}));
                }
                if u.query_pairs().any(|(k, v)| k == "name" && v == "Thành phố thử") {
                    Json(json!({"results": [
                        {"name": "Thành phố thử", "admin1": "Tỉnh thử", "country": "Nước khác", "latitude": 11, "longitude": 12},
                        {"name": "Thành phố thử", "admin1": "Tỉnh khác", "country": "Nước thử", "latitude": 13, "longitude": 14},
                        {"name": "Thành phố thử", "admin3": "Huyện thử", "admin1": "Tỉnh thử", "country": "Nước thử", "latitude": 15, "longitude": 16}
                    ]}))
                } else {
                    Json(json!({}))
                }
            }))
            .route("/v1/forecast", get(|u: axum::http::Uri| async move {
                // Vĩ độ 17: mảng số liệu ngắn hơn mảng ngày.
                if u.query().is_some_and(|q| q.contains("latitude=17")) {
                    return Json(json!({"current": {"temperature_2m": -3}, "daily": {
                        "time": ["2026-01-02"], "weather_code": [73], "temperature_2m_min": [-5], "temperature_2m_max": [],
                        "precipitation_probability_max": [90], "precipitation_sum": [5], "snowfall_sum": [2], "wind_gusts_10m_max": [12]
                    }}));
                }
                // Vĩ độ 18: dự báo từ 18:30, dãy theo giờ bắt đầu từ 00:00 của ngày đầu.
                if u.query().is_some_and(|q| q.contains("latitude=18")) {
                    let so_ngay: usize = u.query().unwrap_or("").split('&')
                        .find_map(|cap| cap.strip_prefix("forecast_days="))
                        .and_then(|v| v.parse().ok()).unwrap_or(1);
                    let gio: Vec<String> = ["2026-01-02", "2026-01-03"].iter()
                        .flat_map(|ngay| (0..24).map(move |h| format!("{ngay}T{h:02}:00")))
                        .take(so_ngay * 24).collect();
                    let ngay: Vec<&str> = ["2026-01-02", "2026-01-03"].into_iter().take(so_ngay).collect();
                    return Json(json!({"current": {"time": "2026-01-02T18:30", "temperature_2m": 20},
                        "daily": {"time": ngay, "weather_code": vec![0; so_ngay],
                            "temperature_2m_min": vec![18; so_ngay], "temperature_2m_max": vec![25; so_ngay],
                            "precipitation_probability_max": vec![10; so_ngay], "precipitation_sum": vec![0; so_ngay],
                            "wind_gusts_10m_max": vec![12; so_ngay]},
                        "hourly": {"time": gio, "weather_code": vec![0; so_ngay * 24],
                            "temperature_2m": vec![20; so_ngay * 24],
                            "precipitation_probability": vec![10; so_ngay * 24]}}));
                }
                // Fixture thường giữ như cũ, không có `snowfall_sum`.
                Json(json!({"current": {"temperature_2m": -3}, "daily": {
                    "time": ["2026-01-02"], "weather_code": [73], "temperature_2m_min": [-5], "temperature_2m_max": [-1],
                    "precipitation_probability_max": [90], "precipitation_sum": [5], "wind_gusts_10m_max": [12]
                }}))
            }));
        let viec = tokio::spawn(async move { axum::serve(may, app).await.expect("phục vụ máy giả") });
        let nguon = ThoiTiet {
            cach: CachGoi {
                cho_phep_loopback: true, pham_vi: PhamVi::Internet, kiem_tls: true,
                het_gio: Duration::from_secs(5), tran_byte: 1 << 20,
            },
            dia_danh: goc.clone(), du_bao: goc, mac_dinh: String::new(),
        };
        (nguon, viec)
    }

    #[tokio::test]
    async fn tim_lai_ten_ngan_van_phai_dung_ca_tinh_va_nuoc() {
        let (nguon, viec) = nguon_gia().await;
        let v = nguon.xem("Thành phố thử, Tỉnh thử, Nước thử", 1, false).await.expect("dự báo");
        viec.abort();
        assert_eq!(v["noi"], "Thành phố thử, Tỉnh thử, Nước thử");
        assert!(v.get("noi_khac").is_none());
    }

    #[tokio::test]
    async fn tim_lai_ten_ngan_khop_dung_tinh_va_ma_nuoc() {
        let (nguon, viec) = nguon_gia().await;
        for ma in ["XZ", "xz", "Xz"] {
            let v = nguon.xem(&format!("Thành phố mã, Tỉnh thử, {ma}"), 1, false).await.expect("dự báo");
            assert_eq!(v["noi"], "Thành phố mã, Tỉnh thử, Nước thử");
            assert!(v.get("noi_khac").is_none());
        }
        assert!(nguon.xem("Thành phố mã, Tỉnh thử, X", 1, false).await.is_err());
        viec.abort();
    }

    #[tokio::test]
    async fn huyen_o_admin3_van_khop_vung() {
        let (nguon, viec) = nguon_gia().await;
        let v = nguon.xem("Thành phố thử, Huyện thử, Tỉnh thử", 1, false).await.expect("dự báo");
        viec.abort();
        assert_eq!(v["noi"], "Thành phố thử, Tỉnh thử, Nước thử");
        assert!(v.get("noi_khac").is_none());
    }

    #[tokio::test]
    async fn ngay_co_tuyet_khong_goi_giang_thuy_la_mua() {
        let (nguon, viec) = nguon_gia().await;
        let v = nguon.xem("15, 16", 1, false).await.expect("dự báo");
        viec.abort();
        let chu = v["trinh_bay"].as_str().expect("bản tin");
        assert!(chu.contains("tuyết") && chu.contains("lượng giáng thuỷ 5 mm"));
        assert!(chu.contains("Khả năng có giáng thuỷ 90%"));
        assert!(!chu.contains("lượng mưa") && !chu.contains("Khả năng mưa"));
    }

    #[tokio::test]
    async fn du_bao_mot_ngay_chieu_toi_van_du_24_moc_gio() {
        let (nguon, viec) = nguon_gia().await;
        let v = nguon.xem("18, 16", 1, true).await.expect("dự báo");
        viec.abort();
        let gio = v["du_lieu"]["gio"].as_array().expect("dãy theo giờ");
        assert_eq!(gio.len(), 24);
        assert_eq!(gio[0]["luc"], "2026-01-02T18:00");
        assert_eq!(gio[23]["luc"], "2026-01-03T17:00");
        assert_eq!(v["du_lieu"]["ngay"].as_array().expect("dãy theo ngày").len(), 1);
    }

    #[tokio::test]
    async fn mang_so_lieu_ngan_hon_mang_ngay_thi_bao_loi() {
        let (nguon, viec) = nguon_gia().await;
        let kq = nguon.xem("17, 16", 1, false).await;
        viec.abort();
        assert!(kq.is_err(), "{kq:?}");
    }
}
