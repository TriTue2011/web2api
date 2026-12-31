//! youtube — tìm bài và phát YouTube, Zing, Facebook ra loa trong nhà.
//!
//! Hai nơi làm việc thật: dịch vụ phụ `dich-vu/youtube-phat` tìm bài, giải luồng, giữ playlist và phiên phát; tích hợp «TriTue YouTube
//! Player» trong Home Assistant ra lệnh cho loa và tự sang bài kế.
//!
//! Khác bản Python, có chủ ý: bản Python ghi phiên «đang phát» mà không loa nào kêu, bản này chỉ báo xong khi Home Assistant đã nhận
//! lệnh. Trang tự ẩn nút theo các hành động module khai.
//!
//! Có hai hàng đợi: hàng đợi của phiên (các bài còn lại của playlist đang phát, dịch vụ giữ) và hàng đợi chung của nhà (tích hợp trong
//! Home Assistant giữ, thẻ trên điện thoại và trang này cùng sửa một chỗ). Chuyển bài phải đi đúng hàng đợi của phiên đang phát.
//! Không nơi nào trong hai bên nói phiên thuộc hàng nào, nên module nhớ lệnh phát gần nhất của chính nó cho từng phiên.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use reqwest::Method;
use serde_json::{Map, Value, json};

use super::cong_nha::CongNha;
use super::dich_vu_phu::{DichVuPhu, cach_goi_noi_bo};
use super::loa::{CachPhat, LenhNhac, Loa};
use super::{BoiCanh, BoxFuture, ModuleRust, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

type ThamSo = Map<String, Value>;
type Kq = Result<Value, String>;

/// Dịch vụ đọc từng trang của YouTube hay Zing nên hai việc này lâu.
const CHO_TIM: Duration = Duration::from_secs(45);
const CHO_NHAP: Duration = Duration::from_secs(150);
const CHO_NHANH: Duration = Duration::from_secs(8);
/// Lõi chỉ đợi 5 giây khi đọc trạng thái thiết bị, nên hỏi dịch vụ rồi hỏi loa phải nằm gọn trong đó.
const CHO_XEM: Duration = Duration::from_secs(3);
const CHO_XEM_LOA: Duration = Duration::from_millis(1500);
const NGUON: [&str; 4] = ["youtube", "zing", "facebook", "http"];

struct YouTube {
    id: String,
    tien_to: String,
    dich_vu: DichVuPhu,
    nha: CongNha,
    /// Bấm «bài kế» liên tiếp phải sang từng bài một.
    lenh: tokio::sync::Mutex<()>,
    /// Giữ thứ tự sửa hàng đợi cả khi đang tra tên bài, không chặn lệnh loa.
    sua_hang: tokio::sync::Mutex<()>,
    /// Lệnh phát gần nhất của module này cho từng phiên: có phải từ hàng đợi chung không, và bài lúc đó.
    da_phat: Mutex<BTreeMap<String, (bool, Value)>>,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let dv = DichVuPhu::doc(bc, "dia_chi", "http://127.0.0.1:8713", "khoa_dich_vu")?;
    Ok(Arc::new(YouTube {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        dich_vu: dv.ok_or("Chưa nhập khoá dịch vụ (khoa_dich_vu), lấy ở tệp integration_token của dịch vụ youtube-phat.")?,
        nha: bc.nha.clone().ok_or("Module này phải chạy trong máy chủ.")?,
        lenh: tokio::sync::Mutex::default(),
        sua_hang: tokio::sync::Mutex::default(),
        da_phat: Mutex::default(),
    }))
}

fn chu<'a>(ts: &'a ThamSo, khoa: &str) -> Option<&'a str> {
    ts.get(khoa).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn ds_chu(v: &Value) -> Vec<String> {
    let mut ra: Vec<String> = Vec::new();
    for s in v.as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !ra.iter().any(|r| r == s) {
            ra.push(s.to_string());
        }
    }
    ra
}

fn cau_loi(ma: &str) -> String {
    match ma {
        "search_unavailable" => "Nguồn nhạc không trả lời, thử lại sau.",
        "invalid_search_query" => "Từ khoá hoặc link chưa đúng.",
        "invalid_search_source" => "Nguồn này không tìm được, chỉ nhận link.",
        "playlist_unavailable" => "Không đọc được playlist: link sai, playlist riêng tư, hoặc nguồn đang lỗi.",
        "playlist_not_found" => "Không tìm thấy playlist trong kho.",
        "playlist_name_required" => "Chưa đặt tên playlist.",
        "playlist_empty" => "Playlist nhập về không có bài nào.",
        "playlist_full" => "Playlist đã đầy.",
        "too_many_playlists" => "Kho đã đủ số playlist tối đa.",
        "invalid_playlist_link" => "Cần link playlist YouTube, link album hoặc playlist Zing, hoặc mã chia sẻ TTPL1.",
        "invalid_share_code" => "Mã chia sẻ không đúng.",
        _ => return format!("Dịch vụ youtube-phat không làm được ({}).", sach(ma, 60)),
    }
    .into()
}

/// Mã 11 ký tự của một video, từ chính mã đó hoặc từ link.
fn ma_youtube(s: &str) -> Option<String> {
    let dung = |m: &str| m.len() == 11 && m.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if dung(s) {
        return Some(s.into());
    }
    let u = reqwest::Url::parse(s).ok()?;
    let may = u.host_str()?;
    let doan: Vec<&str> = u.path_segments()?.collect();
    let ma = match (may, doan.as_slice()) {
        ("youtu.be", [m, ..]) => m.to_string(),
        _ if may != "youtube.com" && !may.ends_with(".youtube.com") => return None,
        (_, ["watch"]) => u.query_pairs().find(|(k, _)| k == "v")?.1.into_owned(),
        (_, ["shorts" | "embed" | "live", m, ..]) => m.to_string(),
        _ => return None,
    };
    dung(&ma).then_some(ma)
}

/// (nguồn, địa chỉ bài) để phát. Zing chỉ nhận link đầy đủ, nên link đi trước mã.
fn bai_cua(muc: &Value) -> Option<(String, String)> {
    let nguon = muc["source"].as_str().filter(|n| NGUON.contains(n)).unwrap_or("youtube");
    let bai = ["url", "id"].iter().filter_map(|k| muc[*k].as_str()).find(|s| !s.is_empty())?;
    Some((nguon.into(), bai.into()))
}

