//! zte-e2633 — danh sách máy đang nối WiFi, đọc từ trang quản trị của bộ phát ZTE E2633 (bản Rust của `modules/zte-e2633`).
//! CHỈ ĐỌC: ngoài đăng nhập chỉ gọi đúng một trang danh sách máy.
//!
//! Bộ phát có thể chỉ cho MỘT phiên quản trị, nên cả tiến trình giữ một phiên cho mỗi (địa chỉ, tài khoản, mật khẩu): cài lại
//! với cùng thông tin thì dùng tiếp phiên đang có. Mật khẩu chỉ đi ra dưới dạng băm kèm mã dùng một lần của bộ phát.
//!
//! Bảo mật: chỉ nối địa chỉ IP trong mạng nhà; chứng chỉ được ghi nhớ ở lượt cài đầu tiên, từ đó vân tay phải khớp trước khi
//! có byte nào đi ra. Lượt đọc nền không bao giờ tự tin chứng chỉ mới.
//!
//! Khác bản Python, có chủ ý:
//! - phiên bị giành mất thì cũng chờ đủ khoảng cách mới đăng nhập lại, để không đá người đang mở trang quản trị ra liên tục;
//! - danh sách đọc nhiều nhất 30 giây một lần, không phải mỗi lượt mở trang; bộ phát chậm thì trang vẫn hiện ngay số đang có;
//! - bộ phát trả lỗi máy chủ (5xx) không bị coi là hết phiên, nên không sinh lượt đăng nhập thừa.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use reqwest::header::{CONTENT_TYPE, COOKIE, REFERER, SET_COOKIE};
use serde_json::{Map, Value, json};
use tokio::time::timeout;

use super::mikrotik::mac_chuan;
use super::tls_ghim::{self, Kiem, VanTay};
use super::{BoiCanh, BoxFuture, DeNghiTin, ModuleRust, dia_chi_ip_nha, ten_may_tu_khai};
use crate::kho_web::bam_sha256;
use crate::quan_tri::thiet_bi::NguonThucThe;
use crate::thoi_gian::{ghi_iso_utc_secs, unix_now_secs};

const DUONG_MA: &str = "/function_module/login_module/login_page/logintoken_lua.lua";
const DUONG_MAY: &str = "/getpage.lua?pid=1005&nextpage=topo_lua.lua&Action=GetALLClients";
const COOKIE_PHIEN: &str = "zte_sess";
const TRAN_BYTE: usize = 1_000_000;
const TRAN_MAY: usize = 512;
const HET_GIO: Duration = Duration::from_secs(8);
const CHU_KY: Duration = Duration::from_secs(30);
/// Lõi chờ mỗi nguồn thiết bị 5 giây; quá mức này thì trả số đang có, lượt đọc vẫn chạy nốt ở nền.
const CHO_LUOT_DOC: Duration = Duration::from_secs(4);
/// Đọc hỏng thì danh sách cũ còn dùng được chừng này, sau đó báo lỗi.
const GIU_SO_CU: Duration = Duration::from_secs(300);
/// Bị từ chối đăng nhập: nghỉ dài để không làm khoá tài khoản.
const NGHI_KHI_TU_CHOI: Duration = Duration::from_secs(1800);

struct Loi {
    chu: String,
    tu_choi: bool,
}

impl From<&str> for Loi {
    fn from(s: &str) -> Self {
        Self { chu: s.into(), tu_choi: false }
    }
}

#[derive(Default)]
struct Phien {
    cookie: BTreeMap<String, String>,
    dang_nhap_luc: Option<Instant>,
    nghi_den: Option<Instant>,
    thu_luc: Option<Instant>,
}

#[derive(Default)]
struct DuLieu {
    may: Option<(Instant, i64, Vec<May>)>,
    loi: Option<String>,
}

/// Phần dùng chung giữa các bản dựng của cùng một bộ phát và tài khoản.
#[derive(Default)]
struct Chung {
    /// Mỗi lúc chỉ một lượt nói chuyện với bộ phát.
    phien: tokio::sync::Mutex<Phien>,
    du_lieu: Mutex<DuLieu>,
}

