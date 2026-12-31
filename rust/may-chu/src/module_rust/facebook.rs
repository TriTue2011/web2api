//! facebook — đăng bài lên Trang qua Graph API chính thức (bản Rust của `modules/facebook`).
//!
//! Mỗi Trang là một thực thể rủi ro «nguy hiểm»: lõi bắt quản trị xác nhận trước khi đăng ra công chúng. Không đăng vào nhóm
//! (Meta đã gỡ API nhóm).
//!
//! - Đăng bài KHÔNG lặp lại được: chỉ gửi lại khi chắc chắn chưa nối được tới Facebook. Mất kết nối sau khi đã gửi thì báo
//!   «không rõ đã đăng chưa», để người dùng mở Trang xem, thà thiếu còn hơn đăng trùng.
//! - Địa chỉ gọi cố định. Token đi trong URL khi đọc, nên lỗi mạng chỉ mang mã ngắn ([`LoiGoi`]).
//! - Ảnh do máy chủ này tải (chỉ địa chỉ Internet, kiểm lại ở mỗi lần chuyển hướng) rồi mới đưa lên; video thì Facebook tự tải,
//!   nên chỉ kiểm địa chỉ là công khai.
//!
//! Khác bản Python, có chủ ý: bài «không rõ kết quả» cũng tính vào khoảng nghỉ giữa hai bài, để không bấm lại ngay thành hai bài.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use reqwest::multipart::{Form, Part};
use reqwest::{Method, RequestBuilder};
use serde_json::{Map, Value, json};
use sha2::Sha256;
use tokio::sync::Mutex;

use super::{BoiCanh, BoxFuture, CachGoi, LoiGoi, ModuleRust, PhamVi, doc_mang, goi_http, sach};
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::ssrf::kiem_va_phan_giai_url_cong_khai;

const GOC: &str = "https://graph.facebook.com/v23.0";
const TRAN_ANH: usize = 4 * 1024 * 1024;
const ANH_TOI_DA: usize = 10;
const CHUYEN_HUONG_TOI_DA: usize = 3;
const TRANG_DANH_SACH_TOI_DA: usize = 20;
const NGHI_GIUA_HAI_BAI: Duration = Duration::from_secs(30);

struct Trang {
    id: String,
    ten: String,
    token: String,
    /// Giữ suốt một lượt đăng: hai lệnh cùng lúc không cùng lọt qua khoảng nghỉ.
    lan_cuoi: Mutex<Option<Instant>>,
}

struct Facebook {
    id: String,
    tien_to: String,
    goc: String,
    app_id: String,
    app_secret: String,
    token_nguoi_dung: String,
    trang: Vec<Trang>,
    cach: CachGoi,
}

#[derive(Debug)]
struct Loi {
    cau: String,
    /// Yêu cầu có thể đã được Facebook thực hiện.
    khong_ro: bool,
    thu_lai_duoc: bool,
}

impl Loi {
    fn chac(cau: impl Into<String>) -> Self {
        Self { cau: cau.into(), khong_ro: false, thu_lai_duoc: false }
    }
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    let (app_id, app_secret) = (bc.chu("app_id"), bc.chu("app_secret"));
    if app_id.is_empty() || app_secret.is_empty() {
        return Err("Chưa đủ App ID và App Secret (app_id, app_secret).".into());
    }
    let moi = bc.chu("user_token");
    let trang = doc_mang(bc.cau_hinh.get("pages"), "pages")?
        .iter()
        .filter_map(|p| {
            let (id, token) = (p["id"].as_str()?, p["access_token"].as_str()?);
            // Mã Trang đi vào đường dẫn và mã thực thể.
            if id.is_empty() || token.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let ten = Some(sach(p["name"].as_str().unwrap_or(""), 100)).filter(|t| !t.is_empty());
            Some(Trang {
                id: id.into(),
                ten: ten.unwrap_or_else(|| id.into()),
                token: token.into(),
                lan_cuoi: Mutex::default(),
            })
        })
        .collect();
    Ok(Arc::new(Facebook {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        goc: bc.goc(GOC),
        app_id: app_id.into(),
        app_secret: app_secret.into(),
        token_nguoi_dung: if moi.is_empty() { bc.chu("user_token_long") } else { moi }.into(),
        trang,
        cach: CachGoi {
            cho_phep_loopback: bc.cho_phep_loopback,
            pham_vi: PhamVi::Internet,
            kiem_tls: true,
            het_gio: Duration::from_secs(30),
            tran_byte: 1024 * 1024,
        },
    }))
}