fn cung_bai(a: &Value, b: &Value) -> bool {
    a["id"].is_string() && a["id"] == b["id"] && a["source"] == b["source"]
}

/// Bài đang phát khớp bài ở con trỏ hàng chung thì là hàng chung, kể cả khi dấu `da_phat` không có
/// (mở từ thẻ điện thoại sau khi w2a khởi động lại) hay còn ghi bài trước (Home Assistant tự sang bài).
/// Dấu chỉ loại trường hợp module vừa phát một bài lẻ trùng đúng bài đang ở con trỏ.
fn nhan_hang_chung(nho: Option<&(bool, Value)>, bai: &Value, chung: &Value) -> bool {
    if matches!(nho, Some((false, da)) if cung_bai(da, bai)) {
        return false;
    }
    let hien_tai = &chung["queue"]["current"];
    chung["queue"]["items"].as_array().is_some_and(|ds| ds.iter().any(|b| b["uid"] == *hien_tai && cung_bai(b, bai)))
}

fn cach_phat(ts: &ThamSo) -> CachPhat {
    CachPhat { am_luong: ts.get("am_luong").and_then(Value::as_f64).map(|m| m / 100.0), co_hinh: chu(ts, "che_do").map(|c| c == "hinh") }
}

/// Mã bài Zing nằm ngay trước đuôi `.html` của link.
fn ma_zing(link: &str) -> Option<String> {
    let u = reqwest::Url::parse(link).ok()?;
    let ma = u.path().rsplit('/').next()?.strip_suffix(".html")?;
    (matches!(ma.len(), 8..=16) && ma.bytes().all(|b| b.is_ascii_alphanumeric())).then(|| ma.to_string())
}

impl YouTube {
    /// Một lượt gọi dịch vụ; chỉ mã 200 kèm một đối tượng JSON mới là xong.
    async fn goi(&self, pt: Method, duong: &str, than: Option<Value>, hoi: &[(&str, &str)], het_gio: Duration) -> Kq {
        let gan = |yc: reqwest::RequestBuilder| {
            let yc = yc.query(hoi);
            match &than {
                Some(t) => yc.json(t),
                None => yc,
            }
        };
        let cach = cach_goi_noi_bo(het_gio, 8 << 20);
        let tra = self.dich_vu.gui(pt, &format!("/api/integration/{duong}"), cach, gan).await;
        let tra = tra.map_err(|e| format!("Dịch vụ youtube-phat: {}.", e.cau()))?;
        let v = tra.json();
        match tra.ma {
            200 if v["success"] == true => Ok(v),
            401 | 403 if v["error"].as_str().is_none_or(|e| e == "unauthorized") => {
                Err("Dịch vụ youtube-phat không nhận khoá; nhập lại khoá trong integration_token.".into())
            }
            ma => Err(v["error"].as_str().map_or_else(|| format!("Dịch vụ youtube-phat trả lời sai định dạng (HTTP {ma})."), cau_loi)),
        }
    }

    async fn playlist(&self, than: Value, het_gio: Duration) -> Kq {
        self.goi(Method::POST, "playlists", Some(than), &[], het_gio).await
    }

    /// Các phiên đang phát, mới nhất trước, chưa xét trạng thái từng loa.
    async fn doc_phien(&self) -> Result<Vec<Value>, String> {
        let mut v = self.goi(Method::GET, "status", None, &[], CHO_XEM).await?;
        let Value::Array(mut ds) = v["sessions"].take() else { return Err("Dịch vụ youtube-phat bản cũ, hãy cập nhật dịch vụ.".into()) };
        ds.retain(|s| s["state"] == "playing" && s["item"].is_object());
        Ok(ds)
    }

    /// Các phiên đang phát, mới nhất trước, kèm trạng thái và vị trí thật của loa đầu tiên.
    async fn cac_phien(&self) -> Result<Vec<Value>, String> {
        let mut ds = self.doc_phien().await?;
        if let Some(loa) = self.nha.loa() {
            let het = tokio::time::Instant::now() + CHO_XEM_LOA;
            for s in &mut ds {
                let Some(dau) = s["output_entity_ids"][0].as_str().map(str::to_string) else { continue };
                let Ok(Some(x)) = tokio::time::timeout_at(het, loa.xem(&dau)).await else { continue };
                if x.trang_thai == "paused" {
                    s["state"] = json!("paused");
                }
                if let Some(v) = x.vi_tri {
                    let tran = s["duration"].as_f64().filter(|d| *d > 0.0).unwrap_or(f64::MAX);
                    s["position"] = json!(v.clamp(0.0, tran).round());
                }
            }
        }
        Ok(ds)
    }

    async fn phien(&self, ts: &ThamSo) -> Kq {
        let ds = self.cac_phien().await?;
        let chon = chu(ts, "phien");
        let p = ds.into_iter().find(|s| chon.is_none_or(|c| s["session_id"] == c));
        p.ok_or_else(|| "Không có phiên nào đang phát.".into())
    }

    /// Loa nào cũng phải được phép ra lệnh ngay, đúng như khi điều khiển từng loa ở trang Thiết bị.
    async fn kiem_loa(&self, ds: &[String]) -> Result<Arc<dyn Loa>, String> {
        let loa = self.noi_loa()?;
        if ds.is_empty() {
            return Err("Chưa chọn loa hoặc tivi để phát.".into());
        }
        for l in ds {
            let dung = l.strip_prefix("media_player.").is_some_and(|t| {
                !t.is_empty() && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            });
            if !dung {
                return Err(format!("«{}» không phải loa hay tivi.", sach(l, 80)));
            }
            let mut kiem = self.nha.kiem_thiet_bi(&loa.ma_thiet_bi(l)).await;
            if kiem.is_ok() && !loa.xem(l).await.is_some_and(|x| x.nhan_bai) {
                kiem = Err("loa không nhận bài gửi tới".into());
            }
            kiem.map_err(|e| format!("Chưa phát ra «{l}» được: {e}."))?;
        }
        Ok(loa)
    }

