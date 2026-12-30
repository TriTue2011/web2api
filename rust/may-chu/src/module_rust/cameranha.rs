//! cameranha — chụp ảnh, nhận cảnh báo chuyển động và phát tiếng qua loa camera (bản Rust của `modules/cameranha`).
//!
//! Có khoá dịch vụ phụ thì mọi việc đi qua `dich-vu/camera` (có ffmpeg: camera RTSP, thu nhỏ ảnh, loa). Không có thì chụp thẳng
//! từ go2rtc. Cảnh báo do Frigate gọi vào cửa webhook, chỉ giữ tóm tắt trong RAM.
//!
//! Khác bản Python, có chủ ý:
//! - chưa bật «cho_ai_xem» thì camera KHÔNG khai hành động chụp, thay vì khai rồi luôn báo lỗi; bật lên là danh sách hành động
//!   đổi nên quản trị phải xác nhận lại thiết bị;
//! - lưu cấu hình thì gọi thật: dịch vụ phụ phải nhận khoá và mọi camera, go2rtc phải có đúng tên luồng;
//! - đăng ký bảng camera trước mỗi lượt gọi: dịch vụ phụ khởi động lại là quên bảng, bản Python khi đó hỏng tới lúc lưu lại.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Method;
use serde_json::{Map, Value, json};

