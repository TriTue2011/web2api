//! Tìm địa điểm và chỉ đường bằng dịch vụ mở, không cần khoá: Nominatim và Photon để tìm chỗ, Valhalla để tìm đường.
//!
//! Bản Python dùng máy chủ OSRM mẫu, nơi chỉ có tuyến ô tô: hỏi đi bộ cũng ra quãng đường và thời gian của ô tô. Valhalla có kiểu
//! đường riêng cho xe máy, xe đạp, đi bộ và trả câu chỉ dẫn tiếng Việt.
//!
//! Địa chỉ người dùng hỏi là dữ liệu riêng: chỉ gửi đi đúng câu cần tra, không vào lỗi hay nhật ký.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use reqwest::{Method, Url};
use serde_json::{Value, json};

use super::{BoiCanh, CachGoi, PhamVi, goi_http, sach};

const NOMINATIM: &str = "https://nominatim.openstreetmap.org";
const PHOTON: &str = "https://photon.komoot.io";
const VALHALLA: &str = "https://valhalla1.openstreetmap.de";
/// Điều khoản của Nominatim: nhiều nhất một yêu cầu mỗi giây cho cả ứng dụng.
const NGHI_NOMINATIM: Duration = Duration::from_millis(1100);
const HAN_DEM: Duration = Duration::from_secs(24 * 3600);
const DEM_TOI_DA: usize = 200;
const BUOC_TOI_DA: usize = 40;

/// Mã, tên, kiểu đường của Valhalla (trống: chỉ mở được bằng bản đồ), kiểu của link Google Maps.
pub(super) const PHUONG_TIEN: [(&str, &str, &str, &str); 5] = [
    ("xe_may", "xe máy", "motor_scooter", "two-wheeler"),
    ("o_to", "ô tô", "auto", "driving"),
    ("di_bo", "đi bộ", "pedestrian", "walking"),
    ("xe_dap", "xe đạp", "bicycle", "bicycling"),
    ("xe_buyt", "xe buýt", "", "transit"),
];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cho {
    vi_do: f64,
    kinh_do: f64,
    ten: String,
    tinh: String,
    /// Chỉ ra được nhờ tìm gần đúng.
    gan_dung: bool,
}

impl Cho {
    fn hien(&self) -> Value {
        let toa_do = format!("{},{}", self.vi_do, self.kinh_do);
        let mut link = Url::parse("https://www.google.com/maps/search/?api=1").expect("link cố định");
        link.query_pairs_mut().append_pair("query", &toa_do);
        json!({"ten": self.ten, "toa_do": toa_do, "tinh": self.tinh, "gan_dung": self.gan_dung, "link": link.as_str()})
    }
}

pub(super) struct ChiDuong {
    cach: CachGoi,
    nominatim: String,
    photon: String,
    valhalla: String,
    luot_truoc: tokio::sync::Mutex<Option<Instant>>,
    dem: Mutex<Vec<(String, Instant, Vec<Cho>)>>,
}

fn toa_do(s: &str) -> Option<(f64, f64)> {
    let (a, b) = s.trim().split_once(',')?;
    let (a, b) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
    (a.abs() <= 90.0 && b.abs() <= 180.0).then_some((a, b))
}

fn la_google_maps(u: &Url) -> bool {
    let h = u.host_str().unwrap_or("");
    let google = h.strip_prefix("www.").or_else(|| h.strip_prefix("maps.")).unwrap_or(h);
    // `google.com`, `google.com.vn`: sau «google.» chỉ còn đuôi quốc gia.
    let duoi = google.strip_prefix("google.").is_some_and(|d| matches!(d.split('.').count(), 1 | 2) && d.split('.').all(|p| p.len() <= 3));
    u.scheme() == "https" && (duoi || matches!(h, "maps.app.goo.gl" | "goo.gl"))
}

