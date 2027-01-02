//! Hạn mức đăng nhập và xác thực lại. Dữ liệu chỉ nằm trong bộ nhớ có trần.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, header};
use serde_json::{Value, json};

use super::mang::{CauHinhWeb, DiaChiKhach};
use crate::loi::LoiApi;

const TOI_DA_KHOA_SAI_RIENG_BIET: usize = 10;
const TOI_DA_IP: usize = 4096;
const TIN_CAY_GIAY: u64 = 3600;
const TOI_DA_TIN_CAY: usize = 1000;
const TOI_DA_THIET_BI: usize = 4096;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
enum PhamVi {
    TaiKhoan(String),
    Cap(Option<IpAddr>, String),
    HaiBuoc(String),
    CapHaiBuoc(Option<IpAddr>, String),
}

struct BanGhi {
    sai: VecDeque<Instant>,
    den: Option<Instant>,
    cap_nhat: Instant,
}

struct BanGhiIp {
    loi: HashMap<String, VecDeque<Instant>>,
    khoa_den: Option<Instant>,
    khoa_cap: HashMap<String, Instant>,
    cap_nhat: Instant,
}

/// Băm SHA-256 (32 ký tự hex đầu) của Bearer token thử trong header Authorization.
/// Trả `(bam, co_bearer)`. Không bao giờ lưu khoá thô vào bộ đếm.
pub(super) fn bam_khoa_thu(headers: &HeaderMap) -> (String, bool) {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim();
    if let Some((kieu, tok)) = auth.split_once(' ') {
        let tok = tok.trim();
        if kieu.eq_ignore_ascii_case("bearer") && !tok.is_empty() {
            return (crate::kho_web::bam_sha256(tok.as_bytes())[..32].to_owned(), true);
        }
    }
    (crate::kho_web::bam_sha256(b"")[..32].to_owned(), false)
}

#[derive(Default)]
pub(super) struct GioiHan {
    ds: HashMap<PhamVi, BanGhi>,
    ip_rl: HashMap<Option<IpAddr>, BanGhiIp>,
    tin_cay: HashMap<(Option<IpAddr>, String), Instant>,
    thiet_bi: HashMap<String, u64>,
    thu_tu_thiet_bi: u64,
}

impl GioiHan {
    fn ghi(&mut self, pv: PhamVi, max: u32, cua_so: Duration, khoa: Duration) {
        const TOI_DA_BAN_GHI: usize = 4096;
        if max == 0 || khoa.is_zero() {
            return;
        }
        let now = Instant::now();
        if self.ds.len() >= TOI_DA_BAN_GHI && !self.ds.contains_key(&pv) {
            // Dọn mục đã hết hạn khoá trước, rồi mới tới mục chưa bị khoá cũ nhất.
            self.ds.retain(|_, m| !m.den.is_some_and(|den| den <= now));
            if self.ds.len() >= TOI_DA_BAN_GHI
                && let Some(cu_nhat) = self
                    .ds
                    .iter()
                    .filter(|(_, m)| m.den.is_none_or(|den| den <= now))
                    .min_by_key(|(_, m)| m.cap_nhat)
                    .map(|(k, _)| k.clone())
                    .or_else(|| self.ds.iter().min_by_key(|(_, m)| m.cap_nhat).map(|(k, _)| k.clone()))
            {
                self.ds.remove(&cu_nhat);
            }
        }
        let m = self.ds.entry(pv).or_insert_with(|| BanGhi {
            sai: VecDeque::new(),
            den: None,
            cap_nhat: now,
        });
        if m.den.is_some_and(|den| den > now) {
            return;
        }
        if m.den.take().is_some() {
            m.sai.clear();
        }
        while m.sai.front().is_some_and(|&t| now.duration_since(t) >= cua_so) {
            m.sai.pop_front();
        }
        m.sai.push_back(now);
        m.cap_nhat = now;
        if m.sai.len() >= max as usize {
            m.den = now.checked_add(khoa);
        }
    }

