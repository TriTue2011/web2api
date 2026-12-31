//! Liên kết tài khoản ChatGPT với Codex bằng mã thiết bị.
//!
//! Đúng luồng `codex login --device-auth` của `openai/codex` (`codex-rs/login/src/device_code_auth.rs`): xin mã, người dùng
//! mở trang của OpenAI và nhập mã, máy chủ hỏi định kỳ rồi tự nhận phiên. Không cần trình duyệt trên máy chủ, không dán token.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{CLIENT_ID, Codex, LoiLamMoi, TEN, TIMEOUT_NGAN, TokenMoi, UA, bay_gio, claims, email_cua, loi_502};
use crate::be_tai_khoan::TOI_DA_MOI_LOAI;
use crate::loi::LoiApi;
use crate::nha_cung_cap::{BoxFutureLienKet, BoxFutureMo, BoxFutureNhan, LienKetTaiKhoan, MaLienKet, TienDoLienKet};
use crate::tuyen::doc_phan_hoi_co_tran;

/// Mã sống 15 phút (theo Codex CLI; máy chủ không trả hạn).
const HAN_MA_GIAY: u64 = 15 * 60;
/// Mã còn ít hơn chừng này thì xin mã mới thay vì đưa lại mã cũ.
const CON_KIP_GIAY: u64 = 120;

/// Nơi OpenAI chuyển trình duyệt về; trình duyệt đăng nhập đọc mã ngay từ địa chỉ này nên không cần gì nghe ở cổng đó.
const CALLBACK_WEB: &str = "http://localhost:1455/auth/callback";

/// Một lượt cấp quyền đang mở trong trình duyệt đăng nhập.
#[derive(Clone)]
struct LuotWeb {
    email: String,
    kiem: String,
    het: u64,
    so: u64,
}

struct Luot {
    so: u64,
    tien_do: TienDoLienKet,
}

#[derive(Default)]
pub(super) struct SoLienKet {
    /// Email chữ thường → lượt gần nhất.
    ds: Mutex<HashMap<String, Luot>>,
    xin_ma: tokio::sync::Mutex<()>,
    /// `state` → lượt cấp quyền qua trình duyệt; mỗi `state` dùng một lần.
    web: Mutex<HashMap<String, LuotWeb>>,
}

impl SoLienKet {
    fn khoa(&self) -> MutexGuard<'_, HashMap<String, Luot>> {
        self.ds.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn khoa_web(&self) -> MutexGuard<'_, HashMap<String, LuotWeb>> {
        self.web.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Kiểm lượt, nhận phiên và ghi tiến độ trong cùng lượt giữ khoá.
    fn nhan_web(&self, state: &str, l: &LuotWeb, nhan: impl FnOnce() -> Result<(), Dung>) -> Result<(), Dung> {
        let mut web = self.khoa_web();
        if !web.get(state).is_some_and(|x| x.so == l.so) {
            return Err(("da_huy", "lượt cấp quyền đã bị huỷ".into()));
        }
        web.remove(state);
        nhan()?;
        self.khoa().insert(l.email.clone(), Luot { so: l.so, tien_do: TienDoLienKet::Xong });
        Ok(())
    }
}