/// Điều một link Google Maps nói thẳng ra: toạ độ đã ghim, hoặc chữ cần tìm.
fn doc_link(u: &Url) -> Option<Result<(f64, f64), String>> {
    let s = u.as_str();
    // `!3d…!4d…` là chính chiếc ghim, `@…` chỉ là tâm màn hình.
    if let Some((_, sau)) = s.split_once("!3d")
        && let Some((vi, sau)) = sau.split_once("!4d")
    {
        let kinh: String = sau.chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-')).collect();
        if let Some(t) = toa_do(&format!("{vi},{kinh}")) {
            return Some(Ok(t));
        }
    }
    let hoi = u.query_pairs().find(|(k, _)| matches!(k.as_ref(), "query" | "q" | "destination")).map(|(_, v)| v.into_owned());
    if let Some(h) = hoi.filter(|h| !h.trim().is_empty()) {
        return Some(toa_do(&h).ok_or(h));
    }
    // Địa điểm trong place/search trước tâm màn hình /@.
    if let Some(mut doan) = u.path_segments()
        && doan.find(|d| matches!(*d, "place" | "search")).is_some()
        && let Some(ten_tho) = doan.next()
    {
        let mut tam = Url::parse("https://x/").ok()?;
        tam.set_query(Some(&format!("q={ten_tho}")));
        if let Some(ten) = tam.query_pairs().next().map(|(_, v)| v.trim().to_string()).filter(|t| !t.is_empty()) {
            return Some(toa_do(&ten).ok_or(ten));
        }
    }
    if let Some((_, sau)) = s.split_once("/@") {
        let hai: Vec<&str> = sau.split(',').take(2).collect();
        if let Some(t) = toa_do(&hai.join(",")) {
            return Some(Ok(t));
        }
    }
    None
}

/// Câu hỏi có nhắc tên tỉnh này không: so theo TỪ (bộ so chữ chung, có dấu khi cả hai bên có dấu), không theo chuỗi con —
/// «ha nam» không được khớp giữa «thanh nam».
fn co_nhac(hoi: &str, tinh: &str) -> bool {
    let tu = crate::so_chu::tach_tu_dau(tinh);
    let bo = match crate::so_chu::tach_tu(tinh).as_slice() {
        [a, b, ..] if a == "thanh" && b == "pho" => 2,
        [a, ..] if a == "tinh" => 1,
        _ => 0,
    };
    crate::so_chu::co_cum(hoi, &tu[bo.min(tu.len())..])
}

fn do_dai(km: f64) -> String {
    if km < 1.0 { format!("{:.0} m", km * 1000.0) } else { format!("{km:.1} km") }
}

impl ChiDuong {
    pub fn moi(bc: &BoiCanh<'_>) -> Self {
        Self {
            cach: CachGoi {
                cho_phep_loopback: bc.cho_phep_loopback,
                pham_vi: PhamVi::Internet,
                kiem_tls: true,
                het_gio: Duration::from_secs(12),
                tran_byte: 4 << 20,
            },
            nominatim: bc.goc(NOMINATIM),
            photon: bc.goc(PHOTON),
            valhalla: bc.goc(VALHALLA),
            luot_truoc: tokio::sync::Mutex::new(None),
            dem: Mutex::new(Vec::new()),
        }
    }

    async fn goi(&self, may: &str, pt: Method, url: &str, than: Option<&Value>) -> Result<Value, String> {
        let gan = |yc: reqwest::RequestBuilder| {
            let yc = yc.header("user-agent", concat!("web2api/", env!("CARGO_PKG_VERSION"))).header("accept-language", "vi");
            match than {
                Some(t) => yc.json(t),
                None => yc,
            }
        };
        let t = goi_http(self.cach, pt, url, gan).await.map_err(|e| format!("{may}: {}", e.cau()))?;
        match t.ma {
            200 | 400 => Ok(t.json()),
            429 => Err(format!("{may} đang giới hạn lượt gọi, hãy thử lại sau ít phút")),
            m => Err(format!("{may} trả HTTP {m}")),
        }
    }