    fn con_lai(&self, pv: &PhamVi) -> Option<u64> {
        let d = self.ds.get(pv)?.den?.checked_duration_since(Instant::now())?;
        Some(d.as_secs().saturating_add(1))
    }

    fn loi_429(&self, pv: &PhamVi) -> Result<(), LoiApi> {
        if let Some(giay) = self.con_lai(pv) {
            return Err(LoiApi::new(
                429,
                "Quá nhiều lần xác thực thất bại. Thử lại sau.",
                Some("rate_limit_error"),
                Some("rate_limit_exceeded"),
            )
            .voi_tieu_de("Retry-After", giay.to_string()));
        }
        Ok(())
    }

    pub(super) fn ip_kiem(
        &self,
        cfg: &CauHinhWeb,
        ip: DiaChiKhach,
        bam_khoa: &str,
        co_bearer: bool,
    ) -> Result<(), LoiApi> {
        if ip.vong_lap_truc_tiep || cfg.rl_loi == 0 || cfg.rl_khoa == 0 {
            return Ok(());
        }
        let now = Instant::now();
        if co_bearer
            && self
                .tin_cay
                .get(&(ip.ip, bam_khoa.to_owned()))
                .is_some_and(|&han| han > now)
        {
            return Ok(());
        }
        let Some(bg) = self.ip_rl.get(&ip.ip) else {
            return Ok(());
        };
        let con_lai_ip = bg
            .khoa_den
            .filter(|&den| den > now)
            .and_then(|den| den.checked_duration_since(now));
        let con_lai_cap = bg
            .khoa_cap
            .get(bam_khoa)
            .copied()
            .filter(|&den| den > now)
            .and_then(|den| den.checked_duration_since(now));
        let con_lai = match (con_lai_ip, con_lai_cap) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if let Some(d) = con_lai {
            return Err(LoiApi::new(
                429,
                "Quá nhiều lần xác thực thất bại. Thử lại sau.",
                Some("rate_limit_error"),
                Some("rate_limit_exceeded"),
            )
            .voi_tieu_de("Retry-After", d.as_secs().saturating_add(1).to_string()));
        }
        Ok(())
    }

    pub(super) fn ip_dung(
        &mut self,
        cfg: &CauHinhWeb,
        ip: DiaChiKhach,
        bam_khoa: &str,
        co_bearer: bool,
    ) {
        if ip.vong_lap_truc_tiep || !co_bearer || cfg.rl_loi == 0 || cfg.rl_khoa == 0 {
            return;
        }
        let now = Instant::now();
        let khoa = (ip.ip, bam_khoa.to_owned());
        if self.tin_cay.len() >= TOI_DA_TIN_CAY && !self.tin_cay.contains_key(&khoa) {
            self.tin_cay.retain(|_, han| *han > now);
            if self.tin_cay.len() >= TOI_DA_TIN_CAY
                && let Some(cu_nhat) = self
                    .tin_cay
                    .iter()
                    .min_by_key(|(_, han)| **han)
                    .map(|(k, _)| k.clone())
            {
                self.tin_cay.remove(&cu_nhat);
            }
        }
        if let Some(han) = now.checked_add(Duration::from_secs(TIN_CAY_GIAY)) {
            self.tin_cay.insert(khoa, han);
        }
    }

