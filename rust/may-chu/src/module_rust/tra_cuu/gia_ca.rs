//! Giá cả hằng ngày: tỷ giá Vietcombank (dự phòng tham khảo quốc tế), vàng Bảo Tín Minh Châu,
//! xăng dầu Petrolimex qua webgia chép lại. Thiếu nguồn, thời điểm hay đơn vị thì báo không đọc được.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::super::{BoiCanh, doc_web};
use super::{khuon, mot_dong};

const GIU: Duration = Duration::from_secs(300);
const PHO_BIEN: [&str; 10] = ["USD", "EUR", "GBP", "JPY", "AUD", "CNY", "SGD", "HKD", "KRW", "THB"];

pub(super) struct GiaCa {
    loopback: bool,
    vcb: String,
    er: String,
    btmc: String,
    webgia: String,
    dem: Mutex<Vec<(String, Instant, Result<String, String>)>>,
    /// Một lượt tải tại một thời điểm: hai lượt hỏi cùng lúc không cùng xin nguồn, nhất là Vietcombank.
    khoa_tai: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
struct TyGia {
    ma: String,
    ten: String,
    mua: Option<f64>,
    chuyen: Option<f64>,
    ban: Option<f64>,
}

/// `Some(None)`: ô «-» không có giá. `None`: đổi khuôn, không đọc được. Chỉ nhận khuôn đã đo:
/// dấu phẩy ngăn nghìn theo nhóm ba, dấu chấm thập phân một hoặc hai chữ số lẻ.
fn so_vcb(s: &str) -> Option<Option<f64>> {
    let s = s.trim();
    if s == "-" {
        return Some(None);
    }
    let (nguyen, le) = match s.split_once('.') {
        Some((a, b)) if (1..=2).contains(&b.len()) && b.bytes().all(|c| c.is_ascii_digit()) => (a, Some(b)),
        Some(_) => return None,
        None => (s, None),
    };
    let nhom: Vec<&str> = nguyen.split(',').collect();
    let dung = !nguyen.is_empty()
        && nhom.iter().all(|g| !g.is_empty() && g.bytes().all(|c| c.is_ascii_digit()))
        && (nhom.len() == 1 || nhom[0].len() <= 3 && nhom[1..].iter().all(|g| g.len() == 3));
    if !dung {
        return None;
    }
    let chu = match le {
        Some(le) => format!("{}.{le}", nguyen.replace(',', "")),
        None => nguyen.replace(',', ""),
    };
    chu.parse().ok().map(Some)
}

/// Giá nguyên: dấu ngăn nghìn theo nhóm ba, hoặc «-» là không có giá.
fn gia_nguyen(s: &str, dau: char) -> Option<Option<f64>> {
    // «-», «Liên hệ»: cửa hàng không niêm yết giá dòng này, không vì thế mà bỏ cả bảng. Ô trống hay ô có chữ số viết lạ thì vẫn là đổi khuôn.
    if !s.is_empty() && !s.chars().any(|c| c.is_ascii_digit()) {
        return Some(None);
    }
    let nhom: Vec<&str> = s.split(dau).collect();
    let dung = nhom.iter().all(|g| !g.is_empty() && g.bytes().all(|c| c.is_ascii_digit()))
        && (nhom.len() == 1 || nhom[0].len() <= 3 && nhom[1..].iter().all(|g| g.len() == 3));
    dung.then(|| s.replace(dau, "").parse().ok()).flatten().map(Some)
}

fn thuoc(dong: &str, ten: &str) -> String {
    let mut phan = dong.split('>').next().unwrap_or("").split('"');
    while let (Some(khoa), Some(gia_tri)) = (phan.next(), phan.next()) {
        if khoa.trim_start().strip_suffix('=') == Some(ten) {
            return gia_tri.trim().to_string();
        }
    }
    String::new()
}

fn bo_the(s: &str) -> String {
    // Đoạn cắt từ «<td» còn mang thuộc tính của thẻ mở (ví dụ class="text-right">18.630):
    // bỏ phần thuộc tính tới dấu «>» đầu tiên khi nó đứng trước thẻ con đầu tiên.
    let s = match (s.find('>'), s.find('<')) {
        (Some(g), Some(l)) if g < l => &s[g + 1..],
        (Some(g), None) => &s[g + 1..],
        _ => s,
    };
    let mut ra = String::new();
    let mut trong = false;
    for c in s.chars() {
        match c {
            '<' => trong = true,
            '>' => trong = false,
            _ if !trong => ra.push(c),
            _ => {}
        }
    }
    mot_dong(&ra.replace("&nbsp;", " "), 200)
}

fn dinh_dang(n: f64) -> String {
    // Số nhỏ giữ thêm chữ số lẻ kẻo tỷ giá 0,376 thành 0,38 hay kết quả đổi tiền thành 0.
    let so_le = if n != 0.0 && n.abs() < 0.01 { 6 } else if n.abs() < 1.0 { 4 } else { 2 };
    dinh_dang_chu(&format!("{n:.so_le$}"))
}

fn dinh_dang_chu(s: &str) -> String {
    let (nguyen, le) = s.split_once('.').unwrap_or((s, ""));
    let le = le.trim_end_matches('0');
    let mut ra = String::new();
    for (i, c) in nguyen.chars().enumerate() {
        if i > 0 && (nguyen.len() - i) % 3 == 0 && c.is_ascii_digit() {
            ra.push('.');
        }
        ra.push(c);
    }
    if le.is_empty() { ra } else { format!("{ra},{le}") }
}

impl GiaCa {
    pub fn moi(bc: &BoiCanh<'_>) -> Self {
        Self {
            loopback: bc.cho_phep_loopback,
            vcb: bc.goc("https://portal.vietcombank.com.vn"),
            er: bc.goc("https://open.er-api.com"),
            btmc: bc.goc("https://btmc.vn"),
            webgia: bc.goc("https://webgia.com"),
            dem: Mutex::new(Vec::new()),
            khoa_tai: tokio::sync::Mutex::new(()),
        }
    }