    /// Trả phiên đang phát trên loa vừa ra lệnh.
    async fn da_xong(&self, tren: &str) -> Kq {
        let ds = self.cac_phien().await.unwrap_or_default();
        let p = ds.into_iter().find(|s| ds_chu(&s["output_entity_ids"]).iter().any(|l| l == tren));
        Ok(json!({"ok": true, "bai": p.as_ref().map(|p| p["item"].clone()), "phien": p}))
    }

    /// Loa người dùng vừa chọn; không chọn thì các loa của phiên đang phát.
    async fn chon_loa(&self, ts: &ThamSo) -> Result<Vec<String>, String> {
        let chon = ds_chu(ts.get("thiet_bi").unwrap_or(&Value::Null));
        if !chon.is_empty() {
            return Ok(chon);
        }
        Ok(self.phien(ts).await.map(|p| ds_chu(&p["output_entity_ids"])).unwrap_or_default())
    }

    /// `dung` nhận danh sách loa đã được phép và trả lệnh phát cho chúng.
    async fn phat_ra(&self, loa: Vec<String>, dung: impl FnOnce(Vec<String>) -> LenhNhac) -> Kq {
        let noi = self.kiem_loa(&loa).await?;
        let dau = loa[0].clone();
        let lenh = dung(loa);
        let chung = matches!(lenh, LenhNhac::HangDoiChung { .. });
        noi.phat_nhac(lenh).await?;
        let kq = self.da_xong(&dau).await?;
        if let Some(ma) = kq["phien"]["session_id"].as_str() {
            let mut nho = self.da_phat.lock().unwrap_or_else(PoisonError::into_inner);
            if nho.len() >= 64 {
                nho.clear();
            }
            nho.insert(ma.to_string(), (chung, kq["bai"].clone()));
        }
        Ok(kq)
    }

    /// Playlist riêng có thể phát đè trên cùng mã phiên, bắt đầu bằng đúng bài của hàng chung.
    async fn la_hang_chung(&self, loa: &dyn Loa, p: &Value) -> bool {
        if p["queue"]["items"].as_array().is_some_and(|a| a.len() > 1) {
            return false;
        }
        let nho = p["session_id"].as_str().and_then(|ma| self.da_phat.lock().unwrap_or_else(PoisonError::into_inner).get(ma).cloned());
        let chung = loa.hang_doi(None).await.unwrap_or_default();
        nhan_hang_chung(nho.as_ref(), &p["item"], &chung)
    }

    async fn phat_bai(
        &self,
        (nguon, bai): (String, String),
        loa: Vec<String>,
        phien: Option<String>,
        playlist: Option<String>,
        cach: CachPhat,
    ) -> Kq {
        self.phat_ra(loa, |loa| LenhNhac::Phat { nguon, bai, loa, phien, them_loa: false, playlist, cach }).await
    }

    async fn phat(&self, nguoi: &str, ts: &ThamSo) -> Kq {
        if let Some(bai) = chu(ts, "muc_tieu") {
            let bai = (chu(ts, "nguon").unwrap_or("youtube").to_string(), bai.to_string());
            let playlist = chu(ts, "playlist_id").map(str::to_string);
            return self.phat_bai(bai, self.chon_loa(ts).await?, None, playlist, cach_phat(ts)).await;
        }
        if ts.contains_key("playlist_id") {
            return self.phat_playlist(ts).await;
        }
        self.lenh_tung_loa(nguoi, ts, "phat", &Map::new()).await
    }

    /// Tạm dừng, phát tiếp, âm lượng, tua: đúng nút của từng loa ở trang Thiết bị.
    async fn lenh_tung_loa(&self, nguoi: &str, ts: &ThamSo, viec: &str, tham_so: &ThamSo) -> Kq {
        let mut ds = if viec == "phat" && let Some(loa) = ts.get("thiet_bi") {
            let chon = ds_chu(loa);
            let ma = chu(ts, "phien");
            let phien = self.doc_phien().await?;
            let noi = self.noi_loa()?;
            let het = tokio::time::Instant::now() + CHO_XEM_LOA;
            let mut tam_dung = Vec::new();
            for p in &phien {
                if ma.is_some_and(|m| p["session_id"] != m) {
                    continue;
                }
                for l in ds_chu(&p["output_entity_ids"]) {
                    if chon.contains(&l) && let Ok(Some(x)) = tokio::time::timeout_at(het, noi.xem(&l)).await
                        && x.trang_thai == "paused"
                    {
                        tam_dung.push(l);
                    }
                }
                if !tam_dung.is_empty() {
                    break;
                }
            }
            if tam_dung.is_empty() {
                return Err("Loa đã chọn không có phiên nào đang phát.".into());
            }
            let p = chon_phien_lenh(phien, ma, &tam_dung)?;
            let mut ds = ds_chu(&p["output_entity_ids"]);
            ds.retain(|l| tam_dung.contains(l));
            ds
        } else {
            ds_chu(&self.phien(ts).await?["output_entity_ids"])
        };
        let loa = self.kiem_loa(&ds).await?;
        if viec == "tua" {
            let mut duoc = Vec::new();
            for l in ds {
                if loa.xem(&l).await.is_some_and(|x| x.tua_duoc) {
                    duoc.push(l);
                }
            }
            ds = duoc;
            if ds.is_empty() {
                return Err("Loa đang phát không nhận lệnh tua.".into());
            }
        }
        for l in &ds {
            self.nha.lam(nguoi, &loa.ma_thiet_bi(l), viec, tham_so).await.map_err(|e| format!("«{l}»: {e}"))?;
        }
        self.da_xong(&ds[0]).await
    }

    async fn phat_playlist(&self, ts: &ThamSo) -> Kq {
        let v = self.goi(Method::GET, "playlists", None, &[], CHO_NHANH).await?;
        let ma = chu(ts, "playlist_id").unwrap_or("");
        let p = v["playlists"].as_array().and_then(|ds| ds.iter().find(|p| p["id"] == ma)).ok_or_else(|| cau_loi("playlist_not_found"))?;
        let bai = bai_cua(&p["items"][vi_tri(ts)]).ok_or("Playlist không có bài ở vị trí đó.")?;
        let (loa, cach) = (self.chon_loa(ts).await?, cach_phat(ts));
        if ts.get("tron") == Some(&json!(true)) {
            return self.phat_ra(loa, |loa| LenhNhac::TronPlaylist { playlist: ma.into(), loa, cach }).await;
        }
        self.phat_bai(bai, loa, None, Some(ma.into()), cach).await
    }