    pub(super) fn ip_sai(&mut self, cfg: &CauHinhWeb, ip: DiaChiKhach, bam_khoa: &str) {
        if ip.vong_lap_truc_tiep || cfg.rl_loi == 0 || cfg.rl_khoa == 0 {
            return;
        }
        let now = Instant::now();
        let cua_so = cua_so_rl(cfg);
        let khoa = khoa_rl(cfg);
        let nguong = nguong_rl(cfg) as usize;
        if nguong == 0 || khoa.is_zero() {
            return;
        }
        self.tin_cay.remove(&(ip.ip, bam_khoa.to_owned()));
        if self.ip_rl.len() >= TOI_DA_IP && !self.ip_rl.contains_key(&ip.ip) {
            let dang_khoa = |bg: &BanGhiIp| {
                bg.khoa_den.is_some_and(|d| d > now) || bg.khoa_cap.values().any(|&d| d > now)
            };
            self.ip_rl.retain(|_, bg| {
                dang_khoa(bg)
                    || bg
                        .loi
                        .values()
                        .any(|moc| moc.back().is_some_and(|&t| now.duration_since(t) < cua_so))
            });
            if self.ip_rl.len() >= TOI_DA_IP
                && let Some(cu_nhat) = self
                    .ip_rl
                    .iter()
                    .filter(|(_, bg)| !dang_khoa(bg))
                    .min_by_key(|(_, bg)| bg.cap_nhat)
                    .map(|(k, _)| *k)
                    .or_else(|| self.ip_rl.iter().min_by_key(|(_, bg)| bg.cap_nhat).map(|(k, _)| *k))
            {
                self.ip_rl.remove(&cu_nhat);
            }
        }
        let bg = self.ip_rl.entry(ip.ip).or_insert_with(|| BanGhiIp {
            loi: HashMap::new(),
            khoa_den: None,
            khoa_cap: HashMap::new(),
            cap_nhat: now,
        });
        for moc in bg.loi.values_mut() {
            while moc.front().is_some_and(|&t| now.duration_since(t) >= cua_so) {
                moc.pop_front();
            }
        }
        bg.loi.retain(|_, v| !v.is_empty());
        bg.khoa_cap.retain(|_, den| *den > now);
        if bg.khoa_den.is_some_and(|den| den > now) {
            return;
        }
        bg.khoa_den = None;
        let so_sai_cap = {
            let moc = bg.loi.entry(bam_khoa.to_owned()).or_default();
            moc.push_back(now);
            moc.len()
        };
        bg.cap_nhat = now;
        if so_sai_cap >= nguong && bg.khoa_cap.get(bam_khoa).is_none_or(|&den| den <= now) {
            if let Some(den) = now.checked_add(khoa) {
                bg.khoa_cap.insert(bam_khoa.to_owned(), den);
            }
            return;
        }
        if bg.loi.len() > TOI_DA_KHOA_SAI_RIENG_BIET {
            bg.khoa_den = now.checked_add(khoa);
        }
    }

    pub(super) fn ten_khoa(&self, ip: DiaChiKhach, ten: &str) -> bool {
        self.con_lai(&PhamVi::Cap(ip.ip, ten.to_owned())).is_some()
            || self.con_lai(&PhamVi::TaiKhoan(ten.to_owned())).is_some()
    }

    pub(super) fn ten_sai(&mut self, cfg: &CauHinhWeb, ip: DiaChiKhach, ten: &str) {
        let t = Duration::from_secs(u64::from(cfg.khoa_phut) * 60);
        self.ghi(PhamVi::Cap(ip.ip, ten.to_owned()), cfg.sai_toi_da, t, t);
        self.ghi(PhamVi::TaiKhoan(ten.to_owned()), cfg.sai_toan_cuc, t, t);
    }

    pub(super) fn ten_dung(&mut self, cfg: &CauHinhWeb, ip: DiaChiKhach, ten: &str) -> usize {
        let cua_so = Duration::from_secs(u64::from(cfg.khoa_phut) * 60);
        let now = Instant::now();
        let so_sai_cap = match self.ds.remove(&PhamVi::Cap(ip.ip, ten.to_owned())) {
            Some(mut m) if m.den.is_none_or(|d| d > now) => {
                while m.sai.front().is_some_and(|&t| now.duration_since(t) >= cua_so) {
                    m.sai.pop_front();
                }
                m.sai.len()
            }
            _ => 0,
        };
        let khoa_ten = PhamVi::TaiKhoan(ten.to_owned());
        let mut so_sai_ten = 0;
        let mut xoa_ten = false;
        if let Some(m) = self.ds.get_mut(&khoa_ten) {
            if m.den.is_some_and(|d| d <= now) {
                m.den = None;
                m.sai.clear();
            } else {
                while m.sai.front().is_some_and(|&t| now.duration_since(t) >= cua_so) {
                    m.sai.pop_front();
                }
            }
            so_sai_ten = m.sai.len();
            for _ in 0..so_sai_cap {
                m.sai.pop_front();
            }
            xoa_ten = m.sai.is_empty() && m.den.is_none_or(|d| d <= now);
        }
        if xoa_ten {
            self.ds.remove(&khoa_ten);
        }
        so_sai_cap.max(so_sai_ten)
    }

