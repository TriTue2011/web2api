//! Tin mới từ RSS của báo, và bản tin cảnh báo trên trang của Trung tâm Dự báo khí tượng thuỷ văn quốc gia (trang này quảng cáo
//! một đường RSS nhưng đường đó trả 404, nên lấy từ trang chủ).
//!
//! «Tin 2» lấy mã bài thứ hai trong kết quả của chính cuộc trò chuyện, không lấy số thứ tự ở danh sách khác.

use std::sync::{Mutex, PoisonError};

use chrono::{NaiveDateTime, TimeZone};
use regex::Regex;
use serde_json::{Value, json};

use super::super::tro_ly::NGUOI_NHAN;
use super::super::{BoiCanh, doc_web};
use super::{khuon, mot_dong};
use crate::kho_web::bam_sha256;
use crate::so_chu::tach_tu;
use crate::thoi_gian::unix_now_secs;

const NHA: chrono_tz::Tz = chrono_tz::Asia::Ho_Chi_Minh;
const NHO_TOI_DA: usize = 300;
/// Trần tổng số bài nhớ của mọi người: quá thì bỏ danh sách của người lâu không xem nhất.
const NHO_TONG_TOI_DA: usize = 3000;
/// Bản tin cảnh báo cũ hơn mức này không còn là cảnh báo.
const CANH_BAO_CON_MOI: i64 = 48 * 3600;

/// Mã, tên hiện, đường RSS (hai báo dùng chung tên mục).
pub(super) static MUC: [(&str, &str, &str); 10] = [
    ("moi_nhat", "TIN MỚI NHẤT", "tin-moi-nhat"),
    ("thoi_su", "THỜI SỰ", "thoi-su"),
    ("the_gioi", "THẾ GIỚI", "the-gioi"),
    ("kinh_doanh", "KINH DOANH", "kinh-doanh"),
    ("the_thao", "THỂ THAO", "the-thao"),
    ("giai_tri", "GIẢI TRÍ", "giai-tri"),
    ("suc_khoe", "SỨC KHOẺ", "suc-khoe"),
    ("giao_duc", "GIÁO DỤC", "giao-duc"),
    ("khoa_hoc", "KHOA HỌC", "khoa-hoc"),
    ("du_lich", "DU LỊCH", "du-lich"),
];

struct Bai {
    tieu_de: String,
    link: String,
    luc: i64,
    nguon: &'static str,
    tom_tat: String,
}

pub(super) struct TinTuc {
    cho_phep_loopback: bool,
    bao: [(&'static str, String); 2],
    khi_tuong: String,
    /// Mỗi người một danh sách (tiêu đề, địa chỉ), mới nhất ở cuối.
    da_hien: Mutex<Vec<(String, Vec<(String, String)>)>>,
}

/// Giờ đăng: chuẩn RSS («Sat, 26 Dec 2026 09:13:52 +0700»), hoặc kiểu Mỹ theo giờ Việt Nam mà Tuổi Trẻ dùng («12/26/2026 1:03:00 PM»).
fn doc_gio(s: &str) -> Option<i64> {
    let s = s.trim();
    let theo_nha = |mau: &str| NHA.from_local_datetime(&NaiveDateTime::parse_from_str(s, mau).ok()?).single().map(|t| t.timestamp());
    chrono::DateTime::parse_from_rfc2822(s).ok().map(|t| t.timestamp()).or_else(|| theo_nha("%m/%d/%Y %I:%M:%S %p")).or_else(|| theo_nha("%d/%m/%Y %H:%M:%S"))
}

fn luc_nha(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0).map(|t| t.with_timezone(&NHA).format("%H:%M %d/%m").to_string()).unwrap_or_default()
}

/// Chữ của một trường RSS: có báo để cả thẻ HTML và ký hiệu `&aacute;` trong tiêu đề, tóm tắt.
fn chu_rss(s: &str, dai: usize) -> String {
    mot_dong(&doc_web::chu_chinh(s).1, dai)
}

fn doc_rss(xml: &str, nguon: &'static str) -> Option<Vec<Bai>> {
    let d = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}').trim_start()).ok()?;
    let muc = d.descendants().filter(|n| n.has_tag_name("item")).filter_map(|n| {
        let t = |ten: &str| n.children().find(|c| c.has_tag_name(ten)).map(|c| c.descendants().filter_map(|x| x.text().filter(|_| x.is_text())).collect::<String>());
        let (tieu_de, link) = (chu_rss(&t("title")?, 200), t("link")?.trim().to_string());
        let hop = !tieu_de.is_empty() && link.starts_with("http");
        hop.then(|| Bai { tieu_de, link, luc: t("pubDate").and_then(|g| doc_gio(&g)).unwrap_or(0), nguon, tom_tat: chu_rss(&t("description").unwrap_or_default(), 600) })
    });
    Some(muc.collect())
}

