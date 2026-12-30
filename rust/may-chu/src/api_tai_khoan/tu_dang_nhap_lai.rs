//! Vòng nền giữ phiên đăng nhập tự động còn sống.
//!
//! Nhà cung cấp chỉ báo phiên nào không còn được nhận; ở đây tìm tài khoản đã lưu và đăng nhập lại qua máy đăng nhập.
//! Lượt chat gặp phiên hỏng trả lỗi hoặc chuyển tài khoản ngay, không chờ trình duyệt.
//!
//! Đăng nhập dồn dập làm tài khoản bị khoá, nên mỗi tài khoản cách nhau ít nhất [`CHO_LAI`] và giãn gấp đôi mỗi lần, kể cả
//! khi đăng nhập được mà phiên lại hỏng. Trang đòi người xử lý thì có chốt, dừng hẳn tới khi quản trị bấm lại.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::AppState;
use crate::gemini_web::khoi_phuc::{che_email, tu_dang_nhap_lai_bat};

use super::hang_loat::ly_do_dung_khoi_phuc;
use super::kho_tk::{BangPhanLoaiAi, doc_kho_tai_khoan, str_cua};
use super::may_dang_nhap::{self, DangChay};
use super::tuyen_luu::nha_lien_ket;

const NHIP: Duration = Duration::from_secs(5);
const NHIP_LUU: Duration = Duration::from_secs(60);
const CHO_LAI: Duration = Duration::from_secs(3600);
const CHO_LAI_TOI_DA: Duration = Duration::from_secs(24 * 3600);
/// Làm mới phiên web từ hồ sơ đã đăng nhập tay: thưa để nhà cung cấp không thấy mở trang dồn dập.
const CHO_LAM_MOI_TAY: Duration = Duration::from_secs(6 * 3600);
/// Chưa tới được trang đăng nhập (dịch vụ tắt, chưa cấu hình): chưa chạm tài khoản nên thử lại sớm.
const CHO_DICH_VU: Duration = Duration::from_secs(300);

/// Lần thử gần nhất của một tài khoản.
struct LanThu {
    luc: Instant,
    cho: Duration,
    /// Mốc sửa bản ghi lúc thử: quản trị đổi mật khẩu thì được thử lại ngay.
    cap_nhat: Value,
}

type SoThu = HashMap<String, LanThu>;

pub async fn chay_nen(state: AppState) {
    let mut so = SoThu::new();
    let mut luu_cuoi = Instant::now();
    loop {
        tokio::time::sleep(NHIP).await;
        if luu_cuoi.elapsed() >= NHIP_LUU {
            may_dang_nhap::luu_phien_doi(&state);
            luu_cuoi = Instant::now();
        }
        mot_vong(&state, &mut so).await;
    }
}

/// Một tài khoản mà nhà cung cấp không còn nhận phiên.
pub(crate) struct PhienHong {
    pub module: String,
    pub ten: String,
    pub email_che: String,
    /// Vòng nền đã dừng hẳn, chờ người làm.
    pub can_nguoi: bool,
}

pub(crate) fn phien_hong(state: &AppState) -> Vec<PhienHong> {
    let ds: Vec<_> = state.nha_cung_cap.tat_ca().into_iter().flat_map(|n| n.phien_hong().into_iter().map(move |e| (n.clone(), e))).collect();
    if ds.is_empty() {
        return Vec::new();
    }
    let tu_lam = tu_dang_nhap_lai_bat(&state.cau_hinh, state.bo_giai_ma.as_ref());
    let kho = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref()).unwrap_or_default();
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    let mot = |(n, email): (std::sync::Arc<dyn crate::nha_cung_cap::NhaCungCapChat>, String)| {
        let dung = tim(state, &bang, &kho, n.id(), &email).is_none_or(|(id, b)| {
            str_cua(b, "trang_thai") == "tam_dung" || ly_do_dung_khoi_phuc(state, str_cua(b, "module_id").trim(), id).is_some()
        });
        let can_nguoi = dung || !tu_lam || (may_dang_nhap::co_cua_web_rieng(n.id()) && !may_dang_nhap::da_dang_nhap_tay(state, n.id(), &email));
        PhienHong { module: n.id().into(), ten: n.ten().into(), email_che: che_email(&email), can_nguoi }
    };
    ds.into_iter().map(mot).collect()
}

async fn mot_vong(state: &AppState, so: &mut SoThu) {
    let gom = |lay: fn(&dyn crate::nha_cung_cap::NhaCungCapChat) -> Vec<String>| -> Vec<(String, String)> {
        state.nha_cung_cap.tat_ca().iter().flat_map(|n| lay(n.as_ref()).into_iter().map(|email| (n.id().to_owned(), email))).collect()
    };
    let (hong, sap_het) = (gom(|n| n.phien_hong()), gom(|n| n.phien_sap_het()));
    if (hong.is_empty() && sap_het.is_empty()) || !tu_dang_nhap_lai_bat(&state.cau_hinh, state.bo_giai_ma.as_ref()) {
        return;
    }
    let Ok(kho) = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref()) else { return };
    let bang = BangPhanLoaiAi::tai(&state.cau_hinh.data_dir);
    for (module, email) in hong {
        let Some((id, ban_ghi)) = tim(state, &bang, &kho, &module, &email) else { continue };
        // Đăng nhập tự động của module có cửa web riêng không lấy được phiên web: chỉ làm mới từ hồ sơ người dùng đã vào một lần.
        if may_dang_nhap::co_cua_web_rieng(&module) {
            lam_moi_tay(state, so, &module, id, ban_ghi).await;
        } else {
            thu(state, so, str_cua(ban_ghi, "module_id").trim(), id, ban_ghi).await;
        }
    }
    for (module, email) in sap_het {
        if let Some((id, ban_ghi)) = tim(state, &bang, &kho, &module, &email) {
            doc_lai(state, so, id, ban_ghi).await;
        }
    }
}

/// Lượt gần nhất hỏng vì mật khẩu hoặc khoá 2FA đã lưu, mà từ đó tới nay bản ghi chưa đổi.
fn sai_thong_tin_chua_sua(state: &AppState, id: &str, ban_ghi: &Map<String, Value>) -> bool {
    let so = super::kho_tk::doc_ket_qua_dang_nhap(&state.cau_hinh, state.bo_giai_ma.as_ref());
    so.get(id).is_some_and(|k| {
        k["ma_loi"].as_str().is_some_and(|m| may_dang_nhap::MA_SAI_THONG_TIN.contains(&m))
            && k["luc"].as_i64() >= ban_ghi.get("cap_nhat").and_then(Value::as_i64)
    })
}

async fn lam_moi_tay(state: &AppState, so: &mut SoThu, module: &str, id: &str, ban_ghi: &Map<String, Value>) {
    let khoa = format!("tay:{id}");
    if so.get(&khoa).is_some_and(|l| l.luc.elapsed() < l.cho)
        || str_cua(ban_ghi, "trang_thai") == "tam_dung"
        || DangChay::co(id)
        || !may_dang_nhap::da_dang_nhap_tay(state, module, str_cua(ban_ghi, "email"))
    {
        return;
    }
    super::dang_nhap_tay::lam_moi(state, id, module, ban_ghi).await;
    so.insert(khoa, LanThu { luc: Instant::now(), cho: CHO_LAM_MOI_TAY, cap_nhat: Value::Null });
}

/// Phiên sắp hết hạn: đọc lại từ hồ sơ trình duyệt. Không được thì thôi, tới lúc hết hạn thật đã có đăng nhập lại.
async fn doc_lai(state: &AppState, so: &mut SoThu, id: &str, ban_ghi: &Map<String, Value>) {
    let khoa = format!("doc-lai:{id}");
    let cap_nhat = ban_ghi.get("cap_nhat").cloned().unwrap_or(Value::Null);
    let truoc = so.get(&khoa).filter(|l| l.cap_nhat == cap_nhat);
    if truoc.is_some_and(|l| l.luc.elapsed() < l.cho) || str_cua(ban_ghi, "trang_thai") == "tam_dung" {
        return;
    }
    let cho = truoc.map_or(CHO_LAI, |l| (l.cho * 2).min(CHO_LAI_TOI_DA));
    // Đọc lại bản ghi ngay trước khi chạy: quản trị có thể vừa tạm dừng trong lúc vòng xử lý tài khoản trước.
    let Ok(kho) = doc_kho_tai_khoan(&state.cau_hinh, state.bo_giai_ma.as_ref()) else { return };
    let Some(ban_ghi) = kho.get(id).and_then(Value::as_object) else { return };
    if str_cua(ban_ghi, "trang_thai") == "tam_dung" {
        return;
    }
    let (module, email) = (str_cua(ban_ghi, "module_id").trim(), che_email(str_cua(ban_ghi, "email")));
    match may_dang_nhap::doc_lai_phien(state, id, ban_ghi).await {
        Ok(()) => tracing::info!(module, %email, "đã lấy phiên mới trước khi phiên cũ hết hạn"),
        Err(ma_loi) => tracing::info!(module, %email, %ma_loi, "chưa lấy được phiên mới, phiên cũ vẫn đang dùng"),
    }
    so.insert(khoa, LanThu { luc: Instant::now(), cho, cap_nhat });
}