impl Chung {
    fn lay(khoa: String) -> Arc<Self> {
        static SO: OnceLock<Mutex<BTreeMap<String, Weak<Chung>>>> = OnceLock::new();
        let mut so = SO.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner);
        so.retain(|_, w| w.strong_count() > 0);
        if let Some(c) = so.get(&khoa).and_then(Weak::upgrade) {
            return c;
        }
        let c = Arc::new(Self::default());
        so.insert(khoa, Arc::downgrade(&c));
        c
    }

    fn khoa(&self) -> MutexGuard<'_, DuLieu> {
        self.du_lieu.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct May {
    mac: String,
    ten: String,
    ip: Option<IpAddr>,
    bang_tan: Option<&'static str>,
    rssi: Option<i64>,
}

struct Ruot {
    dia_chi: SocketAddr,
    goc: String,
    tai_khoan: String,
    mat_khau: String,
    khach: reqwest::Client,
    kiem: Arc<Kiem>,
    /// Có mã hoá, đòi kiểm chứng chỉ mà chưa ghi nhớ bản nào.
    chua_ghim: bool,
    giua_hai_dang_nhap: Duration,
    chung: Arc<Chung>,
}

struct Zte {
    id: String,
    tien_to: String,
    r: Arc<Ruot>,
}

pub(super) fn dung(bc: &BoiCanh<'_>) -> Result<Arc<dyn ModuleRust>, String> {
    for (truong, ten) in [("dia_chi", "địa chỉ bộ phát"), ("tai_khoan", "tài khoản"), ("mat_khau", "mật khẩu")] {
        if bc.chu(truong).is_empty() {
            return Err(format!("Chưa nhập {ten} ({truong})."));
        }
    }
    let (ma_hoa, may) = match bc.chu("dia_chi").trim_end_matches('/') {
        s if s.starts_with("http://") => (false, &s[7..]),
        s => (true, s.strip_prefix("https://").unwrap_or(s)),
    };
    let dia_chi = dia_chi_ip_nha(may, if ma_hoa { 443 } else { 80 }, bc.cho_phep_loopback)
        .map_err(|_| "Địa chỉ phải là số IP trong mạng nhà, ví dụ https://192.168.1.1; không nhận tên miền hay địa chỉ Internet.")?;
    let ghim = match bc.chu("van_tay_tls") {
        "" => None,
        s => Some(VanTay::doc(s).ok_or("Mã nhận dạng chứng chỉ phải là 64 ký tự hex (SHA-256).")?),
    };
    let phai_kiem = bc.dung("kiem_chung_chi_tls", true)?;
    let phut = bc.so("khoang_cach_dang_nhap_phut", 10, 1..=1440)?;
    let khong_dung = |_| "Không dựng được kết nối TLS.".to_string();
    let (tls, kiem) = tls_ghim::cau_hinh(ghim).map_err(khong_dung)?;
    let khach = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(HET_GIO)
        .http1_only()
        .use_preconfigured_tls(tls)
        .build()
        .map_err(|_| "Không dựng được kết nối TLS.".to_string())?;
    // Không cắt khoảng trắng: có thể là một phần của mật khẩu.
    let mat_khau = bc.cau_hinh.get("mat_khau").and_then(Value::as_str).unwrap_or("");
    let tai_khoan = bc.chu("tai_khoan");
    let goc = format!("{}://{dia_chi}", if ma_hoa { "https" } else { "http" });
    let khoa = bam_sha256(json!([goc, tai_khoan, mat_khau]).to_string().as_bytes());
    Ok(Arc::new(Zte {
        id: bc.id.into(),
        tien_to: bc.tien_to.into(),
        r: Arc::new(Ruot {
            dia_chi,
            goc,
            tai_khoan: tai_khoan.into(),
            mat_khau: mat_khau.into(),
            khach,
            kiem,
            chua_ghim: ma_hoa && phai_kiem && ghim.is_none(),
            giua_hai_dang_nhap: Duration::from_secs(phut * 60),
            chung: Chung::lay(khoa),
        }),
    }))
}