    fn noi_loa(&self) -> Result<Arc<dyn Loa>, String> {
        self.nha.loa().ok_or_else(|| "Chưa cài module Home Assistant nên chưa có loa nào để phát.".into())
    }

    async fn phat_hang_doi(&self, ts: &ThamSo) -> Kq {
        let loa = self.chon_loa(ts).await?;
        let noi = self.kiem_loa(&loa).await?;
        let mut tron = ts.get("tron").and_then(Value::as_bool);
        if let Some(ma) = chu(ts, "ma_bai") {
            let mut chon = json!({"action": "select", "uid": ma});
            // Lệnh phát trộn tự bốc bài đầu, sẽ bỏ qua bài vừa chọn: đặt thứ tự ngay lúc chọn.
            if let Some(t) = tron.take() {
                chon["order"] = json!(if t { "shuffle" } else { "sequential" });
                chon["reset_played"] = json!(true);
            }
            noi.hang_doi(Some(chon)).await?;
        } else if noi.hang_doi(None).await?["queue"]["items"].as_array().is_none_or(Vec::is_empty) {
            return Err("Hàng đợi chung đang trống.".into());
        }
        self.phat_ra(loa, |loa| LenhNhac::HangDoiChung { loa, tron, cach: cach_phat(ts) }).await
    }

    /// Bài để xếp vào hàng đợi chung. Thiếu tên bài thì hỏi dịch vụ; Zing không tra theo link được nên phải kèm tên.
    async fn bai_xep_hang(&self, ts: &ThamSo) -> Kq {
        let (nguon, link) = (chu(ts, "nguon").unwrap_or("youtube"), chu(ts, "muc_tieu").unwrap_or(""));
        let ma = match nguon {
            "youtube" => Some(ma_youtube(link).ok_or("Cần mã video hoặc link YouTube.")?),
            "zing" => Some(ma_zing(link).ok_or("Cần link bài hát Zing MP3.")?),
            _ => None,
        };
        let (Some(ma), Some(ten)) = (ma, chu(ts, "tieu_de")) else {
            if nguon == "zing" {
                return Err("Bài Zing cần kèm tên bài.".into());
            }
            let v = self.goi(Method::GET, "search", None, &[("q", link), ("source", nguon), ("limit", "1")], CHO_TIM).await?;
            let mut m = v["items"].get(0).filter(|m| m.is_object()).ok_or("Không tra được bài này.")?.clone();
            m["source"] = json!(nguon);
            return Ok(m);
        };
        let (url, anh) = if nguon == "youtube" {
            (format!("https://www.youtube.com/watch?v={ma}"), format!("https://i.ytimg.com/vi/{ma}/mqdefault.jpg"))
        } else {
            (link.to_string(), String::new())
        };
        Ok(json!({"source": nguon, "id": ma, "url": url, "title": ten, "channel": chu(ts, "kenh"), "duration": ts.get("thoi_luong"), "thumbnail": anh}))
    }

    async fn sua_hang_doi_bai(&self, viec: &str, ts: &ThamSo, bai_san: Option<Value>) -> Kq {
        let noi = self.noi_loa()?;
        let doi = match viec {
            "them_vao_hang_doi" => json!({"action": "add", "items": [bai_san]}),
            "bo_khoi_hang_doi" => json!({"action": "remove", "uid": chu(ts, "ma_bai")}),
            "xoa_het_hang_doi" => json!({"action": "clear"}),
            _ => return Err("Hành động này không có.".into()),
        };
        let v = noi.hang_doi(Some(doi)).await?;
        Ok(json!({"ok": true, "hang_doi": v["queue"]}))
    }

    async fn chinh_lech_loa(&self, ts: &ThamSo) -> Kq {
        let loa = chu(ts, "loa").unwrap_or("").to_string();
        let noi = self.kiem_loa(std::slice::from_ref(&loa)).await?;
        let mili_giay = ts.get("mili_giay").and_then(Value::as_i64).unwrap_or(0);
        noi.phat_nhac(LenhNhac::ChinhLech { loa, mili_giay }).await?;
        Ok(json!({"ok": true}))
    }

    async fn phat_tu_hang_doi(&self, ts: &ThamSo) -> Kq {
        let p = self.phien(ts).await?;
        let bai = bai_cua(&p["queue"]["items"][vi_tri(ts)]).ok_or("Hàng đợi không có bài ở vị trí đó.")?;
        let phien = p["session_id"].as_str().map(str::to_string);
        self.phat_bai(bai, ds_chu(&p["output_entity_ids"]), phien, None, CachPhat::default()).await
    }

    async fn chuyen_bai(&self, ts: &ThamSo, buoc: i64) -> Kq {
        let p = self.phien(ts).await?;
        let ds = ds_chu(&p["output_entity_ids"]);
        let loa = self.kiem_loa(&ds).await?;
        let het = if buoc > 0 { "Đã hết hàng đợi, không còn bài kế" } else { "Đang ở đầu hàng đợi, không còn bài trước" };
        if self.la_hang_chung(&*loa, &p).await {
            let v = loa.hang_doi(Some(json!({"action": if buoc > 0 { "next" } else { "prev" }}))).await?;
            if !v["item"].is_object() {
                return Err(format!("{het}."));
            }
            return self.phat_ra(ds, |loa| LenhNhac::HangDoiChung { loa, tron: None, cach: CachPhat::default() }).await;
        }
        // Đang trộn thì thứ tự nằm ở Home Assistant, vị trí ở đây không nói lên còn bài hay không: để nơi đó quyết.
        let moi = p["queue"]["index"].as_i64().unwrap_or(0) + buoc;
        let ngoai = usize::try_from(moi).ok().is_none_or(|i| p["queue"]["items"].get(i).is_none());
        let kq = loa.phat_nhac(LenhNhac::ChuyenBai { phien: p["session_id"].as_str().unwrap_or("").into(), buoc }).await;
        kq.map_err(|e| if ngoai { format!("{het}. ({e})") } else { e })?;
        self.da_xong(&ds[0]).await
    }