/// Tài khoản đã lưu của phiên hỏng: thuộc chính module đó, hoặc được nối tới nó (đăng nhập ở một nơi, gọi AI ở nơi khác cùng nhóm).
fn tim<'a>(
    state: &AppState,
    bang: &BangPhanLoaiAi,
    kho: &'a Map<String, Value>,
    module: &str,
    email: &str,
) -> Option<(&'a String, &'a Map<String, Value>)> {
    let cung_email: Vec<_> = kho
        .iter()
        .filter_map(|(id, v)| Some((id, v.as_object()?)))
        .filter(|(_, b)| str_cua(b, "email").trim().eq_ignore_ascii_case(email))
        .collect();
    let cua = |b: &Map<String, Value>| str_cua(b, "module_id").trim() == module;
    let noi = |b: &Map<String, Value>| nha_lien_ket(state, bang, b).is_some_and(|n| n.id() == module);
    cung_email.iter().find(|(_, b)| cua(b)).or_else(|| cung_email.iter().find(|(_, b)| noi(b))).copied()
}

async fn thu(state: &AppState, so: &mut SoThu, module: &str, id: &str, ban_ghi: &Map<String, Value>) {
    let cap_nhat = ban_ghi.get("cap_nhat").cloned().unwrap_or(Value::Null);
    // Nhớ lâu hơn mức chờ dài nhất: quên đúng lúc hết 24 giờ thì lượt kế lại bắt đầu từ mức ngắn nhất.
    let truoc = so.get(id).filter(|l| l.cap_nhat == cap_nhat && l.luc.elapsed() < CHO_LAI_TOI_DA * 2);
    if truoc.is_some_and(|l| l.luc.elapsed() < l.cho)
        || str_cua(ban_ghi, "trang_thai") == "tam_dung"
        || DangChay::co(id)
        || ly_do_dung_khoi_phuc(state, module, id).is_some()
        || sai_thong_tin_chua_sua(state, id, ban_ghi)
    {
        return;
    }
    let cho_truoc = truoc.map(|l| l.cho);
    let email = che_email(str_cua(ban_ghi, "email"));
    tracing::info!(module, %email, "phiên không còn được nhận, tự đăng nhập lại");
    let kq = may_dang_nhap::chay_mot_luot(state, id, module, ban_ghi, false).await;
    if kq.ma_loi == "tam_dung" {
        return;
    }
    // Trang đòi người mà lượt này do máy tự chạy: không ai đang nhìn để làm nốt, đóng trình duyệt ngay.
    if kq.can_nguoi {
        may_dang_nhap::dong_luot(state, ban_ghi, false).await;
    }
    let cho = match kq.ma_loi.as_str() {
        "dich_vu_sap" | "chua_cau_hinh" | may_dang_nhap::MA_MAY_BAN => CHO_DICH_VU,
        // Mã gửi về email: thử lại chỉ gửi thêm thư, chờ người nhập mã.
        "cho_2fa" => CHO_LAI_TOI_DA,
        _ => cho_truoc.map_or(CHO_LAI, |c| c.saturating_mul(2)).clamp(CHO_LAI, CHO_LAI_TOI_DA),
    };
    if kq.thanh_cong {
        tracing::info!(module, %email, "đã đăng nhập lại");
    } else {
        tracing::warn!(module, %email, ma_loi = %kq.ma_loi, thu_lai_sau_giay = cho.as_secs(), "tự đăng nhập lại chưa được");
    }
    so.insert(id.to_owned(), LanThu { luc: Instant::now(), cho, cap_nhat });
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use axum::extract::State;
    use axum::http::Uri;
    use axum::{Json, Router};
    use serde_json::json;

    use super::*;
    use super::super::kho_tk::ghi_kho_tai_khoan;
    use crate::cau_hinh::CauHinh;
    use crate::loi::LoiApi;
    use crate::nha_cung_cap::{BoxFutureChat, NhaCungCapChat, SoNhaCungCap, ThongTinModel};

    /// Nhà cung cấp luôn báo phiên của `email` hỏng.
    struct Ncc {
        id: &'static str,
        email: &'static str,
        doi: Mutex<Map<String, Value>>,
        nhan: Mutex<Vec<Map<String, Value>>>,
    }

    impl NhaCungCapChat for Ncc {
        fn id(&self) -> &str {
            self.id
        }
        fn ten(&self) -> &str {
            "giả"
        }
        fn tien_to(&self) -> &str {
            "gemini-web"
        }
        fn cung_cap(&self) -> Vec<String> {
            Vec::new()
        }
        fn danh_sach_models(&self) -> Vec<ThongTinModel> {
            Vec::new()
        }
        fn chat<'a>(&'a self, _: &'a Value, _: bool) -> BoxFutureChat<'a> {
            Box::pin(async { Err(LoiApi::new(501, "giả", None, None)) })
        }
        fn nap_phien(&self, p: &Map<String, Value>) {
            self.nhan.lock().unwrap().push(p.clone());
        }
        fn phien_hong(&self) -> Vec<String> {
            vec![self.email.to_owned()]
        }
        fn phien_doi(&self) -> Map<String, Value> {
            self.doi.lock().unwrap().clone()
        }
    }

    struct Bo {
        state: AppState,
        ncc: Arc<Ncc>,
        so_onboard: Arc<AtomicUsize>,
        so_dong: Arc<AtomicUsize>,
        goc: PathBuf,
        id: String,
    }

    impl Drop for Bo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.goc);
        }
    }

    impl Bo {
        fn ghi(&self, rel: &str, v: &Value) {
            ghi(&self.goc, rel, v);
        }
        fn tai_khoan(&self, them: Value) {
            let mut b = json!({"id": self.id, "email": self.ncc.email, "mat_khau": "mk-gia", "bi_mat": "mk-gia", "module_id": "gemini-web"});
            b.as_object_mut().unwrap().extend(them.as_object().unwrap().clone());
            if self.state.cau_hinh.khoa_chinh.is_some() {
                let mut kho = Map::new();
                kho.insert(self.id.clone(), b);
                ghi_kho_tai_khoan(&self.state.cau_hinh, &kho).unwrap();
            } else {
                self.ghi("bi_mat/_tai_khoan_da_luu.json", &json!({(self.id.clone()): b}));
            }
        }
        fn dem(&self) -> usize {
            self.so_onboard.load(Ordering::SeqCst)
        }
    }

    fn ghi(goc: &std::path::Path, rel: &str, v: &Value) {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        let p = goc.join(rel);
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(p.parent().unwrap()).unwrap();
        std::fs::write(&p, v.to_string()).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    /// Máy đăng nhập giả trả `trang_thai` cho mọi lượt; đếm số lượt mở đăng nhập.
    /// Sổ «đang chạy» và trần thử mỗi giờ là toàn cục theo tài khoản, nên mỗi test một email.
    async fn dung(email: &'static str, trang_thai: &'static str) -> Bo {
        dung_than(email, json!({"ok": true, "state": trang_thai,
            "cookies": {"__Secure-1PSID": "p-moi", "__Secure-1PSIDTS": "t", "SAPISID": "s"}}))
        .await
    }

    /// Như [`dung`], máy đăng nhập giả trả nguyên `than` cho mọi lượt.
    async fn dung_than(email: &'static str, than: Value) -> Bo {
        dung_than_voi(email, than, false).await
    }

    async fn dung_than_voi(email: &'static str, than: Value, co_khoa: bool) -> Bo {
        let dem = Arc::new(AtomicUsize::new(0));
        let dong = Arc::new(AtomicUsize::new(0));
        let app = Router::new()
            .fallback(move |State((d, dong)): State<(Arc<AtomicUsize>, Arc<AtomicUsize>)>, uri: Uri| {
                let than = than.clone();
                async move {
                    if uri.path().ends_with("/onboard") {
                        d.fetch_add(1, Ordering::SeqCst);
                    }
                    if uri.path().ends_with("/close") {
                        dong.fetch_add(1, Ordering::SeqCst);
                    }
                    Json(than)
                }
            })
            .with_state((dem.clone(), dong.clone()));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });

        let goc = std::env::temp_dir().join(format!("w2a-dnl-{:032x}", rand::random::<u128>()));
        std::fs::create_dir_all(&goc).unwrap();
        let dir = goc.to_string_lossy().into_owned();
        let ch = CauHinh::tu_tra_cuu(|k| match k {
            "WEB2API_DATA" => Some(dir.clone()),
            "WEB2API_ADMIN_KEY" => Some("khoa-quan-tri-gia-0001".into()),
            "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
            "WEB2API_MAY_DANG_NHAP_URL" => Some(url.clone()),
            "WEB2API_MAY_DANG_NHAP_KEY" => Some("khoa-dich-vu-gia".into()),
            // Có khoá chính như máy thật: kho tài khoản còn bí mật (tạm dừng thay vì xoá) mới ghi lại được.
            "WEB2API_KHOA_CHINH" if co_khoa => Some("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f".into()),
            _ => None,
        });
        let mut state = AppState::moi(ch).unwrap();
        let ncc = Arc::new(Ncc { id: "gemini-web", email, doi: Mutex::default(), nhan: Mutex::default() });
        let so = SoNhaCungCap::moi();
        so.dang_ky(ncc.clone());
        state.nha_cung_cap = Arc::new(so);
        let id = format!("tk-{}", &crate::crypto::bam_sha256(email.as_bytes())[..16]);
        let bo = Bo { state, ncc, so_onboard: dem, so_dong: dong, goc, id };
        bo.tai_khoan(json!({}));
        bo
    }

    #[tokio::test]
    async fn phien_web_hong_thi_cho_nguoi_khong_mo_trinh_duyet() {
        let mut b = dung("cua-web@example.com", "success").await;
        let so = SoNhaCungCap::moi();
        so.dang_ky(Arc::new(Ncc { id: "grok-web", email: b.ncc.email, doi: Mutex::default(), nhan: Mutex::default() }));
        b.state.nha_cung_cap = Arc::new(so);
        b.tai_khoan(json!({"module_id": "grok-web"}));
        mot_vong(&b.state, &mut SoThu::new()).await;
        assert_eq!(b.dem(), 0);
        let ds = phien_hong(&b.state);
        assert!(ds.len() == 1 && ds[0].can_nguoi);
    }

    /// Lượt do máy tự chạy mà trang đòi người: không ai đang nhìn, nên đóng trình duyệt chứ không để nó mở chờ.
    #[tokio::test]
    async fn luot_nen_gap_trang_doi_nguoi_thi_dong_trinh_duyet() {
        for (email, trang_thai, dong) in [("captcha@example.com", "need_captcha", 1), ("cham@example.com", "need_tap", 1), ("xong@example.com", "success", 0)] {
            let b = dung(email, trang_thai).await;
            mot_vong(&b.state, &mut SoThu::new()).await;
            assert_eq!((b.dem(), b.so_dong.load(Ordering::SeqCst)), (1, dong), "{trang_thai}");
        }
    }

    #[tokio::test]
    async fn dang_nhap_lai_mot_lan_roi_gian_ra_du_phien_van_hong() {
        let b = dung("mot@example.com", "success").await;
        let mut so = SoThu::new();
        for _ in 0..5 {
            mot_vong(&b.state, &mut so).await;
        }
        assert_eq!(b.dem(), 1, "đăng nhập được mà phiên vẫn hỏng thì không được đăng nhập dồn dập");
        assert!(b.ncc.nhan.lock().unwrap().last().unwrap()["mot@example.com"].as_str().unwrap().contains("p-moi"));
        assert_eq!(so[&b.id].cho, CHO_LAI);
        so.get_mut(&b.id).unwrap().luc -= CHO_LAI;
        mot_vong(&b.state, &mut so).await;
        assert_eq!((b.dem(), so[&b.id].cho), (2, CHO_LAI * 2));
    }

    #[tokio::test]
    async fn sai_mat_khau_thi_khong_thu_lai_toi_khi_nguoi_dung_sua() {
        let than = json!({"ok": true, "state": "failed", "error": "Google báo mật khẩu không đúng", "error_code": "sai_mat_khau"});
        let b = dung_than_voi("saimk@example.com", than, true).await;
        mot_vong(&b.state, &mut SoThu::new()).await;
        // Sổ mới như sau khi khởi động lại: vẫn không gõ lại mật khẩu đã biết là sai.
        mot_vong(&b.state, &mut SoThu::new()).await;
        assert_eq!(b.dem(), 1);
        b.tai_khoan(json!({"cap_nhat": crate::thoi_gian::unix_now_secs() + 1}));
        mot_vong(&b.state, &mut SoThu::new()).await;
        assert_eq!(b.dem(), 2, "sửa tài khoản xong thì thử lại");
    }

    #[tokio::test]
    async fn mo_gmail_loi_dich_vu_thi_lan_sau_van_thu_duoc() {
        use axum::http::StatusCode;

        let mut b = dung("w2a-thu-g035-a2@gmail.com", "success").await;
        b.tai_khoan(json!({"module_id": "claude-web", "dang_nhap_bang": "truc_tiep"}));
        let dem = b.so_onboard.clone();
        let app = Router::new().fallback(move |uri: Uri| {
            let dem = dem.clone();
            async move {
                if uri.path() == "/v1/gemini-web/onboard" && dem.fetch_add(1, Ordering::SeqCst) == 0 {
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
                }
                if uri.path().ends_with("/ma-xac-minh") && dem.load(Ordering::SeqCst) < 2 {
                    return (StatusCode::UNAUTHORIZED, Json(json!({})));
                }
                if uri.path().ends_with("/session") {
                    return (StatusCode::OK, Json(json!({"ok": true, "session_key": "phien-gia"})));
                }
                (StatusCode::OK, Json(json!({"ok": true, "state": "success", "cookies": {"gia": "phien-gia"}})))
            }
        });
        let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        doi_dich_vu(&mut b, &format!("http://{}", l.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(l, app).await });
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        let thu = || may_dang_nhap::chay_mot_luot(&b.state, &b.id, "claude-web", &ban_ghi, false);
        thu().await;
        assert_eq!(b.dem(), 1);
        let kq = thu().await;
        assert_eq!(b.dem(), 2, "lỗi dịch vụ không phải Google từ chối mật khẩu");
        assert!(kq.thanh_cong);
    }

    #[tokio::test]
    async fn canh_ma_nen_gap_ho_so_dang_ban_van_cho_va_luu_phien() {
        use axum::http::StatusCode;

        let mut b = dung("w2a.thu.canh.ma.nen.gia.000000000001@gmail.com", "success").await;
        b.tai_khoan(json!({"module_id": "claude-web", "dang_nhap_bang": "truc_tiep"}));
        let gui = Arc::new(AtomicUsize::new(0));
        let dem = gui.clone();
        let gmail = Arc::new(AtomicUsize::new(0));
        let hoi_sau_gui = Arc::new(AtomicUsize::new(0));
        let hoi = hoi_sau_gui.clone();
        let app = Router::new().fallback(move |uri: Uri| {
            let dem = dem.clone();
            let gmail = gmail.clone();
            let hoi = hoi.clone();
            async move {
                let duong = uri.path();
                let than = if duong.ends_with("/ma-xac-minh") {
                    if gmail.load(Ordering::SeqCst) == 0 {
                        return (StatusCode::UNAUTHORIZED, Json(json!({})));
                    }
                    json!({"ok": true, "ma": "123456"})
                } else if duong == "/v1/gemini-web/onboard" {
                    json!({"ok": true, "state": "need_captcha"})
                } else if duong.starts_with("/v1/gemini-web/") && duong.ends_with("/onboard-status") {
                    let lan = gmail.fetch_add(1, Ordering::SeqCst);
                    json!({"ok": true, "state": if lan == 0 { "need_captcha" } else { "success" }})
                } else if duong.ends_with("/onboard-2fa-code") {
                    dem.fetch_add(1, Ordering::SeqCst);
                    return (StatusCode::CONFLICT, Json(json!({
                        "detail": "ho_so_dang_ban", "ma_loi": "ho_so_dang_ban", "error_code": "ho_so_dang_ban"
                    })));
                } else if duong.ends_with("/onboard-status") && dem.load(Ordering::SeqCst) != 0 {
                    hoi.fetch_add(1, Ordering::SeqCst);
                    json!({"ok": true, "state": "success"})
                } else if duong.ends_with("/session") {
                    assert!(hoi.load(Ordering::SeqCst) > 0, "phải hỏi trạng thái sau HTTP 409");
                    json!({"ok": true, "session_key": "phien-gia"})
                } else {
                    json!({"ok": true, "state": "need_code"})
                };
                (StatusCode::OK, Json(than))
            }
        });
        let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        doi_dich_vu(&mut b, &format!("http://{}", l.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(l, app).await });
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        let kq = may_dang_nhap::chay_mot_luot(&b.state, &b.id, "claude-web", &ban_ghi, false).await;
        assert!(kq.cho_2fa);
        assert!(may_dang_nhap::lay_tin_cho_bao(&b.state, &b.id).is_some());
        tokio::time::timeout(Duration::from_secs(15), async {
            while !may_dang_nhap::da_ghi_thanh_cong(&b.state, &b.id) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }).await.expect("tác vụ nền phải lưu phiên dù người dùng đã gửi mã trước");
        assert_eq!(gui.load(Ordering::SeqCst), 1);
        assert!(hoi_sau_gui.load(Ordering::SeqCst) > 0);
        assert!(may_dang_nhap::lay_tin_cho_bao(&b.state, &b.id).is_none(), "không báo nhập mã lại sau HTTP 409");
        let m = may_dang_nhap::doc_tep_module(&b.state, "claude-web").unwrap();
        assert_eq!(m["phien_dang_nhap_tu_dong"][b.ncc.email]["du_lieu"]["session_key"], "phien-gia");
    }

    #[tokio::test]
    async fn canh_ma_nen_mat_phan_hoi_sau_khi_gui_ma_van_luu_phien() {
        use axum::http::StatusCode;

        let mut b = dung("w2a.thu.mat.phan.hoi.gia.00000000001@gmail.com", "success").await;
        b.tai_khoan(json!({"module_id": "claude-web", "dang_nhap_bang": "truc_tiep"}));
        let gui = Arc::new(AtomicUsize::new(0));
        let dem = gui.clone();
        let gmail = Arc::new(AtomicUsize::new(0));
        let hoi_sau_gui = Arc::new(AtomicUsize::new(0));
        let hoi = hoi_sau_gui.clone();
        let app = Router::new().fallback(move |uri: Uri| {
            let dem = dem.clone();
            let gmail = gmail.clone();
            let hoi = hoi.clone();
            async move {
                let duong = uri.path();
                let than = if duong.ends_with("/ma-xac-minh") {
                    if gmail.load(Ordering::SeqCst) == 0 {
                        return (StatusCode::UNAUTHORIZED, "{}".to_owned());
                    }
                    json!({"ok": true, "ma": "123456"})
                } else if duong == "/v1/gemini-web/onboard" {
                    json!({"ok": true, "state": "need_captcha"})
                } else if duong.starts_with("/v1/gemini-web/") && duong.ends_with("/onboard-status") {
                    let lan = gmail.fetch_add(1, Ordering::SeqCst);
                    json!({"ok": true, "state": if lan == 0 { "need_captcha" } else { "success" }})
                } else if duong.ends_with("/onboard-2fa-code") {
                    dem.fetch_add(1, Ordering::SeqCst);
                    return (StatusCode::OK, "phản hồi đứt".to_owned());
                } else if duong.ends_with("/onboard-status") && dem.load(Ordering::SeqCst) != 0 {
                    hoi.fetch_add(1, Ordering::SeqCst);
                    json!({"ok": true, "state": "success"})
                } else if duong.ends_with("/session") {
                    assert!(hoi.load(Ordering::SeqCst) > 0, "phải hỏi trạng thái sau khi mất phản hồi");
                    json!({"ok": true, "session_key": "phien-gia"})
                } else {
                    json!({"ok": true, "state": "need_code"})
                };
                (StatusCode::OK, than.to_string())
            }
        });
        let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        doi_dich_vu(&mut b, &format!("http://{}", l.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(l, app).await });
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        let kq = may_dang_nhap::chay_mot_luot(&b.state, &b.id, "claude-web", &ban_ghi, false).await;
        assert!(kq.cho_2fa);
        assert!(may_dang_nhap::lay_tin_cho_bao(&b.state, &b.id).is_some());
        tokio::time::timeout(Duration::from_secs(15), async {
            while !may_dang_nhap::da_ghi_thanh_cong(&b.state, &b.id) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }).await.expect("tác vụ nền phải lưu phiên dù người dùng đã gửi mã trước");
        assert_eq!(gui.load(Ordering::SeqCst), 1);
        assert!(hoi_sau_gui.load(Ordering::SeqCst) > 0);
        let m = may_dang_nhap::doc_tep_module(&b.state, "claude-web").unwrap();
        assert_eq!(m["phien_dang_nhap_tu_dong"][b.ncc.email]["du_lieu"]["session_key"], "phien-gia");
    }

    #[tokio::test]
    async fn canh_ma_nen_gui_hong_thi_ban_giao_nhap_tay() {
        use axum::http::StatusCode;

        let mut b = dung("w2a-thu-gui-ma-hong-00000000000000000001@gmail.com", "success").await;
        b.tai_khoan(json!({"module_id": "claude-web", "dang_nhap_bang": "truc_tiep"}));
        let gui = Arc::new(AtomicUsize::new(0));
        let dem = gui.clone();
        let gmail = Arc::new(AtomicUsize::new(0));
        let hoi_sau_gui = Arc::new(AtomicUsize::new(0));
        let hoi = hoi_sau_gui.clone();
        let app = Router::new().fallback(move |uri: Uri| {
            let dem = dem.clone();
            let gmail = gmail.clone();
            let hoi = hoi.clone();
            async move {
                let duong = uri.path();
                let than = if duong.ends_with("/ma-xac-minh") {
                    if gmail.load(Ordering::SeqCst) == 0 {
                        return (StatusCode::UNAUTHORIZED, Json(json!({})));
                    }
                    json!({"ok": true, "ma": "123456"})
                } else if duong == "/v1/gemini-web/onboard" {
                    json!({"ok": true, "state": "need_captcha"})
                } else if duong.starts_with("/v1/gemini-web/") && duong.ends_with("/onboard-status") {
                    let lan = gmail.fetch_add(1, Ordering::SeqCst);
                    json!({"ok": true, "state": if lan == 0 { "need_captcha" } else { "success" }})
                } else if duong.ends_with("/onboard-2fa-code") {
                    dem.fetch_add(1, Ordering::SeqCst);
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
                } else {
                    if duong.ends_with("/onboard-status") && dem.load(Ordering::SeqCst) != 0 {
                        hoi.fetch_add(1, Ordering::SeqCst);
                    }
                    json!({"ok": true, "state": "need_code"})
                };
                (StatusCode::OK, Json(than))
            }
        });
        let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        doi_dich_vu(&mut b, &format!("http://{}", l.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(l, app).await });
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        let kq = may_dang_nhap::chay_mot_luot(&b.state, &b.id, "claude-web", &ban_ghi, false).await;
        assert!(kq.cho_2fa);
        assert!(may_dang_nhap::lay_tin_cho_bao(&b.state, &b.id).is_some());
        tokio::time::timeout(Duration::from_secs(15), async {
            while may_dang_nhap::lay_tin_cho_bao(&b.state, &b.id).is_none() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }).await.expect("gửi mã hỏng phải báo người dùng nhập tay");
        assert_eq!(gui.load(Ordering::SeqCst), 1);
        assert_eq!(hoi_sau_gui.load(Ordering::SeqCst), 0);
        assert!(!may_dang_nhap::da_ghi_thanh_cong(&b.state, &b.id));
        assert!(!b.goc.join("bi_mat/claude-web.json").exists());
    }

    #[tokio::test]
    async fn trang_doi_nguoi_xu_ly_thi_dung_han() {
        let b = dung("dung-han@example.com", "need_captcha").await;
        mot_vong(&b.state, &mut SoThu::new()).await;
        // Sổ mới như sau khi khởi động lại: chốt nằm trên đĩa nên vẫn chặn.
        mot_vong(&b.state, &mut SoThu::new()).await;
        assert_eq!(b.dem(), 1);
        assert!(ly_do_dung_khoi_phuc(&b.state, "gemini-web", &b.id).is_some());
    }

    #[tokio::test]
    async fn cong_tac_tat_tam_dung_hoac_khong_phai_tai_khoan_cua_module_thi_khong_dang_nhap() {
        let b = dung("hai@example.com", "success").await;
        b.ghi("bi_mat/_tu_dang_nhap_lai.json", &json!({"bat": false}));
        mot_vong(&b.state, &mut SoThu::new()).await;
        b.ghi("bi_mat/_tu_dang_nhap_lai.json", &json!({"bat": true}));
        b.tai_khoan(json!({"trang_thai": "tam_dung"}));
        mot_vong(&b.state, &mut SoThu::new()).await;
        b.tai_khoan(json!({"module_id": "claude-web"}));
        mot_vong(&b.state, &mut SoThu::new()).await;
        assert_eq!(b.dem(), 0);
    }

    #[tokio::test]
    async fn cookie_xoay_vong_duoc_luu_va_khong_dung_cookie_dan_tay_hay_tai_khoan_da_xoa() {
        let b = dung("ba@example.com", "success").await;
        b.ghi("bi_mat/gemini-web.json", &json!({"cookies": ["tay", "cu"], "cookie_dang_nhap_tu_dong": {"ba@example.com": "cu"}}));
        *b.ncc.doi.lock().unwrap() = json!({"ba@example.com": "moi", "da.xoa@example.com": "x"}).as_object().unwrap().clone();
        may_dang_nhap::luu_phien_doi(&b.state);
        let v: Value = serde_json::from_slice(&std::fs::read(b.goc.join("bi_mat/gemini-web.json")).unwrap()).unwrap();
        assert_eq!(v, json!({"cookies": ["tay", "moi"], "cookie_dang_nhap_tu_dong": {"ba@example.com": "moi"}}));
        assert_eq!(b.ncc.nhan.lock().unwrap().last().unwrap(), json!({"ba@example.com": "moi"}).as_object().unwrap());
    }

    #[tokio::test]
    async fn day_cookie_dan_tay_thi_khong_bao_da_luu_phien_tu_dong() {
        let b = dung("day-cookie@example.invalid", "success").await;
        let tay: Vec<_> = (0..32).map(|i| format!("tay-{i}")).collect();
        let cu = json!({"cookies": tay});
        b.ghi("bi_mat/gemini-web.json", &cu);
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        let kq = may_dang_nhap::chay_mot_luot(&b.state, &b.id, "gemini-web", &ban_ghi, false).await;
        assert_eq!(b.dem(), 1);
        assert!(!kq.thanh_cong);
        assert_eq!(kq.ma_loi, "khong_luu_duoc");
        let sau: Value = serde_json::from_slice(&std::fs::read(b.goc.join("bi_mat/gemini-web.json")).unwrap()).unwrap();
        assert_eq!(sau, cu);
        assert!(b.ncc.nhan.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn day_cookie_thi_khong_loai_phien_tu_dong_cua_tai_khoan_khac() {
        let b = dung("them-phien@example.invalid", "success").await;
        let mut ds: Vec<_> = (0..31).map(|i| format!("tay-{i}")).collect();
        ds.push("phien-cu".to_owned());
        let cu = json!({"cookies": ds, "cookie_dang_nhap_tu_dong": {"phien-cu@example.invalid": "phien-cu"}});
        b.ghi("bi_mat/gemini-web.json", &cu);
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        let kq = may_dang_nhap::chay_mot_luot(&b.state, &b.id, "gemini-web", &ban_ghi, false).await;
        assert_eq!(b.dem(), 1);
        assert_eq!(kq.ma_loi, "khong_luu_duoc");
        let sau: Value = serde_json::from_slice(&std::fs::read(b.goc.join("bi_mat/gemini-web.json")).unwrap()).unwrap();
        assert_eq!(sau, cu);
        assert!(b.ncc.nhan.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn google_tra_email_khac_thi_khong_nap_phien() {
        let b = dung_than("dich@example.invalid", json!({
            "ok": true, "state": "success", "email": "khac@example.invalid",
            "cookies": {"__Secure-1PSID": "phien-khac", "__Secure-1PSIDTS": "t", "SAPISID": "s"}
        })).await;
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        let kq = may_dang_nhap::chay_mot_luot(&b.state, &b.id, "gemini-web", &ban_ghi, false).await;
        assert_eq!(b.dem(), 1);
        assert_eq!(kq.ma_loi, may_dang_nhap::PHIEN_CUA_TAI_KHOAN_KHAC);
        assert!(!b.goc.join("bi_mat/gemini-web.json").exists());
        assert!(b.ncc.nhan.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn keo_lai_google_doi_psid_khong_kem_email_thi_luu_dung_ho_so() {
        thu_keo_lai_google("truc_tiep", "keo-cookie-gia@example.invalid", "keo-cookie-gia@example.invalid").await;
    }

    #[tokio::test]
    async fn claude_nho_google_doi_psid_thi_luu_cho_tai_khoan_duoc_chon() {
        thu_keo_lai_google("google", "google-gia@example.invalid", "claude-gia@example.invalid").await;
    }

    async fn thu_keo_lai_google(cach: &'static str, email: &'static str, email_claude: &'static str) {
        use axum::http::StatusCode;
        use super::super::kho_tk::ma_tai_khoan;

        let mut b = dung_than_voi(email, json!({"ok": true, "state": "success"}), true).await;
        let ho_so = may_dang_nhap::ho_so_google(email).unwrap();
        let keo = Arc::new(AtomicUsize::new(0));
        let dem = keo.clone();
        let doc_thu = Arc::new(AtomicUsize::new(0));
        let doc = doc_thu.clone();
        let (bat_dau, ket_qua, tien_to) = may_dang_nhap::duong_claude_thu(cach);
        let ho_so_claude = if cach == "google" {
            ho_so.clone()
        } else {
            may_dang_nhap::ten_ho_so(tien_to, email_claude).unwrap()
        };
        let da_goi = Arc::new(Mutex::new(Vec::new()));
        let ghi_goi = da_goi.clone();
        // Có mặt thì trang đích vừa mở là tài khoản Google bị xoá khỏi kho.
        let xoa_google = Arc::new(Mutex::new(None::<(AppState, String)>));
        let sap_xoa = xoa_google.clone();
        let app = Router::new().fallback(move |pp: axum::http::Method, uri: Uri, than: axum::body::Bytes| {
            let sap_xoa = sap_xoa.clone();
            let ho_so = ho_so.clone();
            let ho_so_claude = ho_so_claude.clone();
            let dem = dem.clone();
            let doc = doc.clone();
            let ghi_goi = ghi_goi.clone();
            async move {
                let duong = uri.path();
                let mau = duong.replace(&ho_so, "{ho_so}").replace(&ho_so_claude, "{ho_so}");
                ghi_goi.lock().unwrap().push(format!("{pp} {mau}"));
                let v = if pp == axum::http::Method::POST && duong == format!("/v1/google/{ho_so}/cookie-moi") {
                    json!({"ok": true})
                } else if pp == axum::http::Method::POST && duong == format!("/v1/google/{ho_so}/ma-xac-minh") {
                    doc.fetch_add(1, Ordering::SeqCst);
                    json!({"ok": true})
                } else if pp == axum::http::Method::GET && duong == format!("/v1/gemini-web/{ho_so}/cookies") {
                    dem.fetch_add(1, Ordering::SeqCst);
                    json!({"ok": true, "cookies": {"__Secure-1PSID": "p-moi", "__Secure-1PSIDTS": "t", "SAPISID": "s"}})
                } else if pp == axum::http::Method::POST && duong == bat_dau {
                    if let Some((st, id)) = sap_xoa.lock().unwrap().take() {
                        let mut kho = doc_kho_tai_khoan(&st.cau_hinh, st.bo_giai_ma.as_ref()).unwrap();
                        kho.remove(&id).unwrap();
                        ghi_kho_tai_khoan(&st.cau_hinh, &kho).unwrap();
                    }
                    let v: Value = serde_json::from_slice(&than).unwrap();
                    assert!(v["profile"] == ho_so_claude);
                    if cach == "google" {
                        assert!(v["profile"] == ho_so && v["email"] == email);
                    } else {
                        assert!(v["profile"] != ho_so && v["email"] == email_claude);
                    }
                    json!({"ok": true, "state": "success"})
                } else if pp == axum::http::Method::GET && duong == ket_qua.replace("{ho_so}", &ho_so_claude) {
                    if cach == "google" {
                        assert!(duong.split('/').any(|p| p == ho_so));
                    }
                    json!({"ok": true, "session_key": "phien-gia"})
                } else {
                    return (StatusCode::NOT_FOUND, Json(json!({})));
                };
                (StatusCode::OK, Json(v))
            }
        });
        let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        doi_dich_vu(&mut b, &format!("http://{}", l.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(l, app).await });
        let bang = BangPhanLoaiAi::tai(&b.state.cau_hinh.data_dir);
        let mut kho = doc_kho_tai_khoan(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref()).unwrap();
        let phan_vung = if email == email_claude { "claude-web" } else { "" };
        let id_claude = ma_tai_khoan(email_claude, phan_vung);
        let id = id_claude.as_str();
        let mut ban_ghi = json!({
            "id": id, "email": email_claude, "module_id": "claude-web",
            "phan_vung": phan_vung, "mat_khau": "", "dang_nhap_bang": cach,
            "cach_dang_nhap": bang.cach_dang_nhap.email
        });
        if cach == "google" {
            ban_ghi["cach_dang_nhap"] = json!(bang.cach_dang_nhap.ho_so);
            ban_ghi[bang.truong_ho_so()] = json!(b.id);
            ban_ghi[bang.truong_tai_khoan_dnh()] = json!(b.id);
        }
        assert!(kho.insert(id.to_owned(), ban_ghi).is_none());
        ghi_kho_tai_khoan(&b.state.cau_hinh, &kho).unwrap();
        let doc = |id: &str| super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), id)
            .unwrap().unwrap();
        let ban_ghi = doc(id);
        if cach == "google" {
            let lien_ket = super::super::kho_tk::lay_tai_khoan_dnh_id(&bang, &ban_ghi);
            assert_eq!(lien_ket, b.id);
            let google = doc(lien_ket);
            assert_eq!(str_cua(&google, "module_id"), "gemini-web");
            assert!(str_cua(&google, "email") == email);
        }
        let ghi_gemini = |du_lieu: &Value| {
            crate::kho::ghi_tep_bi_mat_json(&b.state.cau_hinh, "bi_mat/gemini-web.json", du_lieu).unwrap();
            let doc_lai = crate::kho::doc_bi_mat_module_json(
                &b.state.cau_hinh, "gemini-web", b.state.bo_giai_ma.as_ref(),
            ).unwrap();
            assert!(doc_lai.as_ref() == Some(du_lieu), "kho Gemini đọc lại không khớp");
        };
        ghi_gemini(&json!({
            "cookies": ["__Secure-1PSID=p-cu", "__Secure-1PSID=p-phu; SAPISID=khac"],
            "cookie_dang_nhap_tu_dong": {
                (email): "__Secure-1PSID=p-cu",
                "phu@thu.invalid": "__Secure-1PSID=p-phu; SAPISID=khac"
            }
        }));
        let thu = || may_dang_nhap::chay_mot_luot(&b.state, id, "claude-web", &ban_ghi, false);
        let kq = thu().await;
        assert!(kq.thanh_cong, "{cach}: {} — {:?}", kq.ma_loi, da_goi.lock().unwrap());
        assert_eq!(keo.load(Ordering::SeqCst), 1);
        assert_eq!(doc_thu.load(Ordering::SeqCst), usize::from(cach == "truc_tiep"));
        let m = may_dang_nhap::doc_tep_module(&b.state, "gemini-web").unwrap();
        assert!(m["cookie_dang_nhap_tu_dong"][email].as_str().unwrap().contains("__Secure-1PSID=p-moi"));
        assert!(m["cookie_dang_nhap_tu_dong"]["phu@thu.invalid"] == "__Secure-1PSID=p-phu; SAPISID=khac");
        assert!(b.ncc.nhan.lock().unwrap().last().unwrap()[email].as_str().unwrap().contains("__Secure-1PSID=p-moi"));
        if email != email_claude {
            assert!(m["cookie_dang_nhap_tu_dong"].get(email_claude).is_none());
            assert!(!b.ncc.nhan.lock().unwrap().last().unwrap().contains_key(email_claude));
        }
        let claude = may_dang_nhap::doc_tep_module(&b.state, "claude-web").unwrap();
        assert!(claude["phien_dang_nhap_tu_dong"][email_claude]["du_lieu"]["session_key"] == "phien-gia");

        let tay: Vec<_> = (0..32).map(|i| format!("tay-{i}")).collect();
        ghi_gemini(&json!({"cookies": tay}));
        // Đăng nhập trực tiếp không nhờ phiên Google: giữ phiên Gmail hỏng thì lượt Claude vẫn xong.
        let mong = |kq: &may_dang_nhap::KetQuaDn, ma: &str| if cach == "google" { !kq.thanh_cong && kq.ma_loi == ma } else { kq.thanh_cong };
        let kq = thu().await;
        assert!(mong(&kq, "khong_luu_duoc"), "{cach}: {}", kq.ma_loi);
        assert_eq!(keo.load(Ordering::SeqCst), 2);
        let m = may_dang_nhap::doc_tep_module(&b.state, "gemini-web").unwrap();
        assert_eq!(m["cookies"], json!(tay));
        assert!(m.get("cookie_dang_nhap_tu_dong").is_none());

        // Hồ sơ đang mang phiên của hộp thư khác: không nạp phiên đó dưới tên tài khoản này.
        let kho_khac = json!({
            "cookies": ["__Secure-1PSID=p-cu", "__Secure-1PSID=p-moi; SAPISID=khac"],
            "cookie_dang_nhap_tu_dong": {(email): "__Secure-1PSID=p-cu", "phu@thu.invalid": "__Secure-1PSID=p-moi; SAPISID=khac"}
        });
        ghi_gemini(&kho_khac);
        let kq = thu().await;
        assert!(mong(&kq, may_dang_nhap::PHIEN_CUA_TAI_KHOAN_KHAC), "{cach}: {}", kq.ma_loi);
        let m = may_dang_nhap::doc_tep_module(&b.state, "gemini-web").unwrap();
        assert_eq!(m["cookie_dang_nhap_tu_dong"], kho_khac["cookie_dang_nhap_tu_dong"]);

        // Tài khoản Google bị xoá giữa lượt, tài khoản Claude còn: lượt Claude vẫn xong.
        if cach == "google" {
            ghi_gemini(&json!({"cookies": []}));
            *xoa_google.lock().unwrap() = Some((b.state.clone(), b.id.clone()));
            may_dang_nhap::hoan_luot_thu(&format!("claude-web|google|{email_claude}"));
            let kq = thu().await;
            assert!(kq.thanh_cong, "{}", kq.ma_loi);
        }
    }

    #[tokio::test]
    async fn da_gian_toi_24_gio_thi_khong_quay_ve_1_gio() {
        let b = dung("bon@example.com", "success").await;
        let mut so = SoThu::new();
        mot_vong(&b.state, &mut so).await;
        let l = so.get_mut(&b.id).unwrap();
        (l.cho, l.luc) = (CHO_LAI_TOI_DA, l.luc - CHO_LAI_TOI_DA);
        mot_vong(&b.state, &mut so).await;
        assert_eq!((b.dem(), so[&b.id].cho), (2, CHO_LAI_TOI_DA));
    }

    #[tokio::test]
    async fn xoa_tai_khoan_giua_luot_thi_khong_luu_phien_va_hai_luot_khong_chong_nhau() {
        let b = dung("nam@example.com", "success").await;
        let ban_ghi = doc_kho_tai_khoan(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref()).unwrap()[&b.id].as_object().unwrap().clone();
        let luot = || may_dang_nhap::chay_mot_luot(&b.state, &b.id, "gemini-web", &ban_ghi, false);

        let giu = DangChay::giu(&b.id).unwrap();
        assert_eq!((luot().await.ma_loi.as_str(), b.dem()), ("dang_chay", 0));
        assert!(DangChay::co(&b.id), "lượt bị từ chối không được xoá chỗ của lượt đang chạy");
        drop(giu);

        b.ghi("bi_mat/_tai_khoan_da_luu.json", &json!({}));
        assert_eq!((luot().await.ma_loi.as_str(), b.dem()), ("tai_khoan_da_xoa", 1));
        assert!(!b.goc.join("bi_mat/gemini-web.json").exists());
        assert!(b.ncc.nhan.lock().unwrap().is_empty());
        for tep in std::fs::read_dir(b.goc.join("bi_mat")).unwrap().flatten().filter(|t| t.path().is_file()) {
            assert!(!std::fs::read_to_string(tep.path()).unwrap_or_default().contains(&b.id), "{:?}", tep.path());
        }
    }

    #[tokio::test]
    async fn hai_tai_khoan_ghi_cung_luc_thi_con_du_hai_ket_qua() {
        let b = dung("ghi-so-g036-a1@example.invalid", "success").await;
        let (bao_a, cho_a) = std::sync::mpsc::channel();
        let (bao_b, cho_b) = std::sync::mpsc::channel();
        let (cho_ghi_a, ghi_a) = std::sync::mpsc::channel();
        let (cho_ghi_b, ghi_b) = std::sync::mpsc::channel();
        let state = &b.state;
        let han = Duration::from_secs(10);
        let bi_chan = std::thread::scope(|nhom| {
            let a = nhom.spawn(move || {
                may_dang_nhap::SAU_DOC_SO.with(|moc| {
                    *moc.borrow_mut() = Some(Box::new(move || {
                        bao_a.send(()).unwrap();
                        ghi_a.recv_timeout(han).expect("chưa cho A ghi");
                    }));
                });
                let kq = may_dang_nhap::KetQuaDn { thanh_cong: true, ..Default::default() };
                may_dang_nhap::ghi_so_ket_qua(state, "tk-00000000000000a1", &kq);
            });
            cho_a.recv_timeout(han).expect("A chưa đọc sổ");
            let b = nhom.spawn(move || {
                let bao_cho = bao_b.clone();
                may_dang_nhap::CHO_KHOA_SO.with(|moc| {
                    *moc.borrow_mut() = Some(Box::new(move || bao_cho.send(true).unwrap()));
                });
                may_dang_nhap::SAU_DOC_SO.with(|moc| {
                    *moc.borrow_mut() = Some(Box::new(move || {
                        bao_b.send(false).unwrap();
                        ghi_b.recv_timeout(han).expect("chưa cho B ghi");
                    }));
                });
                let kq = may_dang_nhap::KetQuaDn { thanh_cong: true, ..Default::default() };
                may_dang_nhap::ghi_so_ket_qua(state, "tk-00000000000000b1", &kq);
            });
            // B phải chạm khoá hoặc đọc xong bản cũ trước khi A được ghi.
            let bi_chan = cho_b.recv_timeout(han).expect("B chưa tới sổ");
            cho_ghi_a.send(()).unwrap();
            a.join().unwrap();
            if bi_chan {
                assert!(!cho_b.recv_timeout(han).expect("B chưa đọc sau khi A nhả khoá"));
            }
            cho_ghi_b.send(()).unwrap();
            b.join().unwrap();
            bi_chan
        });
        let so = crate::kho::doc_tep_bi_mat_rel_json(
            &state.cau_hinh, super::super::kho_tk::REL_KET_QUA_DANG_NHAP, state.bo_giai_ma.as_ref(),
        ).unwrap().unwrap();
        assert_eq!(so["tk-00000000000000a1"]["ket_qua"], "thanh_cong");
        assert_eq!(so["tk-00000000000000b1"]["ket_qua"], "thanh_cong");
        assert!(may_dang_nhap::da_ghi_thanh_cong(state, "tk-00000000000000a1"));
        assert!(may_dang_nhap::da_ghi_thanh_cong(state, "tk-00000000000000b1"));
        assert!(bi_chan, "B phải đợi A ghi xong mới được đọc sổ");
    }

    #[tokio::test]
    async fn xoa_phien_ghi_hong_thi_khong_nap_lai_phien_cu() {
        for truong in ["cookie_dang_nhap_tu_dong", "phien_dang_nhap_tu_dong"] {
            let b = dung("xoa-phien@example.invalid", "success").await;
            let email = b.ncc.email;
            let khac = "phien-khac@example.invalid";
            let phu = "phien-phu@example.invalid";
            let tep = b.goc.join("bi_mat/gemini-web.json");
            let mut du_lieu = json!({
                (truong): {(email): "phien-gia", (khac): "phien-khac"},
                "cookies": ["phien-gia", "phien-khac"]
            });
            if truong == "phien_dang_nhap_tu_dong" {
                du_lieu[truong][phu] = json!("phien-phu");
            }
            b.ghi("bi_mat/gemini-web.json", &du_lieu);
            let cu = std::fs::read(&tep).unwrap();
            may_dang_nhap::GHI_PHIEN_HONG.with(|hong| hong.set(true));
            assert_eq!(may_dang_nhap::xoa_phien(&b.state, "gemini-web", email), Err("khong_luu_duoc"));
            assert_eq!(std::fs::read(&tep).unwrap(), cu, "ghi hỏng phải giữ nguyên tệp cũ");
            {
                let nhan = b.ncc.nhan.lock().unwrap();
                assert_eq!(nhan.len(), 1, "{truong}: không nạp lại khi ghi hỏng");
                assert!(!nhan[0].contains_key(email));
                assert_eq!(nhan[0][khac], "phien-khac");
            }
            // Buộc đường nạp thật đọc lại tệp cũ khi một phiên khác thay đổi.
            if truong == "cookie_dang_nhap_tu_dong" {
                b.ncc.doi.lock().unwrap().insert(khac.to_owned(), json!("phien-khac"));
                may_dang_nhap::luu_phien_doi(&b.state);
            } else {
                may_dang_nhap::xoa_phien(&b.state, "gemini-web", phu).unwrap();
            }
            let da_ghi: Value = serde_json::from_slice(&std::fs::read(&tep).unwrap()).unwrap();
            assert!(da_ghi[truong].get(email).is_none(), "lần ghi kế tiếp phải bỏ phiên cũ khỏi đĩa");
            assert_eq!(da_ghi[truong][khac], "phien-khac");
            {
                let nhan = b.ncc.nhan.lock().unwrap();
                assert_eq!(nhan.len(), 2);
                assert!(!nhan[1].contains_key(email), "{truong}: không được dùng lại phiên đã gỡ");
                assert_eq!(nhan[1][khac], "phien-khac");
            }
            if truong == "cookie_dang_nhap_tu_dong" {
                b.ncc.doi.lock().unwrap().insert(khac.to_owned(), json!("phien-moi"));
                may_dang_nhap::luu_phien_doi(&b.state);
                let sau: Value = serde_json::from_slice(&std::fs::read(&tep).unwrap()).unwrap();
                assert!(sau[truong].get(email).is_none());
                assert_eq!(sau[truong][khac], "phien-moi");
                assert_eq!(sau["cookies"], json!(["phien-moi"]));
                assert!(!b.ncc.nhan.lock().unwrap().last().unwrap().contains_key(email));
            }
            // Nạp từ bản trên đĩa ở kho mới, không dùng được sổ chờ xoá của kho cũ.
            let moi = dung(email, "success").await;
            std::fs::copy(&tep, moi.goc.join("bi_mat/gemini-web.json")).unwrap();
            if truong == "cookie_dang_nhap_tu_dong" {
                moi.ncc.doi.lock().unwrap().insert(khac.to_owned(), json!("phien-moi"));
                may_dang_nhap::luu_phien_doi(&moi.state);
            } else {
                may_dang_nhap::xoa_phien(&moi.state, "gemini-web", khac).unwrap();
            }
            let nhan = moi.ncc.nhan.lock().unwrap();
            assert_eq!(nhan.len(), 1);
            assert!(!nhan[0].contains_key(email), "{truong}: kho mới không được nạp lại phiên đã gỡ");
            if truong == "cookie_dang_nhap_tu_dong" {
                assert_eq!(nhan[0][khac], "phien-moi");
            }
        }
    }

    #[tokio::test]
    async fn xoa_lai_cung_tai_khoan_sau_khi_ghi_hong_phai_xoa_tren_dia() {
        for truong in ["cookie_dang_nhap_tu_dong", "phien_dang_nhap_tu_dong"] {
            let b = dung("xoa-lai@example.test", "success").await;
            let email = b.ncc.email;
            let khac = "giu-lai@example.test";
            let rel = "bi_mat/gemini-web.json";
            let tep = b.goc.join(rel);
            let mut du_lieu = json!({(truong): {(email): "phien-gia", (khac): "phien-khac"}});
            if truong == "cookie_dang_nhap_tu_dong" {
                du_lieu["cookies"] = json!(["phien-gia", "phien-khac"]);
            }
            b.ghi(rel, &du_lieu);
            let cu = std::fs::read(&tep).unwrap();
            let xoa = || may_dang_nhap::xoa_phien(&b.state, "gemini-web", email);
            may_dang_nhap::GHI_PHIEN_HONG.with(|hong| hong.set(true));
            assert_eq!(xoa(), Err("khong_luu_duoc"));
            assert_eq!(std::fs::read(&tep).unwrap(), cu);
            assert!(!b.ncc.nhan.lock().unwrap().last().unwrap().contains_key(email));

            // Xoá lại chính tài khoản đó, không nhờ lượt ghi của tài khoản khác.
            xoa().unwrap();
            let sau: Value = serde_json::from_slice(&std::fs::read(&tep).unwrap()).unwrap();
            assert!(sau[truong].get(email).is_none(), "{truong}: vẫn còn phiên trên đĩa");
            assert_eq!(sau[truong][khac], "phien-khac");
            if truong == "cookie_dang_nhap_tu_dong" {
                assert_eq!(sau["cookies"], json!(["phien-khac"]));
            }

            // Kho mới không có dấu chờ xoá của kho cũ.
            let moi = dung(email, "success").await;
            std::fs::copy(&tep, moi.goc.join(rel)).unwrap();
            let m = may_dang_nhap::doc_tep_module(&moi.state, "gemini-web").unwrap();
            moi.state.nha_cung_cap.nap_phien("gemini-web", m[truong].as_object().unwrap());
            let nhan = moi.ncc.nhan.lock().unwrap();
            assert!(!nhan.last().unwrap().contains_key(email));
            assert_eq!(nhan.last().unwrap()[khac], "phien-khac");
        }
    }

    fn con_tai_khoan(b: &Bo) -> bool {
        doc_kho_tai_khoan(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref()).unwrap().contains_key(&b.id)
    }

    /// Tệp nào dưới thư mục dữ liệu chứa `chu` (nhật ký quản trị nằm ở đó).
    fn co_tep_chua(goc: &std::path::Path, chu: &str) -> bool {
        let mut hang = vec![goc.to_path_buf()];
        while let Some(d) = hang.pop() {
            for t in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = t.path();
                if p.is_dir() {
                    hang.push(p);
                } else if std::fs::read(&p).is_ok_and(|b| String::from_utf8_lossy(&b).contains(chu)) {
                    return true;
                }
            }
        }
        false
    }

    #[tokio::test]
    async fn nha_cung_cap_bao_bi_cam_thi_xoa_tai_khoan_ghi_canh_bao_va_khong_dang_nhap_nua() {
        let b = dung_than("cam@example.com", json!({"ok": true, "state": "failed", "error": "OpenAI báo tài khoản đã bị vô hiệu hoá",
            "error_code": "account_deactivated"}))
        .await;
        mot_vong(&b.state, &mut SoThu::new()).await;
        assert_eq!(b.dem(), 1);
        assert!(!con_tai_khoan(&b), "tài khoản bị cấm phải bị xoá");
        assert!(co_tep_chua(&b.goc, "đã bị nhà cung cấp cấm"), "phải có nhật ký báo người dùng");
        // Trang AI đọc sổ này để báo: email che khi không xin xem, đủ khi quản trị xin xem.
        let ds = may_dang_nhap::so_bi_cam_gan_day(&b.state, false);
        assert_eq!((ds.len(), ds[0]["module_id"].as_str(), ds[0]["con_giu"].as_bool()), (1, Some("gemini-web"), Some(false)));
        assert!(ds[0].get("email").is_none() && !ds[0]["email_che"].as_str().unwrap().contains("cam@"));
        assert_eq!(may_dang_nhap::so_bi_cam_gan_day(&b.state, true)[0]["email"], "cam@example.com");
        // Phiên vẫn báo hỏng, sổ thử lại mới (như sau khởi động lại): không còn tài khoản nên không đăng nhập nữa.
        mot_vong(&b.state, &mut SoThu::new()).await;
        assert_eq!(b.dem(), 1);
    }

    #[tokio::test]
    async fn doc_so_bi_cam_hong_thi_khong_ghi_de() {
        let b = dung_than("so-hong@example.invalid", json!({
            "ok": true, "state": "failed", "error_code": "account_deactivated"
        })).await;
        let tep = b.goc.join("bi_mat/_tai_khoan_bi_cam.json");
        b.ghi("bi_mat/_tai_khoan_bi_cam.json", &json!({"ds": []}));
        let cu = br#"{"ds":[{"module_id":"gia"}"#;
        std::fs::write(&tep, cu).unwrap();
        mot_vong(&b.state, &mut SoThu::new()).await;
        assert_eq!(b.dem(), 1);
        assert!(!con_tai_khoan(&b));
        assert_eq!(std::fs::read(tep).unwrap(), cu);
    }

    #[tokio::test]
    async fn bi_cam_bao_dang_can_nguoi_cung_xoa() {
        // Đường đăng nhập bằng email trả «need_human» kèm mã: mã quyết định, không phải trạng thái.
        let b = dung_than("cam2@example.com", json!({"ok": true, "state": "need_human", "error": "tai_khoan_bi_khoa",
            "error_code": "account_deactivated"}))
        .await;
        mot_vong(&b.state, &mut SoThu::new()).await;
        assert!(!con_tai_khoan(&b));
        assert!(ly_do_dung_khoi_phuc(&b.state, "gemini-web", &b.id).is_none(), "đã xoá thì không để lại chốt mang tên nó");
    }

    #[tokio::test]
    async fn gmail_bi_cam_thi_tam_dung_giu_ban_ghi_bao_nguoi_dung_va_khong_dang_nhap_nua() {
        // Hộp thư Gmail còn phục vụ đường khác (đọc mã xác minh, đăng nhập Google): nhà cung cấp cấm thì thôi dùng
        // ở nhà đó, không xoá bản ghi mang mật khẩu Gmail. googlemail.com là cùng hộp thư.
        for email in ["cam.gia@gmail.com", "cam.gia2@GoogleMail.com"] {
            let b = dung_than_voi(email, json!({"ok": true, "state": "failed", "error": "x",
                "error_code": "account_deactivated"}), true)
            .await;
            mot_vong(&b.state, &mut SoThu::new()).await;
            assert_eq!(b.dem(), 1, "{email}");
            let kho = doc_kho_tai_khoan(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref()).unwrap();
            let bg = kho.get(&b.id).and_then(Value::as_object).unwrap_or_else(|| panic!("{email}: Gmail bị cấm không được xoá"));
            assert_eq!(str_cua(bg, "trang_thai"), "tam_dung", "{email}");
            assert_eq!(str_cua(bg, "mat_khau"), "mk-gia", "{email}: giữ nguyên bí mật Gmail");
            assert!(co_tep_chua(&b.goc, "đã bị nhà cung cấp cấm"), "{email}: phải báo người dùng");
            assert!(co_tep_chua(&b.goc, "khoá hẳn"), "{email}: lời báo nói rõ là giữ lại và khoá, không phải đã xoá");
            let ds = may_dang_nhap::so_bi_cam_gan_day(&b.state, false);
            assert_eq!((ds.len(), ds[0]["con_giu"].as_bool()), (1, Some(true)), "{email}: trang AI phải biết là còn giữ");
            assert!(ly_do_dung_khoi_phuc(&b.state, "gemini-web", &b.id).is_none(), "{email}");
            mot_vong(&b.state, &mut SoThu::new()).await;
            assert_eq!(b.dem(), 1, "{email}: đã tạm dừng thì vòng sau không đăng nhập lại");
        }
    }

    #[tokio::test]
    async fn may_dang_nhap_ban_thi_khong_ghi_that_bai_khong_doi_nguoi_va_thu_lai_som() {
        let b = dung_than("ban@example.com", json!({"ok": true, "state": "failed",
            "error": "Đã mở 2 trình duyệt (trần 2) — thử lại sau.", "error_code": "dang_ban"}))
        .await;
        let mut so = SoThu::new();
        mot_vong(&b.state, &mut so).await;
        assert_eq!(b.dem(), 1);
        assert!(con_tai_khoan(&b));
        assert!(ly_do_dung_khoi_phuc(&b.state, "gemini-web", &b.id).is_none(), "bận không phải cần người");
        assert!(may_dang_nhap::so_bi_cam_gan_day(&b.state, true).is_empty());
        let so_kq = crate::kho::doc_tep_bi_mat_rel_json(&b.state.cau_hinh, super::super::kho_tk::REL_KET_QUA_DANG_NHAP, b.state.bo_giai_ma.as_ref())
            .ok()
            .flatten()
            .unwrap_or_default();
        assert!(so_kq.get(&b.id).is_none(), "bận không được ghi thành kết quả đăng nhập: {so_kq}");
        assert_eq!(so.get(&b.id).map(|l| l.cho), Some(CHO_DICH_VU), "máy bận thì thử lại theo nhịp dịch vụ, không giãn tới giờ");
        // Lượt bận chưa chạm nhà cung cấp nên không được ăn vào trần thử mỗi giờ: bận nhiều hơn trần vẫn còn được thử tiếp.
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .expect("đọc kho")
            .expect("còn bản ghi");
        for lan in 2..=4 {
            let kq = may_dang_nhap::chay_mot_luot(&b.state, &b.id, "gemini-web", &ban_ghi, false).await;
            assert_eq!(kq.ma_loi, may_dang_nhap::MA_MAY_BAN, "lần {lan}: {:?}", kq.huong_dan);
            assert_eq!(b.dem(), lan, "lần {lan} phải tới được máy đăng nhập");
        }
    }

    #[tokio::test]
    async fn ho_so_dang_ban_thi_khong_ghi_that_bai_va_hoan_luot() {
        let b = dung_than("ho-so-ban@example.invalid", json!({
            "ok": true, "state": "failed", "error_code": "ho_so_dang_ban"
        })).await;
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        for lan in 1..=4 {
            let kq = may_dang_nhap::chay_mot_luot(&b.state, &b.id, "gemini-web", &ban_ghi, false).await;
            assert_eq!(kq.ma_loi, may_dang_nhap::MA_MAY_BAN);
            assert_eq!(b.dem(), lan);
        }
        let so_kq = crate::kho::doc_tep_bi_mat_rel_json(&b.state.cau_hinh, super::super::kho_tk::REL_KET_QUA_DANG_NHAP, b.state.bo_giai_ma.as_ref())
            .ok()
            .flatten()
            .unwrap_or_default();
        assert!(so_kq.get(&b.id).is_none(), "bận không được ghi thành kết quả đăng nhập: {so_kq}");
    }

    fn doi_dich_vu(b: &mut Bo, url: &str) {
        let mut ch = CauHinh::tu_tra_cuu(|k| match k {
            "WEB2API_DATA" => Some(b.goc.to_string_lossy().into_owned()),
            "WEB2API_ADMIN_KEY" => Some("khoa-quan-tri-gia-0001".into()),
            "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
            "WEB2API_MAY_DANG_NHAP_URL" => Some(url.to_owned()),
            "WEB2API_MAY_DANG_NHAP_KEY" => Some("khoa-dich-vu-gia".into()),
            _ => None,
        });
        ch.khoa_chinh = b.state.cau_hinh.khoa_chinh.clone();
        let mut state = AppState::moi(ch).unwrap();
        state.nha_cung_cap = b.state.nha_cung_cap.clone();
        b.state = state;
    }

    #[tokio::test]
    async fn khong_noi_duoc_luc_mo_thi_hoan_luot_va_giu_ket_qua_cu() {
        let mut b = dung("khong-noi@example.invalid", "success").await;
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        assert!(may_dang_nhap::chay_mot_luot(&b.state, &b.id, "gemini-web", &ban_ghi, false).await.thanh_cong);
        let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        drop(l);
        doi_dich_vu(&mut b, &url);
        for _ in 0..4 {
            let kq = may_dang_nhap::chay_mot_luot(&b.state, &b.id, "gemini-web", &ban_ghi, false).await;
            assert_eq!(kq.ma_loi, "dich_vu_sap");
            assert!(may_dang_nhap::da_ghi_thanh_cong(&b.state, &b.id));
        }
    }

    #[tokio::test]
    async fn mat_ket_noi_sau_khi_nhan_onboard_van_tinh_luot() {
        let mut b = dung("mat-phan-hoi@example.invalid", "running").await;
        let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        doi_dich_vu(&mut b, &format!("http://{}", l.local_addr().unwrap()));
        let dem = b.so_onboard.clone();
        let may = tokio::spawn(async move {
            loop {
                let (s, _) = l.accept().await.unwrap();
                let mut du_lieu = Vec::new();
                loop {
                    s.readable().await.unwrap();
                    let mut buf = [0_u8; 1024];
                    match s.try_read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => du_lieu.extend_from_slice(&buf[..n]),
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
                        Err(e) => panic!("{e}"),
                    }
                    if du_lieu.windows(4).any(|w| w == b"\r\n\r\n") {
                        assert!(du_lieu.starts_with(b"POST "));
                        assert!(du_lieu.windows(9).any(|w| w == b"/onboard "));
                        dem.fetch_add(1, Ordering::SeqCst);
                        // Dịch vụ đã nhận yêu cầu nhưng đóng kết nối trước khi trả lời.
                        break;
                    }
                }
            }
        });
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        let thu = || may_dang_nhap::chay_mot_luot(&b.state, &b.id, "gemini-web", &ban_ghi, false);
        for _ in 0..3 {
            assert_eq!(thu().await.ma_loi, "dich_vu_sap");
        }
        assert_eq!(thu().await.ma_loi, "qua_tran_thu");
        assert_eq!(b.dem(), 3);
        may.abort();
    }

    #[tokio::test]
    async fn loi_http_luc_hoi_trang_thai_van_tinh_luot_da_mo() {
        let mut b = dung("hoi-trang-thai@example.invalid", "running").await;
        let dem = b.so_onboard.clone();
        let app = Router::new().fallback(move |uri: Uri| {
            let dem = dem.clone();
            async move {
                if uri.path().ends_with("/onboard") {
                    dem.fetch_add(1, Ordering::SeqCst);
                    (axum::http::StatusCode::OK, Json(json!({"ok": true, "state": "running"})))
                } else {
                    (axum::http::StatusCode::UNAUTHORIZED, Json(json!({})))
                }
            }
        });
        let l = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        let ch = CauHinh::tu_tra_cuu(|k| match k {
            "WEB2API_DATA" => Some(b.goc.to_string_lossy().into_owned()),
            "WEB2API_ADMIN_KEY" => Some("khoa-quan-tri-gia-0001".into()),
            "WEB2API_TEST_CHO_PHEP_LOOPBACK" => Some("1".into()),
            "WEB2API_MAY_DANG_NHAP_URL" => Some(url.clone()),
            "WEB2API_MAY_DANG_NHAP_KEY" => Some("khoa-dich-vu-gia".into()),
            _ => None,
        });
        let mut state = AppState::moi(ch).unwrap();
        state.nha_cung_cap = b.state.nha_cung_cap.clone();
        b.state = state;
        let ban_ghi = super::super::kho_tk::tim_theo_id(&b.state.cau_hinh, b.state.bo_giai_ma.as_ref(), &b.id)
            .unwrap().unwrap();
        let thu = || may_dang_nhap::chay_mot_luot(&b.state, &b.id, "gemini-web", &ban_ghi, false);
        for _ in 0..3 {
            assert_eq!(thu().await.ma_loi, "sai_khoa_dich_vu");
        }
        assert_eq!(thu().await.ma_loi, "qua_tran_thu");
        assert_eq!(b.dem(), 3);
    }

    #[tokio::test]
    async fn loi_thuong_hay_ma_la_thi_giu_tai_khoan() {
        for (email, than) in [
            ("loi1@example.com", json!({"ok": true, "state": "failed", "error": "Het thoi gian ma chua hoan tat"})),
            ("loi2@example.com", json!({"ok": true, "state": "failed", "error": "x", "error_code": "rate_limited"})),
            ("loi3@example.com", json!({"ok": true, "state": "need_human", "error": "can_nguoi"})),
        ] {
            let b = dung_than(email, than).await;
            mot_vong(&b.state, &mut SoThu::new()).await;
            assert_eq!(b.dem(), 1, "{email}");
            assert!(con_tai_khoan(&b), "{email}: lỗi không phải bị cấm thì không được xoá");
            assert!(!co_tep_chua(&b.goc, "đã bị nhà cung cấp cấm"), "{email}");
            assert!(may_dang_nhap::so_bi_cam_gan_day(&b.state, true).is_empty(), "{email}");
        }
    }
}