    pub(super) fn kiem_va_ghi_nhan_thiet_bi(
        &mut self,
        ten: &str,
        ip: DiaChiKhach,
        ua: &str,
    ) -> bool {
        let ip_str = ip.ip.map(|x| x.to_string()).unwrap_or_default();
        let ua_str = ua.trim();
        let dau = crate::kho_web::bam_sha256(format!("{ip_str}|{ua_str}").as_bytes());
        let khoa = format!("{}:{dau}", ten.to_ascii_lowercase());
        if let Some(muc) = self.thiet_bi.get_mut(&khoa) {
            self.thu_tu_thiet_bi = self.thu_tu_thiet_bi.saturating_add(1);
            *muc = self.thu_tu_thiet_bi;
            return false;
        }
        if self.thiet_bi.len() >= TOI_DA_THIET_BI
            && let Some(cu_nhat) = self
                .thiet_bi
                .iter()
                .min_by_key(|(_, thu_tu)| **thu_tu)
                .map(|(k, _)| k.clone())
        {
            self.thiet_bi.remove(&cu_nhat);
        }
        self.thu_tu_thiet_bi = self.thu_tu_thiet_bi.saturating_add(1);
        self.thiet_bi.insert(khoa, self.thu_tu_thiet_bi);
        true
    }

    pub(super) fn hai_buoc_kiem(&self, ip: DiaChiKhach, id: &str) -> Result<(), LoiApi> {
        self.loi_429(&PhamVi::CapHaiBuoc(ip.ip, id.to_owned()))?;
        self.loi_429(&PhamVi::HaiBuoc(id.to_owned()))
    }

    pub(super) fn hai_buoc_sai(&mut self, cfg: &CauHinhWeb, ip: DiaChiKhach, id: &str) {
        // Ngưỡng riêng theo cấu hình khoá đăng nhập (không tắt được bằng 0):
        // tắt chặn IP xác thực API không được tắt luôn giới hạn dò mã 2FA,
        // kể cả khi cấu hình đăng nhập đặt 0 cho số lần sai/thời gian khoá.
        let t = Duration::from_secs(u64::from(cfg.khoa_phut.max(5)) * 60);
        let sai_cap = if cfg.sai_toi_da == 0 { 5 } else { cfg.sai_toi_da };
        let sai_toan_cuc = if cfg.sai_toan_cuc == 0 { 10 } else { cfg.sai_toan_cuc };
        self.ghi(PhamVi::CapHaiBuoc(ip.ip, id.to_owned()), sai_cap, t, t);
        self.ghi(PhamVi::HaiBuoc(id.to_owned()), sai_toan_cuc, t, t);
    }

    pub(super) fn danh_sach(&self) -> Vec<Value> {
        let mut ra: Vec<Value> = self
            .ds
            .keys()
            .filter_map(|pv| {
                let (loai, ten, ip) = match pv {
                    PhamVi::TaiKhoan(ten) => ("tai_khoan", Some(ten), None),
                    PhamVi::Cap(ip, ten) => ("cap_ip_ten", Some(ten), *ip),
                    _ => return None,
                };
                let giay = self.con_lai(pv)?;
                Some(json!({
                    "loai": loai,
                    "ten": ten,
                    "ip": ip.map(|x| x.to_string()),
                    "con_lai_giay": giay,
                }))
            })
            .collect();
        let now = Instant::now();
        for (ip, bg) in &self.ip_rl {
            let ip_str = ip.map(|x| x.to_string());
            if let Some(d) = bg
                .khoa_den
                .filter(|&den| den > now)
                .and_then(|den| den.checked_duration_since(now))
            {
                ra.push(json!({
                    "loai": "ip",
                    "ten": Value::Null,
                    "ip": ip_str,
                    "con_lai_giay": d.as_secs().saturating_add(1),
                }));
            }
            for (bam, &den) in &bg.khoa_cap {
                if den > now {
                    let giay = den.duration_since(now).as_secs().saturating_add(1);
                    // Khoá theo cặp IP–khoá, không phải toàn IP: loại riêng kèm
                    // đầu băm khoá để nhận diện, không lộ khoá thô.
                    ra.push(json!({
                        "loai": "ip_cap_khoa",
                        "ten": Value::Null,
                        "ip": ip_str,
                        "dau_khoa": bam.chars().take(8).collect::<String>(),
                        "gia_tri": ma_cap_khoa(*ip, bam),
                        "con_lai_giay": giay,
                    }));
                }
            }
        }
        ra
    }

