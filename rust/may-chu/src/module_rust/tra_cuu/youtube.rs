//! Lời thoại YouTube: đọc `captionTracks` trên trang xem, tải phụ đề dạng json3.
//! Chỉ gọi trang xem và địa chỉ phụ đề chính danh sách đó trả về; lời thoại là dữ liệu không tin cậy.

use std::time::Duration;

use serde_json::Value;

use super::super::{BoiCanh, doc_web};

pub(super) struct YouTube {
    /// Gốc thay thế khi kiểm thử bằng máy giả; thật thì trống, gọi thẳng YouTube.
    goc: Option<String>,
    cho_phep_loopback: bool,
}

impl YouTube {
    pub(super) fn moi(bc: &BoiCanh<'_>) -> Self {
        Self {
            goc: bc.cau_hinh.get("goc_thu").and_then(Value::as_str).map(|s| s.trim_end_matches('/').to_string()),
            cho_phep_loopback: bc.cho_phep_loopback,
        }
    }

    /// Lời thoại kèm mốc thời gian của một video, thành trang để trả theo khúc.
    pub(super) async fn doc(&self, lien_ket: &str) -> Result<(doc_web::Trang, bool), String> {
        let ma = ma_youtube(lien_ket).ok_or("Liên kết không phải video YouTube.")?;
        let trang_xem = match &self.goc {
            Some(goc) => format!("{goc}/watch?v={ma}"),
            None => format!("https://www.youtube.com/watch?v={ma}"),
        };
        let tho = doc_web::tai(&trang_xem, self.cho_phep_loopback).await
            .map_err(|_| "Trang xem YouTube bị chặn hoặc không mở được, thử lại sau.".to_string())?;
        self.kiem_may_cuoi(&tho.url)?;
        // Chỉ trạng thái phát OK xác nhận video xem được.
        let trang_thai = trang_thai_phat(&tho.chu);
        if trang_thai.as_deref() == Some("LOGIN_REQUIRED") {
            // Máy chủ bị nghi là bot cũng ra trạng thái này, không hẳn video riêng tư hay hỏng.
            return Err("YouTube không cho xem video này: có thể máy chủ bị chặn vì bị nghi là bot, hoặc video cần đăng nhập, nên chưa biết có phụ đề hay không.".into());
        }
        if trang_thai.as_deref().is_some_and(|s| s != "OK") {
            return Err("YouTube không cho xem video này (video không xem được), nên chưa biết có phụ đề hay không.".into());
        }
        let ds = caption_tracks(&tho.chu)
            .map_err(|_| "Phụ đề của video hỏng: danh sách phụ đề trên trang xem không đọc được.".to_string())?;
        if ds.is_none() && trang_thai.is_none() {
            return Err("Trang xem YouTube bị chặn hoặc thiếu trạng thái phát, chưa biết có phụ đề hay không.".into());
        }
        let Some(ds) = ds.filter(|ds| !ds.is_empty()) else {
            return Err("Video này không có phụ đề để đọc.".into());
        };
        let ten_video = tieu_de(&tho.chu);
        // Ưu tiên tiếng Việt thủ công, rồi tiếng Việt tự động, rồi ngôn ngữ khác (thủ công trước).
        let diem = |t: &Value| {
            let vi = t["languageCode"].as_str().is_some_and(|l| l == "vi" || l.starts_with("vi-"));
            let tu_dong = t["kind"].as_str() == Some("asr");
            (!vi, tu_dong)
        };
        let chon = ds.iter().min_by_key(|t| diem(t)).ok_or("Video này không có phụ đề để đọc.")?;
        let dia_chi = chon["baseUrl"].as_str().ok_or("Phụ đề của video hỏng: thiếu địa chỉ tải.")?;
        let dia_chi = self.kiem_dia_chi_phu_de(dia_chi)?;
        let phu_de = tokio::time::timeout(Duration::from_secs(20), tai_phu_de(&dia_chi)).await
            .map_err(|_| "Không tải được phụ đề của video: hết giờ.")??;
        if phu_de.trim().is_empty() {
            return Err("YouTube trả phụ đề trống, có thể địa chỉ phụ đề đòi xác thực nên bị chặn.".into());
        }
        let (chu, thieu) = loi_thoai(&phu_de).ok_or("Phụ đề của video hỏng, không đọc được lời thoại.")?;
        if chu.trim().is_empty() {
            if thieu {
                return Err("Phụ đề của video hỏng, lời thoại có thể thiếu.".into());
            }
            return Err("Phụ đề của video trống, không có lời thoại.".into());
        }
        Ok((doc_web::Trang {
            url: format!("https://www.youtube.com/watch?v={ma}"),
            tieu_de: ten_video,
            chu,
        }, thieu))
    }