    /// Giữ bản đã tải 5 phút, nhất là Vietcombank chỉ xin một lượt mỗi 5 phút.
    /// Lượt tải lỗi cũng được nhớ 5 phút để không xin lại ngay; các lượt tải xếp hàng qua một khoá.
    async fn tai(&self, khoa: &str, url: String) -> Result<String, String> {
        // Bản đệm còn hạn thì trả ngay, không chờ lượt tải nguồn khác đang chạy.
        let doc_dem = |dem: &Vec<(String, Instant, Result<String, String>)>| {
            dem.iter().find(|(k, luc, _)| k == khoa && luc.elapsed() < GIU).map(|(_, _, kq)| kq.clone())
        };
        if let Ok(dem) = self.dem.lock() && let Some(kq) = doc_dem(&dem) {
            return kq;
        }
        let _giu = self.khoa_tai.lock().await;
        if let Ok(dem) = self.dem.lock() && let Some(kq) = doc_dem(&dem) {
            return kq;
        }
        let kq = doc_web::tai(&url, self.loopback).await
            .map(|t| t.chu)
            .map_err(|_| "Không lấy được giá từ nguồn, thử lại sau.".to_string());
        if let Ok(mut dem) = self.dem.lock() {
            dem.retain(|(k, _, _)| k != khoa);
            dem.push((khoa.into(), Instant::now(), kq.clone()));
        }
        kq
    }

    async fn bang_vcb(&self) -> Result<(String, Vec<TyGia>), String> {
        let chu = self.tai("vcb", format!("{}/Usercontrols/TVPortal.TyGia/pXML.aspx", self.vcb)).await?;
        let luc = chu.split_once("<DateTime>").and_then(|(_, s)| s.split("</DateTime>").next()).unwrap_or("").trim();
        // DateTime kiểu tháng/ngày/năm giờ phút giây AM/PM.
        let luc_vn = chrono::NaiveDateTime::parse_from_str(luc, "%m/%d/%Y %I:%M:%S %p")
            .map(|t| t.format("%H:%M %d/%m/%Y").to_string())
            .map_err(|_| "Không đọc được thời điểm cập nhật tỷ giá Vietcombank.".to_string())?;
        let mut ds = Vec::new();
        for dong in chu.split("<Exrate").skip(1).filter(|s| s.starts_with(char::is_whitespace)) {
            let ma = thuoc(dong, "CurrencyCode");
            // Thiếu mã hay thuộc tính giá, hoặc một ô đổi khuôn, là nguồn đổi khuôn: báo lỗi, không bỏ dòng im lặng.
            if ma.is_empty() {
                return Err("Không đọc được bảng tỷ giá Vietcombank.".into());
            }
            let (Some(mua), Some(chuyen), Some(ban)) =
                (so_vcb(&thuoc(dong, "Buy")), so_vcb(&thuoc(dong, "Transfer")), so_vcb(&thuoc(dong, "Sell")))
            else {
                return Err("Không đọc được bảng tỷ giá Vietcombank.".into());
            };
            ds.push(TyGia { ten: mot_dong(&thuoc(dong, "CurrencyName"), 60), mua, chuyen, ban, ma });
        }
        if ds.is_empty() || ds.iter().all(|t| t.mua.is_none() && t.chuyen.is_none() && t.ban.is_none()) {
            return Err("Không đọc được bảng tỷ giá Vietcombank.".into());
        }
        Ok((luc_vn, ds))
    }