    async fn nominatim(&self, duong: &str, hoi: &[(&str, &str)]) -> Result<Value, String> {
        let mut u = Url::parse(&format!("{}/{duong}", self.nominatim)).map_err(|_| "địa chỉ dịch vụ sai")?;
        u.query_pairs_mut().extend_pairs(hoi).append_pair("format", "jsonv2").append_pair("addressdetails", "1");
        // Giữ khoá suốt lượt gọi: các câu hỏi cùng lúc xếp hàng, không dồn vào một giây.
        let mut truoc = self.luot_truoc.lock().await;
        if let Some(t) = *truoc {
            tokio::time::sleep(NGHI_NOMINATIM.saturating_sub(t.elapsed())).await;
        }
        let kq = self.goi("Nominatim", Method::GET, u.as_str(), None).await;
        *truoc = Some(Instant::now());
        kq
    }

    async fn photon(&self, hoi: &str) -> Result<Vec<Cho>, String> {
        let mut u = Url::parse(&format!("{}/api/", self.photon)).map_err(|_| "địa chỉ dịch vụ sai")?;
        u.query_pairs_mut().append_pair("q", hoi).append_pair("limit", "5");
        let v = self.goi("Photon", Method::GET, u.as_str(), None).await?;
        let mot = |f: &Value| {
            let p = &f["properties"];
            let chu = |k: &str| p[k].as_str().filter(|s| !s.is_empty());
            let mut ten: Vec<&str> = Vec::new();
            for k in ["name", "housenumber", "street", "district", "city", "state", "country"] {
                if let Some(c) = chu(k).filter(|c| !ten.contains(c)) {
                    ten.push(c);
                }
            }
            Some(Cho {
                kinh_do: f["geometry"]["coordinates"][0].as_f64()?,
                vi_do: f["geometry"]["coordinates"][1].as_f64()?,
                ten: sach(&ten.join(", "), 200),
                tinh: sach(chu("state").or(chu("city")).unwrap_or(""), 60),
                gan_dung: true,
            })
        };
        Ok(v["features"].as_array().map(|ds| ds.iter().filter_map(mot).collect()).unwrap_or_default())
    }

    /// Địa chỉ của một toạ độ; rỗng khi không tra được.
    pub async fn ten_tu_toa_do(&self, vi: f64, kinh: f64) -> Result<Cho, String> {
        let (a, b) = (vi.to_string(), kinh.to_string());
        let v = self.nominatim("reverse", &[("lat", &a), ("lon", &b), ("zoom", "18")]).await?;
        Ok(Cho { vi_do: vi, kinh_do: kinh, ..mot_cho(&v).unwrap_or(Cho { vi_do: vi, kinh_do: kinh, ten: String::new(), tinh: String::new(), gan_dung: false }) })
    }

    /// Theo link chia sẻ rút gọn của Google Maps tới link đầy đủ. Chỉ đọc địa chỉ chuyển hướng, chỉ đi qua máy của Google Maps.
    async fn mo_link(&self, mut u: Url) -> Result<Result<(f64, f64), String>, String> {
        for _ in 0..4 {
            if !la_google_maps(&u) {
                break;
            }
            if let Some(d) = doc_link(&u) {
                return Ok(d);
            }
            let t = goi_http(self.cach, Method::GET, u.as_str(), |yc| yc).await.map_err(|e| format!("Không mở được link bản đồ: {}.", e.cau()))?;
            let toi = t.dau.get("location").and_then(|l| l.to_str().ok()).and_then(|l| u.join(l).ok());
            u = toi.ok_or("Link bản đồ này không ghi vị trí. Hãy gửi địa chỉ bằng chữ.")?;
        }
        Err("Link bản đồ này không ghi vị trí. Hãy gửi địa chỉ bằng chữ.".into())
    }