    pub(super) fn bo_chan(&mut self, loai: &str, gia_tri: &str) -> usize {
        if loai == "ip_cap_khoa" {
            let now = Instant::now();
            for (ip, bg) in &mut self.ip_rl {
                let bam = bg.khoa_cap.iter().find_map(|(bam, &den)| {
                    (den > now && ma_cap_khoa(*ip, bam) == gia_tri).then(|| bam.clone())
                });
                if let Some(bam) = bam {
                    bg.khoa_cap.remove(&bam);
                    bg.loi.remove(&bam);
                    return 1;
                }
            }
            return 0;
        }
        // Chỉ đếm mục đang bị khoá thật; bộ đếm chưa tới ngưỡng bị xoá nhưng không phải một chặn đang hiệu lực.
        let now = Instant::now();
        let mut da_bo = 0_usize;
        self.ds.retain(|pv, m| {
            let khop = match pv {
                PhamVi::TaiKhoan(ten) => {
                    loai == "tat_ca" || (loai == "tai_khoan" && ten.eq_ignore_ascii_case(gia_tri))
                }
                PhamVi::Cap(ip, ten) => {
                    loai == "tat_ca"
                        || (loai == "tai_khoan" && ten.eq_ignore_ascii_case(gia_tri))
                        || (loai == "ip" && trung_ip(*ip, gia_tri))
                }
                PhamVi::HaiBuoc(_) | PhamVi::CapHaiBuoc(_, _) => false,
            };
            if khop && m.den.is_some_and(|den| den > now) {
                da_bo += 1;
            }
            !khop
        });
        if loai == "tat_ca" || loai == "ip" {
            let now = Instant::now();
            self.ip_rl.retain(|ip, bg| {
                let khop = loai == "tat_ca" || trung_ip(*ip, gia_tri);
                if !khop {
                    return true;
                }
                if bg.khoa_den.is_some_and(|d| d > now)
                    || bg.khoa_cap.values().any(|&d| d > now)
                {
                    da_bo += 1;
                }
                false
            });
        }
        da_bo
    }
}

fn ma_cap_khoa(ip: Option<IpAddr>, bam: &str) -> String {
    let ip = ip.map(|x| x.to_string()).unwrap_or_default();
    crate::kho_web::bam_sha256(format!("{ip}|{bam}").as_bytes())
}

fn trung_ip(ip: Option<IpAddr>, gia_tri: &str) -> bool {
    gia_tri
        .parse::<IpAddr>()
        .is_ok_and(|mok| Some(mok.to_canonical()) == ip)
}

fn nguong_rl(cfg: &CauHinhWeb) -> u32 {
    if cfg.rl_loi == 0 {
        0
    } else {
        cfg.rl_loi.saturating_add(1)
    }
}

fn cua_so_rl(cfg: &CauHinhWeb) -> Duration {
    Duration::from_secs(u64::from(cfg.rl_cua_so))
}

fn khoa_rl(cfg: &CauHinhWeb) -> Duration {
    Duration::from_secs(u64::from(cfg.rl_khoa))
}

#[cfg(test)]
mod kiem_thu {
    use super::*;

    fn ip_ngoai() -> DiaChiKhach {
        DiaChiKhach {
            ip: Some(std::net::Ipv4Addr::new(203, 0, 113, 20).into()),
            vong_lap_truc_tiep: false,
        }
    }