    async fn quoc_te(&self) -> Result<(String, serde_json::Map<String, Value>), String> {
        let chu = self.tai("er", format!("{}/v6/latest/USD", self.er)).await?;
        let v: Value = serde_json::from_str(&chu).map_err(|_| "Không đọc được tỷ giá tham khảo quốc tế.".to_string())?;
        if v["result"] != "success" || v["base_code"] != "USD" {
            return Err("Không đọc được tỷ giá tham khảo quốc tế.".into());
        }
        let unix = v["time_last_update_unix"].as_i64().ok_or("Không đọc được thời điểm cập nhật tỷ giá tham khảo quốc tế.")?;
        let luc = chrono::DateTime::from_timestamp(unix, 0)
            .and_then(|t| t.checked_add_signed(chrono::Duration::hours(7)))
            .map(|t| t.format("%H:%M %d/%m/%Y").to_string())
            .ok_or("Không đọc được thời điểm cập nhật tỷ giá tham khảo quốc tế.")?;
        let rates = v["rates"].as_object().filter(|r| !r.is_empty()).ok_or("Không đọc được tỷ giá tham khảo quốc tế.")?;
        Ok((luc, rates.clone()))
    }

    pub async fn ty_gia(&self, ma: &str) -> Result<Value, String> {
        let ma = ma.trim().to_uppercase();
        let (luc, ds) = self.bang_vcb().await?;
        let chon: Vec<&TyGia> = if ma.is_empty() {
            PHO_BIEN.iter().filter_map(|m| ds.iter().find(|t| &t.ma == m)).collect()
        } else {
            ds.iter().filter(|t| t.ma == ma).collect()
        };
        if chon.is_empty() {
            if ma.is_empty() {
                return Err("Không đọc được bảng tỷ giá Vietcombank.".into());
            }
            let (luc, rates) = self.quoc_te().await?;
            let gia = rates.get(&ma).and_then(Value::as_f64).filter(|n| *n > 0.0)
                .ok_or("Không thấy đồng đã hỏi ở Vietcombank lẫn nguồn tham khảo quốc tế.")?;
            let don_vi = format!("1 USD = {} {ma}", dinh_dang_chu(&gia.to_string()));
            return Ok(json!({"ok": true, "nguon": "open.er-api.com (tỷ giá tham khảo quốc tế, không phải giá ngân hàng)",
                "luc_cap_nhat": luc, "don_vi": don_vi, "nguon_ngoai": true,
                "trinh_bay": khuon("💱 TỶ GIÁ THAM KHẢO QUỐC TẾ", &[(don_vi, format!("Cập nhật {luc} giờ Việt Nam"))], "")}));
        }
        let o = |n: Option<f64>| n.map_or_else(|| "không có giá".into(), dinh_dang);
        let muc: Vec<(String, String)> = chon.iter().map(|t| (
            format!("{} ({})", t.ma, t.ten),
            format!("Mua {} · Chuyển khoản {} · Bán {} VNĐ", o(t.mua), o(t.chuyen), o(t.ban)),
        )).collect();
        Ok(json!({"ok": true, "nguon": "Vietcombank", "luc_cap_nhat": luc, "don_vi": "VNĐ cho 1 đơn vị ngoại tệ",
            "ty_gia": chon.iter().map(|t| json!({"ma": t.ma, "ten": t.ten, "mua": t.mua, "chuyen_khoan": t.chuyen, "ban": t.ban})).collect::<Vec<_>>(),
            "nguon_ngoai": true,
            "trinh_bay": khuon("💱 TỶ GIÁ VIETCOMBANK", &muc, &format!("Cập nhật {luc} giờ Việt Nam"))}))
    }