    async fn dung_phien(&self, ts: &ThamSo) -> Kq {
        let p = self.phien(ts).await?;
        let phien = p["session_id"].as_str().unwrap_or("").to_string();
        match self.nha.loa().filter(|_| p["output_entity_ids"][0].is_string()) {
            Some(loa) => loa.phat_nhac(LenhNhac::Dung { phien }).await?,
            None => drop(self.goi(Method::POST, "stop", Some(json!({"session_id": phien})), &[], CHO_NHANH).await?),
        }
        Ok(json!({"ok": true, "da_dung": true, "phien": null}))
    }

    async fn doi_loa(&self, ts: &ThamSo) -> Kq {
        let muon = ds_chu(ts.get("thiet_bi").unwrap_or(&Value::Null));
        let loa = self.kiem_loa(&muon).await?;
        let p = self.phien(ts).await?;
        let cu = ds_chu(&p["output_entity_ids"]);
        let them: Vec<String> = muon.iter().filter(|l| !cu.contains(l)).cloned().collect();
        let bo: Vec<String> = cu.into_iter().filter(|l| !muon.contains(l)).collect();
        // Thêm trước, bỏ sau: phiên hết loa là dịch vụ xoá luôn phiên.
        if !them.is_empty() {
            let (nguon, bai) = bai_cua(&p["item"]).ok_or("Phiên này không còn bài để phát.")?;
            let phien = p["session_id"].as_str().map(str::to_string);
            loa.phat_nhac(LenhNhac::Phat { nguon, bai, loa: them, phien, them_loa: true, playlist: None, cach: CachPhat::default() }).await?;
        }
        if !bo.is_empty() {
            loa.phat_nhac(LenhNhac::BoLoa(bo)).await?;
        }
        self.da_xong(&muon[0]).await
    }

    async fn them_vao_playlist(&self, ts: &ThamSo) -> Kq {
        let nguon = chu(ts, "nguon").unwrap_or("youtube");
        let tho = chu(ts, "muc_tieu").unwrap_or("");
        let id = if nguon == "youtube" { ma_youtube(tho).ok_or("Cần mã video hoặc link YouTube.")? } else { tho.to_string() };
        let muc = json!({"source": nguon, "id": id, "url": tho, "title": chu(ts, "tieu_de")});
        let v = self.playlist(json!({"action": "add", "id": chu(ts, "playlist_id"), "items": [muc]}), CHO_NHANH).await?;
        if v["added"] == 0 {
            return Err("Bài này đã có trong playlist, hoặc link chưa đúng.".into());
        }
        Ok(json!({"ok": true, "playlist": v["playlist"], "added": v["added"]}))
    }

    async fn xem(&self, viec: &str, ts: &ThamSo) -> Kq {
        match viec {
            "trang_thai" => {
                let p = self.cac_phien().await?.into_iter().next();
                Ok(json!({"ok": true, "trang_thai": gia_tri(p.as_ref()), "phien": p}))
            }
            "cac_phien" => Ok(json!({"ok": true, "cac_phien": self.cac_phien().await?})),
            "tim" => {
                let nguon = chu(ts, "nguon").unwrap_or("youtube");
                let gioi_han = ts.get("gioi_han").and_then(Value::as_u64).unwrap_or(10).to_string();
                let hoi = [("q", chu(ts, "tu_khoa").unwrap_or("")), ("source", nguon), ("limit", &gioi_han)];
                let mut v = self.goi(Method::GET, "search", None, &hoi, CHO_TIM).await?;
                for m in v["items"].as_array_mut().into_iter().flatten().filter(|m| m.is_object()) {
                    if m["source"].is_null() {
                        m["source"] = json!(nguon);
                    }
                }
                Ok(json!({"ok": true, "ket_qua": v["items"], "tong": v["total"]}))
            }
            "danh_sach_playlist" => {
                let v = self.goi(Method::GET, "playlists", None, &[], CHO_NHANH).await?;
                Ok(json!({"ok": true, "danh_sach": v["playlists"]}))
            }
            "hang_doi_chung" => Ok(json!({"ok": true, "hang_doi": self.noi_loa()?.hang_doi(None).await?["queue"]})),
            _ => Err("Hành động này không có.".into()),
        }
    }

    async fn dieu_khien(&self, nguoi: &str, viec: &str, ts: &ThamSo) -> Kq {
        let _sua = match viec {
            "them_vao_hang_doi" | "bo_khoi_hang_doi" | "xoa_het_hang_doi" => Some(self.sua_hang.lock().await),
            _ => None,
        };
        // Chưa có loa thì báo ngay, đừng tra tên bài (có thể chờ lâu) rồi mới biết không xếp hàng được.
        // Tra tên bài trước khi giữ khoá lệnh chung.
        let bai_san = if viec == "them_vao_hang_doi" {
            self.noi_loa()?;
            Some(self.bai_xep_hang(ts).await?)
        } else {
            None
        };
        let _mot = self.lenh.lock().await;
        match viec {
            "phat" => self.phat(nguoi, ts).await,
            "tam_dung" => self.lenh_tung_loa(nguoi, ts, "tam_dung", &Map::new()).await,
            "am_luong" => self.lenh_tung_loa(nguoi, ts, "chinh_am_luong", &chi_lay(ts, "muc")).await,
            "tua" => self.lenh_tung_loa(nguoi, ts, "tua", &chi_lay(ts, "giay")).await,
            "dung" => self.dung_phien(ts).await,
            "bai_ke" => self.chuyen_bai(ts, 1).await,
            "bai_truoc" => self.chuyen_bai(ts, -1).await,
            "doi_loa" => self.doi_loa(ts).await,
            "phat_tu_hang_doi" => self.phat_tu_hang_doi(ts).await,
            "phat_playlist" => self.phat_playlist(ts).await,
            "phat_hang_doi" => self.phat_hang_doi(ts).await,
            "chinh_lech_loa" => self.chinh_lech_loa(ts).await,
            _ => self.sua_hang_doi_bai(viec, ts, bai_san).await,
        }
    }