    /// Sau chuyển hướng vẫn phải ở máy YouTube, hoặc máy giả khi kiểm thử.
    fn kiem_may_cuoi(&self, u: &reqwest::Url) -> Result<(), String> {
        let may = u.host_str().unwrap_or("");
        let may_gia = self.goc.as_deref().and_then(|g| reqwest::Url::parse(g).ok())
            .is_some_and(|g| g.host_str() == Some(may) && g.port() == u.port());
        if may_gia || u.scheme() == "https" && (may == "youtube.com" || may.ends_with(".youtube.com")) {
            Ok(())
        } else {
            Err("Trang xem YouTube bị chặn hoặc chuyển hướng ra ngoài YouTube.".into())
        }
    }

    /// Chỉ gọi máy YouTube, hoặc máy giả khi kiểm thử; địa chỉ lạ trong trang là phụ đề hỏng.
    fn kiem_dia_chi_phu_de(&self, dia_chi: &str) -> Result<String, String> {
        let u = reqwest::Url::parse(dia_chi).map_err(|_| "Phụ đề của video hỏng: địa chỉ không hợp lệ.".to_string())?;
        if !u.username().is_empty() || u.password().is_some() {
            return Err("Phụ đề của video hỏng: địa chỉ không hợp lệ.".into());
        }
        let may = u.host_str().unwrap_or("");
        let may_gia = self.cho_phep_loopback && self.goc.as_deref().and_then(|g| reqwest::Url::parse(g).ok())
            .is_some_and(|g| g.origin() == u.origin() && may.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()));
        if !may_gia && (u.scheme() != "https" || may != "youtube.com" && !may.ends_with(".youtube.com")) {
            return Err("Phụ đề của video hỏng: địa chỉ ngoài YouTube.".into());
        }
        // Ép dạng json3, bỏ tham số fmt cũ nếu có.
        let mut u = u;
        let cap: Vec<(String, String)> = u.query_pairs()
            .filter(|(k, _)| k != "fmt").map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
        u.query_pairs_mut().clear().extend_pairs(cap.iter().map(|(k, v)| (k, v))).append_pair("fmt", "json3");
        Ok(u.into())
    }
}

/// Chỉ tải đúng địa chỉ phụ đề đã kiểm, không theo chuyển hướng.
async fn tai_phu_de(dia_chi: &str) -> Result<String, String> {
    let loi = "Không tải được phụ đề của video, thử lại sau.";
    let khach = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|_| loi)?;
    let mut tra = khach.get(dia_chi)
        .header(reqwest::header::USER_AGENT, "Mozilla/5.0 (compatible; web2api)")
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send().await.map_err(|_| loi)?;
    if tra.status().is_redirection() {
        return Err("Không tải được phụ đề: địa chỉ phụ đề chuyển hướng.".into());
    }
    if !tra.status().is_success() {
        return Err(loi.into());
    }
    let qua_lon = "Phụ đề lớn hơn mức cho phép.";
    if tra.content_length().is_some_and(|n| n > doc_web::TRAN_BYTE as u64) {
        return Err(qua_lon.into());
    }
    let mut than = Vec::new();
    while let Some(khuc) = tra.chunk().await.map_err(|_| loi)? {
        if khuc.len() > doc_web::TRAN_BYTE - than.len() {
            return Err(qua_lon.into());
        }
        than.extend_from_slice(&khuc);
    }
    String::from_utf8(than).map_err(|_| "Phụ đề của video hỏng, không đọc được chữ.".into())
}

/// Giá trị `status` ngay trong `playabilityStatus` của trang xem, không quét chữ ở nơi khác.
fn trang_thai_phat(chu: &str) -> Option<String> {
    let (_, sau) = chu.split_once("\"playabilityStatus\"")?;
    let sau = sau.trim_start().strip_prefix(':')?;
    let khoi = serde_json::Deserializer::from_str(sau).into_iter::<Value>().next()?.ok()?;
    khoi["status"].as_str().map(str::to_owned)
}