/// Số phiên bộ phát nhúng trong trang đăng nhập: `addParameter("_sessionTOKEN", "<số>")`.
fn ma_phien(trang: &str) -> Option<&str> {
    let sau = trang.split_once("addParameter(\"_sessionTOKEN\",")?.1;
    let (so, _) = sau.trim_start().strip_prefix('"')?.split_once('"')?;
    (!so.is_empty() && so.bytes().all(|b| b.is_ascii_digit())).then_some(so)
}

/// Phần chữ của một mẩu XML ngắn.
fn bo_the(s: &str) -> String {
    let mut trong_the = false;
    let chu: String = s
        .chars()
        .filter(|c| {
            let giu = !trong_the && *c != '<';
            trong_the = if trong_the { *c != '>' } else { *c == '<' };
            giu
        })
        .collect();
    chu.trim().into()
}

fn doc_may(v: &Value) -> Option<May> {
    let chu = |k: &str| match &v[k] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    Some(May {
        mac: mac_chuan(&chu("MACAddress").replace('-', ":"))?,
        ten: ten_may_tu_khai(&chu("HostName"), 40),
        ip: chu("IPAddress").parse().ok(),
        bang_tan: match chu("AccessType").as_str() {
            "1" => Some("2.4G"),
            "2" => Some("5G"),
            _ => None,
        },
        rssi: chu("RSSI").parse().ok(),
    })
}