/// Câu giải thích theo mã lỗi của Graph. Bảng đóng: mã do Meta đặt, mã lạ thì hiện nguyên mã.
fn dich_loi(e: &Value) -> String {
    let (ma, phu) = (e["code"].as_i64().unwrap_or(0), e["error_subcode"].as_i64().unwrap_or(0));
    let theo_phu = match phu {
        1366046 => "Ảnh phải nhỏ hơn 4 MB và là JPG hoặc PNG.",
        1390008 => "Đăng quá nhanh; chờ một lát rồi thử lại.",
        1346003 => "Nội dung bị Facebook gắn cờ lạm dụng.",
        1404102 => "Nội dung vi phạm Tiêu chuẩn cộng đồng của Facebook.",
        1404078 => "Trang chưa cấp quyền đăng; lấy user token mới rồi cài lại.",
        1366051 => "Những ảnh này đã được đăng trước đó.",
        1609008 => "Facebook không cho đăng link facebook.com.",
        2061006 => "Link trong bài không đúng định dạng.",
        4854002 => "Cần mở app Facebook trên điện thoại xác minh danh tính trước khi đăng dưới tên Trang này.",
        2069019 => "Facebook không nhận tệp này.",
        _ => "",
    };
    let theo_ma = match ma {
        190 => "Token Facebook hết hạn hoặc bị thu hồi; lấy user token mới rồi cài lại.",
        200 => "Thiếu quyền đăng lên Trang này (cần pages_manage_posts).",
        100 => "Tham số gửi lên Facebook không hợp lệ.",
        _ => "",
    };
    match (theo_phu, theo_ma, sach(e["error_user_msg"].as_str().unwrap_or(""), 300)) {
        ("", "", nguoi) if !nguoi.is_empty() => nguoi,
        ("", "", _) => format!("Facebook báo lỗi mã {ma}."),
        ("", m, _) | (m, _, _) => m.into(),
    }
}