/// Lượt hỏi cần dừng: mã lỗi và lời chỉ dẫn cho người dùng.
type Dung = (&'static str, String);

#[cfg(test)]
mod kiem_luot_web {
    use super::*;

    #[tokio::test]
    async fn huy_khi_dang_nhan_thi_khong_nhan_lai_phien_va_khong_ghi_xong() {
        let so = SoLienKet::default();
        let l = LuotWeb { email: "tai-khoan-gia".into(), kiem: "gia".into(), het: u64::MAX, so: 1 };
        so.khoa_web().insert("luot".into(), l.clone());
        let da_nhan = std::cell::Cell::new(false);
        let (cho, doi) = tokio::sync::oneshot::channel();
        let xu_ly = async {
            doi.await.expect("đổi mã");
            so.nhan_web("luot", &l, || {
                da_nhan.set(true);
                Ok(())
            }).map_err(|(_, tin)| tin)
        };
        tokio::pin!(xu_ly);
        std::future::poll_fn(|cx| {
            assert!(xu_ly.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        }).await;
        so.khoa_web().retain(|_, x| x.email != l.email);
        cho.send(()).expect("trả mã");
        assert_eq!(xu_ly.await, Err("lượt cấp quyền đã bị huỷ".into()));
        assert!(!da_nhan.get());
        assert!(!so.khoa().contains_key(&l.email));
    }
}

impl Codex {
    /// Gọi một đường `deviceauth`; trả mã trạng thái và thân JSON.
    async fn goi_thiet_bi(&self, duong: &str, than: Value) -> Result<(u16, Value), LoiApi> {
        let (client, goc) = self.ket_noi(&self.goc_oauth, TIMEOUT_NGAN, false).await?;
        let resp = client
            .post(format!("{goc}/api/accounts/deviceauth/{duong}"))
            .header("User-Agent", UA)
            .json(&than)
            .send()
            .await
            .map_err(|_| loi_502("Không nối được máy chủ đăng nhập OpenAI".into(), "upstream_unreachable"))?;
        let ma = resp.status().as_u16();
        let raw = doc_phan_hoi_co_tran(resp, 1024 * 1024, 1.0, TEN).await?;
        Ok((ma, serde_json::from_slice(&raw).unwrap_or(Value::Null)))
    }

    async fn xin_ma(&self, email: &str) -> Result<MaLienKet, LoiApi> {
        let _giu = self.lien_ket.xin_ma.lock().await;
        if let TienDoLienKet::Cho(m) = self.tien_do(email)
            && m.het_luc > bay_gio().saturating_add(CON_KIP_GIAY)
        {
            return Ok(m);
        }
        {
            let mut tt = self.khoa_tt();
            if tt.ds.len() >= TOI_DA_MOI_LOAI && !tt.ds.iter().any(|t| t.email().eq_ignore_ascii_case(email)) {
                let tin = format!("Codex đã đủ {TOI_DA_MOI_LOAI} tài khoản; xoá bớt một tài khoản rồi liên kết lại.");
                return Err(LoiApi::new(409, tin, None, Some("du_tai_khoan")));
            }
            // Không ghi được kho thì duyệt xong cũng mất phiên: báo ngay, đừng để người dùng nhập mã vô ích.
            self.luu(&mut tt)
                .map_err(|_| LoiApi::new(503, "Codex: không ghi được kho tài khoản", Some("api_error"), Some("storage_error")))?;
        }
        let (st, v) = self.goi_thiet_bi("usercode", json!({"client_id": CLIENT_ID})).await?;
        let chuoi = |k: &str| v[k].as_str().filter(|s| !s.is_empty());
        let hop_le = |s: &&str| s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let ma = chuoi("user_code").or_else(|| chuoi("usercode")).filter(hop_le);
        let (200, Some(ma), Some(id)) = (st, ma, chuoi("device_auth_id")) else {
            return Err(loi_502(format!("OpenAI chưa cấp được mã liên kết (HTTP {st}); thử lại sau."), "device_code_failed"));
        };
        // Nguồn trả khoảng nghỉ dạng chuỗi.
        let nghi = v["interval"].as_u64().or_else(|| v["interval"].as_str()?.trim().parse().ok()).unwrap_or(5).clamp(1, 60);
        let ra = MaLienKet {
            url: format!("{}/codex/device", self.goc_oauth),
            ma: ma.to_string(),
            het_luc: bay_gio().saturating_add(HAN_MA_GIAY),
        };
        let so = rand::random::<u64>();
        self.lien_ket.khoa().insert(email.to_string(), Luot { so, tien_do: TienDoLienKet::Cho(ra.clone()) });
        if let Some(me) = self.tu_than.upgrade() {
            let (email, than) = (email.to_string(), json!({"device_auth_id": id, "user_code": ma}));
            let het = ra.het_luc;
            tokio::spawn(async move {
                let tien_do = match me.cho_duyet(&email, so, than, Duration::from_secs(nghi), het).await {
                    Ok(true) => TienDoLienKet::Xong,
                    Ok(false) => return, // đã có lượt mới hơn hoặc tài khoản bị xoá
                    Err((ma_loi, huong_dan)) => {
                        tracing::warn!(module = super::ID, ma_loi, "liên kết tài khoản không thành");
                        TienDoLienKet::Loi { ma_loi: ma_loi.into(), huong_dan }
                    }
                };
                if let Some(l) = me.lien_ket.khoa().get_mut(&email).filter(|l| l.so == so) {
                    l.tien_do = tien_do;
                }
            });
        }
        Ok(ra)
    }

    fn con_hieu_luc(&self, email: &str, so: u64) -> bool {
        self.lien_ket.khoa().get(email).is_some_and(|l| l.so == so)
    }

    /// Hỏi tới khi người dùng duyệt, rồi đổi mã lấy phiên. `Ok(false)` = lượt này không còn hiệu lực.
    async fn cho_duyet(&self, email: &str, so: u64, than: Value, nghi: Duration, het: u64) -> Result<bool, Dung> {
        let duyet = loop {
            tokio::time::sleep(nghi).await;
            if !self.con_hieu_luc(email, so) {
                return Ok(false);
            }
            if bay_gio() >= het {
                return Err(("ma_het_han", "Mã đã hết hạn; bấm liên kết để lấy mã mới.".into()));
            }
            match self.goi_thiet_bi("token", than.clone()).await {
                Ok((200, v)) => break v,
                // 403/404 = chưa duyệt. Nghẽn, lỗi máy chủ hoặc mất mạng thì hỏi tiếp tới khi mã hết hạn.
                Ok((403 | 404 | 408 | 429 | 500..=599, _)) | Err(_) => {}
                Ok((st, _)) => return Err(("bi_tu_choi", format!("OpenAI từ chối mã (HTTP {st}); bấm liên kết để thử lại."))),
            }
        };
        let (Some(ma), Some(kiem)) = (duyet["authorization_code"].as_str(), duyet["code_verifier"].as_str()) else {
            return Err(("phan_hoi_la", "OpenAI trả phản hồi không hiểu được; thử lại sau.".into()));
        };
        let t = self.doi_ma(ma, kiem, &format!("{}/deviceauth/callback", self.goc_oauth)).await?;
        let c = claims(&t.access);
        if !email_cua(&c).eq_ignore_ascii_case(email) {
            return Err((
                "email_khong_khop",
                "Bạn vừa duyệt bằng một tài khoản ChatGPT khác. Đăng nhập đúng tài khoản này trên trang OpenAI rồi liên kết lại.".into(),
            ));
        }
        self.nhan_va_luu(&t, so, None).await
    }

    /// Tài khoản vừa tạm dừng: mã và trang cấp quyền đang chờ hết hiệu lực.
    pub(super) fn huy_lien_ket(&self, email: &std::collections::BTreeSet<String>) {
        self.lien_ket.khoa_web().retain(|_, l| !email.contains(&l.email));
        self.lien_ket.khoa().retain(|e, l| !(matches!(l.tien_do, TienDoLienKet::Cho(_)) && email.contains(&e.to_lowercase())));
    }

    /// Chờ làm mới xong mới kiểm lượt và nhận phiên, cùng khoá với lúc gỡ.
    async fn nhan_va_luu(&self, t: &TokenMoi, so: u64, web: Option<(&str, &LuotWeb)>) -> Result<bool, Dung> {
        let email = email_cua(&claims(&t.access)).to_lowercase();
        let khoa = self.khoa_tt().cung_tai_khoan(t).map(|tk| tk.khoa_lam_moi.clone());
        let _giu = match &khoa {
            Some(k) => Some(k.lock().await),
            None => None,
        };
        let kq = {
            let mut tt = self.khoa_tt();
            if tt.tam_dung.contains(&email) {
                return Err(("tam_dung", "Tài khoản đang tạm dừng nên không nhận phiên mới; bật lại rồi liên kết.".into()));
            }
            let mut nhan = || {
                tt.them_hoac_cap_nhat(t);
                let ds: Vec<String> = tt.ds.iter().filter(|t| t.email().eq_ignore_ascii_case(&email)).map(|t| t.ma().to_string()).collect();
                ds.iter().for_each(|ma| tt.models.hoi_lai_ngay(ma));
                self.luu(&mut tt).map_err(|_| {
                    ("khong_luu_duoc", "Đã duyệt nhưng chưa ghi được xuống đĩa; kiểm tra dung lượng đĩa của w2a.".to_string())
                })
            };
            let kq = if let Some((state, l)) = web {
                self.lien_ket.nhan_web(state, l, nhan)
            } else {
                let ds = self.lien_ket.khoa();
                if !ds.get(&email).is_some_and(|l| l.so == so) {
                    return Ok(false);
                }
                nhan()
            };
            kq
        };
        // Ghi đĩa hỏng thì phiên vẫn đã nằm trong bộ nhớ: làm mới model trước khi báo lỗi.
        self.lam_moi_models_nen();
        kq?;
        tracing::info!(module = super::ID, "đã liên kết một tài khoản");
        Ok(true)
    }

    async fn doi_ma(&self, ma: &str, kiem: &str, ve: &str) -> Result<TokenMoi, Dung> {
        self.doi_ma_tho(ma, kiem, ve).await.map_err(|e| {
            let ly_do = match e {
                LoiLamMoi::Tam(s) => s,
                LoiLamMoi::TamDung => "Tài khoản đang tạm dừng.".into(),
                LoiLamMoi::Chet(l) => l.thong_diep().to_string(),
            };
            ("doi_ma_that_bai", format!("Đã duyệt nhưng chưa lấy được phiên ({ly_do}); bấm liên kết để thử lại."))
        })
    }

    /// Nhận địa chỉ quay về từ trình duyệt đăng nhập: đúng `state` đã phát cho đúng email mới đổi mã.
    async fn nhan_web(&self, email: &str, url: &str) -> Result<(), String> {
        let u = reqwest::Url::parse(url).map_err(|_| "địa chỉ quay về không hợp lệ")?;
        let lay = |k: &str| u.query_pairs().find(|(a, _)| a == k).map(|(_, v)| v.into_owned());
        let state = lay("state").ok_or_else(|| "lượt cấp quyền đã hết hạn".to_string())?;
        let l = {
            let mut web = self.lien_ket.khoa_web();
            let Some(l) = web.get_mut(&state).filter(|l| {
                l.email.eq_ignore_ascii_case(email.trim()) && l.het > bay_gio() && !l.kiem.is_empty()
            }) else {
                return Err("lượt cấp quyền đã hết hạn".into());
            };
            // Lấy mã kiểm một lần, giữ thế hệ để lúc gỡ vẫn huỷ được lượt đang đổi mã.
            LuotWeb { kiem: std::mem::take(&mut l.kiem), ..l.clone() }
        };
        let kq = async {
            let Some(ma) = lay("code") else {
                return Err("OpenAI không cấp quyền".into());
            };
            let t = self.doi_ma(&ma, &l.kiem, CALLBACK_WEB).await.map_err(|(_, tin)| tin)?;
            if !email_cua(&claims(&t.access)).eq_ignore_ascii_case(&l.email) {
                return Err("trình duyệt đang đăng nhập một tài khoản ChatGPT khác".into());
            }
            self.nhan_va_luu(&t, l.so, Some((&state, &l))).await.map(|_| ()).map_err(|(_, tin)| tin)
        }.await;
        if kq.is_err() {
            let mut web = self.lien_ket.khoa_web();
            if web.get(&state).is_some_and(|x| x.so == l.so) {
                web.remove(&state);
            }
        }
        kq
    }

    async fn doi_ma_tho(&self, ma: &str, kiem: &str, ve: &str) -> Result<TokenMoi, LoiLamMoi> {
        let (client, goc) =
            self.ket_noi(&self.goc_oauth, TIMEOUT_NGAN, false).await.map_err(|e| LoiLamMoi::Tam(e.thong_diep))?;
        // `redirect_uri` phải khớp địa chỉ OpenAI đã gắn với mã; bước này nhận dạng form, không nhận JSON như lúc làm mới.
        let form = [
            ("grant_type", "authorization_code"),
            ("client_id", CLIENT_ID),
            ("code", ma),
            ("code_verifier", kiem),
            ("redirect_uri", ve),
        ];
        let rb = client.post(format!("{goc}/oauth/token")).header("User-Agent", UA).form(&form);
        let t = Self::doc_token(rb, "").await?;
        if t.refresh.is_empty() {
            return Err(LoiLamMoi::Tam("máy chủ đăng nhập không trả refresh token".into()));
        }
        Ok(t)
    }
}

impl LienKetTaiKhoan for Codex {
    fn duong(&self) -> &'static str {
        "codex"
    }

    fn ten_duong(&self) -> &'static str {
        "Codex"
    }

    fn bat_dau<'a>(&'a self, email: &'a str) -> BoxFutureLienKet<'a> {
        Box::pin(async move { self.xin_ma(&email.trim().to_lowercase()).await })
    }

    fn tien_do(&self, email: &str) -> TienDoLienKet {
        self.lien_ket.khoa().get(&email.trim().to_lowercase()).map_or(TienDoLienKet::ChuaBatDau, |l| l.tien_do.clone())
    }

    fn dung_duoc(&self, email: &str) -> Option<bool> {
        let tt = self.khoa_tt();
        let mut ds = tt.ds.iter().filter(|t| t.email().eq_ignore_ascii_case(email.trim())).peekable();
        ds.peek()?;
        Some(ds.any(|t| !t.da_chet()))
    }

    /// Chọn cửa sổ đầy nhất còn hiệu lực; khi hết lượt vẫn lấy lúc hồi từ bể tài khoản.
    fn han_muc(&self, email: &str) -> Option<Value> {
        let mut tt = self.khoa_tt();
        let email = email.trim();
        let tk = tt.ds.iter()
            .filter(|t| !email.is_empty() && t.email().eq_ignore_ascii_case(email))
            .min_by_key(|t| t.da_chet())?;
        let (ma, goi) = (tk.ma().to_owned(), tk.chuoi("plan").to_owned());
        let nay = bay_gio();
        let vai = tt.be.trang_thai("chat", nay).into_iter().find(|s| s.id == ma);
        let het = vai.as_ref().is_some_and(|v| v.ly_do == Some(crate::be_tai_khoan::LyDo::HetHanMuc));
        let m = tt.han_muc.get(&ma).cloned().unwrap_or(Value::Null);
        let day = ["chinh", "phu"].iter().map(|w| &m[*w])
            .filter(|c| c["da_dung_pct"].is_number() && c["hoi_luc"].as_f64().is_none_or(|h| h > nay as f64))
            .max_by(|a, b| {
                a["da_dung_pct"].as_f64().unwrap_or(0.0).total_cmp(&b["da_dung_pct"].as_f64().unwrap_or(0.0))
            });
        let hoi_luc = vai.and_then(|v| v.het_luc).filter(|_| het).map(|h| json!(h)).unwrap_or_else(|| day.map_or(Value::Null, |c| c["hoi_luc"].clone()));
        Some(json!({"goi": if goi.is_empty() { Value::Null } else { json!(goi) }, "da_dung_pct": day.map_or(Value::Null, |c| c["da_dung_pct"].clone()),
            "hoi_luc": hoi_luc, "het": het, "luot": Value::Null, "token": Value::Null, "luc_do": day.map(|c| &c["luc_do"])}))
    }

    fn cac_muc(&self, email: &str) -> Vec<Value> {
        let tt = self.khoa_tt();
        let email = email.trim();
        let Some(tk) = tt.ds.iter()
            .filter(|t| !email.is_empty() && t.email().eq_ignore_ascii_case(email))
            .min_by_key(|t| t.da_chet()) else {
            return Vec::new();
        };
        let Some(m) = tt.han_muc.get(tk.ma()) else { return Vec::new() };
        // Danh sách số đo thô: giữ nguyên phần trăm đã đo kèm giờ hồi và
        // lúc đo để trang quản trị tự ghi đã hồi; chỉ han_muc mới bỏ
        // cửa sổ đã hồi khi gộp số chọn tài khoản.
        let mut ra = Vec::new();
        for ten in ["chinh", "phu"] {
            let Some(w) = m.get(ten) else { continue };
            let nhan = match w["cua_so_phut"].as_f64().filter(|p| *p > 0.0) {
                Some(p) if p % 1440.0 == 0.0 => format!("{} ngày", p / 1440.0),
                Some(p) if p % 60.0 == 0.0 => format!("{} giờ", p / 60.0),
                Some(p) => format!("{p} phút"),
                None if ten == "chinh" => "Cửa sổ chính".into(),
                None => "Cửa sổ phụ".into(),
            };
            let hoi = w["hoi_luc"].as_f64();
            let reset = hoi.filter(|s| *s >= 0.0 && s.fract() == 0.0).map(|s| s as u64);
            ra.push(json!({
                "ten": ten, "nhan": nhan, "con_lai": null, "tong": null,
                "da_dung_pct": w["da_dung_pct"], "reset_luc": reset, "luc_do": w["luc_do"]
            }));
        }
        ra
    }

    fn do_lai<'a>(&'a self, email: &'a str) -> Option<BoxFutureNhan<'a>> {
        Some(Box::pin(self.do_han_muc(email)))
    }

    fn mo_dang_nhap<'a>(&'a self, email: &'a str) -> BoxFutureMo<'a> {
        Box::pin(async move {
            let email = email.trim().to_lowercase();
            if self.dung_duoc(&email) == Some(true) {
                return Ok(None);
            }
            {
                let tt = self.khoa_tt();
                if tt.ds.len() >= TOI_DA_MOI_LOAI && !tt.ds.iter().any(|t| t.email().eq_ignore_ascii_case(&email)) {
                    return Ok(None);
                }
            }
            let ngau = || URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
            let (kiem, state) = (ngau(), ngau());
            let thach = URL_SAFE_NO_PAD.encode(Sha256::digest(kiem.as_bytes()));
            let ds = [
                ("response_type", "code"),
                ("client_id", CLIENT_ID),
                ("redirect_uri", CALLBACK_WEB),
                ("scope", "openid profile email offline_access"),
                ("code_challenge", &thach),
                ("code_challenge_method", "S256"),
                ("id_token_add_organizations", "true"),
                ("codex_cli_simplified_flow", "true"),
                ("state", &state),
            ];
            let url = reqwest::Url::parse_with_params("https://auth.openai.com/oauth/authorize", ds).map_err(|_| LoiApi::new(500, "Không dựng được địa chỉ cấp quyền", None, None))?;
            let mut web = self.lien_ket.khoa_web();
            // Lượt đang đổi mã tự gỡ khi xong; chỉ dọn hộ khi đã quá hạn thêm một lần nữa.
            let nay = bay_gio();
            web.retain(|_, l| {
                if l.kiem.is_empty() { l.het.saturating_add(HAN_MA_GIAY) > nay } else { l.het > nay && l.email != email }
            });
            web.insert(state, LuotWeb { email, kiem, het: bay_gio().saturating_add(HAN_MA_GIAY), so: rand::random() });
            Ok(Some(url.into()))
        })
    }

    fn nhan_dang_nhap<'a>(&'a self, email: &'a str, url: &'a str) -> BoxFutureNhan<'a> {
        Box::pin(self.nhan_web(email, url))
    }

    fn go(&self, email: &str) {
        let email = email.trim().to_lowercase();
        let mut tt = self.khoa_tt();
        self.lien_ket.khoa_web().retain(|_, l| l.email != email);
        self.lien_ket.khoa().remove(&email);
        let (bo, giu): (Vec<_>, Vec<_>) =
            std::mem::take(&mut tt.ds).into_iter().partition(|t| t.email().eq_ignore_ascii_case(&email));
        tt.ds = giu;
        if bo.is_empty() && !tt.can_luu {
            return;
        }
        for t in &bo {
            tt.han_muc.remove(t.ma());
            tt.be.go(t.ma());
        }
        if self.luu(&mut tt).is_err() {
            // A1: LienKetTaiKhoan::go trả () nên chưa thể báo lỗi ghi kho cho bên gọi; giữ thay đổi để ghi lại.
            tracing::warn!(module = super::ID, "không ghi được kho khi gỡ tài khoản");
        }
    }
}