impl Ruot {
    async fn goi(&self, p: &mut Phien, duong: &str, than: Option<String>) -> Result<(u16, String), Loi> {
        let url = format!("{}{duong}", self.goc);
        let mut yc = match than {
            None => self.khach.get(url),
            Some(t) => self
                .khach
                .post(url)
                .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header("check", bam_sha256(t.as_bytes()))
                .body(t),
        };
        yc = yc.header(REFERER, format!("{}/", self.goc));
        if !p.cookie.is_empty() {
            yc = yc.header(COOKIE, p.cookie.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; "));
        }
        let hong = |e: reqwest::Error| -> Loi {
            if e.is_connect() && self.kiem.doi().is_some() {
                "Chứng chỉ của bộ phát đã đổi so với bản đã ghi nhớ nên chưa gửi mật khẩu.".into()
            } else if e.is_connect() || e.is_timeout() {
                Loi { chu: format!("Không nối được bộ phát ở {}: kiểm lại địa chỉ và mạng.", self.dia_chi), tu_choi: false }
            } else {
                "Bộ phát ngắt kết nối giữa chừng.".into()
            }
        };
        let mut tra = yc.send().await.map_err(hong)?;
        for c in tra.headers().get_all(SET_COOKIE).iter().filter_map(|c| c.to_str().ok()) {
            if let Some((k, v)) = c.split(';').next().and_then(|c| c.split_once('=')) {
                if v.trim().is_empty() {
                    p.cookie.remove(k.trim());
                } else {
                    p.cookie.insert(k.trim().into(), v.trim().into());
                }
            }
        }
        let mut than = Vec::new();
        while let Some(khuc) = tra.chunk().await.map_err(hong)? {
            if than.len() + khuc.len() > TRAN_BYTE {
                return Err("Bộ phát trả dữ liệu lớn hơn mức cho phép.".into());
            }
            than.extend_from_slice(&khuc);
        }
        Ok((tra.status().as_u16(), String::from_utf8_lossy(&than).into_owned()))
    }

    async fn dang_nhap(&self, p: &mut Phien) -> Result<(), Loi> {
        p.cookie.clear();
        let la = "Trang này không giống trang quản trị ZTE E2633: kiểm lại địa chỉ.";
        let (ma_http, trang) = self.goi(p, "/", None).await?;
        if !(200..300).contains(&ma_http) {
            return Err(Loi { chu: format!("Bộ phát báo lỗi HTTP {ma_http} khi đăng nhập."), tu_choi: false });
        }
        let so = ma_phien(&trang).ok_or(la)?;
        let (ma_http, ma) = self.goi(p, DUONG_MA, None).await?;
        if !(200..300).contains(&ma_http) {
            return Err(Loi { chu: format!("Bộ phát báo lỗi HTTP {ma_http} khi đăng nhập."), tu_choi: false });
        }
        let ma = bo_the(&ma);
        if ma.is_empty() {
            return Err(la.into());
        }
        // Bộ phát đòi đúng thứ tự trường này, và header `check` là băm của đúng chuỗi thân.
        let mut form = reqwest::Url::parse("http://x/").map_err(|_| la)?;
        form.query_pairs_mut()
            .append_pair("Username", &self.tai_khoan)
            .append_pair("Password", &bam_sha256(format!("{}{ma}", self.mat_khau).as_bytes()))
            .append_pair("action", "login")
            .append_pair("Frm_Logintoken", "")
            .append_pair("captchaCode", "")
            .append_pair("_sessionTOKEN", so);
        p.dang_nhap_luc = Some(Instant::now());
        let (ma_http, tra) = self.goi(p, "/", Some(form.query().unwrap_or("").into())).await?;
        if ma_http >= 500 {
            return Err(Loi { chu: format!("Bộ phát báo lỗi HTTP {ma_http} khi đăng nhập."), tu_choi: false });
        }
        let khoa = serde_json::from_str::<Value>(&tra).is_ok_and(|v| match &v["bi_khoa"] {
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64() != Some(0.0),
            Value::String(s) => !s.is_empty(),
            _ => false,
        });
        if khoa || !p.cookie.contains_key(COOKIE_PHIEN) {
            p.cookie.clear();
            let chu = if khoa {
                "Bộ phát đang khoá tài khoản này vì đăng nhập sai nhiều lần; chờ nó mở khoá rồi thử lại."
            } else {
                "Bộ phát từ chối đăng nhập: sai tài khoản, mật khẩu, hoặc đang có người khác mở trang quản trị."
            };
            return Err(Loi { chu: chu.into(), tu_choi: true });
        }
        Ok(())
    }

    /// Một lượt đọc. `cai` là quản trị đang bấm Lưu: bỏ qua thời gian nghỉ, và chỉ lúc đó mới được nối khi chưa ghim chứng chỉ.
    async fn doc(&self, cai: bool) -> Result<(), String> {
        let mut p = self.chung.phien.lock().await;
        if !cai && p.thu_luc.is_some_and(|t| t.elapsed() < CHU_KY) {
            return Ok(());
        }
        p.thu_luc = Some(Instant::now());
        let kq = self.doc_trong_phien(&mut p, cai).await;
        let mut d = self.chung.khoa();
        match kq {
            Ok(may) => {
                p.nghi_den = None;
                *d = DuLieu { may: Some((Instant::now(), unix_now_secs(), may)), loi: None };
                Ok(())
            }
            Err(e) => {
                if e.tu_choi {
                    p.nghi_den = Some(Instant::now() + NGHI_KHI_TU_CHOI);
                }
                d.loi = Some(e.chu.clone());
                Err(e.chu)
            }
        }
    }

    async fn doc_trong_phien(&self, p: &mut Phien, cai: bool) -> Result<Vec<May>, Loi> {
        if !cai && self.chua_ghim {
            return Err("Chưa ghi nhớ chứng chỉ của bộ phát: mở Cài đặt của module rồi bấm Lưu.".into());
        }
        let mut vua_dang_nhap = false;
        loop {
            if !p.cookie.contains_key(COOKIE_PHIEN) {
                let phut = |con: Duration| con.as_secs().div_ceil(60);
                if let Some(con) = p.nghi_den.and_then(|t| t.checked_duration_since(Instant::now())).filter(|_| !cai) {
                    let chu = format!("Bộ phát đã từ chối đăng nhập; thử lại sau {} phút, hoặc sửa mật khẩu rồi bấm Lưu.", phut(con));
                    return Err(Loi { chu, tu_choi: false });
                }
                let con = p.dang_nhap_luc.and_then(|t| self.giua_hai_dang_nhap.checked_sub(t.elapsed()));
                if let Some(con) = con.filter(|_| !cai) {
                    let chu = format!("Phiên với bộ phát đã hết; đăng nhập lại sau {} phút.", phut(con));
                    return Err(Loi { chu, tu_choi: false });
                }
                self.dang_nhap(p).await?;
                vua_dang_nhap = true;
            }
            let (ma, than) = self.goi(p, DUONG_MAY, None).await?;
            if ma >= 500 {
                return Err(Loi { chu: format!("Bộ phát báo lỗi HTTP {ma}."), tu_choi: false });
            }
            match serde_json::from_str::<Value>(&than) {
                // Thiếu danh sách là đọc hỏng, không phải «không có máy nào».
                Ok(v) => {
                    let ds = v["clientsData"].as_array().ok_or("Bộ phát trả danh sách máy sai khuôn.")?;
                    return Ok(ds.iter().filter_map(doc_may).take(TRAN_MAY).collect());
                }
                // Không phải JSON là trang đăng nhập: hết phiên.
                Err(_) => p.cookie.clear(),
            }
            if vua_dang_nhap {
                return Err("Đăng nhập được nhưng bộ phát không cho đọc danh sách máy.".into());
            }
        }
    }

    /// Làm mới nếu tới hạn. Lượt đọc chạy ở tác vụ riêng nên người xem bỏ đi giữa chừng cũng không cắt ngang phiên.
    async fn lam_moi(self: &Arc<Self>) {
        let r = self.clone();
        let viec = tokio::spawn(async move { r.doc(false).await });
        let _ = timeout(CHO_LUOT_DOC, viec).await;
    }

    /// Danh sách còn hạn, hoặc lý do không có.
    fn con_han<T>(&self, f: impl FnOnce(i64, &[May]) -> T) -> Result<T, String> {
        let d = self.chung.khoa();
        match &d.may {
            Some((t, luc, may)) if t.elapsed() < GIU_SO_CU => Ok(f(*luc, may)),
            _ => Err(d.loi.clone().unwrap_or_else(|| "Đang đọc bộ phát lần đầu, thử lại sau vài giây.".into())),
        }
    }
}

impl ModuleRust for Zte {
    fn kiem(&self) -> BoxFuture<'_, Result<Map<String, Value>, String>> {
        Box::pin(async move {
            self.r.doc(true).await?;
            let mut luu = Map::new();
            if let (true, Some(vt)) = (self.r.chua_ghim, self.r.kiem.thay()) {
                luu.insert("van_tay_tls".into(), json!(vt.hex()));
            }
            Ok(luu)
        })
    }