    /// Các chỗ khớp với câu hỏi: địa chỉ, tên nơi, toạ độ hoặc link Google Maps.
    pub async fn tim(&self, hoi: &str) -> Result<Vec<Cho>, String> {
        let hoi = sach(hoi, 300);
        if hoi.is_empty() {
            return Err("Cần tên nơi hoặc địa chỉ.".into());
        }
        let ghim = |(vi_do, kinh_do): (f64, f64)| async move {
            let ten = self.ten_tu_toa_do(vi_do, kinh_do).await;
            let mut c = ten.unwrap_or(Cho { vi_do, kinh_do, ten: String::new(), tinh: String::new(), gan_dung: false });
            if c.ten.is_empty() {
                c.ten = "Vị trí đã ghim".into();
            }
            vec![c]
        };
        if let Some(t) = toa_do(&hoi) {
            return Ok(ghim(t).await);
        }
        let chu = match Url::parse(&hoi).ok().filter(|u| u.has_host()) {
            None => hoi,
            Some(u) if !la_google_maps(&u) => return Err("Chỉ đọc được link của Google Maps.".into()),
            Some(u) => match self.mo_link(u).await? {
                Ok(t) => return Ok(ghim(t).await),
                Err(ten) => sach(&ten, 300),
            },
        };
        let khoa = chu.to_lowercase();
        {
            let mut dem = self.dem.lock().unwrap_or_else(PoisonError::into_inner);
            dem.retain(|(_, l, _)| l.elapsed() < HAN_DEM);
            if let Some((_, _, ds)) = dem.iter().find(|(k, ..)| *k == khoa) {
                return Ok(ds.clone());
            }
        }
        // Trong nước trước; không có thì tìm gần đúng (gõ sai, thiếu dấu, tên thường gọi), sau cùng mới ra cả thế giới.
        let nhieu = |v: Value| -> Vec<Cho> { v.as_array().map(|d| d.iter().filter_map(mot_cho).collect()).unwrap_or_default() };
        let mut loi = None;
        let mut ds = match self.nominatim("search", &[("q", &chu), ("limit", "5"), ("countrycodes", "vn")]).await {
            Ok(v) => nhieu(v),
            Err(e) => {
                loi = Some(e);
                Vec::new()
            }
        };
        if ds.is_empty() {
            match self.photon(&chu).await {
                Ok(d) => ds = d,
                Err(e) => loi = loi.or(Some(e)),
            }
        }
        if ds.is_empty() && loi.is_none() {
            ds = nhieu(self.nominatim("search", &[("q", &chu), ("limit", "5")]).await?);
        }
        if ds.is_empty() {
            return loi.map_or(Ok(Vec::new()), |e| Err(format!("Chưa tra được địa điểm: {e}.")));
        }
        let mut dem = self.dem.lock().unwrap_or_else(PoisonError::into_inner);
        if dem.len() >= DEM_TOI_DA {
            dem.remove(0);
        }
        dem.push((khoa, Instant::now(), ds.clone()));
        Ok(ds)
    }

    pub async fn tim_dia_diem(&self, hoi: &str) -> Result<Value, String> {
        let ds = self.tim(hoi).await?;
        let cau = if ds.is_empty() { "Không tìm thấy nơi nào khớp." } else { "Có nhiều nơi khớp thì hỏi lại người dùng muốn nơi nào." };
        Ok(json!({"ok": true, "ket_qua": ds.iter().map(Cho::hien).collect::<Vec<_>>(), "ghi_chu": cau}))
    }