    pub async fn doi_tien(&self, so: f64, tu: &str, sang: &str) -> Result<Value, String> {
        let (tu, sang) = (tu.trim().to_uppercase(), sang.trim().to_uppercase());
        if !so.is_finite() || so < 0.0 || tu.len() != 3 || sang.len() != 3 {
            return Err("Số tiền và mã tiền (3 chữ, ví dụ USD) chưa đúng.".into());
        }
        let (luc, ds) = self.bang_vcb().await?;
        // Chỉ dùng giá chuyển khoản và ghi đúng như vậy; đồng có ở Vietcombank mà ô chuyển khoản
        // là «-» thì báo không có giá, không lấy giá mua/bán hay lén sang nguồn quốc tế.
        let gia_vnd = |ma: &str| -> Result<Option<f64>, String> {
            if ma == "VND" {
                return Ok(Some(1.0));
            }
            match ds.iter().find(|t| t.ma == ma) {
                Some(t) => t.chuyen.map(Some).ok_or_else(|| "Vietcombank không có giá chuyển khoản cho đồng đã hỏi.".to_string()),
                None => Ok(None),
            }
        };
        let (ket, nguon, luc) = match (gia_vnd(&tu)?, gia_vnd(&sang)?) {
            (Some(a), Some(b)) if b > 0.0 => (so * a / b, "Vietcombank (giá chuyển khoản)", luc),
            _ => {
                let (luc, rates) = self.quoc_te().await?;
                let (a, b) = (rates.get(&tu).and_then(Value::as_f64), rates.get(&sang).and_then(Value::as_f64));
                match (a, b) {
                    (Some(a), Some(b)) if a > 0.0 => (so * b / a, "open.er-api.com (tỷ giá tham khảo quốc tế)", luc),
                    _ => return Err("Không thấy tỷ giá của đồng đã hỏi ở các nguồn.".into()),
                }
            }
        };
        if !ket.is_finite() {
            return Err("Số tiền quá lớn để đổi.".into());
        }
        Ok(json!({"ok": true, "so": so, "tu": tu, "sang": sang, "ket_qua": ket, "nguon": nguon, "luc_cap_nhat": luc,
            "don_vi": sang, "nguon_ngoai": true,
            "trinh_bay": khuon("💱 ĐỔI TIỀN", &[(format!("{} {tu} ≈ {} {sang}", dinh_dang(so), dinh_dang(ket)),
                format!("Nguồn {nguon}, cập nhật {luc} giờ Việt Nam"))], "")}))
    }