    async fn kho_playlist(&self, viec: &str, ts: &ThamSo) -> Kq {
        let (than, het_gio) = match viec {
            "nhap_playlist" => (json!({"action": "import", "text": chu(ts, "text"), "name": chu(ts, "ten")}), CHO_NHAP),
            "tao_playlist" => (json!({"action": "create", "name": chu(ts, "ten")}), CHO_NHANH),
            "xoa_playlist" => (json!({"action": "delete", "id": chu(ts, "playlist_id")}), CHO_NHANH),
            "them_vao_playlist" => return self.them_vao_playlist(ts).await,
            _ => return Err("Hành động này không có.".into()),
        };
        let v = self.playlist(than, het_gio).await?;
        Ok(json!({"ok": true, "playlist": v["playlist"]}))
    }
}

fn chi_lay(ts: &ThamSo, khoa: &str) -> ThamSo {
    ts.iter().filter(|(k, _)| *k == khoa).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Phiên nhận lệnh từng loa: đã nêu mã phiên thì lấy đúng phiên đó (loa chọn kèm phải là loa của phiên),
/// chưa nêu mà có chọn loa thì phiên đầu tiên của một loa đã chọn, không chọn gì thì phiên mới nhất.
fn chon_phien_lenh(ds: Vec<Value>, phien: Option<&str>, chon: &[String]) -> Result<Value, &'static str> {
    if let Some(ma) = phien {
        let p = ds.into_iter().find(|s| s["session_id"] == ma).ok_or("Không có phiên nào đang phát.")?;
        if !chon.is_empty() && !ds_chu(&p["output_entity_ids"]).iter().any(|l| chon.contains(l)) {
            return Err("Loa đã chọn không có phiên nào đang phát.");
        }
        return Ok(p);
    }
    if chon.is_empty() {
        return ds.into_iter().next().ok_or("Không có phiên nào đang phát.");
    }
    ds.into_iter()
        .find(|s| ds_chu(&s["output_entity_ids"]).iter().any(|l| chon.contains(l)))
        .ok_or("Loa đã chọn không có phiên nào đang phát.")
}

fn vi_tri(ts: &ThamSo) -> usize {
    ts.get("chi_so").and_then(Value::as_u64).unwrap_or(0).min(100_000) as usize
}

/// Chỉ hai mục module này khai mới có trạng thái ở đây; mã ngoài không nhận nhầm trạng thái phát.
fn la_muc_cua(tien_to: &str, id: &str) -> bool {
    id.strip_prefix(tien_to).and_then(|d| d.strip_prefix('.')).is_some_and(|d| matches!(d, "xem" | "dieu_khien"))
}

fn gia_tri(phien: Option<&Value>) -> &'static str {
    match phien.map(|p| p["state"] == "paused") {
        None => "dung",
        Some(true) => "tam_dung",
        Some(false) => "dang_phat",
    }
}

const KHO_PLAYLIST: [&str; 4] = ["nhap_playlist", "tao_playlist", "xoa_playlist", "them_vao_playlist"];

fn hanh_dong(ma: &str, mo_ta: &str, bat_buoc: &[&str], thuoc_tinh: Value) -> Value {
    json!({"hanh_dong": ma, "mo_ta": mo_ta,
        "tham_so": {"type": "object", "required": bat_buoc, "additionalProperties": false, "properties": thuoc_tinh}})
}

/// Trả tên loa trong nhà hoặc ra lệnh cho loa: chỉ quản trị, kẻo khoá khách chỉ được cấp module này lại điều khiển được cả nhà.
fn quan_tri(mut h: Value) -> Value {
    h["chi_quan_tri"] = json!(true);
    h
}

fn cac_hanh_dong_xem() -> Vec<Value> {
    vec![
        quan_tri(hanh_dong("trang_thai", "Bài đang phát lúc hỏi", &[], json!({}))),
        quan_tri(hanh_dong("cac_phien", "Các nhóm loa đang phát, mỗi nhóm một bài", &[], json!({}))),
        hanh_dong("tim", "Tìm bài trên YouTube hoặc Zing MP3; Facebook chỉ nhận link", &["tu_khoa"], json!({
            "tu_khoa": {"type": "string", "minLength": 1, "maxLength": 2048, "description": "Từ khoá, link bài hoặc link playlist"},
            "nguon": {"type": "string", "enum": ["youtube", "zing", "facebook"], "description": "Để trống là YouTube"},
            "gioi_han": {"type": "integer", "minimum": 1, "maximum": 30, "description": "Số kết quả, để trống là 10"},
        })),
        hanh_dong("danh_sach_playlist", "Các playlist trong kho", &[], json!({})),
        quan_tri(hanh_dong("hang_doi_chung", "Hàng đợi chung của nhà, cùng một danh sách với thẻ trong Home Assistant", &[], json!({}))),
    ]
}

