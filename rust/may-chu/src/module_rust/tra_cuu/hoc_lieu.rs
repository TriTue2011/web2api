//! Tra Wikipedia và bài báo khoa học trên arXiv, không cần khoá.

use std::time::Duration;

use reqwest::{Method, Url};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio::time::Instant;

use super::super::{BoiCanh, CachGoi, PhamVi, doc_web, goi_http};
use super::{TRICH_DAI, khuon, mot_dong};

const LOI_WIKI: &str = "Không lấy được bài từ Wikipedia, thử lại sau.";
const LOI_ARXIV: &str = "Không lấy được bài từ arXiv, thử lại sau.";

/// Các lượt hỏi arXiv cách nhau ít nhất ba giây, kể cả khi cài lại module.
static LUOT_ARXIV: Mutex<Option<Instant>> = Mutex::const_new(None);

pub(super) struct HocLieu {
    cach: CachGoi,
    vi: String,
    en: String,
    arxiv: String,
}

struct Bai {
    ten: String,
    mo_dau: String,
    dia_chi: String,
    dinh_huong: bool,
    /// Tên người dùng gõ khi Wikipedia đổi hướng sang bài này.
    doi_huong_tu: Option<String>,
}

fn khong_thay(nguon: &str) -> Value {
    json!({"ok": true, "nguon_ngoai": true, "trinh_bay": khuon(nguon, &[], "Không thấy bài phù hợp.")})
}

/// Wikipedia coi dấu cách và gạch dưới như nhau, tự viết hoa chữ đầu; gộp dấu cách/gạch dưới lặp và chuẩn hoá NFC.
fn ten_bai(s: &str) -> String {
    let nfc = icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(s);
    let ten = nfc.replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chu = ten.chars();
    match chu.next() {
        // Chữ mà dạng hoa dài hơn một ký tự (ß thành SS) thì giữ nguyên, kẻo thành tên bài khác.
        Some(dau) if dau.to_uppercase().count() == 1 => dau.to_uppercase().chain(chu).collect(),
        Some(dau) => std::iter::once(dau).chain(chu).collect(),
        None => String::new(),
    }
}

/// Giải mã phần trăm trong một đoạn đường dẫn để so tên bài sau chuyển hướng.
fn giai_ma_duong(s: &str) -> String {
    let b = s.as_bytes();
    let mut ra = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() && let (Some(a), Some(c)) = (hex(b[i + 1]), hex(b[i + 2])) {
            ra.push((a * 16 + c) as u8);
            i += 3;
        } else {
            ra.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&ra).into_owned()
}

/// Câu hỏi arXiv: cụm trong ngoặc kép giữ nguyên thành một điều kiện, từ lẻ mỗi từ một điều kiện, nối bằng AND.
/// arXiv đọc ngoặc đơn là cú pháp và coi `"SU 2"` như `"SU(2)"` (đo 27/12/2026). Dấu câu đứng một mình không phải điều kiện.
fn hoi_arxiv(hoi: &str) -> String {
    let co_chu = |s: &str| s.chars().any(char::is_alphanumeric);
    let sach = hoi.replace(['(', ')'], " ");
    let mut phan = Vec::new();
    let mut con = sach.as_str();
    loop {
        con = con.trim_start();
        if con.is_empty() {
            break;
        }
        if let Some(sau) = con.strip_prefix('"') {
            match sau.find('"') {
                Some(i) => {
                    let cum = sau[..i].split_whitespace().collect::<Vec<_>>().join(" ");
                    if co_chu(&cum) {
                        phan.push(format!("all:\"{cum}\""));
                    }
                    con = &sau[i + 1..];
                }
                None => {
                    // Ngoặc kép lẻ: bỏ dấu, phần còn lại xét như từ thường.
                    con = sau;
                }
            }
        } else {
            let i = con.find(|c: char| c.is_whitespace() || c == '"').unwrap_or(con.len());
            if co_chu(&con[..i]) {
                phan.push(format!("all:{}", &con[..i]));
            }
            con = &con[i..];
        }
    }
    phan.join(" AND ")
}