use super::dich_vu_phu::{DichVuPhu, cach_goi_noi_bo, doc_goc};
use super::{BoiCanh, BoxFuture, LoiGoi, ModuleRust, TraVe, doc_mang, goi_http, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::quan_tri::tien_ich::bo_dau;
use crate::quan_tri::webhook::{CauHinhWebhook, WebhookProvider};
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const DICH_VU_MAC_DINH: &str = "http://127.0.0.1:8714";
const CANH_BAO_GIU: usize = 20;
const TRAN_ANH: usize = 8 * 1024 * 1024;
/// Dịch vụ phụ nhận tối đa 2 MB âm thanh.
const TRAN_AM_THANH_B64: usize = 2_800_000;
/// Mô hình nhìn ảnh không cần hơn, ảnh to chỉ tốn token.
const RONG_CHO_AI: &str = "768";

struct Camera {
    slug: String,
    ten: String,
    /// Đúng khuôn `/dang-ky` của dịch vụ phụ. Chứa mật khẩu: không đưa vào câu lỗi, trạng thái hay nhật ký.
    ban_ghi: Value,
    /// Gốc go2rtc; `None` là camera RTSP khai thẳng.
    go2rtc: Option<String>,
}

struct CanhBao {
    id: String,
    loai: String,
    camera: String,
    luc: String,
}

struct CameraNha {
    id: String,
    tien_to: String,
    ds: Vec<Camera>,
    dich_vu: Option<DichVuPhu>,
    loa: bool,
    cho_anh: bool,
    phat_toi_da: u64,
    co_webhook: bool,
    canh_bao: Mutex<VecDeque<CanhBao>>,
    /// Phiên bộ đàm → (camera, người mở, lúc dùng gần nhất): phiên của camera này không dùng qua loa camera khác.
    phien_bo_dam: Mutex<HashMap<String, (String, String, Instant)>>,
}

/// Tên camera thành mã: bỏ dấu, chữ thường, số và «-».
fn slug(ten: &str) -> String {
    let mut ra = String::new();
    for c in bo_dau(ten).chars() {
        if c.is_ascii_alphanumeric() {
            ra.push(c.to_ascii_lowercase());
        } else if !ra.is_empty() && !ra.ends_with('-') {
            ra.push('-');
        }
    }
    ra.trim_end_matches('-').to_string()
}

fn doc_camera(i: usize, muc: &Value) -> Result<Camera, String> {
    let chu = |k: &str| muc[k].as_str().map_or("", str::trim);
    let ten = sach(chu("name"), 60);
    let slug = slug(&ten);
    if slug.is_empty() {
        return Err(format!("Camera thứ {} thiếu tên (name).", i + 1));
    }
    let loi = |e: &str| format!("Camera «{ten}»: {e}.");
    let go2rtc = match chu("kind") {
        "" | "go2rtc" => {
            if chu("src").is_empty() {
                return Err(loi("thiếu tên luồng (src)"));
            }
            Some(doc_goc(chu("base")).map_err(|e| loi(&format!("địa chỉ go2rtc (base) {e}")))?)
        }
        "rtsp" => {
            for (k, bat_buoc) in [("url", true), ("url_ai", false)] {
                let trong = chu(k).is_empty();
                let dung = reqwest::Url::parse(chu(k)).is_ok_and(|u| u.scheme() == "rtsp" && u.has_host());
                if (trong && bat_buoc) || (!trong && !dung) {
                    return Err(loi(&format!("«{k}» phải có dạng rtsp://…")));
                }
            }
            None
        }
        _ => return Err(loi("«kind» phải là go2rtc hoặc rtsp")),
    };
    let mut ban_ghi = json!({"id": slug, "name": ten, "kind": if go2rtc.is_some() { "go2rtc" } else { "rtsp" }});
    for k in ["base", "src", "src_ai", "url", "url_ai", "username", "password", "cho_loa"] {
        if !muc[k].is_null() {
            ban_ghi[k] = muc[k].clone();
        }
    }
    Ok(Camera { slug, ten, ban_ghi, go2rtc })
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let mut ds: Vec<Camera> = Vec::new();
    for (i, muc) in doc_mang(bc.cau_hinh.get("danh_sach_camera"), "danh_sach_camera")?.iter().enumerate() {
        let c = doc_camera(i, muc)?;
        if ds.iter().any(|d| d.slug == c.slug) {
            return Err(format!("Có hai camera cùng tên «{}»; đặt tên khác nhau.", c.ten));
        }
        ds.push(c);
    }
    if ds.is_empty() {
        return Err("Chưa có camera nào trong danh_sach_camera.".into());
    }
    let dich_vu = DichVuPhu::doc(bc, "dich_vu_url", DICH_VU_MAC_DINH, "dich_vu_khoa")?;
    let loa = bc.dung("loa_bat", false)?;
    if dich_vu.is_none() {
        if let Some(c) = ds.iter().find(|c| c.go2rtc.is_none()) {
            return Err(format!("Camera «{}» khai bằng RTSP nên cần dịch vụ phụ camera: nhập dich_vu_khoa.", c.ten));
        }
        if loa {
            return Err("Phát tiếng qua loa cần dịch vụ phụ camera: nhập dich_vu_khoa.".into());
        }
    }
    Ok(Arc::new(CameraNha {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        ds,
        dich_vu,
        loa,
        cho_anh: bc.dung("cho_ai_xem", false)?,
        phat_toi_da: bc.so("phat_toi_da_giay", 10, 1..=30)?,
        co_webhook: !bc.chu("ma_webhook").is_empty(),
        canh_bao: Mutex::default(),
        phien_bo_dam: Mutex::default(),
    }))
}

/// Rộng × cao trong đầu tệp JPEG; không phải JPEG đọc được thì `None`.
pub(crate) fn kich_thuoc_jpeg(b: &[u8]) -> Option<(u16, u16)> {
    let mut con = b.strip_prefix(&[0xFF, 0xD8])?;
    loop {
        let [0xFF, dau, sau @ ..] = con else { return None };
        match dau {
            0xFF => con = &con[1..],
            0x01 | 0xD0..=0xD8 => con = sau,
            _ => {
                let dai = usize::from(u16::from_be_bytes([*sau.first()?, *sau.get(1)?]));
                // SOF0–SOF15, trừ DHT, JPG và DAC là các đoạn không mang kích thước.
                if (0xC0..=0xCF).contains(dau) && !matches!(dau, 0xC4 | 0xC8 | 0xCC) {
                    let so = |i: usize| Some(u16::from_be_bytes([*sau.get(i)?, *sau.get(i + 1)?])).filter(|n| *n > 0);
                    return Some((so(5)?, so(3)?));
                }
                con = sau.get(dai.max(2)..)?;
            }
        }
    }
}

impl Camera {
    fn chu(&self, k: &str) -> &str {
        self.ban_ghi[k].as_str().map_or("", str::trim)
    }

    async fn goi_go2rtc(&self, goc: &str, duong: &str, tham_so: &[(&str, &str)]) -> Result<TraVe, String> {
        let gan = |yc: reqwest::RequestBuilder| {
            let yc = yc.query(tham_so);
            if self.chu("username").is_empty() { yc } else { yc.basic_auth(self.chu("username"), self.ban_ghi["password"].as_str()) }
        };
        let cach = cach_goi_noi_bo(Duration::from_secs(20), TRAN_ANH);
        let tra = goi_http(cach, Method::GET, &format!("{goc}{duong}"), gan).await.map_err(|e| match e {
            LoiGoi::DiaChi => format!("Camera «{}»: địa chỉ go2rtc phải nằm trong mạng nhà.", self.ten),
            e => format!("Camera «{}»: go2rtc {}.", self.ten, e.cau()),
        })?;
        match tra.ma {
            200 => Ok(tra),
            401 | 403 => Err(format!("Camera «{}»: go2rtc không nhận tài khoản hoặc mật khẩu.", self.ten)),
            404 => Err(format!("Camera «{}»: go2rtc không có luồng này.", self.ten)),
            ma => Err(format!("Camera «{}»: go2rtc trả mã {ma}.", self.ten)),
        }
    }

    /// Luồng `chup_thang` sẽ chọn; kiểm cấu hình phải kiểm đúng luồng này.
    fn luong_chup(&self, cho_ai: bool) -> &str {
        let phu = self.chu("src_ai");
        // Luồng phụ dạng rtsp:// chỉ dịch vụ phụ mở được.
        if cho_ai && !phu.is_empty() && !phu.contains("://") { phu } else { self.chu("src") }
    }

    async fn chup_thang(&self, goc: &str, cho_ai: bool) -> Result<Vec<u8>, String> {
        let src = self.luong_chup(cho_ai);
        let mut tham_so = vec![("src", src)];
        if cho_ai {
            tham_so.push(("w", RONG_CHO_AI));
        }
        Ok(self.goi_go2rtc(goc, "/api/frame.jpeg", &tham_so).await?.than)
    }
}

impl CameraNha {
    async fn dang_ky(&self, dv: &DichVuPhu) -> Result<(), String> {
        let bang: Vec<&Value> = self.ds.iter().map(|c| &c.ban_ghi).collect();
        let cach = cach_goi_noi_bo(Duration::from_secs(15), 64 * 1024);
        dv.lenh("/dang-ky", &json!({"danh_sach": bang}), cach).await.map(|_| ())
    }

    async fn chup(&self, cam: &Camera, cho_ai: bool) -> Result<Value, String> {
        let anh = match (&self.dich_vu, &cam.go2rtc) {
            (Some(dv), _) => {
                self.dang_ky(dv).await?;
                let than = json!({"cam_id": cam.slug, "cho_ai": cho_ai});
                let v = dv.lenh("/chup", &than, cach_goi_noi_bo(Duration::from_secs(30), TRAN_ANH * 4 / 3)).await?;
                STANDARD.decode(v["anh_b64"].as_str().unwrap_or("")).unwrap_or_default()
            }
            (None, Some(goc)) => cam.chup_thang(goc, cho_ai).await?,
            (None, None) => return Err("Camera RTSP cần dịch vụ phụ.".into()),
        };
        let (rong, cao) = kich_thuoc_jpeg(&anh).ok_or_else(|| format!("Camera «{}» không trả về ảnh JPEG.", cam.ten))?;
        Ok(json!({"ok": true, "trang_thai_moi": {
            "anh_base64": STANDARD.encode(anh), "dinh_dang": "image/jpeg", "kich_thuoc": [rong, cao], "luc": ghi_iso_utc_secs(unix_now_secs()),
        }}))
    }

    async fn loa(&self, cam: &Camera, nguoi_goi: &str, hanh_dong: &str, tham_so: &Map<String, Value>) -> Result<Value, String> {
        let dv = self.dich_vu.as_ref().filter(|_| self.loa).ok_or("Loa camera đang tắt trong cấu hình.")?;
        let chu = |k: &str| tham_so.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or(format!("Thiếu «{k}»."));
        // Dịch vụ phụ chỉ biết mã phiên: module phải tự gắn phiên với camera và người mở.
        if matches!(hanh_dong, "bo_dam_them" | "bo_dam_dong") {
            let phien = chu("phien")?;
            let mut bang = self.phien_bo_dam.lock().unwrap_or_else(PoisonError::into_inner);
            bang.retain(|_, (_, _, luc)| luc.elapsed() < Duration::from_secs(300));
            if bang.get(phien).is_none_or(|(slug, nguoi, _)| slug != &cam.slug || nguoi != nguoi_goi) {
                return Err("Phiên bộ đàm không thuộc camera hoặc người mở này; hãy mở phiên mới.".into());
            }
        }
        let (duong, than) = match hanh_dong {
            "phat" => {
                let giay = tham_so.get("toi_da_giay").and_then(Value::as_u64).unwrap_or(self.phat_toi_da).clamp(1, self.phat_toi_da);
                ("/phat", json!({"cam_id": cam.slug, "am_thanh_b64": chu("am_thanh_b64")?, "toi_da_giay": giay}))
            }
            "bo_dam_mo" => ("/bo_dam/mo", json!({"cam_id": cam.slug})),
            "bo_dam_them" => ("/bo_dam/them", json!({"phien": chu("phien")?, "alaw_b64": chu("alaw_b64")?})),
            "bo_dam_dong" => ("/bo_dam/dong", json!({"phien": chu("phien")?})),
            _ => return Err("Loa camera không có hành động đó.".into()),
        };
        // Phiên bộ đàm đang mở không cần tra bảng camera nữa.
        if than.get("cam_id").is_some() {
            self.dang_ky(dv).await?;
        }
        let kq = dv.lenh(duong, &than, cach_goi_noi_bo(Duration::from_secs(40), 64 * 1024)).await?;
        let mut bang = self.phien_bo_dam.lock().unwrap_or_else(PoisonError::into_inner);
        bang.retain(|_, (_, _, luc)| luc.elapsed() < Duration::from_secs(300));
        match hanh_dong {
            "bo_dam_mo" => {
                if let Some(phien) = kq["phien"].as_str().filter(|p| !p.is_empty()) {
                    bang.insert(phien.to_string(), (cam.slug.clone(), nguoi_goi.to_string(), Instant::now()));
                }
            }
            "bo_dam_them" => {
                if let Some(muc) = bang.get_mut(chu("phien")?) {
                    muc.2 = Instant::now();
                }
            }
            "bo_dam_dong" => {
                bang.remove(chu("phien")?);
            }
            _ => {}
        }
        Ok(kq)
    }

    async fn lam(&self, nguoi_goi: &str, id: &str, hanh_dong: &str, tham_so: &Map<String, Value>) -> Result<Value, String> {
        let ma = id.strip_prefix(&self.tien_to).and_then(|s| s.strip_prefix('.')).unwrap_or("");
        let (la_loa, ma) = ma.strip_prefix("phat_").map_or((false, ma), |m| (true, m));
        let Some(cam) = self.ds.iter().find(|c| c.slug == ma) else {
            return Ok(json!({"ok": false, "loi": "Không có camera này."}));
        };
        let kq = match hanh_dong {
            _ if la_loa => self.loa(cam, nguoi_goi, hanh_dong, tham_so).await,
            "canh_bao_moi_nhat" => {
                let giu = self.canh_bao.lock().unwrap_or_else(PoisonError::into_inner);
                let ds: Vec<Value> = giu
                    .iter()
                    .rev()
                    .filter(|cb| self.cua(cam, cb))
                    .map(|cb| json!({"id": cb.id, "loai": cb.loai, "camera": cb.camera, "luc": cb.luc}))
                    .collect();
                Ok(json!({"ok": true, "canh_bao": ds}))
            }
            // Chặn theo dữ liệu trả ra: mọi đường lấy ảnh đều qua đây.
            "chup" | "chup_cho_ai" if !self.cho_anh => Err("Chưa cho phép lấy ảnh camera (cho_ai_xem) trong cấu hình.".into()),
            "chup" | "chup_cho_ai" => self.chup(cam, hanh_dong == "chup_cho_ai").await,
            _ => Err("Camera không có hành động đó.".into()),
        };
        Ok(kq.unwrap_or_else(|e| json!({"ok": false, "loi": e})))
    }

    /// Frigate đặt tên camera riêng: khớp theo tên hiển thị hoặc tên luồng.
    fn cua(&self, cam: &Camera, cb: &CanhBao) -> bool {
        let ten = slug(&cb.camera);
        ten == cam.slug || ten == slug(cam.chu("src"))
    }
}

fn hanh_dong_loa() -> Value {
    let chuoi = |mo_ta: &str, dai: usize| json!({"type": "string", "bi_mat": true, "minLength": 1, "maxLength": dai, "description": mo_ta});
    let phien = chuoi("Mã phiên do bo_dam_mo trả về", 200);
    json!([
        {"hanh_dong": "phat", "mo_ta": "Phát một đoạn âm thanh ra loa camera", "rui_ro": "nguy_hiem", "tham_so": {
            "type": "object", "required": ["am_thanh_b64"], "additionalProperties": false, "properties": {
                "am_thanh_b64": chuoi("Tệp WAV hoặc MP3 mã base64", TRAN_AM_THANH_B64),
                "toi_da_giay": {"type": "integer", "minimum": 1, "maximum": 30, "description": "Phát nhiều nhất bao nhiêu giây"}}}},
        {"hanh_dong": "bo_dam_mo", "mo_ta": "Mở bộ đàm hai chiều với camera", "rui_ro": "nguy_hiem"},
        {"hanh_dong": "bo_dam_them", "mo_ta": "Gửi tiếng vào bộ đàm đang mở", "rui_ro": "nguy_hiem", "tham_so": {
            "type": "object", "required": ["phien", "alaw_b64"], "additionalProperties": false,
            "properties": {"phien": phien, "alaw_b64": chuoi("Tiếng A-law 8 kHz mã base64", TRAN_AM_THANH_B64)}}},
        {"hanh_dong": "bo_dam_dong", "mo_ta": "Đóng bộ đàm", "tham_so": {
            "type": "object", "required": ["phien"], "additionalProperties": false, "properties": {"phien": phien}}},
    ])
}

impl ModuleRust for CameraNha {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            if let Some(dv) = &self.dich_vu {
                self.dang_ky(dv).await?;
                return Ok(Map::new());
            }
            for (cam, goc) in self.ds.iter().filter_map(|c| Some((c, c.go2rtc.as_ref()?))) {
                // Danh sách luồng chứ không chụp thử: camera chạy pin hay đang tắt vẫn lưu được cấu hình.
                let luong = cam.goi_go2rtc(goc, "/api/streams", &[]).await?.json();
                // Bật cho AI xem thì luồng phụ `src_ai` cũng phải có thật, không đợi tới lúc chụp mới hỏng.
                for ten_luong in [cam.luong_chup(false), cam.luong_chup(self.cho_anh)] {
                    if luong.get(ten_luong).is_none() {
                        return Err(format!("Camera «{}»: go2rtc không có luồng tên «{}».", cam.ten, sach(ten_luong, 60)));
                    }
                }
            }
            Ok(Map::new())
        })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            let mut ra = json!({"ok": true, "so_camera": self.ds.len(), "dich_vu_phu": self.dich_vu.is_some(), "loa_bat": self.loa,
                "cho_lay_anh": self.cho_anh, "so_canh_bao_giu": self.canh_bao.lock().unwrap_or_else(PoisonError::into_inner).len()});
            if let Err(e) = self.kiem().await {
                ra["ok"] = json!(false);
                ra["loi"] = json!(e);
            }
            ra
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }

    fn webhook(self: Arc<Self>) -> Option<Arc<dyn WebhookProvider>> {
        self.co_webhook.then_some(self as _)
    }
}

