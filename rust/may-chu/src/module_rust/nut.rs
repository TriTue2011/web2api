//! Đọc bộ lưu điện qua NUT (`upsd`, cổng 3493, lệnh `LIST VAR`) và quyết định lúc nào cần báo. Chỉ đọc, không đăng nhập.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::sach;

const HET_GIO: Duration = Duration::from_secs(5);
const DOC_TOI_DA: usize = 64 * 1024;
/// Chạy pin liên tục chừng này giây mới báo: điện chớp vài giây thì im.
const XAC_NHAN_MAT: i64 = 10;
/// Không đọc được bộ lưu điện chừng này giây thì báo, kẻo lần mất điện sau im lặng.
const MAT_DOC: i64 = 180;

pub(super) type Bien = BTreeMap<String, String>;

pub(super) fn ten_ups_hop_le(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub(super) async fn doc(ups: &str, may: SocketAddr) -> Result<Bien, String> {
    let viec = async {
        let mut s = TcpStream::connect(may).await.map_err(|_| "không nối được tới máy chủ NUT")?;
        s.write_all(format!("LIST VAR {ups}\n").as_bytes()).await.map_err(|_| "máy chủ NUT ngắt kết nối")?;
        let het = format!("END LIST VAR {ups}\n");
        let mut ra = Vec::new();
        let mut dem = [0_u8; 4096];
        while !ra.ends_with(het.as_bytes()) {
            let n = s.read(&mut dem).await.map_err(|_| "máy chủ NUT ngắt kết nối")?;
            if n == 0 || ra.len() + n > DOC_TOI_DA {
                return Err("máy chủ NUT trả lời dở dang".to_string());
            }
            ra.extend_from_slice(&dem[..n]);
            if ra.starts_with(b"ERR ") && ra.ends_with(b"\n") {
                return Err(match String::from_utf8_lossy(&ra[4..]).trim() {
                    "UNKNOWN-UPS" => format!("máy chủ NUT không có bộ lưu điện tên «{ups}»"),
                    "ACCESS-DENIED" => "máy chủ NUT không cho máy này đọc".into(),
                    e => format!("máy chủ NUT báo lỗi {}", sach(e, 60)),
                });
            }
        }
        Ok(ra)
    };
    let tho = tokio::time::timeout(HET_GIO, viec).await.map_err(|_| "máy chủ NUT không trả lời kịp")??;
    let dau = format!("VAR {ups} ");
    Ok(String::from_utf8_lossy(&tho)
        .lines()
        .filter_map(|d| d.strip_prefix(&dau)?.split_once(' '))
        .map(|(k, v)| (sach(k, 60), sach(v.trim().trim_matches('"'), 100)))
        .collect())
}

/// Những gì phải nhớ giữa các lần đọc, cả khi máy chủ khởi động lại vì chính lần mất điện đó.
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct So {
    pub pin_tu: Option<i64>,
    pub da_bao_mat: bool,
    pub da_bao_yeu: bool,
    pub da_bao_tat: bool,
    pub mat_doc_tu: Option<i64>,
    pub da_bao_mat_doc: bool,
}

fn gio(ts: i64, mui: chrono_tz::Tz) -> String {
    chrono::DateTime::from_timestamp(ts, 0).map(|t| t.with_timezone(&mui).format("%H:%M %d/%m").to_string()).unwrap_or_default()
}

fn pin(d: &Bien) -> String {
    d.get("battery.charge").map(|p| format!(", pin còn {p}%")).unwrap_or_default()
}

/// Một lần đọc: sửa sổ, trả các tin cần báo.
pub(super) fn buoc(so: &mut So, d: Option<&Bien>, luc: i64, mui: chrono_tz::Tz) -> Vec<String> {
    let mut tin = Vec::new();
    let co: Vec<&str> = d.and_then(|d| d.get("ups.status")).map(|s| s.split_whitespace().collect()).unwrap_or_default();
    let Some(d) = d.filter(|_| co.contains(&"OB") || co.contains(&"OL")) else {
        let tu = *so.mat_doc_tu.get_or_insert(luc);
        if luc - tu >= MAT_DOC && !so.da_bao_mat_doc {
            so.da_bao_mat_doc = true;
            let (loi, kiem) = if co.is_empty() {
                ("Không đọc được bộ lưu điện", "máy chạy NUT")
            } else {
                ("Bộ lưu điện không cho biết đang dùng điện lưới hay pin", "bộ lưu điện")
            };
            tin.push(format!("⚠️ {loi} từ {}. Mất điện lúc này sẽ không được báo; hãy kiểm {kiem}.", gio(tu, mui)));
        }
        return tin;
    };
    so.mat_doc_tu = None;
    if std::mem::take(&mut so.da_bao_mat_doc) {
        tin.push(format!("✅ Đọc lại được bộ lưu điện lúc {}.", gio(luc, mui)));
    }
    if co.contains(&"OB") {
        let tu = *so.pin_tu.get_or_insert(luc);
        let yeu = co.contains(&"LB");
        let tat = co.contains(&"FSD");
        if !so.da_bao_mat && (yeu || tat || luc - tu >= XAC_NHAN_MAT) {
            so.da_bao_mat = true;
            let con = d.get("battery.runtime").and_then(|r| r.parse::<f64>().ok()).map(|g| format!(", chạy được khoảng {:.0} phút", g / 60.0));
            tin.push(format!("⚡ Mất điện từ {}. Bộ lưu điện đang chạy pin{}{}.", gio(tu, mui), pin(d), con.unwrap_or_default()));
        }
        if yeu && !so.da_bao_yeu {
            so.da_bao_yeu = true;
            tin.push(format!("🪫 Bộ lưu điện sắp cạn{}. Máy dùng điện của nó sắp tắt.", pin(d)));
        }
        if tat && !so.da_bao_tat {
            so.da_bao_tat = true;
            tin.push(format!("⚠️ NUT đã yêu cầu tắt máy cưỡng bức{}.", pin(d)));
        }
    } else if co.contains(&"OL") {
        let tu = so.pin_tu.take();
        so.da_bao_yeu = false;
        so.da_bao_tat = false;
        if let (Some(tu), true) = (tu, std::mem::take(&mut so.da_bao_mat)) {
            tin.push(format!("🔌 Có điện lại lúc {}, mất điện khoảng {} phút{}.", gio(luc, mui), (luc - tu + 30) / 60, pin(d)));
        }
    }
    tin
}

pub(super) fn tom_tat(d: &Bien) -> String {
    let co = d.get("ups.status").map_or("", String::as_str);
    let mut ds: Vec<&str> = co
        .split_whitespace()
        .filter_map(|c| match c {
            "OL" => Some("đang dùng điện lưới"),
            "OB" => Some("đang chạy pin"),
            "LB" => Some("pin yếu"),
            "FSD" => Some("đang tắt máy"),
            "CHRG" => Some("đang sạc"),
            "RB" => Some("cần thay ắc quy"),
            "OFF" => Some("đã ngắt điện ra"),
            _ => None,
        })
        .collect();
    if ds.is_empty() {
        ds.push("không rõ trạng thái");
    }
    format!("{}{}", ds.join(", "), pin(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NHA: chrono_tz::Tz = chrono_tz::Asia::Ho_Chi_Minh;
    /// 07:00 ngày 01/01/2026 ở Việt Nam. Không lấy mốc năm 1970: khi đó Sài Gòn dùng UTC+8.
    const T0: i64 = 1_767_225_600;

    fn d(st: &str) -> Bien {
        [("ups.status", st), ("battery.charge", "80"), ("battery.runtime", "600")].map(|(k, v)| (k.to_string(), v.to_string())).into()
    }

    #[test]
    fn chop_dien_thi_im_mat_lau_thi_bao_mot_lan() {
        let mut so = So::default();
        assert!(buoc(&mut so, Some(&d("OL")), T0 + 0, NHA).is_empty());
        assert!(buoc(&mut so, Some(&d("OB DISCHRG")), T0 + 5, NHA).is_empty());
        assert!(buoc(&mut so, Some(&d("OL CHRG")), T0 + 10, NHA).is_empty(), "điện chớp");
        assert!(buoc(&mut so, Some(&d("OB")), T0 + 100, NHA).is_empty());
        let t = buoc(&mut so, Some(&d("OB")), T0 + 110, NHA);
        assert!(t.len() == 1 && t[0].contains("Mất điện từ 07:01 01/01") && t[0].contains("pin còn 80%") && t[0].contains("10 phút"), "{t:?}");
        assert!(buoc(&mut so, Some(&d("OB")), T0 + 200, NHA).is_empty());
        assert_eq!(buoc(&mut so, Some(&d("OB LB")), T0 + 300, NHA).len(), 1);
        assert!(buoc(&mut so, Some(&d("OB LB")), T0 + 305, NHA).is_empty());
        let t = buoc(&mut so, Some(&d("OL")), T0 + 700, NHA);
        assert!(t.len() == 1 && t[0].contains("khoảng 10 phút"), "{t:?}");
        assert!(so == So::default());
        assert_eq!(buoc(&mut so, Some(&d("OB LB")), T0 + 800, NHA).len(), 2, "pin yếu ngay thì báo ngay");
    }

    #[test]
    fn tat_cuong_buc_khong_phai_pin_yeu() {
        let mut so = So::default();
        let mut ups = d("OB FSD");
        ups.insert("battery.charge".into(), "90".into());
        let tin = buoc(&mut so, Some(&ups), T0, NHA);
        assert_eq!(tin.len(), 2);
        assert!(tin[0].contains("Mất điện"));
        assert!(tin[1].contains("tắt máy cưỡng bức") && tin[1].contains("90%"));
        assert!(tin.iter().all(|t| !t.contains("sắp cạn")));
        assert!(buoc(&mut so, Some(&ups), T0 + 5, NHA).is_empty());
        let tin = buoc(&mut so, Some(&d("OB FSD LB")), T0 + 10, NHA);
        assert!(tin.len() == 1 && tin[0].contains("sắp cạn"));
        buoc(&mut so, Some(&d("OL")), T0 + 20, NHA);
        assert!(so == So::default());
    }

    #[test]
    fn mat_doc_lau_thi_bao_va_bao_lai_khi_doc_duoc() {
        let mut so = So::default();
        assert!(buoc(&mut so, None, T0 + 0, NHA).is_empty() && buoc(&mut so, None, T0 + 179, NHA).is_empty());
        assert_eq!(buoc(&mut so, None, T0 + 180, NHA).len(), 1);
        assert!(buoc(&mut so, None, T0 + 999, NHA).is_empty());
        assert!(buoc(&mut so, Some(&d("OL")), T0 + 1000, NHA)[0].contains("Đọc lại được"));
    }

    #[test]
    fn chua_biet_nguon_dien_thi_chua_bao_doc_lai_duoc() {
        let mut so = So::default();
        let mut thieu = d("OL");
        thieu.remove("ups.status");
        assert!(buoc(&mut so, None, T0, NHA).is_empty());
        assert_eq!(buoc(&mut so, Some(&thieu), T0 + MAT_DOC, NHA).len(), 1);
        for ups in [thieu, d(""), d("   "), d("UNKNOWN"), d("CHRG")] {
            assert!(buoc(&mut so, Some(&ups), T0 + 200, NHA).is_empty());
            assert_eq!(so.mat_doc_tu, Some(T0));
            assert!(so.da_bao_mat_doc);
        }
        let tin = buoc(&mut so, Some(&d("OL CHRG")), T0 + 210, NHA);
        assert!(tin.len() == 1 && tin[0].contains("Đọc lại được"));
        assert!(so == So::default());
    }
}