fn doc_atom(xml: &str, so: usize) -> Option<Vec<(String, String)>> {
    let d = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}').trim_start()).ok()?;
    let goc = d.root_element();
    if !goc.has_tag_name("feed") {
        return None;
    }
    let mut muc = Vec::new();
    for n in goc.children().filter(|n| n.has_tag_name("entry")).take(so) {
        let truong = |ten: &str| n.children().find(|c| c.has_tag_name(ten)).and_then(|c| c.text()).map(str::trim);
        let ten = mot_dong(truong("title")?, 400);
        let ngay = chrono::DateTime::parse_from_rfc3339(truong("published")?).ok()?.date_naive();
        let tom_tat = mot_dong(truong("summary")?, 600);
        let mut dia_chi = Url::parse(truong("id")?).ok()?;
        if !matches!(dia_chi.scheme(), "http" | "https") || dia_chi.host_str() != Some("arxiv.org")
            || !dia_chi.username().is_empty() || dia_chi.password().is_some() || dia_chi.port().is_some()
            || !dia_chi.path().strip_prefix("/abs/").is_some_and(|ma| !ma.is_empty())
            || dia_chi.query().is_some() || dia_chi.fragment().is_some()
        {
            return None;
        }
        dia_chi.set_scheme("https").ok()?;
        let tac_gia: Vec<String> = n.children().filter(|c| c.has_tag_name("author"))
            .filter_map(|a| a.children().find(|c| c.has_tag_name("name")).and_then(|c| c.text()))
            .map(|s| mot_dong(s, 120)).filter(|s| !s.is_empty()).take(4).collect();
        if ten.is_empty() || tom_tat.is_empty() || tac_gia.is_empty() {
            return None;
        }
        let mut tac_gia_hien = tac_gia[..tac_gia.len().min(3)].join(", ");
        if tac_gia.len() > 3 {
            tac_gia_hien += " và cộng sự";
        }
        muc.push((format!("{ten} ({tac_gia_hien}, {ngay})"), format!("{tom_tat} — {dia_chi}")));
    }
    Some(muc)
}

impl HocLieu {
    pub fn moi(bc: &BoiCanh<'_>) -> Self {
        Self {
            cach: CachGoi {
                cho_phep_loopback: bc.cho_phep_loopback,
                pham_vi: PhamVi::Internet,
                kiem_tls: true,
                het_gio: Duration::from_secs(12),
                tran_byte: 1 << 20,
            },
            vi: bc.goc("https://vi.wikipedia.org"),
            en: bc.goc("https://en.wikipedia.org"),
            arxiv: bc.goc("https://export.arxiv.org"),
        }
    }

    fn wikipedia(&self, tieng: Option<&Value>) -> Result<(&str, &'static str), String> {
        match tieng {
            None => Ok((&self.vi, "vi.wikipedia.org")),
            Some(Value::String(t)) if t == "vi" => Ok((&self.vi, "vi.wikipedia.org")),
            Some(Value::String(t)) if t == "en" => Ok((&self.en, "en.wikipedia.org")),
            _ => Err("Wikipedia chỉ hỗ trợ tiếng Việt (vi) và tiếng Anh (en).".into()),
        }
    }

    async fn goi_wiki(&self, url: Url) -> Result<Option<Value>, String> {
        let gan = |y: reqwest::RequestBuilder| y.header("user-agent", concat!("web2api/", env!("CARGO_PKG_VERSION")));
        let t = tokio::time::timeout(self.cach.het_gio, goi_http(self.cach, Method::GET, url.as_str(), gan))
            .await.map_err(|_| LOI_WIKI)?.map_err(|_| LOI_WIKI)?;
        match t.ma {
            200 => Ok(Some(t.json())),
            404 => Ok(None),
            _ => Err(LOI_WIKI.into()),
        }
    }