    pub async fn tim_duong(&self, di: &str, den: &str, xe: &str) -> Result<Value, String> {
        let (_, ten_xe, kieu, kieu_link) = *PHUONG_TIEN.iter().find(|(m, ..)| *m == xe).unwrap_or(&PHUONG_TIEN[0]);
        let dau = |ds: Vec<Cho>, phia: &str| ds.into_iter().next().ok_or_else(|| format!("Không tìm thấy điểm {phia}. Hãy ghi rõ hơn (phường, tỉnh) hoặc gửi link ghim Google Maps."));
        let a = dau(self.tim(di).await?, "đi")?;
        let b = dau(self.tim(den).await?, "đến")?;
        let mut link = Url::parse("https://www.google.com/maps/dir/?api=1").expect("link cố định");
        link.query_pairs_mut()
            .append_pair("origin", &format!("{},{}", a.vi_do, a.kinh_do))
            .append_pair("destination", &format!("{},{}", b.vi_do, b.kinh_do))
            .append_pair("travelmode", kieu_link);
        let mut ra = json!({"ok": true, "di_tu": a.hien(), "den": b.hien(), "phuong_tien": ten_xe, "link": link.as_str()});
        // Câu hỏi không nêu tỉnh mà hai đầu ra hai tỉnh thì nhiều khả năng hiểu nhầm một đầu: nói ra, không tự từ chối.
        let ngo: Vec<String> = [("đi", di, &a), ("đến", den, &b)]
            .into_iter()
            .filter(|(_, hoi, c)| a.tinh != b.tinh && !c.tinh.is_empty() && !co_nhac(hoi, &c.tinh) && toa_do(hoi).is_none() && !hoi.contains("://"))
            .map(|(phia, _, c)| format!("điểm {phia} đang hiểu là ở {}", c.tinh))
            .collect();
        if !ngo.is_empty() {
            ra["can_xac_nhan"] = json!(format!("Hai đầu ở hai tỉnh khác nhau: {}. Hỏi lại người dùng có đúng không.", ngo.join(", ")));
        }
        if kieu.is_empty() {
            ra["vi_sao_khong_co_tuyen"] = json!("Tuyến xe buýt chỉ xem được trên bản đồ, hãy mở link.");
            return Ok(ra);
        }
        let diem = |c: &Cho| json!({"lat": c.vi_do, "lon": c.kinh_do});
        let than = json!({"locations": [diem(&a), diem(&b)], "costing": kieu, "language": "vi-VN", "units": "kilometers"});
        let kq = self.goi("Valhalla", Method::POST, &format!("{}/route", self.valhalla), Some(&than)).await;
        let chuyen = kq.as_ref().ok().map(|v| &v["trip"]).filter(|t| t["summary"]["length"].is_number());
        let Some(t) = chuyen else {
            let vi_sao = match &kq {
                Err(e) => e.clone(),
                Ok(v) => {
                    let ma = v["error_code"].as_i64();
                    let cau = v["error"].as_str().unwrap_or("");
                    // 442 và 171 là mã Valhalla cho «không có đường».
                    if !matches!(ma, Some(442 | 171)) && (ma.is_some() || !cau.is_empty()) {
                        format!("dịch vụ tính tuyến từ chối{}: {}", ma.map_or(String::new(), |m| format!(" (mã {m})")), if cau.is_empty() { "không rõ lý do" } else { cau })
                    } else {
                        "không có đường nối hai điểm này".into()
                    }
                }
            };
            ra["vi_sao_khong_co_tuyen"] = json!(format!("Chưa tính được tuyến: {vi_sao}. Mở link để xem trên bản đồ."));
            return Ok(ra);
        };
        let buoc: Vec<String> = t["legs"].as_array().into_iter().flatten().flat_map(|l| l["maneuvers"].as_array().into_iter().flatten()).map(|m| {
            let km = m["length"].as_f64().unwrap_or(0.0);
            let cau = sach(m["instruction"].as_str().unwrap_or(""), 200);
            if km > 0.0 { format!("{} ({})", cau.trim_end_matches('.'), do_dai(km)) } else { cau }
        }).collect();
        let phut = (t["summary"]["time"].as_f64().unwrap_or(0.0) / 60.0).ceil().max(1.0);
        ra["quang_duong"] = json!(do_dai(t["summary"]["length"].as_f64().unwrap_or(0.0)));
        ra["phut"] = json!(phut);
        ra["ghi_chu"] = json!("Thời gian chưa tính tắc đường.");
        ra["so_buoc"] = json!(buoc.len());
        ra["cac_buoc"] = json!(buoc.into_iter().take(BUOC_TOI_DA).collect::<Vec<_>>());
        Ok(ra)
    }
}