/// Loại ảnh theo byte đầu tệp, không theo tên hay kiểu khai báo.
fn kieu_anh(b: &[u8]) -> Option<&'static str> {
    match b {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

impl Facebook {
    /// Chứng minh lời gọi đến từ chủ app: HMAC-SHA256 của token, khoá là App Secret (Meta khuyên kèm mọi lời gọi).
    fn chung_minh(&self, token: &str) -> String {
        let mut m = Hmac::<Sha256>::new_from_slice(self.app_secret.as_bytes()).expect("HMAC nhận khoá mọi độ dài");
        m.update(token.as_bytes());
        m.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
    }

    async fn goi(&self, pt: Method, duong: &str, gan: impl Fn(RequestBuilder) -> RequestBuilder) -> Result<Value, Loi> {
        let doc = pt == Method::GET;
        let url = format!("{}/{duong}", self.goc);
        let mut lan = 0;
        loop {
            lan += 1;
            let loi = match goi_http(self.cach, pt.clone(), &url, &gan).await {
                Ok(t) => {
                    let v = t.json();
                    let e = &v["error"];
                    if t.ma < 400 && v.is_object() && e.is_null() {
                        return Ok(v);
                    }
                    let ma = e["code"].as_i64().unwrap_or(0);
                    if ma == 0 && !doc {
                        Loi { khong_ro: true, ..Loi::chac("Facebook trả lỗi không kèm chi tiết") }
                    } else {
                        let thoang_qua = t.ma == 429
                            || e["is_transient"] == json!(true)
                            || matches!(ma, 4 | 17 | 32 | 613)
                            || (t.ma >= 500 && ma == 0);
                        // Lệnh đăng đã được trả lời thì không bao giờ tự gửi lại.
                        Loi { thu_lai_duoc: doc && thoang_qua, ..Loi::chac(dich_loi(e)) }
                    }
                }
                Err(e) => {
                    let chua_gui = matches!(e, LoiGoi::KhongNoiDuoc | LoiGoi::DiaChi);
                    Loi {
                        cau: format!("Không gọi được Facebook: {}", e.cau()),
                        khong_ro: !doc && !chua_gui,
                        thu_lai_duoc: e == LoiGoi::KhongNoiDuoc || (doc && !chua_gui),
                    }
                }
            };
            if !loi.thu_lai_duoc || lan >= 2 {
                return Err(loi);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn doc(&self, duong: &str, token: &str, tham_so: &[(&str, &str)]) -> Result<Value, Loi> {
        let proof = self.chung_minh(token);
        self.goi(Method::GET, duong, |yc| yc.query(tham_so).query(&[("access_token", token), ("appsecret_proof", &proof)])).await
    }

    async fn dang(&self, trang: &Trang, muc: &str, mut than: Value) -> Result<Value, Loi> {
        than["access_token"] = json!(trang.token);
        than["appsecret_proof"] = json!(self.chung_minh(&trang.token));
        self.goi(Method::POST, &format!("{}/{muc}", trang.id), |yc| yc.json(&than)).await
    }

    /// Đổi token vừa nhập lấy token dài hạn rồi lấy mọi Trang kèm token riêng của từng Trang.
    async fn ket_noi(&self) -> Result<Map<String, Value>, Loi> {
        if self.token_nguoi_dung.is_empty() {
            return Err(Loi::chac("Chưa có user token; lấy ở Graph API Explorer rồi dán vào trường «User token»."));
        }
        let doi = self
            .doc(
                "oauth/access_token",
                &self.token_nguoi_dung,
                &[
                    ("grant_type", "fb_exchange_token"),
                    ("client_id", &self.app_id),
                    ("client_secret", &self.app_secret),
                    ("fb_exchange_token", &self.token_nguoi_dung),
                ],
            )
            .await?;
        let token = doi["access_token"].as_str().filter(|t| !t.is_empty()).ok_or_else(|| Loi::chac("Facebook không trả token dài hạn."))?;
        let mut trang: Vec<Value> = Vec::new();
        let mut sau = String::new();
        let mut con_nua = false;
        for _ in 0..TRANG_DANH_SACH_TOI_DA {
            let mut ts = vec![("fields", "id,name,access_token"), ("limit", "100")];
            if !sau.is_empty() {
                ts.push(("after", &sau));
            }
            let v = self.doc("me/accounts", token, &ts).await?;
            for p in v["data"].as_array().into_iter().flatten() {
                if p["id"].is_string() && p["access_token"].is_string() {
                    trang.push(json!({"id": p["id"], "name": sach(p["name"].as_str().unwrap_or(""), 100), "access_token": p["access_token"]}));
                }
            }
            sau = v["paging"]["cursors"]["after"].as_str().unwrap_or("").to_string();
            // Còn trang hay không xét riêng `paging.next`, không suy từ cursor: trang cuối vẫn có thể
            // kèm cursor, và còn `next` mà thiếu cursor thì không lấy tiếp được chứ không phải đã hết.
            con_nua = con_trang_sau(&v);
            if !con_nua {
                break;
            }
            if sau.is_empty() {
                return Err(Loi::chac("Facebook còn Trang chưa lấy nhưng không trả con trỏ để lấy tiếp; chưa lưu danh sách thiếu."));
            }
        }
        if con_nua {
            // Chạm trần vòng mà còn trang tiếp theo: báo rõ thay vì lưu danh sách thiếu lặng lẽ,
            // không suy ra tài khoản quản lý bao nhiêu Trang.
            return Err(Loi::chac(format!(
                "Chưa lấy hết danh sách Trang sau {TRANG_DANH_SACH_TOI_DA} vòng (vẫn còn trang tiếp theo) nên chưa lưu; hãy giảm số Trang cấp cho ứng dụng rồi cài lại."
            )));
        }
        if trang.is_empty() {
            return Err(Loi::chac("Token dùng được nhưng tài khoản chưa cấp Trang nào (cần quyền pages_show_list và pages_manage_posts)."));
        }
        // Token ngắn hạn đã dùng xong thì xoá, không lưu lại.
        Ok(Map::from_iter([
            ("user_token".to_string(), json!("")),
            ("user_token_long".to_string(), json!(token)),
            ("pages".to_string(), json!(Value::Array(trang).to_string())),
        ]))
    }

    async fn tai_anh(&self, url: &str) -> Result<(Vec<u8>, &'static str), Loi> {
        let cach = CachGoi { tran_byte: TRAN_ANH, ..self.cach };
        let mut url = reqwest::Url::parse(url.trim()).map_err(|_| Loi::chac("Có link ảnh không hợp lệ."))?;
        for _ in 0..=CHUYEN_HUONG_TOI_DA {
            let t = goi_http(cach, Method::GET, url.as_str(), |yc| yc)
                .await
                .map_err(|e| Loi::chac(format!("Không tải được ảnh: {}.", e.cau())))?;
            if (300..400).contains(&t.ma) {
                let toi = t.dau.get("location").and_then(|l| l.to_str().ok()).and_then(|l| url.join(l).ok());
                url = toi.ok_or_else(|| Loi::chac("Không tải được ảnh: chuyển hướng sai."))?;
                continue;
            }
            if t.ma != 200 {
                return Err(Loi::chac(format!("Không tải được ảnh: máy chủ ảnh trả HTTP {}.", t.ma)));
            }
            let kieu = kieu_anh(&t.than).ok_or_else(|| Loi::chac("Link ảnh không dẫn tới tệp ảnh."))?;
            return Ok((t.than, kieu));
        }
        Err(Loi::chac("Không tải được ảnh: chuyển hướng quá nhiều lần."))
    }

    async fn dang_anh(&self, trang: &Trang, urls: &[Value], chu_thich: &str) -> Result<Value, Loi> {
        if !(1..=ANH_TOI_DA).contains(&urls.len()) {
            return Err(Loi::chac(format!("Cần từ 1 đến {ANH_TOI_DA} ảnh.")));
        }
        // Tải đủ ảnh trước khi đưa lên tấm nào: một link hỏng thì không để lại ảnh mồ côi trên Trang.
        let mut anh = Vec::new();
        for u in urls {
            anh.push(self.tai_anh(u.as_str().unwrap_or("")).await?);
        }
        let proof = self.chung_minh(&trang.token);
        let mut ma_anh = Vec::new();
        for (tep, kieu) in &anh {
            let duong = format!("{}/photos", trang.id);
            let kq = self
                .goi(Method::POST, &duong, |yc| {
                    let phan = Part::bytes(tep.clone()).file_name("anh").mime_str(kieu).expect("kiểu MIME cố định");
                    let form = Form::new()
                        .text("published", "false")
                        .text("access_token", trang.token.clone())
                        .text("appsecret_proof", proof.clone())
                        .part("source", phan);
                    yc.multipart(form)
                })
                .await
                // Ảnh chưa công bố: hỏng ở bước này thì chắc chắn chưa có bài nào hiện ra.
                .map_err(|e| Loi::chac(format!("Chưa đăng bài vì đưa ảnh lên không được. {}", e.cau)))?;
            let id = kq["id"].as_str().ok_or_else(|| Loi::chac("Chưa đăng bài: Facebook không trả mã ảnh."))?;
            ma_anh.push(json!({"media_fbid": id}));
        }
        let than = json!({"message": chu_thich, "attached_media": ma_anh, "published": true, "fields": "id,permalink_url"});
        self.dang(trang, "feed", than).await
    }

    async fn dang_mot_bai(&self, trang: &Trang, hanh_dong: &str, ts: &Map<String, Value>) -> Result<Value, Loi> {
        let chu = |k: &str| ts.get(k).and_then(Value::as_str).map_or("", str::trim);
        match hanh_dong {
            "dang_bai" => {
                if chu("noi_dung").is_empty() {
                    return Err(Loi::chac("Thiếu nội dung bài đăng."));
                }
                let mut than = json!({"message": chu("noi_dung"), "published": true, "fields": "id,permalink_url"});
                if !chu("link").is_empty() {
                    than["link"] = json!(chu("link"));
                }
                self.dang(trang, "feed", than).await
            }
            "dang_anh" => {
                let urls = ts.get("media_urls").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
                self.dang_anh(trang, urls, chu("caption")).await
            }
            "dang_video" => {
                kiem_va_phan_giai_url_cong_khai(chu("url"), self.cach.cho_phep_loopback)
                    .await
                    .map_err(|_| Loi::chac("Link video phải là địa chỉ công khai trên Internet."))?;
                let than = json!({"file_url": chu("url"), "description": chu("mo_ta"), "published": true});
                let mut kq = self.dang(trang, "videos", than).await?;
                if let Some(id) = kq["id"].as_str().map(str::to_string) {
                    kq["permalink_url"] = json!(format!("https://www.facebook.com/reel/{id}"));
                }
                Ok(kq)
            }
            _ => Err(Loi::chac("Trang không có hành động đó.")),
        }
    }

    async fn dang_co_nhip(&self, trang: &Trang, hanh_dong: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        let mut lan_cuoi = trang.lan_cuoi.lock().await;
        if let Some(con) = lan_cuoi.and_then(|l| NGHI_GIUA_HAI_BAI.checked_sub(l.elapsed())) {
            return Err(format!("Vừa đăng xong; chờ {} giây nữa.", con.as_secs() + 1));
        }
        let kq = self.dang_mot_bai(trang, hanh_dong, ts).await;
        if kq.as_ref().map_or_else(|e| e.khong_ro, |_| true) {
            *lan_cuoi = Some(Instant::now());
        }
        let v = kq.map_err(|e| {
            if e.khong_ro {
                format!("{}. KHÔNG rõ bài đã đăng hay chưa; mở Trang kiểm tra trước khi đăng lại.", e.cau.trim_end_matches('.'))
            } else {
                e.cau
            }
        })?;
        let id = v["post_id"].as_str().or(v["id"].as_str()).unwrap_or("");
        let url = match v["permalink_url"].as_str().unwrap_or("") {
            "" => format!("https://www.facebook.com/{id}"),
            l if l.starts_with('/') => format!("https://www.facebook.com{l}"),
            l => l.to_string(),
        };
        Ok(json!({"ok": true, "trang_thai_moi": {"id_bai": id, "url": url}}))
    }

    /// Hỏi Facebook xem token từng Trang còn dùng được không.
    async fn kiem_trang(&self) -> Result<Value, String> {
        if self.trang.is_empty() {
            return Err("Chưa kết nối Trang nào.".into());
        }
        let mut hong = Vec::new();
        for t in &self.trang {
            if let Err(e) = self.doc(&t.id, &t.token, &[("fields", "id")]).await {
                hong.push(format!("{}: {}", t.ten, e.cau));
            }
        }
        if hong.is_empty() {
            Ok(json!({"ok": true, "trang_thai_moi": {"so_trang_song": self.trang.len(), "tong_trang": self.trang.len()}}))
        } else {
            Err(hong.join(" "))
        }
    }

    fn ma_trang(&self, t: &Trang) -> String {
        format!("{}.trang_{}", self.tien_to, t.id)
    }

    async fn chay(&self, id: &str, hanh_dong: &str, ts: &Map<String, Value>) -> Result<Value, String> {
        if id == format!("{}.ket_noi", self.tien_to) {
            return match hanh_dong {
                "liet_ke_trang" => {
                    let ds: Vec<Value> = self.trang.iter().map(|t| json!({"id": t.id, "name": t.ten})).collect();
                    Ok(json!({"ok": true, "trang_thai_moi": {"trang": ds}}))
                }
                "kiem_tra" => self.kiem_trang().await,
                _ => Err("Thiết bị này không có hành động đó.".into()),
            };
        }
        let trang = self.trang.iter().find(|t| self.ma_trang(t) == id).ok_or("Trang này không còn trong cấu hình.")?;
        self.dang_co_nhip(trang, hanh_dong, ts).await
    }
}

/// Facebook có báo còn trang danh sách tiếp theo không, xét riêng `paging.next`.
fn con_trang_sau(v: &Value) -> bool {
    v["paging"]["next"].as_str().is_some_and(|s| !s.is_empty())
}

impl ModuleRust for Facebook {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move { self.ket_noi().await.map_err(|e| e.cau) })
    }

    /// Không gọi mạng: sức khoẻ được hỏi thường xuyên. Muốn hỏi Facebook thật thì dùng hành động «kiem_tra».
    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            if self.trang.is_empty() {
                json!({"ok": false, "loi": "Chưa kết nối Trang nào."})
            } else {
                json!({"ok": true, "so_trang": self.trang.len()})
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

fn hanh_dong(ma: &str, mo_ta: &str, bat_buoc: &[&str], thuoc_tinh: Value) -> Value {
    json!({"hanh_dong": ma, "mo_ta": mo_ta, "tham_so": {
        "type": "object", "additionalProperties": false, "required": bat_buoc, "properties": thuoc_tinh,
    }})
}

impl NguonThucThe for Facebook {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            let link = |mo_ta: &str| json!({"type": "string", "maxLength": 2048, "description": mo_ta});
            let chu = |mo_ta: &str| json!({"type": "string", "maxLength": 5000, "description": mo_ta});
            let dang = json!([
                hanh_dong("dang_bai", "Đăng bài chữ, kèm link nếu có.", &["noi_dung"], json!({
                    "noi_dung": {"type": "string", "minLength": 1, "maxLength": 5000, "description": "Nội dung bài"},
                    "link": link("Link kèm bài"),
                })),
                hanh_dong("dang_anh", "Đăng bài kèm 1 đến 10 ảnh.", &["media_urls"], json!({
                    "media_urls": {"type": "array", "minItems": 1, "maxItems": ANH_TOI_DA,
                        "items": {"type": "string", "maxLength": 2048}, "description": "Link ảnh công khai, mỗi ảnh dưới 4 MB"},
                    "caption": chu("Chú thích"),
                })),
                hanh_dong("dang_video", "Đăng video; Facebook tự tải từ link.", &["url"], json!({
                    "url": link("Link video công khai"),
                    "mo_ta": chu("Mô tả"),
                })),
            ]);
            let mut ds = vec![json!({
                "id": format!("{}.ket_noi", self.tien_to), "ten": "Kết nối Facebook", "loai": "cong_cu", "thuoc_tinh": {},
                "rui_ro_mac_dinh": "doc",
                "tinh_nang": [
                    hanh_dong("liet_ke_trang", "Liệt kê các Trang đã kết nối.", &[], json!({})),
                    hanh_dong("kiem_tra", "Hỏi Facebook xem token từng Trang còn dùng được không.", &[], json!({})),
                ],
            })];
            ds.extend(self.trang.iter().map(|t| {
                json!({
                    "id": self.ma_trang(t), "ten": format!("Trang Facebook — {}", t.ten), "loai": "cong_cu",
                    "thuoc_tinh": {"page_id": t.id}, "rui_ro_mac_dinh": "nguy_hiem", "tinh_nang": dang,
                })
            }));
            Ok(ds)
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            let co = !self.trang.is_empty();
            Ok(ids
                .into_iter()
                .filter(|id| id.ends_with(".ket_noi") || self.trang.iter().any(|t| self.ma_trang(t) == *id))
                .map(|id| (id, json!({"gia_tri": if co { "da_ket_noi" } else { "chua_ket_noi" }, "hop_le": true})))
                .collect())
        })
    }

    fn thuc_hien(&self, id: String, hanh_dong: String, tham_so: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { Ok(self.chay(&id, &hanh_dong, &tham_so).await.unwrap_or_else(|e| json!({"ok": false, "loi": e}))) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn con_trang_sau_xet_rieng_paging_next() {
        // Trang cuối: có cursor nhưng không có `next` thì đã hết.
        assert!(!con_trang_sau(&json!({"paging": {"cursors": {"after": "x"}}})));
        assert!(!con_trang_sau(&json!({"paging": {"next": "", "cursors": {"after": "x"}}})));
        assert!(!con_trang_sau(&json!({})));
        // Còn `next` thì còn trang, kể cả khi không kèm cursor.
        assert!(con_trang_sau(&json!({"paging": {"next": "https://graph.facebook.com/v23.0/me/accounts?after=x"}})));
        assert!(con_trang_sau(&json!({"paging": {"next": "https://graph.facebook.com/v23.0/me/accounts?after=x", "cursors": {"after": "x"}}})));
    }

    #[tokio::test]
    async fn ket_noi_cham_tran_con_trang_sau_thi_khong_luu_danh_sach_thieu() {
        use axum::{Json, Router, routing::get};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dem = Arc::new(AtomicUsize::new(0));
        let luot = dem.clone();
        let app = Router::new()
            .route("/oauth/access_token", get(|| async { Json(json!({"access_token": "dai"})) }))
            .route("/me/accounts", get(move |uri: axum::http::Uri| {
                let n = luot.fetch_add(1, Ordering::SeqCst) + 1;
                async move {
                    let query = uri.query().unwrap_or("");
                    assert!(query.split('&').any(|p| p == "limit=100"));
                    if n > 1 {
                        let sau = format!("after={}", n - 1);
                        assert!(query.split('&').any(|p| p == sau));
                    }
                    Json(json!({
                        "data": [{"id": n.to_string(), "name": "Trang thử", "access_token": "trang"}],
                        "paging": {"next": "trang-tiep", "cursors": {"after": n.to_string()}}
                    }))
                }
            }));
        let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let goc = format!("http://{}", nghe.local_addr().unwrap());
        let may = tokio::spawn(async move { axum::serve(nghe, app).await.unwrap() });
        let fb = Facebook {
            id: "facebook".into(),
            tien_to: "facebook".into(),
            goc,
            app_id: "1".into(),
            app_secret: "x".into(),
            token_nguoi_dung: "ngan".into(),
            trang: Vec::new(),
            cach: CachGoi { cho_phep_loopback: true, pham_vi: PhamVi::Internet, kiem_tls: true, het_gio: Duration::from_secs(5), tran_byte: 1024 },
        };
        let kq = fb.ket_noi().await;
        may.abort();
        assert_eq!(dem.load(Ordering::SeqCst), 20, "phải lấy đủ 20 lượt và không gọi lượt 21");
        let loi = kq.expect_err("không được lưu danh sách thiếu khi vẫn còn paging.next");
        assert!(loi.cau.contains("20 vòng") && loi.cau.contains("chưa lưu"), "{}", loi.cau);
    }

    #[tokio::test]
    async fn kiem_trang_chua_co_trang_nao_thi_bao_hong() {
        let fb = Facebook {
            id: "facebook".into(),
            tien_to: "facebook".into(),
            goc: GOC.into(),
            app_id: "1".into(),
            app_secret: "x".into(),
            token_nguoi_dung: String::new(),
            trang: Vec::new(),
            cach: CachGoi { cho_phep_loopback: false, pham_vi: PhamVi::Internet, kiem_tls: true, het_gio: Duration::from_secs(30), tran_byte: 1024 },
        };
        assert!(fb.kiem_trang().await.is_err(), "0/0 Trang không được báo ok");
    }
}