    async fn mo_dau(&self, goc: &str, may: &str, ten: &str) -> Result<Option<Bai>, String> {
        if ten.is_empty() || matches!(ten, "." | "..") || ten.chars().any(char::is_control) {
            return Err("Tiêu đề bài không hợp lệ.".into());
        }
        let ten = ten_bai(ten);
        let mut url = Url::parse(&format!("{goc}/api/rest_v1/page/summary")).map_err(|_| LOI_WIKI)?;
        url.path_segments_mut().map_err(|_| LOI_WIKI)?.push(&ten.replace(' ', "_"));
        // Tên đổi hướng được Wikipedia chuyển hướng sang bài đích; doc_web theo chuyển hướng và trả địa chỉ cuối.
        let t = match doc_web::tai(url.as_str(), self.cach.cho_phep_loopback).await {
            Ok(t) => t,
            Err(e) if e.contains("HTTP 404") => return Ok(None),
            Err(_) => return Err(LOI_WIKI.into()),
        };
        let v: Value = serde_json::from_str(&t.chu).map_err(|_| LOI_WIKI)?;
        let tieu_de = v["title"].as_str().ok_or(LOI_WIKI)?;
        let cuoi = t.url.path_segments().and_then(|mut ds| ds.next_back()).map(giai_ma_duong).unwrap_or_default();
        // Tiêu đề khác chỉ nhận khi có chuyển hướng thật tới bài đích, hoặc Wikipedia xác nhận tên đã gõ;
        // khác hẳn mà không có xác nhận thì coi như không thấy, không lấy bài gần đúng.
        let doi_huong_tu = if ten_bai(tieu_de) == ten {
            None
        } else if ten_bai(&cuoi) != ten
            || v["titles"]["normalized"].as_str().is_some_and(|t| ten_bai(t) == ten)
            || v["normalizedtitle"].as_str().is_some_and(|t| ten_bai(t) == ten)
        {
            Some(mot_dong(&ten, 400))
        } else {
            return Ok(None);
        };
        let dinh_huong = match v["type"].as_str() {
            Some("standard") => false,
            Some("disambiguation") => true,
            _ => return Err(LOI_WIKI.into()),
        };
        let dia_chi = Url::parse(v["content_urls"]["desktop"]["page"].as_str().ok_or(LOI_WIKI)?).map_err(|_| LOI_WIKI)?;
        if dia_chi.scheme() != "https" || dia_chi.host_str() != Some(may) || !dia_chi.username().is_empty()
            || dia_chi.password().is_some() || dia_chi.port().is_some() || !dia_chi.path().starts_with("/wiki/")
        {
            return Err(LOI_WIKI.into());
        }
        let ten = mot_dong(tieu_de, 400);
        let mo_dau = mot_dong(v["extract"].as_str().ok_or(LOI_WIKI)?, 6000);
        if ten.is_empty() || mo_dau.is_empty() {
            return Err(LOI_WIKI.into());
        }
        Ok(Some(Bai { ten, mo_dau, dia_chi: dia_chi.into(), dinh_huong, doi_huong_tu }))
    }