/// Tên video từ `videoDetails` trên trang xem, không có thì lấy thẻ tiêu đề; chữ lạ thì để trống.
fn tieu_de(chu: &str) -> String {
    let tu_json = chu.find("\"videoDetails\":").and_then(|dau| {
        let sau = &chu[dau..];
        let mo = sau.find("\"title\":\"")? + "\"title\":".len();
        let mut thoat = false;
        for (i, c) in sau[mo..].char_indices().skip(1) {
            match c {
                _ if thoat => thoat = false,
                '\\' => thoat = true,
                '"' => return serde_json::from_str::<String>(&sau[mo..=mo + i]).ok(),
                _ => {}
            }
        }
        None
    });
    let ten = tu_json.or_else(|| {
        let mo = chu.find("<title>")? + "<title>".len();
        let dong = chu[mo..].find("</title>")? + mo;
        Some(chu[mo..dong].trim().trim_end_matches(" - YouTube").to_string())
    });
    ten.map(|t| super::mot_dong(&t, 300)).unwrap_or_default()
}

/// Mã 11 ký tự của một video, từ chính mã đó hoặc từ link, như `ma_youtube` ở module youtube.
fn ma_youtube(s: &str) -> Option<String> {
    let s = s.trim();
    let dung = |m: &str| m.len() == 11 && m.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if dung(s) {
        return Some(s.into());
    }
    // Link dán thiếu https:// vẫn nhận, như cách doc_web tự thêm.
    let day = if s.contains("://") { s.to_string() } else { format!("https://{s}") };
    let u = reqwest::Url::parse(&day).ok()?;
    let may = u.host_str()?;
    let doan: Vec<&str> = u.path_segments()?.collect();
    let ma = match (may, doan.as_slice()) {
        ("youtu.be", [m, ..]) => m.to_string(),
        _ if may != "youtube.com" && !may.ends_with(".youtube.com")
            && may != "youtube-nocookie.com" && !may.ends_with(".youtube-nocookie.com") => return None,
        (_, ["watch"]) => u.query_pairs().find(|(k, _)| k == "v")?.1.into_owned(),
        (_, ["shorts" | "embed" | "live" | "v", m, ..]) => m.to_string(),
        _ => return None,
    };
    dung(&ma).then_some(ma)
}

/// Danh sách `captionTracks` trong trang xem: `Ok(None)` là không có, `Err` là có mà hỏng.
fn caption_tracks(chu: &str) -> Result<Option<Vec<Value>>, ()> {
    let Some(dau) = chu.find("\"captionTracks\":") else { return Ok(None) };
    let sau = &chu[dau + "\"captionTracks\":".len()..];
    // Giá trị phải là mảng ngay sau dấu hai chấm; null hay kiểu khác là hỏng, không lấy mảng của trường sau.
    let mo = sau.len() - sau.trim_start().len();
    if !sau[mo..].starts_with('[') {
        return Err(());
    }
    // Cắt đúng mảng, tôn trọng chuỗi và dấu thoát.
    let (mut sau_do, mut trong_chu, mut thoat) = (0i32, false, false);
    for (i, c) in sau[mo..].char_indices() {
        match c {
            _ if thoat => thoat = false,
            '\\' if trong_chu => thoat = true,
            '"' => trong_chu = !trong_chu,
            '[' if !trong_chu => sau_do += 1,
            ']' if !trong_chu => {
                sau_do -= 1;
                if sau_do == 0 {
                    return serde_json::from_str::<Vec<Value>>(&sau[mo..=mo + i]).map(Some).map_err(|_| ());
                }
            }
            _ => {}
        }
    }
    Err(())
}

/// Ghép phụ đề json3 thành các dòng «[phút:giây] lời thoại», báo nếu phải bỏ sự kiện hỏng.
fn loi_thoai(chu: &str) -> Option<(String, bool)> {
    let v: Value = serde_json::from_str(chu).ok()?;
    let mut dong = Vec::new();
    let mut thieu = false;
    'su_kien: for su_kien in v["events"].as_array()? {
        let Some(muc) = su_kien.as_object() else {
            thieu = true;
            continue;
        };
        // Sự kiện định dạng cửa sổ có thể không có lời.
        let Some(doan) = muc.get("segs") else { continue };
        let Some(doan) = doan.as_array() else {
            thieu = true;
            continue;
        };
        let mut loi = String::new();
        for d in doan {
            let Some(chu) = d["utf8"].as_str() else {
                thieu = true;
                continue 'su_kien;
            };
            loi.push_str(chu);
        }
        let loi = doc_web::sach_chu(&loi.replace('\n', " "));
        if loi.is_empty() {
            continue;
        }
        // Không tự gán 00:00 khi mốc giờ hỏng.
        let Some(moc) = su_kien["tStartMs"].as_u64() else {
            thieu = true;
            continue;
        };
        let giay = moc / 1000;
        dong.push(format!("[{:02}:{:02}] {loi}", giay / 60, giay % 60));
    }
    Some((dong.join("\n"), thieu))
}