impl NguonThucThe for CameraNha {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let mut ra = Vec::new();
            for cam in &self.ds {
                let mut tn = vec![json!({"hanh_dong": "canh_bao_moi_nhat", "mo_ta": "Xem các cảnh báo chuyển động gần nhất"})];
                if self.cho_anh {
                    tn.push(json!({"hanh_dong": "chup", "mo_ta": "Chụp một ảnh hiện tại"}));
                    tn.push(json!({"hanh_dong": "chup_cho_ai", "mo_ta": "Chụp ảnh nhỏ cho mô hình nhìn ảnh"}));
                }
                ra.push(json!({"id": format!("{}.{}", self.tien_to, cam.slug), "ten": format!("Camera {}", cam.ten), "loai": "camera",
                    "thuoc_tinh": {}, "rui_ro_mac_dinh": "doc", "tinh_nang": tn}));
                if self.loa {
                    ra.push(json!({"id": format!("{}.phat_{}", self.tien_to, cam.slug), "ten": format!("Loa camera {}", cam.ten),
                        "loai": "camera_phat", "thuoc_tinh": {}, "rui_ro_mac_dinh": "nguy_hiem", "tinh_nang": hanh_dong_loa()}));
                }
            }
            Ok(ra)
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let giu = self.canh_bao.lock().unwrap_or_else(PoisonError::into_inner);
            let mut ra = BTreeMap::new();
            for cam in &self.ds {
                let cuoi = giu.iter().rev().find(|cb| self.cua(cam, cb));
                let (gia_tri, luc) = cuoi.map_or(("Chưa có cảnh báo".into(), None), |cb| (format!("Cảnh báo: {}", cb.loai), Some(&cb.luc)));
                ra.insert(format!("{}.{}", self.tien_to, cam.slug), json!({"gia_tri": gia_tri, "don_vi": null, "luc": luc, "hop_le": true}));
            }
            ra.retain(|id, _| ids.contains(id));
            Ok(ra)
        })
    }

    fn thuc_hien(&self, id: String, hanh_dong: String, tham_so: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { self.lam("", &id, &hanh_dong, &tham_so).await })
    }

    fn thuc_hien_cho(&self, nguoi_goi: String, id: String, hanh_dong: String, tham_so: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { self.lam(&nguoi_goi, &id, &hanh_dong, &tham_so).await })
    }
}