fn cac_hanh_dong_dieu_khien() -> Vec<Value> {
    let chuoi = |dai: u32, mo_ta: &str| json!({"type": "string", "minLength": 1, "maxLength": dai, "description": mo_ta});
    let phien = chuoi(64, "Mã phiên; để trống là phiên mới nhất");
    let nguon = json!({"type": "string", "enum": NGUON, "description": "Để trống là YouTube"});
    let muc_tieu = chuoi(2048, "Mã video, link bài, hoặc link thẳng tới tệp âm thanh");
    let ma_playlist = chuoi(64, "Mã playlist trong kho");
    let chi_so = json!({"type": "integer", "minimum": 0, "description": "Vị trí bài, đếm từ 0"});
    let loa = json!({"type": "array", "minItems": 1, "maxItems": 16, "items": {"type": "string", "minLength": 1, "maxLength": 128},
        "description": "Loa hoặc tivi trong Home Assistant, dạng media_player.phong_khach; để trống là loa đang phát"});
    let am_luong = json!({"type": "integer", "minimum": 0, "maximum": 100, "description": "Âm lượng đặt trước khi phát; để trống là giữ nguyên"});
    let che_do = json!({"type": "string", "enum": ["tieng", "hinh"],
        "description": "Bài YouTube trên tivi: «tieng» chỉ phát tiếng, «hinh» mở hình; để trống là theo từng loa"});
    let tron = json!({"type": "boolean", "description": "Phát trộn, mỗi bài một lần"});
    let ma_bai = chuoi(32, "Mã «uid» của bài trong hàng đợi chung");
    vec![
        quan_tri(hanh_dong("phat", "Phát một bài ra loa; không nêu bài thì phát tiếp phiên đang tạm dừng", &[], json!({
            "muc_tieu": muc_tieu, "nguon": nguon, "phien": phien, "playlist_id": ma_playlist, "thiet_bi": loa,
            "tieu_de": {"type": "string", "maxLength": 512, "description": "Không cần, dịch vụ tự tra tên bài"},
            "thoi_luong": {"type": "number", "minimum": 0, "description": "Không cần, dịch vụ tự tra"},
            "am_luong": am_luong, "che_do": che_do,
        }))),
        quan_tri(hanh_dong("tam_dung", "Tạm dừng, giữ nguyên bài", &[], json!({"phien": phien}))),
        quan_tri(hanh_dong("dung", "Dừng hẳn phiên phát", &[], json!({"phien": phien}))),
        quan_tri(hanh_dong("bai_ke", "Sang bài kế trong hàng đợi", &[], json!({"phien": phien}))),
        quan_tri(hanh_dong("bai_truoc", "Về bài trước trong hàng đợi", &[], json!({"phien": phien}))),
        quan_tri(hanh_dong("doi_loa", "Đổi loa của phiên đang phát, loa giữ lại không bị ngắt", &["thiet_bi"], json!({"phien": phien, "thiet_bi": loa}))),
        quan_tri(hanh_dong("phat_tu_hang_doi", "Phát bài ở vị trí chọn, giữ nguyên hàng đợi", &["chi_so"], json!({"phien": phien, "chi_so": chi_so}))),
        quan_tri(hanh_dong("phat_playlist", "Phát một playlist trong kho", &["playlist_id"], json!({
            "playlist_id": ma_playlist, "chi_so": chi_so, "thiet_bi": loa, "tron": tron, "am_luong": am_luong, "che_do": che_do,
        }))),
        quan_tri(hanh_dong("tua", "Tua bài đang phát tới giây chọn", &["giay"], json!({
            "phien": phien, "giay": {"type": "integer", "minimum": 0, "maximum": 86_400, "description": "Giây tính từ đầu bài"},
        }))),
        quan_tri(hanh_dong("am_luong", "Đặt âm lượng mọi loa của phiên đang phát", &["muc"], json!({
            "phien": phien, "muc": {"type": "integer", "minimum": 0, "maximum": 100, "description": "Từ 0 đến 100"},
        }))),
        quan_tri(hanh_dong("phat_hang_doi", "Phát hàng đợi chung của nhà, từ bài hiện tại hoặc bài chọn", &[], json!({
            "ma_bai": ma_bai, "thiet_bi": loa, "tron": tron, "am_luong": am_luong, "che_do": che_do,
        }))),
        quan_tri(hanh_dong("them_vao_hang_doi", "Xếp một bài vào cuối hàng đợi chung của nhà", &["muc_tieu"], json!({
            "muc_tieu": chuoi(2048, "Mã video hoặc link bài"),
            "nguon": {"type": "string", "enum": ["youtube", "zing", "facebook"], "description": "Để trống là YouTube"},
            "tieu_de": {"type": "string", "maxLength": 512, "description": "Tên bài; bài Zing bắt buộc, nguồn khác để trống thì tự tra"},
            "kenh": {"type": "string", "maxLength": 256, "description": "Ca sĩ hoặc kênh"},
            "thoi_luong": {"type": "number", "minimum": 0, "description": "Số giây"},
        }))),
        quan_tri(hanh_dong("bo_khoi_hang_doi", "Bỏ một bài khỏi hàng đợi chung", &["ma_bai"], json!({"ma_bai": ma_bai}))),
        quan_tri(hanh_dong("xoa_het_hang_doi", "Xoá hết hàng đợi chung", &[], json!({}))),
        quan_tri(hanh_dong("chinh_lech_loa", "Chỉnh độ lệch của một loa khi phát cùng loa khác; 0 là bỏ chỉnh", &["loa", "mili_giay"], json!({
            "loa": chuoi(128, "Loa trong Home Assistant, dạng media_player.phong_khach"),
            "mili_giay": {"type": "integer", "minimum": -10_000, "maximum": 10_000, "description": "Âm là phát sớm hơn, dương là muộn hơn"},
        }))),
        quan_tri(hanh_dong("nhap_playlist", "Nhập playlist từ link YouTube, link Zing hoặc mã chia sẻ TTPL1", &["text"], json!({
            "text": chuoi(400_000, "Link playlist hoặc mã chia sẻ"), "ten": chuoi(120, "Tên đặt cho playlist"),
        }))),
        quan_tri(hanh_dong("tao_playlist", "Tạo playlist trống", &["ten"], json!({"ten": chuoi(120, "Tên playlist")}))),
        quan_tri(hanh_dong("xoa_playlist", "Xoá một playlist khỏi kho", &["playlist_id"], json!({"playlist_id": ma_playlist}))),
        quan_tri(hanh_dong("them_vao_playlist", "Thêm một bài vào playlist", &["playlist_id", "muc_tieu"], json!({
            "playlist_id": ma_playlist, "muc_tieu": muc_tieu, "nguon": nguon,
            "tieu_de": {"type": "string", "maxLength": 512, "description": "Tên bài"},
        }))),
    ]
}