/// Các bản tin trên trang chủ khí tượng: `<a href="…-post123.html" …>TIÊU ĐỀ<label>(26/12/2026 10:00:00)</label>`.
fn doc_khi_tuong(h: &str, goc: &reqwest::Url) -> Vec<Bai> {
    let Ok(mau) = Regex::new(r#"(?is)<a\s[^>]*\bhref="([^"]+-post\d+\.html)"[^>]*>(.*?)</a\s*>"#) else {
        return Vec::new();
    };
    let Ok(gio) = Regex::new(r"(?i)<label\b[^>]*>\s*\((\d\d/\d\d/\d{4} \d\d:\d\d:\d\d)\)") else {
        return Vec::new();
    };
    mau.captures_iter(h)
        .filter_map(|c| {
            let link = goc.join(&c[1]).ok().filter(|u| u.host_str() == goc.host_str())?;
            let nhan = gio.captures(&c[2])?;
            let tieu_de = chu_rss(&c[2][..nhan.get(0)?.start()], 300);
            if tieu_de.is_empty() {
                return None;
            }
            Some(Bai { tieu_de, link: link.into(), luc: doc_gio(&nhan[1])?, nguon: "Trung tâm Dự báo KTTV quốc gia", tom_tat: String::new() })
        })
        .collect()
}

/// Mới nhất trước, mỗi địa chỉ một lần.
fn xep(ds: &mut Vec<Bai>, so: usize) {
    ds.sort_by_key(|b| std::cmp::Reverse(b.luc));
    let mut da = std::collections::HashSet::new();
    ds.retain(|b| da.insert(b.link.clone()));
    ds.truncate(so);
}

impl TinTuc {
    pub fn moi(bc: &BoiCanh<'_>) -> Self {
        Self {
            cho_phep_loopback: bc.cho_phep_loopback,
            bao: [("VnExpress", bc.goc("https://vnexpress.net")), ("Tuổi Trẻ", bc.goc("https://tuoitre.vn"))],
            khi_tuong: format!("{}/kttv/vi-VN/1/index.html", bc.goc("https://www.nchmf.gov.vn")),
            da_hien: Mutex::new(Vec::new()),
        }
    }

    fn trinh_bay(&self, tieu_de: &str, ds: &[Bai], goi_y: &str) -> String {
        let nguoi = NGUOI_NHAN.try_with(Clone::clone).unwrap_or_default();
        let mut tat_ca = self.da_hien.lock().unwrap_or_else(PoisonError::into_inner);
        let i = tat_ca.iter().position(|(k, _)| k == &nguoi).unwrap_or_else(|| {
            tat_ca.push((nguoi, Vec::new()));
            tat_ca.len() - 1
        });
        // Người vừa xem xuống cuối: danh sách của họ không bị bỏ trước người lâu không xem.
        let mut cua_nguoi = tat_ca.remove(i);
        for b in ds {
            cua_nguoi.1.retain(|n| n.1 != b.link || n.0 != b.tieu_de);
            cua_nguoi.1.push((b.tieu_de.clone(), b.link.clone()));
        }
        let thua = cua_nguoi.1.len().saturating_sub(NHO_TOI_DA);
        cua_nguoi.1.drain(..thua);
        tat_ca.push(cua_nguoi);
        let mut tong: usize = tat_ca.iter().map(|(_, ds)| ds.len()).sum();
        while tat_ca.len() > 1 && tong > NHO_TONG_TOI_DA {
            tong -= tat_ca.remove(0).1.len();
        }
        drop(tat_ca);
        let muc: Vec<(String, String)> = ds
            .iter()
            .map(|b| {
                let luc = if b.luc > 0 { format!(", {}", luc_nha(b.luc)) } else { String::new() };
                (format!("{} ({}{luc})", b.tieu_de, b.nguon), mot_dong(&b.tom_tat, 160))
            })
            .collect();
        khuon(tieu_de, &muc, goi_y)
    }