    #[test]
    fn tat_chan_ip_khong_tat_gioi_han_ma_hai_buoc() {
        let cfg = CauHinhWeb::tu_tra_cuu(|ten| match ten {
            "WEB2API_RL_LOI_XAC_THUC" | "WEB2API_RL_KHOA_GIAY" => Some("0".to_owned()),
            _ => None,
        });
        let mut han = GioiHan::default();
        for _ in 0..cfg.sai_toi_da {
            han.hai_buoc_sai(&cfg, ip_ngoai(), "nd_mau");
        }
        assert!(han.hai_buoc_kiem(ip_ngoai(), "nd_mau").is_err());
    }

    #[test]
    fn danh_sach_phan_biet_khoa_cap_ip_khoa_voi_khoa_toan_ip() {
        let cfg = CauHinhWeb::tu_tra_cuu(|_| None);
        let mut han = GioiHan::default();
        for _ in 0..=cfg.rl_loi {
            han.ip_sai(&cfg, ip_ngoai(), "bamkhoa-mau-0000");
        }
        let ds = han.danh_sach();
        assert!(ds.iter().any(|m| m["loai"] == "ip_cap_khoa" && m["dau_khoa"] == "bamkhoa-"), "{ds:?}");
        assert!(!ds.iter().any(|m| m["loai"] == "ip"), "{ds:?}");
    }

    #[test]
    fn bo_chan_rieng_cap_ip_khoa_trung_dau_bam() {
        let cfg = CauHinhWeb::tu_tra_cuu(|_| None);
        let mut han = GioiHan::default();
        let ip = ip_ngoai();
        let a = "01234567aaaaaaaaaaaaaaaaaaaaaaaa";
        let b = "01234567bbbbbbbbbbbbbbbbbbbbbbbb";
        for bam in [a, b] {
            for _ in 0..=cfg.rl_loi {
                han.ip_sai(&cfg, ip, bam);
            }
            assert!(han.ip_kiem(&cfg, ip, bam, true).is_err());
        }
        let ds = han.danh_sach();
        assert_eq!(ds.len(), 2);
        assert_eq!(ds[0]["dau_khoa"], ds[1]["dau_khoa"]);
        assert_ne!(ds[0]["gia_tri"], ds[1]["gia_tri"]);
        let muc = &ds[0];
        let loai = muc["loai"].as_str().unwrap();
        let gia_tri = muc["gia_tri"].as_str().unwrap();
        assert_eq!(han.bo_chan(loai, gia_tri), 1);
        assert_eq!(han.bo_chan(loai, gia_tri), 0);
        assert_eq!(han.danh_sach().len(), 1);
        let a_mo = han.ip_kiem(&cfg, ip, a, true).is_ok();
        let b_mo = han.ip_kiem(&cfg, ip, b, true).is_ok();
        assert_ne!(a_mo, b_mo);
        let da_mo = if a_mo { a } else { b };
        han.ip_sai(&cfg, ip, da_mo);
        assert!(han.ip_kiem(&cfg, ip, da_mo, true).is_ok());
        assert_eq!(han.bo_chan("ip", muc["ip"].as_str().unwrap()), 1);
        assert!(han.ip_kiem(&cfg, ip, a, true).is_ok());
        assert!(han.ip_kiem(&cfg, ip, b, true).is_ok());
    }

    #[test]
    fn bo_chan_khong_dem_bo_dem_chua_khoa() {
        let cfg = CauHinhWeb::tu_tra_cuu(|_| None);
        let mut han = GioiHan::default();
        han.ten_sai(&cfg, ip_ngoai(), "nd_mau");
        assert_eq!(han.bo_chan("tai_khoan", "nd_mau"), 0);
        for _ in 0..cfg.sai_toi_da {
            han.ten_sai(&cfg, ip_ngoai(), "nd_mau");
        }
        // Chỉ cặp IP–tên tới ngưỡng riêng, bộ đếm toàn cục chưa khoá.
        assert_eq!(han.bo_chan("tai_khoan", "nd_mau"), 1);
    }
}