    fn de_nghi_tin(&self) -> Option<DeNghiTin> {
        let vt = self.r.kiem.doi()?;
        Some(DeNghiTin {
            truong: "van_tay_tls",
            gia_tri: vt.hex(),
            ma_hien_thi: vt.mat_na(),
            thong_bao: format!(
                "Chứng chỉ của bộ phát đã đổi. Có thể do bộ phát vừa cập nhật hoặc đặt lại, cũng có thể có thiết bị giả mạo nó. Mã \
                 nhận dạng mới: {}. Kiểm tra kỹ rồi mới bấm «Tin chứng chỉ này».",
                vt.mat_na()
            ),
        })
    }

    fn suc_khoe(&self) -> BoxFuture<'_, Value> {
        Box::pin(async move {
            self.r.lam_moi().await;
            let loi = self.r.chung.khoa().loi.clone();
            match (self.r.con_han(|_, m| m.len()), loi) {
                (Ok(n), None) => json!({"ok": true, "so_may": n}),
                (Ok(n), Some(e)) => json!({"ok": false, "loi": e, "so_may": n}),
                (Err(e), _) => json!({"ok": false, "loi": e}),
            }
        })
    }

    fn thiet_bi(self: Arc<Self>) -> Option<Arc<dyn NguonThucThe>> {
        Some(self)
    }
}

impl NguonThucThe for Zte {
    fn id(&self) -> &str {
        &self.id
    }

    fn tien_to(&self) -> &str {
        &self.tien_to
    }