impl ModuleRust for YouTube {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move { self.goi(Method::GET, "health", None, &[], CHO_NHANH).await.map(|_| Map::new()) })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            match self.kiem().await {
                Ok(_) if self.nha.loa().is_none() => json!({"ok": true, "ghi_chu": "Tìm bài được; cài thêm module Home Assistant để phát ra loa."}),
                Ok(_) => json!({"ok": true}),
                Err(e) => json!({"ok": false, "loi": e}),
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for YouTube {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            Ok(vec![
                json!({
                    "id": format!("{}.xem", self.tien_to), "ten": "YouTube: tìm và xem", "loai": "cong_cu", "khu": "",
                    "tinh_nang": cac_hanh_dong_xem(), "rui_ro_mac_dinh": "doc", "thuoc_tinh": {},
                }),
                json!({
                    "id": format!("{}.dieu_khien", self.tien_to), "ten": "YouTube: phát ra loa", "loai": "cong_cu", "khu": "",
                    "tinh_nang": cac_hanh_dong_dieu_khien(), "rui_ro_mac_dinh": "ghi", "thuoc_tinh": {},
                }),
            ])
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let ds = self.cac_phien().await?;
            let tt = json!({"gia_tri": gia_tri(ds.first()), "don_vi": null, "luc": ghi_iso_utc_secs(unix_now_secs()), "hop_le": true});
            Ok(ids.into_iter().filter(|id| la_muc_cua(&self.tien_to, id)).map(|id| (id, tt.clone())).collect())
        })
    }

    fn thuc_hien(&self, id: String, viec: String, ts: ThamSo) -> BoxFuture<'_, Kq> {
        self.thuc_hien_cho("quan_tri".into(), id, viec, ts)
    }

    fn thuc_hien_cho(&self, nguoi: String, id: String, viec: String, ts: ThamSo) -> BoxFuture<'_, Kq> {
        Box::pin(async move {
            let kq = match id.strip_prefix(&self.tien_to).and_then(|d| d.strip_prefix('.')) {
                Some("xem") => self.xem(&viec, &ts).await,
                Some("dieu_khien") if KHO_PLAYLIST.contains(&viec.as_str()) => self.kho_playlist(&viec, &ts).await,
                Some("dieu_khien") => self.dieu_khien(&nguoi, &viec, &ts).await,
                _ => Err("Không có thiết bị này.".into()),
            };
            Ok(kq.unwrap_or_else(|e| json!({"ok": false, "loi": e})))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_ma_video_tu_moi_dang_link() {
        for s in [
            "dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?t=5",
            "https://www.youtube.com/watch?list=PL1&v=dQw4w9WgXcQ",
            "https://m.youtube.com/shorts/dQw4w9WgXcQ",
        ] {
            assert_eq!(ma_youtube(s).as_deref(), Some("dQw4w9WgXcQ"), "{s}");
        }
        for s in ["", "ngan", "https://youtube.com.gia.example/watch?v=dQw4w9WgXcQ", "https://www.youtube.com/playlist?list=PL1"] {
            assert_eq!(ma_youtube(s), None, "{s}");
        }
    }

    #[test]
    fn trang_thai_chi_tra_hai_muc_cua_module() {
        assert!(la_muc_cua("youtube", "youtube.xem"));
        assert!(la_muc_cua("youtube", "youtube.dieu_khien"));
        for id in ["youtube.khac", "ha.light_a", "youtube", "youtube2.xem"] {
            assert!(!la_muc_cua("youtube", id), "{id}");
        }
    }

    #[test]
    fn moi_hanh_dong_sua_kho_playlist_chi_danh_cho_quan_tri() {
        let ds = cac_hanh_dong_dieu_khien();
        for ma in KHO_PLAYLIST {
            let h = ds.iter().find(|h| h["hanh_dong"] == ma).expect("hành động sửa kho");
            assert_eq!(h["chi_quan_tri"], true, "{ma}");
        }
    }

    #[test]
    fn mo_hang_chung_tu_the_dien_thoai_sau_khoi_dong_lai_thi_nhan_hang_chung() {
        // w2a vừa khởi động lại nên không có dấu da_phat; phiên đang ở bài tại con trỏ hàng chung.
        let bai_a = json!({"source": "youtube", "id": "aaaaaaaaaaa"});
        let chung = json!({"queue": {"current": "mot", "items": [
            {"uid": "mot", "source": "youtube", "id": "aaaaaaaaaaa"},
            {"uid": "hai", "source": "youtube", "id": "bbbbbbbbbbb"},
        ]}});
        assert!(nhan_hang_chung(None, &bai_a, &chung));
    }

    #[test]
    fn home_assistant_tu_sang_bai_thi_van_nhan_hang_chung() {
        // Module phát hàng chung ở bài A, Home Assistant tự sang B: dấu còn ghi A, con trỏ đã ở B.
        let bai_a = json!({"source": "youtube", "id": "aaaaaaaaaaa"});
        let bai_b = json!({"source": "youtube", "id": "bbbbbbbbbbb"});
        let chung = json!({"queue": {"current": "hai", "items": [
            {"uid": "mot", "source": "youtube", "id": "aaaaaaaaaaa"},
            {"uid": "hai", "source": "youtube", "id": "bbbbbbbbbbb"},
        ]}});
        assert!(nhan_hang_chung(Some(&(true, bai_a)), &bai_b, &chung));
    }

    #[test]
    fn phat_mot_bai_le_trung_con_tro_thi_khong_nhan_hang_chung() {
        // Module vừa phát một bài lẻ trùng bài ở con trỏ: không dịch con trỏ hàng chung.
        let bai_a = json!({"source": "youtube", "id": "aaaaaaaaaaa"});
        let chung = json!({"queue": {"current": "mot", "items": [
            {"uid": "mot", "source": "youtube", "id": "aaaaaaaaaaa"},
            {"uid": "hai", "source": "youtube", "id": "bbbbbbbbbbb"},
        ]}});
        assert!(!nhan_hang_chung(Some(&(false, bai_a.clone())), &bai_a, &chung));
    }

    #[test]
    fn phien_da_neu_thang_loa_chon_kem_ca_hai_phong() {
        let phien = |ma: &str, loa: &str| json!({"session_id": ma, "output_entity_ids": [loa]});
        let ds = || vec![phien("khach", "media_player.khach"), phien("ngu", "media_player.ngu")];
        let ca_hai = vec!["media_player.ngu".to_string(), "media_player.khach".to_string()];
        // Phiên phòng ngủ nêu rõ, loa chọn gồm cả hai phòng: vẫn đúng phiên phòng ngủ, không lấy phiên mới hơn.
        assert_eq!(chon_phien_lenh(ds(), Some("ngu"), &ca_hai).expect("phiên ngủ")["session_id"], "ngu");
        // Chưa nêu phiên, chỉ chọn loa phòng ngủ: phiên của loa đó.
        assert_eq!(chon_phien_lenh(ds(), None, &ca_hai[..1]).expect("phiên ngủ")["session_id"], "ngu");
        // Phiên nêu rõ mà loa chọn không thuộc phiên đó: báo lỗi, không lặng lẽ sang phòng khác.
        assert!(chon_phien_lenh(ds(), Some("ngu"), &ca_hai[1..]).is_err());
    }

}