    pub async fn vang(&self, so_lieu: bool) -> Result<Value, String> {
        let chu = self.tai("btmc", format!("{}/", self.btmc)).await?;
        // Chỉ nhận thẻ table mang lớp đó, không cắt nhầm chữ trong CSS hay script đứng trước bảng.
        let vi_tri = chu.match_indices("<table").map(|(i, _)| i)
            .find(|&i| chu[i..].split('>').next().is_some_and(|the| the.contains("bd_price_home")))
            .ok_or("Không đọc được bảng giá vàng Bảo Tín Minh Châu.")?;
        let sau = &chu[vi_tri..];
        let bang = sau.split("</table>").next().unwrap_or("");
        // Thời điểm và đơn vị chỉ lấy ở phần ngay sau bảng vàng, trước bảng kế tiếp.
        let duoi = sau.split("</table>").nth(1).unwrap_or("").split("<table").next().unwrap_or("");
        let luc = duoi.split_once("Cập nhật lúc").and_then(|(_, s)| {
            let s = bo_the(&s.chars().take(40).collect::<String>());
            // Chỉ chữ số ASCII: chữ số Unicode nhiều byte làm lệch các lát cắt giờ ở dưới.
            let mau = regex::Regex::new(r"[0-9]{2}/[0-9]{2}/[0-9]{4} [0-9]{2}:[0-9]{2}").ok()?;
            mau.find(&s).map(|m| m.as_str().to_string())
        }).ok_or("Không đọc được thời điểm cập nhật giá vàng.")?;
        if !duoi.contains("ĐVT 1 = 1.000 VNĐ") {
            return Err("Không đọc được đơn vị giá vàng.".into());
        }
        let mut muc = Vec::new();
        let mut loai = Vec::new();
        let mut dau = None;
        let mut dau_du = None;
        // Bảng ghi nghìn đồng một chỉ; số liệu cho web là đồng một lượng.
        let dong_luong = |x: Option<f64>| x.map(|x| (x * 10_000.0).round() as i64);
        let sach_ten = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        for dong in bang.split("<tr").skip(1) {
            let o: Vec<String> = dong.split("<td").skip(1)
                .map(|c| bo_the(c.split("</td>").next().unwrap_or("")))
                .collect();
            if o.is_empty() {
                continue;
            }
            if !matches!(o.len(), 4 | 5) {
                return Err("Không đọc được bảng giá vàng Bảo Tín Minh Châu.".into());
            }
            let bon = &o[o.len() - 4..];
            let gia = |s: &str| gia_nguyen(s, if s.contains(',') { ',' } else { '.' });
            let (Some(mua), Some(ban)) = (gia(&bon[2]), gia(&bon[3])) else {
                return Err("Không đọc được bảng giá vàng Bảo Tín Minh Châu.".into());
            };
            if bon[0].is_empty() {
                return Err("Không đọc được bảng giá vàng Bảo Tín Minh Châu.".into());
            }
            if dau.is_none() {
                dau = Some((mua, ban));
            }
            if dau_du.is_none() && mua.is_some() && ban.is_some() {
                dau_du = Some((mua, ban));
            }
            let ham = sach_ten(&bon[1].replace(['(', ')'], " "));
            let ten_loai = if ham.is_empty() { sach_ten(&bon[0]) } else { format!("{} ({ham})", sach_ten(&bon[0])) };
            loai.push(json!({"ten": ten_loai, "mua": dong_luong(mua), "ban": dong_luong(ban)}));
            muc.push((format!("{} ({})", bon[0], bon[1]),
                format!("Mua {} · Bán {} nghìn đồng/chỉ", mua.map_or_else(|| "không có giá".into(), dinh_dang), ban.map_or_else(|| "không có giá".into(), dinh_dang))));
        }
        if muc.is_empty() {
            return Err("Không đọc được bảng giá vàng Bảo Tín Minh Châu.".into());
        }
        let mut ra = json!({"ok": true, "nguon": "Bảo Tín Minh Châu (btmc.vn)", "luc_cap_nhat": luc,
            "don_vi": "nghìn đồng/chỉ (ĐVT 1 = 1.000 VNĐ)", "nguon_ngoai": true,
            "trinh_bay": khuon("🥇 GIÁ VÀNG BẢO TÍN MINH CHÂU", &muc, &format!("Cập nhật {luc}"))});
        if so_lieu {
            let (mua_hang, ban_hang) = dau_du.or(dau).unwrap_or((None, None));
            // `luc` đã đúng khuôn ngày/tháng/năm giờ:phút giờ Việt Nam.
            let luc_rfc = format!("{}-{}-{}T{}:00+07:00", &luc[6..10], &luc[3..5], &luc[0..2], &luc[11..16]);
            ra["hang"] = json!([{"ma": "btmc", "ten": "Bảo Tín Minh Châu", "nguon": "btmc.vn", "luc": luc_rfc,
                "mua": dong_luong(mua_hang), "ban": dong_luong(ban_hang), "hom_qua": null, "loai": loai}]);
        }
        Ok(ra)
    }

