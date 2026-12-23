//! youtube — tìm bài và phát YouTube, Zing, Facebook ra loa trong nhà.
//!
//! Hai nơi làm việc thật: dịch vụ phụ `dich-vu/youtube-phat` tìm bài, giải luồng, giữ playlist và phiên phát; tích hợp «TriTue YouTube
//! Player» trong Home Assistant ra lệnh cho loa và tự sang bài kế. Module chỉ nối hai bên, không giữ trạng thái nào.
//!
//! Khác bản Python, có chủ ý: bản Python ghi phiên «đang phát» mà không loa nào kêu, bản này chỉ báo xong khi Home Assistant đã nhận
//! lệnh. Tua và sửa hàng đợi chưa có vì dịch vụ chưa mở đường cho hai việc đó; trang tự ẩn nút theo các hành động module khai.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Map, Value, json};

use super::cong_nha::CongNha;
use super::dich_vu_phu::{DichVuPhu, cach_goi_noi_bo};
use super::loa::{LenhNhac, Loa};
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
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let dv = DichVuPhu::doc(bc, "dia_chi", "http://127.0.0.1:8713", "khoa_dich_vu")?;
    Ok(Arc::new(YouTube {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        dich_vu: dv.ok_or("Chưa nhập khoá dịch vụ (khoa_dich_vu), lấy ở tệp integration_token của dịch vụ youtube-phat.")?,
        nha: bc.nha.clone().ok_or("Module này phải chạy trong máy chủ.")?,
        lenh: tokio::sync::Mutex::default(),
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

    /// Các phiên đang phát, mới nhất trước, kèm trạng thái và vị trí thật của loa đầu tiên.
    async fn cac_phien(&self) -> Result<Vec<Value>, String> {
        let mut v = self.goi(Method::GET, "status", None, &[], CHO_XEM).await?;
        let Value::Array(mut ds) = v["sessions"].take() else { return Err("Dịch vụ youtube-phat bản cũ, hãy cập nhật dịch vụ.".into()) };
        ds.retain(|s| s["state"] == "playing" && s["item"].is_object());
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
        let loa = self.nha.loa().ok_or("Chưa cài module Home Assistant nên chưa có loa nào để phát.")?;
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
            let kiem = self.nha.kiem_lenh(&loa.ma_thiet_bi(l), "phat", &Map::new()).await;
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

    async fn phat_bai(&self, (nguon, bai): (String, String), loa: Vec<String>, phien: Option<String>, playlist: Option<String>) -> Kq {
        let noi = self.kiem_loa(&loa).await?;
        let dau = loa[0].clone();
        noi.phat_nhac(LenhNhac::Phat { nguon, bai, loa, phien, them_loa: false, playlist }).await?;
        self.da_xong(&dau).await
    }

    async fn phat(&self, nguoi: &str, ts: &ThamSo) -> Kq {
        if let Some(bai) = chu(ts, "muc_tieu") {
            let bai = (chu(ts, "nguon").unwrap_or("youtube").to_string(), bai.to_string());
            let playlist = chu(ts, "playlist_id").map(str::to_string);
            return self.phat_bai(bai, self.chon_loa(ts).await?, None, playlist).await;
        }
        if ts.contains_key("playlist_id") {
            return self.phat_playlist(ts).await;
        }
        self.lenh_tung_loa(nguoi, ts, "phat").await
    }

    /// Tạm dừng hoặc phát tiếp: đúng nút của từng loa ở trang Thiết bị.
    async fn lenh_tung_loa(&self, nguoi: &str, ts: &ThamSo, viec: &str) -> Kq {
        let p = self.phien(ts).await?;
        let ds = ds_chu(&p["output_entity_ids"]);
        let loa = self.kiem_loa(&ds).await?;
        for l in &ds {
            self.nha.lam(nguoi, &loa.ma_thiet_bi(l), viec, &Map::new()).await.map_err(|e| format!("«{l}»: {e}"))?;
        }
        self.da_xong(&ds[0]).await
    }

    async fn phat_playlist(&self, ts: &ThamSo) -> Kq {
        let v = self.goi(Method::GET, "playlists", None, &[], CHO_NHANH).await?;
        let ma = chu(ts, "playlist_id").unwrap_or("");
        let p = v["playlists"].as_array().and_then(|ds| ds.iter().find(|p| p["id"] == ma)).ok_or_else(|| cau_loi("playlist_not_found"))?;
        let bai = bai_cua(&p["items"][vi_tri(ts)]).ok_or("Playlist không có bài ở vị trí đó.")?;
        self.phat_bai(bai, self.chon_loa(ts).await?, None, Some(ma.into())).await
    }

    async fn phat_tu_hang_doi(&self, ts: &ThamSo) -> Kq {
        let p = self.phien(ts).await?;
        let bai = bai_cua(&p["queue"]["items"][vi_tri(ts)]).ok_or("Hàng đợi không có bài ở vị trí đó.")?;
        let phien = p["session_id"].as_str().map(str::to_string);
        self.phat_bai(bai, ds_chu(&p["output_entity_ids"]), phien, None).await
    }

    async fn chuyen_bai(&self, ts: &ThamSo, buoc: i64) -> Kq {
        let p = self.phien(ts).await?;
        let moi = p["queue"]["index"].as_i64().unwrap_or(0) + buoc;
        if moi < 0 {
            return Err("Đang ở đầu hàng đợi, không còn bài trước.".into());
        }
        if p["queue"]["items"].get(moi as usize).is_none() {
            return Err("Đã hết hàng đợi, không còn bài kế.".into());
        }
        let ds = ds_chu(&p["output_entity_ids"]);
        let loa = self.kiem_loa(&ds).await?;
        loa.phat_nhac(LenhNhac::ChuyenBai { phien: p["session_id"].as_str().unwrap_or("").into(), buoc }).await?;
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
            loa.phat_nhac(LenhNhac::Phat { nguon, bai, loa: them, phien, them_loa: true, playlist: None }).await?;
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
            _ => Err("Hành động này không có.".into()),
        }
    }

    async fn dieu_khien(&self, nguoi: &str, viec: &str, ts: &ThamSo) -> Kq {
        let _mot = self.lenh.lock().await;
        match viec {
            "phat" => self.phat(nguoi, ts).await,
            "tam_dung" => self.lenh_tung_loa(nguoi, ts, "tam_dung").await,
            "dung" => self.dung_phien(ts).await,
            "bai_ke" => self.chuyen_bai(ts, 1).await,
            "bai_truoc" => self.chuyen_bai(ts, -1).await,
            "doi_loa" => self.doi_loa(ts).await,
            "phat_tu_hang_doi" => self.phat_tu_hang_doi(ts).await,
            "phat_playlist" => self.phat_playlist(ts).await,
            _ => Err("Hành động này không có.".into()),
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

fn vi_tri(ts: &ThamSo) -> usize {
    ts.get("chi_so").and_then(Value::as_u64).unwrap_or(0).min(100_000) as usize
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
    vec![
        quan_tri(hanh_dong("phat", "Phát một bài ra loa; không nêu bài thì phát tiếp phiên đang tạm dừng", &[], json!({
            "muc_tieu": muc_tieu, "nguon": nguon, "phien": phien, "playlist_id": ma_playlist, "thiet_bi": loa,
            "tieu_de": {"type": "string", "maxLength": 512, "description": "Không cần, dịch vụ tự tra tên bài"},
            "thoi_luong": {"type": "number", "minimum": 0, "description": "Không cần, dịch vụ tự tra"},
        }))),
        quan_tri(hanh_dong("tam_dung", "Tạm dừng, giữ nguyên bài", &[], json!({"phien": phien}))),
        quan_tri(hanh_dong("dung", "Dừng hẳn phiên phát", &[], json!({"phien": phien}))),
        quan_tri(hanh_dong("bai_ke", "Sang bài kế trong hàng đợi", &[], json!({"phien": phien}))),
        quan_tri(hanh_dong("bai_truoc", "Về bài trước trong hàng đợi", &[], json!({"phien": phien}))),
        quan_tri(hanh_dong("doi_loa", "Đổi loa của phiên đang phát, loa giữ lại không bị ngắt", &["thiet_bi"], json!({"phien": phien, "thiet_bi": loa}))),
        quan_tri(hanh_dong("phat_tu_hang_doi", "Phát bài ở vị trí chọn, giữ nguyên hàng đợi", &["chi_so"], json!({"phien": phien, "chi_so": chi_so}))),
        quan_tri(hanh_dong("phat_playlist", "Phát một playlist trong kho", &["playlist_id"], json!({
            "playlist_id": ma_playlist, "chi_so": chi_so, "thiet_bi": loa,
        }))),
        hanh_dong("nhap_playlist", "Nhập playlist từ link YouTube, link Zing hoặc mã chia sẻ TTPL1", &["text"], json!({
            "text": chuoi(400_000, "Link playlist hoặc mã chia sẻ"), "ten": chuoi(120, "Tên đặt cho playlist"),
        })),
        hanh_dong("tao_playlist", "Tạo playlist trống", &["ten"], json!({"ten": chuoi(120, "Tên playlist")})),
        hanh_dong("xoa_playlist", "Xoá một playlist khỏi kho", &["playlist_id"], json!({"playlist_id": ma_playlist})),
        hanh_dong("them_vao_playlist", "Thêm một bài vào playlist", &["playlist_id", "muc_tieu"], json!({
            "playlist_id": ma_playlist, "muc_tieu": muc_tieu, "nguon": nguon,
            "tieu_de": {"type": "string", "maxLength": 512, "description": "Tên bài"},
        })),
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
            Ok(ids.into_iter().map(|id| (id, tt.clone())).collect())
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
}