    pub async fn tin_moi(&self, muc: &str, so: usize, so_lieu: bool) -> Result<Value, String> {
        let (_, ten, duong) = MUC.iter().find(|m| m.0 == muc).unwrap_or(&MUC[0]);
        let tai = |i: usize| {
            let (bao, goc) = (self.bao[i].0, self.bao[i].1.as_str());
            async move {
                let t = doc_web::tai(&format!("{goc}/rss/{duong}.rss"), self.cho_phep_loopback).await.ok()?;
                doc_rss(&t.chu, bao).filter(|ds| !ds.is_empty())
            }
        };
        let (a, b) = tokio::join!(tai(0), tai(1));
        let hong: Vec<&str> = [&a, &b].iter().zip(&self.bao).filter(|(x, _)| x.is_none()).map(|(_, b)| b.0).collect();
        let mut ds: Vec<Bai> = [a, b].into_iter().flatten().flatten().collect();
        if ds.is_empty() {
            return Err("Chưa lấy được tin từ báo nào, thử lại sau.".into());
        }
        xep(&mut ds, so);
        let mut v = json!({"ok": true, "trinh_bay": self.trinh_bay(&format!("📰 {ten}"), &ds, "Muốn đọc bài nào thì nhắn: tin 2"), "nguon_ngoai": true,
            "ma_bai": ds.iter().map(|b| bam_sha256(b.link.as_bytes())).collect::<Vec<_>>(),
            "ghi_chu": "Đưa nguyên «trinh_bay» cho người dùng, giữ số thứ tự. Người dùng nhắn «tin 2» thì gọi doc_tin với tiêu đề và mã thứ hai trong «ma_bai» của chính danh sách này."});
        if !hong.is_empty() {
            v["khong_lay_duoc"] = json!(hong);
        }
        if so_lieu {
            v["bai"] = json!(ds.iter().map(|b| json!({
                "ma": bam_sha256(b.link.as_bytes()), "tieu_de": b.tieu_de, "nguon": b.nguon,
                "luc": if b.luc > 0 {
                    chrono::DateTime::from_timestamp(b.luc, 0).map(|t| t.with_timezone(&NHA).format("%Y-%m-%dT%H:%M:%S+07:00").to_string())
                } else { None },
                "tom_tat": b.tom_tat, "dia_chi": b.link})).collect::<Vec<_>>());
            v["cac_muc"] = json!(MUC.iter().map(|m| {
                let thuong = m.1.to_lowercase();
                let mut ky_tu = thuong.chars();
                let ten_hien = ky_tu.next().map(|c| c.to_uppercase().collect::<String>() + ky_tu.as_str()).unwrap_or_default();
                json!({"ma": m.0, "ten": ten_hien})
            }).collect::<Vec<_>>());
        }
        Ok(v)
    }

    pub async fn canh_bao(&self, so: usize) -> Result<Value, String> {
        let t = doc_web::tai(&self.khi_tuong, self.cho_phep_loopback).await.map_err(|_| "Chưa lấy được bản tin của cơ quan khí tượng. Đây KHÔNG có nghĩa là không có cảnh báo.")?;
        let mut ds = doc_khi_tuong(&t.chu, &t.url);
        if ds.is_empty() {
            return Err("Trang của cơ quan khí tượng đã đổi khuôn, chưa đọc được. Đây KHÔNG có nghĩa là không có cảnh báo.".into());
        }
        let moc = unix_now_secs() - CANH_BAO_CON_MOI;
        ds.retain(|b| b.luc >= moc);
        if ds.is_empty() {
            return Ok(json!({"ok": true, "nguon_ngoai": true, "trinh_bay": "Trang của cơ quan khí tượng không có bản tin nào trong 48 giờ qua."}));
        }
        xep(&mut ds, so);
        Ok(json!({"ok": true, "trinh_bay": self.trinh_bay("⚠️ BẢN TIN KHÍ TƯỢNG", &ds, "Muốn đọc bản tin nào thì nhắn: tin 2"), "nguon_ngoai": true,
            "ma_bai": ds.iter().map(|b| bam_sha256(b.link.as_bytes())).collect::<Vec<_>>(),
            "ghi_chu": "Đây là bản tin cho cả nước: chỉ nói với người dùng là có liên quan khi tiêu đề nêu đúng vùng họ hỏi. Muốn chắc thì gọi doc_tin với tiêu đề và mã cùng thứ tự trong «ma_bai» của chính danh sách này."}))
    }