fn mot_cho(v: &Value) -> Option<Cho> {
    let so = |k: &str| v[k].as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v[k].as_f64());
    let dc = &v["address"];
    let tinh = ["state", "province", "city"].iter().find_map(|k| dc[*k].as_str()).unwrap_or("");
    let ten = v["display_name"].as_str()?;
    // Mã bưu chính và tên nước ở cuối không giúp ai nhận ra chỗ nào.
    let mut doan: Vec<&str> = ten.split(',').map(str::trim).collect();
    while doan.len() > 1 && doan.last().is_some_and(|d| dc["country"].as_str() == Some("Việt Nam") && (*d == "Việt Nam" || dc["postcode"].as_str() == Some(d))) {
        doan.pop();
    }
    Some(Cho { vi_do: so("lat")?, kinh_do: so("lon")?, ten: sach(&doan.join(", "), 200), tinh: sach(tinh, 60), gan_dung: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_link_google_maps() {
        let d = |s: &str| doc_link(&Url::parse(s).expect("link"));
        let ghim = "https://www.google.com/maps/place/L%C4%83ng+B%C3%A1c/@21.03,105.83,17z/data=!4m6!3d21.0367!4d105.8346?entry=x";
        assert_eq!(d(ghim), Some(Ok((21.0367, 105.8346))), "ghim, không phải tâm màn hình");
        assert_eq!(d("https://www.google.com/maps/@21.03,105.83,17z"), Some(Ok((21.03, 105.83))));
        assert_eq!(d("https://www.google.com/maps/search/?api=1&query=21.5%2C105.5"), Some(Ok((21.5, 105.5))));
        assert_eq!(d("https://www.google.com/maps?q=H%E1%BB%93+T%C3%A2y"), Some(Err("Hồ Tây".into())));
        assert_eq!(d("https://www.google.com/maps/place/H%E1%BB%93+T%C3%A2y/data=abc"), Some(Err("Hồ Tây".into())));
        assert_eq!(d("https://maps.app.goo.gl/AbCd"), None);
        assert_eq!(d("https://www.google.com/maps/place/21.5,105.5/@21.503,105.5,17z"), Some(Ok((21.5, 105.5))), "place trước tâm màn hình");
        for (s, la) in [
            ("https://maps.app.goo.gl/x", true), ("https://www.google.com.vn/maps", true), ("https://maps.google.com/?q=1,2", true),
            ("http://maps.app.goo.gl/x", false), ("https://google.com.ke-xau.vn/maps", false), ("https://google.evil.example/maps", false),
        ] {
            assert_eq!(la_google_maps(&Url::parse(s).expect("link")), la, "{s}");
        }
    }

    #[tokio::test]
    async fn valhalla_tu_choi_thi_noi_dung_ly_do() {
        let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("mở cổng");
        let goc = format!("http://{}", nghe.local_addr().expect("cổng"));
        let app = axum::Router::new().fallback(|than: String| async move {
            let loi = if than.contains("\"auto\"") {
                json!({"error_code": 154, "error": "Path distance exceeds the max distance limit"})
            } else {
                json!({"error_code": 442, "error": "No path could be found for input"})
            };
            (axum::http::StatusCode::BAD_REQUEST, axum::Json(loi))
        });
        tokio::spawn(async move { axum::serve(nghe, app).await });
        let cd = ChiDuong {
            cach: CachGoi { cho_phep_loopback: true, pham_vi: PhamVi::Internet, kiem_tls: true, het_gio: Duration::from_secs(5), tran_byte: 1 << 20 },
            nominatim: goc.clone(),
            photon: goc.clone(),
            valhalla: goc,
            luot_truoc: tokio::sync::Mutex::new(None),
            dem: Mutex::new(Vec::new()),
        };
        for (xe, mong) in [("xe_may", "không có đường nối hai điểm này"), ("o_to", "từ chối (mã 154): Path distance exceeds")] {
            let v = cd.tim_duong("21.5,105.5", "21.6,105.6", xe).await.expect("trả lời");
            assert!(v["vi_sao_khong_co_tuyen"].as_str().is_some_and(|s| s.contains(mong)), "{v}");
        }
    }

    #[test]
    fn toa_do_va_ten_tinh() {
        assert_eq!(toa_do(" 21.02 , 105.8"), Some((21.02, 105.8)));
        for s in ["91,0", "0,181", "NaN,1", "12 Hàng Bài, Hà Nội", "1"] {
            assert_eq!(toa_do(s), None, "{s}");
        }
        assert!(co_nhac("Hồ Tây, ha noi", "Thành phố Hà Nội") && !co_nhac("chợ Bến Thành", "Thành phố Hồ Chí Minh"));
        assert!(co_nhac("đi Hà Nam", "Tỉnh Hà Nam") && !co_nhac("ra Thanh Nam", "Tỉnh Hà Nam"), "so theo từ, không theo chuỗi con");
    }
}