    pub async fn bach_khoa(&self, hoi: &str, tieng: Option<&Value>) -> Result<Value, String> {
        let (goc, may) = self.wikipedia(tieng)?;
        if hoi.is_empty() {
            return Err("Chưa có điều cần tìm.".into());
        }
        let url = Url::parse_with_params(&format!("{goc}/w/api.php"), &[
            ("action", "query"), ("list", "search"), ("srsearch", hoi), ("srlimit", "5"), ("format", "json"), ("formatversion", "2"),
        ]).map_err(|_| LOI_WIKI)?;
        let v = self.goi_wiki(url).await?.ok_or(LOI_WIKI)?;
        let ds = v["query"]["search"].as_array().ok_or(LOI_WIKI)?;
        let Some(dau) = ds.first() else {
            return Ok(khong_thay("Wikipedia"));
        };
        let mut muc = Vec::new();
        for b in ds.iter().take(5) {
            let ten = mot_dong(b["title"].as_str().ok_or(LOI_WIKI)?, 400);
            let trich = mot_dong(&doc_web::chu_chinh(b["snippet"].as_str().ok_or(LOI_WIKI)?).1, TRICH_DAI);
            if ten.is_empty() {
                return Err(LOI_WIKI.into());
            }
            muc.push((ten, trich));
        }
        // Đọc mở đầu hỏng thì vẫn trả danh sách đã tìm được, chỉ báo rõ phần còn thiếu.
        let mo_dau = match self.mo_dau(goc, may, dau["title"].as_str().ok_or(LOI_WIKI)?).await {
            Ok(Some(b)) => {
                let loai = if b.dinh_huong { "Trang định hướng" } else { "Mở đầu bài đầu tiên" };
                let doi = b.doi_huong_tu.as_ref().map_or(String::new(), |t| format!(" («{t}» đổi hướng tới «{}»)", b.ten));
                format!("{loai}{doi}: {} — {}", b.mo_dau, b.dia_chi)
            }
            Ok(None) => "Không thấy đúng bài đầu tiên để đọc phần mở đầu.".into(),
            Err(_) => "Chưa đọc được phần mở đầu của bài đầu tiên, thử lại sau.".into(),
        };
        Ok(json!({"ok": true, "nguon_ngoai": true, "trinh_bay": khuon("Wikipedia", &muc, &mo_dau)}))
    }

    pub async fn doc_bai(&self, ten: &str, tieng: Option<&Value>) -> Result<Value, String> {
        let (goc, may) = self.wikipedia(tieng)?;
        let Some(b) = self.mo_dau(goc, may, ten).await? else {
            return Ok(khong_thay("Wikipedia"));
        };
        let nhan = if b.dinh_huong { "Wikipedia — Trang định hướng" } else { "Wikipedia" };
        let muc = [(b.ten.clone(), b.mo_dau.clone())];
        let goi_y = match &b.doi_huong_tu {
            Some(t) => format!("«{t}» đổi hướng tới bài này. {}", b.dia_chi),
            None => b.dia_chi.clone(),
        };
        Ok(json!({"ok": true, "nguon_ngoai": true, "tieu_de": b.ten, "mo_dau": b.mo_dau, "dia_chi": b.dia_chi,
            "doi_huong_tu": b.doi_huong_tu, "trinh_bay": khuon(nhan, &muc, &goi_y)}))
    }

    pub async fn nghien_cuu(&self, hoi: &str, so: usize) -> Result<Value, String> {
        let cau = hoi_arxiv(hoi);
        if cau.is_empty() {
            return Err("Chưa có điều cần tìm.".into());
        }
        if !(1..=10).contains(&so) {
            return Err("Số bài phải từ 1 đến 10.".into());
        }
        let url = Url::parse_with_params(&format!("{}/api/query", self.arxiv), &[
            ("search_query", cau), ("max_results", so.to_string()),
        ]).map_err(|_| LOI_ARXIV)?;
        // Đặt chỗ lượt hỏi cách nhau ba giây rồi nhả khoá ngay: lượt chậm không chặn hàng đợi,
        // và lượt bị huỷ giữa chừng vẫn giữ chỗ đã đặt nên lượt sau không hỏi sớm hơn ba giây.
        let bat_dau = {
            let mut luot = LUOT_ARXIV.lock().await;
            let bay_gio = Instant::now();
            let bat_dau = luot.map_or(bay_gio, |truoc| truoc.max(bay_gio));
            *luot = Some(bat_dau + Duration::from_secs(3));
            bat_dau
        };
        tokio::time::sleep_until(bat_dau).await;
        let t = doc_web::tai(url.as_str(), self.cach.cho_phep_loopback).await.map_err(|_| LOI_ARXIV)?;
        let muc = doc_atom(&t.chu, so).ok_or(LOI_ARXIV)?;
        if muc.is_empty() {
            return Ok(khong_thay("arXiv"));
        }
        Ok(json!({"ok": true, "nguon_ngoai": true, "trinh_bay": khuon("arXiv", &muc, "")}))
    }
}