    pub async fn xang_dau(&self, so_lieu: bool) -> Result<Value, String> {
        let chu = self.tai("webgia", format!("{}/gia-xang-dau/petrolimex/", self.webgia)).await?;
        // Chỉ đọc bảng có đúng ba cột Sản phẩm, Vùng 1, Vùng 2; thêm cột hay đổi thứ tự là đổi khuôn, báo lỗi.
        let bang = chu.split("<table").skip(1)
            .map(|b| b.split("</table>").next().unwrap_or(""))
            .find(|b| {
                let dau = b.split("<tr").nth(1).unwrap_or("");
                let cot: Vec<String> = dau.split("<th").skip(1)
                    .map(|c| bo_the(c.split("</th>").next().unwrap_or(""))).collect();
                cot == ["Sản phẩm", "Vùng 1", "Vùng 2"]
            })
            .ok_or("Không đọc được bảng giá xăng dầu.")?;
        let mut muc = Vec::new();
        let mut hang_xang = Vec::new();
        for dong in bang.split("<tr").skip(1) {
            let th = dong.split("<th").nth(1).and_then(|s| s.split("</th>").next()).map(bo_the).unwrap_or_default();
            let td: Vec<String> = dong.split("<td").skip(1).map(|c| bo_the(c.split("</td>").next().unwrap_or(""))).collect();
            // Hàng tiêu đề, và hàng ghi chú một ô ở chân bảng («Đơn vị: đồng / lít»).
            if (th == "Sản phẩm" && td.is_empty()) || (th.is_empty() && td.len() == 1) {
                continue;
            }
            if th.is_empty() || td.len() != 2 {
                return Err("Không đọc được bảng giá xăng dầu.".into());
            }
            let (Some(v1), Some(v2)) = (gia_nguyen(&td[0], '.'), gia_nguyen(&td[1], '.')) else {
                return Err("Không đọc được bảng giá xăng dầu.".into());
            };
            hang_xang.push(json!({"ten": th.clone(), "vung1": v1.map(|x| x.round() as i64),
                "vung2": v2.map(|x| x.round() as i64), "ky_truoc": null}));
            muc.push((th, format!("Vùng 1 {} · Vùng 2 {} đồng/lít",
                v1.map_or_else(|| "không có giá".into(), dinh_dang),
                v2.map_or_else(|| "không có giá".into(), dinh_dang))));
        }
        if muc.is_empty() {
            return Err("Không đọc được bảng giá xăng dầu.".into());
        }
        // Ngày chỉ tìm trong chữ hiện của chính bảng giá, không lấy ngày trong thuộc tính hay liên kết.
        let chu_bang = regex::Regex::new(r"<[^>]*>").map(|the| the.replace_all(bang, " ").into_owned()).unwrap_or_default();
        let ngay = regex::Regex::new(r"\d{2}/\d{2}/\d{4}").ok()
            .and_then(|mau| mau.find(&chu_bang).map(|m| m.as_str().to_string()));
        let luc = ngay.clone().unwrap_or_else(|| "trang không ghi ngày áp dụng".into());
        let mut ra = json!({"ok": true, "nguon": "webgia.com chép giá Petrolimex (bên thứ ba, không phải trang Petrolimex)",
            "luc_cap_nhat": luc, "don_vi": "đồng/lít", "nguon_ngoai": true,
            "trinh_bay": khuon("⛽ GIÁ XĂNG DẦU PETROLIMEX", &muc, &format!("Nguồn webgia.com chép lại; {luc}"))});
        if so_lieu {
            ra["xang"] = json!(hang_xang);
        }
        Ok(ra)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn gio_vang_chu_so_unicode_khong_lam_hong_luot() {
        use axum::{Router, routing::get};
        let may = tokio::net::TcpListener::bind(("localhost", 0)).await.expect("máy giả");
        let goc = format!("http://{}", may.local_addr().expect("địa chỉ máy giả"));
        let app = Router::new().route("/", get(|| async {
            "<table class=\"bd_price_home\"><tr><td>Vàng thử</td><td>9999</td><td>10.000</td><td>10.100</td></tr></table>\
             <p>Cập nhật lúc ٠٢/٠١/٢٠٢٦ ١٨:٣٠ 02/01/2026 18:30 ĐVT 1 = 1.000 VNĐ</p>"
        }));
        let viec = tokio::spawn(async move { axum::serve(may, app).await.expect("phục vụ máy giả") });
        let gia = GiaCa {
            loopback: true, vcb: String::new(), er: String::new(), btmc: goc, webgia: String::new(),
            dem: Mutex::new(Vec::new()), khoa_tai: tokio::sync::Mutex::new(()),
        };
        let v = gia.vang(true).await.expect("giá vàng");
        viec.abort();
        assert_eq!(v["luc_cap_nhat"], "02/01/2026 18:30");
        assert_eq!(v["hang"][0]["luc"], "2026-01-02T18:30:00+07:00");
    }
}