    /// Chỉ chọn bài đúng cả mã và tiêu đề trong danh sách của người đang hỏi.
    pub fn chon_bai(&self, tieu_de: &str, ma: &str) -> Result<String, String> {
        if ma.is_empty() {
            return Err("Thiếu mã bài. Lấy lại danh sách tin rồi chọn.".into());
        }
        let nguoi = NGUOI_NHAN.try_with(Clone::clone).unwrap_or_default();
        let nho = self.da_hien.lock().unwrap_or_else(PoisonError::into_inner);
        let hoi = tach_tu(tieu_de);
        nho.iter()
            .find(|(k, _)| k == &nguoi)
            .into_iter()
            .flat_map(|(_, ds)| ds)
            .find(|b| bam_sha256(b.1.as_bytes()) == ma && tach_tu(&b.0) == hoi)
            .map(|b| b.1.clone())
            .ok_or_else(|| "Không có bài này trong danh sách vừa hiện. Lấy lại danh sách tin rồi chọn.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn khong_lay_bai_cua_danh_sach_khac_khi_trung_tieu_de() {
        let tin = TinTuc {
            cho_phep_loopback: false,
            bao: [("Báo A", String::new()), ("Báo B", String::new())],
            khi_tuong: String::new(),
            da_hien: Mutex::new(Vec::new()),
        };
        let bai = |link: &str| Bai {
            tieu_de: "Tin cùng tiêu đề".into(), link: link.into(), luc: 0, nguon: "Báo", tom_tat: String::new(),
        };
        tin.trinh_bay("Tin", &[bai("https://a.example/1")], "");
        assert!(tin.chon_bai("Tin cùng tiêu đề", "").is_err());
        assert!(tin.chon_bai("Tin cùng tiêu", "").is_err());
        assert_eq!(tin.chon_bai("Tin cùng tiêu đề", &bam_sha256(b"https://a.example/1")).expect("bài đầu"), "https://a.example/1");
        tin.trinh_bay("Tin", &[bai("https://b.example/2")], "");
        assert!(tin.chon_bai("Tin cùng tiêu đề", "").is_err());
        assert!(tin.chon_bai("Tin cùng tiêu", "").is_err());
        let a = "https://a.example/1";
        let b = "https://b.example/2";
        let ma_a = bam_sha256(a.as_bytes());
        let ma_b = bam_sha256(b.as_bytes());
        assert_eq!(tin.chon_bai("Tin cùng tiêu đề", &ma_a).expect("danh sách đầu"), a);
        assert_eq!(tin.chon_bai("Tin cùng tiêu đề", &ma_b).expect("danh sách sau"), b);
        tin.trinh_bay("Tin", &[bai(b), bai(a)], "");
        assert_eq!(tin.chon_bai("Tin cùng tiêu đề", &ma_a).expect("bài thứ hai"), a);
        assert_eq!(tin.chon_bai("Tin cùng tiêu đề", &ma_b).expect("bài thứ nhất"), b);
        assert!(tin.chon_bai("Tin khác", &ma_a).is_err());
        assert!(tin.chon_bai("Tin cùng tiêu đề", "sai").is_err());
        tin.trinh_bay("Tin", &[Bai { tieu_de: "Tiêu đề mới".into(), ..bai(a) }], "");
        assert_eq!(tin.chon_bai("Tin cùng tiêu đề", &ma_a).expect("tiêu đề trước"), a);
        assert_eq!(tin.chon_bai("Tiêu đề mới", &ma_a).expect("tiêu đề sau"), a);
    }

    #[tokio::test]
    async fn nguoi_khac_xem_nhieu_tin_khong_day_mat_bai_vua_hien() {
        let tin = TinTuc {
            cho_phep_loopback: false,
            bao: [("Báo A", String::new()), ("Báo B", String::new())],
            khi_tuong: String::new(),
            da_hien: Mutex::new(Vec::new()),
        };
        let bai = |i: usize| Bai {
            tieu_de: format!("Tin thử {i}"), link: format!("https://tin.example/{i}"), luc: 0, nguon: "Báo", tom_tat: String::new(),
        };
        let ma = bam_sha256(b"https://tin.example/2");
        NGUOI_NHAN.scope("kenh-a".into(), async {
            tin.trinh_bay("Tin", &[bai(1), bai(2)], "");
        }).await;
        NGUOI_NHAN.scope("kenh-b".into(), async {
            for i in 3..=NHO_TOI_DA + 3 {
                tin.trinh_bay("Tin", &[bai(i)], "");
            }
            assert!(tin.chon_bai("Tin thử 2", &ma).is_err());
        }).await;
        NGUOI_NHAN.scope("kenh-a".into(), async {
            assert_eq!(tin.chon_bai("Tin thử 2", &ma).expect("bài thứ hai"), "https://tin.example/2");
            assert!(tin.chon_bai("Tin thử 1", &ma).is_err());
            assert!(tin.chon_bai("Tin thử 2", "sai").is_err());
        }).await;
    }

    #[tokio::test]
    async fn nhieu_nguoi_xem_tin_thi_bo_danh_sach_lau_nhat() {
        let tin = TinTuc {
            cho_phep_loopback: false,
            bao: [("Báo A", String::new()), ("Báo B", String::new())],
            khi_tuong: String::new(),
            da_hien: Mutex::new((0..NHO_TONG_TOI_DA).map(|i| (format!("kenh-{i}"), vec![(format!("Tin {i}"), format!("https://tin.example/{i}"))])).collect()),
        };
        let bai = Bai { tieu_de: "Tin mới".into(), link: "https://tin.example/moi".into(), luc: 0, nguon: "Báo", tom_tat: String::new() };
        NGUOI_NHAN.scope("kenh-moi".into(), async {
            tin.trinh_bay("Tin", &[bai], "");
            assert_eq!(tin.chon_bai("Tin mới", &bam_sha256(b"https://tin.example/moi")).expect("bài mới"), "https://tin.example/moi");
        }).await;
        NGUOI_NHAN.scope("kenh-0".into(), async {
            assert!(tin.chon_bai("Tin 0", &bam_sha256(b"https://tin.example/0")).is_err());
        }).await;
        NGUOI_NHAN.scope("kenh-1".into(), async {
            assert_eq!(tin.chon_bai("Tin 1", &bam_sha256(b"https://tin.example/1")).expect("bài còn"), "https://tin.example/1");
        }).await;
    }

    #[test]
    fn doc_hai_kieu_rss_va_trang_khi_tuong() {
        let x = "<?xml version=\"1.0\"?><rss><channel><title>Báo</title><item><title><![CDATA[Dự đo&aacute;n <b>đẹp</b>]]></title><link><![CDATA[https://a.vn/1.htm]]></link>\
            <description><![CDATA[<a href=\"https://a.vn/1.htm\"><img src=\"x\"></a></br>Tóm tắt]]></description><pubDate>12/26/2026 1:03:00 PM</pubDate></item>\
            <item><title>Không có địa chỉ</title></item><item><title>Hai</title><link>javascript:x</link></item></channel></rss>";
        let ds = doc_rss(x, "Báo").expect("rss");
        assert_eq!(ds.len(), 1);
        assert_eq!((ds[0].tieu_de.as_str(), ds[0].tom_tat.as_str(), luc_nha(ds[0].luc).as_str()), ("Dự đoán đẹp", "Tóm tắt", "13:03 26/12"));
        assert_eq!(doc_gio("Sat, 26 Dec 2026 13:03:00 +0700"), Some(ds[0].luc));
        assert!(doc_rss("<html><p>lỗi", "Báo").is_none());

        let h = r#"<a href="/kttv/tin-lu-post12.html" alt="TIN LŨ">TIN LŨ<label>(26/12/2026 13:03:00)</label></a><a href="https://la.vn/x-post1.html">LẠ<label>(26/12/2026 10:00:00)</label></a>"#;
        let k = doc_khi_tuong(h, &reqwest::Url::parse("https://k.vn/kttv/index.html").expect("url"));
        assert_eq!(k.len(), 1, "địa chỉ sang máy khác thì bỏ");
        assert_eq!((k[0].tieu_de.as_str(), k[0].link.as_str(), k[0].luc), ("TIN LŨ", "https://k.vn/kttv/tin-lu-post12.html", ds[0].luc));
    }
}