impl WebhookProvider for CameraNha {
    fn id(&self) -> &str {
        &self.id
    }

    fn cau_hinh(&self) -> CauHinhWebhook {
        CauHinhWebhook { bi_mat: Some("ma_webhook".into()), tran_byte: Some(65_536), ..CauHinhWebhook::default() }
    }

    /// Frigate gửi «new», nhiều «update» rồi «end» cho cùng một sự kiện: chỉ lấy tin đầu.
    fn id_su_kien(&self, body: &Value) -> Option<String> {
        body["after"]["id"].as_str().map(str::trim).filter(|m| !m.is_empty()).map(|m| format!("frigate-{m}"))
    }

    fn xu_ly(&self, payload: Value) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let sau = &payload["after"];
            let chu = |v: &Value| sach(v.as_str().unwrap_or(""), 60);
            let camera = chu(&sau["camera"]);
            // Không rõ camera nào thì không phải sự kiện chuyển động của Frigate (ví dụ tin thử); vẫn trả ok để nó không gửi lại.
            if !camera.is_empty() {
                let loai = Some(chu(&sau["label"])).filter(|l| !l.is_empty()).unwrap_or_else(|| "chuyển động".into());
                let cb = CanhBao { id: chu(&sau["id"]), loai, camera, luc: ghi_iso_utc_secs(unix_now_secs()) };
                let mut giu = self.canh_bao.lock().unwrap_or_else(PoisonError::into_inner);
                giu.push_back(cb);
                if giu.len() > CANH_BAO_GIU {
                    giu.pop_front();
                }
            }
            Ok(json!({"ok": true}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luong_cho_ai_la_src_ai() {
        let cam = doc_camera(0, &json!({"name": "Sân", "base": "http://127.0.0.1:1984", "src": "san", "src_ai": "san_ai"})).expect("camera");
        assert_eq!(cam.luong_chup(false), "san");
        assert_eq!(cam.luong_chup(true), "san_ai", "kiem phải kiểm cả luồng này khi bật cho_ai_xem");
    }

    #[test]
    fn ten_thanh_ma() {
        for (ten, ma) in [("Cửa  trước", "cua-truoc"), ("Phòng đọc #2", "phong-doc-2"), ("--", ""), ("phat_san", "phat-san")] {
            assert_eq!(slug(ten), ma, "{ten}");
        }
    }

    #[test]
    fn doc_kich_thuoc_va_khong_sap_voi_anh_hong() {
        let anh = [0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xFF, 0xC2, 0, 11, 8, 1, 0x68, 2, 0x80, 3, 0xFF, 0xD9];
        assert_eq!(kich_thuoc_jpeg(&anh), Some((640, 360)));
        for n in 0..17 {
            assert_eq!(kich_thuoc_jpeg(&anh[..n]), None, "{n}");
        }
        assert_eq!(kich_thuoc_jpeg(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0, 0xFF, 0xE0, 0xFF]), None);
        assert_eq!(kich_thuoc_jpeg(b"<html>"), None);
    }
}