    fn thuc_the(&self) -> BoxFuture<'_, Result<Vec<Value>, String>> {
        Box::pin(async move {
            self.r.lam_moi().await;
            self.r.con_han(|_, may| {
                may.iter()
                    .map(|m| {
                        json!({"id": format!("{}.{}", self.tien_to, m.mac.replace(':', "")), "ten": m.ten, "loai": "may_mang", "nhom": "may",
                            "thuoc_tinh": {"mac": m.mac, "ip": m.ip, "ten_may_tu_khai": m.ten, "bang_tan": m.bang_tan, "rssi": m.rssi,
                                "nguon": "wifi"},
                            "tinh_nang": [], "rui_ro_mac_dinh": "doc"})
                    })
                    .collect()
            })
        })
    }

    fn trang_thai(&self, ids: Vec<String>) -> BoxFuture<'_, Result<BTreeMap<String, Value>, String>> {
        Box::pin(async move {
            self.r.lam_moi().await;
            self.r.con_han(|luc, may| {
                let co: BTreeSet<String> = may.iter().map(|m| format!("{}.{}", self.tien_to, m.mac.replace(':', ""))).collect();
                let mot = |id: String| {
                    let gt = if co.contains(&id) { "len" } else { "xuong" };
                    (id, json!({"gia_tri": gt, "don_vi": null, "luc": ghi_iso_utc_secs(luc), "hop_le": true}))
                };
                ids.into_iter().map(mot).collect()
            })
        })
    }

    fn thuc_hien(&self, _: String, _: String, _: Map<String, Value>) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async { Ok(json!({"ok": false, "loi": "Module ZTE chỉ đọc danh sách máy, không có hành động nào."})) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_trang_dang_nhap_va_mot_may() {
        assert_eq!(ma_phien("x addParameter(\"_sessionTOKEN\",  \"12345\"); y"), Some("12345"));
        for s in ["", "addParameter(\"_sessionTOKEN\", \"\")", "addParameter(\"_sessionTOKEN\", \"12<\")", "addParameter(\"_sessionTOKEN\", 12)"] {
            assert_eq!(ma_phien(s), None, "{s}");
        }
        assert_eq!((bo_the("<ajax><t>987é</t></ajax>\n"), bo_the("<t></t>"), bo_the("<hở")), ("987é".into(), String::new(), String::new()));
        let m = doc_may(&json!({"MACAddress": "AA-00-00-00-00-01", "HostName": "may\u{7} <b>", "AccessType": 2, "RSSI": "-50", "IPAddress": "la"}));
        let m = m.expect("máy");
        assert_eq!((m.mac.as_str(), m.ten.as_str(), m.bang_tan, m.rssi, m.ip), ("aa:00:00:00:00:01", "may-b", Some("5G"), Some(-50), None));
        for v in [json!({"MACAddress": "x"}), json!([]), json!("chữ"), Value::Null] {
            assert!(doc_may(&v).is_none(), "{v}");
        }
    }

    /// Bộ phát giả không mã hoá. `che_do`: rỗng là bình thường, "tu_choi", "500", "la" (JSON thiếu danh sách).
    #[derive(Clone, Default)]
    struct Gia {
        che_do: Arc<Mutex<&'static str>>,
        phien: Arc<Mutex<u32>>,
        dang_nhap: Arc<Mutex<u32>>,
    }

    async fn gia() -> (Gia, Arc<Ruot>) {
        use axum::http::{HeaderMap, Method, StatusCode, Uri};
        use axum::response::IntoResponse;
        let g = Gia::default();
        let g2 = g.clone();
        let app = axum::Router::new().fallback(move |m: Method, u: Uri, h: HeaderMap| {
            let g = g2.clone();
            async move {
                let cd = *g.che_do.lock().expect("khoá");
                if m == Method::POST {
                    *g.dang_nhap.lock().expect("khoá") += 1;
                    if cd == "loi_dang_nhap" {
                        return StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                    if cd == "tu_choi" {
                        return "sai".into_response();
                    }
                    let mut so = g.phien.lock().expect("khoá");
                    *so += 1;
                    return ([("set-cookie", format!("zte_sess=p{so}; path=/; HttpOnly"))], "").into_response();
                }
                match u.path() {
                    "/" if cd == "loi_mo_trang" => StatusCode::SERVICE_UNAVAILABLE.into_response(),
                    "/" if cd == "loi_trang_co_so" => (StatusCode::SERVICE_UNAVAILABLE, "addParameter(\"_sessionTOKEN\", \"77\")").into_response(),
                    "/" => "addParameter(\"_sessionTOKEN\", \"77\")".into_response(),
                    DUONG_MA if cd == "loi_lay_ma" => (StatusCode::SERVICE_UNAVAILABLE, "<html>Chưa sẵn sàng</html>").into_response(),
                    "/getpage.lua" if cd == "500" => StatusCode::BAD_GATEWAY.into_response(),
                    "/getpage.lua" if cd == "la" => "{}".into_response(),
                    "/getpage.lua" => {
                        let dung = format!("zte_sess=p{}", g.phien.lock().expect("khoá"));
                        if h.get("cookie").is_some_and(|c| *c == dung) {
                            json!({"clientsData": [{"MACAddress": "aa:00:00:00:00:01"}]}).to_string().into_response()
                        } else {
                            "<html>đăng nhập</html>".into_response()
                        }
                    }
                    _ => "<a>123</a>".into_response(),
                }
            }
        });
        let nghe = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("cổng");
        let dc = format!("http://{}", nghe.local_addr().expect("địa chỉ"));
        tokio::spawn(async move { axum::serve(nghe, app).await });
        let ch = json!({"dia_chi": dc, "tai_khoan": "xem", "mat_khau": "gia"});
        let r = ruot(&ch);
        (g, r)
    }

    fn ruot(ch: &Value) -> Arc<Ruot> {
        let bc = BoiCanh { id: "zte-e2633", tien_to: "zte", cau_hinh: ch.as_object().expect("cấu hình"), cho_phep_loopback: true, thu_muc: "/x".into(), nha: None };
        let ma = bc.chu("dia_chi").trim_start_matches("http://").to_string();
        dung(&bc).map(drop).expect("dựng");
        let khoa = bam_sha256(json!([ch["dia_chi"], ch["tai_khoan"], ch["mat_khau"]]).to_string().as_bytes());
        let (_, kiem) = tls_ghim::cau_hinh(None).expect("tls");
        Arc::new(Ruot {
            dia_chi: ma.parse().expect("địa chỉ"),
            goc: ch["dia_chi"].as_str().expect("địa chỉ").into(),
            tai_khoan: "xem".into(),
            mat_khau: "gia".into(),
            khach: reqwest::Client::builder().no_proxy().timeout(HET_GIO).build().expect("khách"),
            kiem,
            chua_ghim: false,
            giua_hai_dang_nhap: Duration::from_secs(600),
            chung: Chung::lay(khoa),
        })
    }

    #[tokio::test]
    async fn het_phien_cho_du_khoang_cach_va_giu_danh_sach_cu() {
        let (g, r) = gia().await;
        let so_dn = || *g.dang_nhap.lock().expect("khoá");
        let toi_han = async || r.chung.phien.lock().await.thu_luc = None;
        r.doc(false).await.expect("đọc");
        r.doc(false).await.expect("chưa tới hạn");
        assert_eq!(so_dn(), 1);
        toi_han().await;
        r.doc(false).await.expect("dùng tiếp phiên");
        assert_eq!(so_dn(), 1);

        // Bộ phát trục trặc: không phải hết phiên, không đăng nhập thêm, danh sách cũ còn nguyên.
        for cd in ["500", "la"] {
            *g.che_do.lock().expect("khoá") = cd;
            toi_han().await;
            r.doc(false).await.expect_err(cd);
            assert_eq!((so_dn(), r.con_han(|_, m| m.len())), (1, Ok(1)), "{cd}");
        }
        *g.che_do.lock().expect("khoá") = "";

        // Người khác vào trang quản trị, phiên của ta mất: chờ đủ khoảng cách.
        *g.phien.lock().expect("khoá") = 50;
        toi_han().await;
        let e = r.doc(false).await.expect_err("chờ");
        assert!(e.contains("đăng nhập lại sau") && so_dn() == 1, "{e}");
        toi_han().await;
        let truoc = Instant::now().checked_sub(Duration::from_secs(601)).expect("lùi giờ");
        r.chung.phien.lock().await.dang_nhap_luc = Some(truoc);
        r.doc(false).await.expect("đủ khoảng cách");
        assert_eq!(so_dn(), 2);
    }

    #[tokio::test]
    async fn mo_trang_dau_hong_khong_chan_luot_sau() {
        let (g, r) = gia().await;
        *g.che_do.lock().expect("khoá") = "loi_mo_trang";
        r.doc(false).await.expect_err("trang đầu hỏng");
        assert_eq!(*g.dang_nhap.lock().expect("khoá"), 0);
        *g.che_do.lock().expect("khoá") = "";
        r.chung.phien.lock().await.thu_luc = None;
        r.doc(false).await.expect("bộ phát đã sẵn sàng");
        assert_eq!(*g.dang_nhap.lock().expect("khoá"), 1);
        assert_eq!(r.con_han(|_, m| m.len()), Ok(1));
    }

    #[tokio::test]
    async fn trang_khoi_tao_503_co_chu_khong_gui_dang_nhap_va_khong_chan_luot_sau() {
        for cd in ["loi_trang_co_so", "loi_lay_ma"] {
            let (g, r) = gia().await;
            *g.che_do.lock().expect("khoá") = cd;
            let e = r.doc(false).await.expect_err("trang khởi tạo hỏng");
            assert!(e.contains("HTTP 503") && !e.contains("từ chối"), "{cd}: {e}");
            assert_eq!(*g.dang_nhap.lock().expect("khoá"), 0, "{cd}");
            {
                let mut p = r.chung.phien.lock().await;
                assert!(p.dang_nhap_luc.is_none() && p.nghi_den.is_none(), "{cd}");
                p.thu_luc = None;
            }
            *g.che_do.lock().expect("khoá") = "";
            r.doc(false).await.expect("bộ phát đã phục hồi");
            assert_eq!(*g.dang_nhap.lock().expect("khoá"), 1, "{cd}");
            assert_eq!(r.con_han(|_, m| m.len()), Ok(1), "{cd}");
        }
    }

    #[tokio::test]
    async fn bi_tu_choi_thi_nghi_dai_va_so_cu_co_han() {
        let (g, r) = gia().await;
        let so_dn = || *g.dang_nhap.lock().expect("khoá");
        *g.che_do.lock().expect("khoá") = "tu_choi";
        assert!(r.doc(false).await.expect_err("từ chối").contains("từ chối đăng nhập"));
        {
            let mut p = r.chung.phien.lock().await;
            (p.thu_luc, p.dang_nhap_luc) = (None, None);
        }
        assert!(r.doc(false).await.expect_err("nghỉ").contains("thử lại sau 30 phút"));
        assert_eq!(so_dn(), 1, "nghỉ dài, không thử dồn");
        // Quản trị bấm Lưu thì thử ngay, được là hết nghỉ.
        *g.che_do.lock().expect("khoá") = "";
        r.doc(true).await.expect("quản trị thử lại");
        assert_eq!(so_dn(), 2);
        assert!(r.chung.phien.lock().await.nghi_den.is_none());

        let mut d = r.chung.khoa();
        let (_, luc, may) = d.may.take().expect("số");
        d.may = Some((Instant::now().checked_sub(GIU_SO_CU).expect("lùi giờ"), luc, may));
        d.loi = Some("hỏng".into());
        drop(d);
        assert_eq!(r.con_han(|_, m| m.len()), Err("hỏng".into()), "quá 5 phút thì không trả danh sách cũ");
    }

    #[tokio::test]
    async fn dang_nhap_503_khong_bi_nghi_nhu_sai_mat_khau() {
        let (g, r) = gia().await;
        *g.che_do.lock().expect("khoá") = "loi_dang_nhap";
        let e = r.doc(false).await.expect_err("lỗi máy chủ");
        assert!(e.contains("HTTP 503") && !e.contains("từ chối"), "{e}");
        {
            let mut p = r.chung.phien.lock().await;
            assert!(p.nghi_den.is_none());
            p.thu_luc = None;
            p.dang_nhap_luc = Instant::now().checked_sub(r.giua_hai_dang_nhap);
        }
        *g.che_do.lock().expect("khoá") = "";
        r.doc(false).await.expect("đủ khoảng cách đăng nhập thường");
        assert_eq!(*g.dang_nhap.lock().expect("khoá"), 2);
        assert_eq!(r.con_han(|_, m| m.len()), Ok(1));
    }
}
