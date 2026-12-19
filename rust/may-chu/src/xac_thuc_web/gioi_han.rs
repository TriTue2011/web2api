//! Hạn mức đăng nhập và xác thực lại. Dữ liệu chỉ nằm trong bộ nhớ có trần.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::mang::{CauHinhWeb, DiaChiKhach};
use crate::loi::LoiApi;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
enum PhamVi {
    DiaChi(Option<IpAddr>),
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

#[derive(Default)]
pub(super) struct GioiHan {
    ds: HashMap<PhamVi, BanGhi>,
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
            return Err(LoiApi::new(429, "Quá nhiều lần xác thực thất bại. Thử lại sau.",
                Some("rate_limit_error"), Some("rate_limit_exceeded"))
                .voi_tieu_de("Retry-After", giay.to_string()));
        }
        Ok(())
    }

    pub(super) fn ip_kiem(&self, ip: DiaChiKhach) -> Result<(), LoiApi> {
        if ip.vong_lap_truc_tiep {
            return Ok(());
        }
        self.loi_429(&PhamVi::DiaChi(ip.ip))
    }

    pub(super) fn ip_sai(&mut self, cfg: &CauHinhWeb, ip: DiaChiKhach) {
        if !ip.vong_lap_truc_tiep {
            self.ghi(PhamVi::DiaChi(ip.ip), nguong_rl(cfg), cua_so_rl(cfg), khoa_rl(cfg));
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

    pub(super) fn ten_dung(&mut self, ip: DiaChiKhach, ten: &str) {
        let cap = self.ds.remove(&PhamVi::Cap(ip.ip, ten.to_owned()));
        if let Some(ten) = self.ds.get_mut(&PhamVi::TaiKhoan(ten.to_owned())) {
            for _ in 0..cap.map_or(0, |m| m.sai.len()) {
                ten.sai.pop_front();
            }
        }
    }

    pub(super) fn hai_buoc_kiem(&self, ip: DiaChiKhach, id: &str) -> Result<(), LoiApi> {
        self.loi_429(&PhamVi::CapHaiBuoc(ip.ip, id.to_owned()))?;
        self.loi_429(&PhamVi::HaiBuoc(id.to_owned()))
    }

    pub(super) fn hai_buoc_sai(&mut self, cfg: &CauHinhWeb, ip: DiaChiKhach, id: &str) {
        self.ghi(PhamVi::CapHaiBuoc(ip.ip, id.to_owned()), nguong_rl(cfg), cua_so_rl(cfg), khoa_rl(cfg));
        self.ghi(PhamVi::HaiBuoc(id.to_owned()), nguong_rl(cfg), cua_so_rl(cfg), khoa_rl(cfg));
    }

    pub(super) fn danh_sach(&self) -> Vec<Value> {
        self.ds.keys().filter_map(|pv| {
            let (loai, ten, ip) = match pv {
                PhamVi::DiaChi(ip) => ("ip", None, *ip),
                PhamVi::TaiKhoan(ten) => ("tai_khoan", Some(ten), None),
                PhamVi::Cap(ip, ten) => ("cap_ip_ten", Some(ten), *ip),
                _ => return None,
            };
            let giay = self.con_lai(pv)?;
            Some(json!({"loai": loai, "ten": ten, "ip": ip.map(|x| x.to_string()), "con_lai_giay": giay}))
        }).collect()
    }

    pub(super) fn bo_chan(&mut self, loai: &str, gia_tri: &str) -> usize {
        let cu = self.ds.len();
        self.ds.retain(|pv, _| !match pv {
            PhamVi::TaiKhoan(ten) => loai == "tat_ca" || loai == "tai_khoan" && ten.eq_ignore_ascii_case(gia_tri),
            PhamVi::DiaChi(ip) => loai == "tat_ca" || loai == "ip" && trung_ip(*ip, gia_tri),
            PhamVi::Cap(ip, ten) => loai == "tat_ca" || loai == "tai_khoan" && ten.eq_ignore_ascii_case(gia_tri)
                || loai == "ip" && trung_ip(*ip, gia_tri),
            PhamVi::HaiBuoc(_) | PhamVi::CapHaiBuoc(_, _) => false,
        });
        cu - self.ds.len()
    }
}

fn trung_ip(ip: Option<IpAddr>, gia_tri: &str) -> bool {
    gia_tri.parse::<IpAddr>().is_ok_and(|mok| Some(mok.to_canonical()) == ip)
}

fn nguong_rl(cfg: &CauHinhWeb) -> u32 {
    if cfg.rl_loi == 0 { 0 } else { cfg.rl_loi.saturating_add(1) }
}

fn cua_so_rl(cfg: &CauHinhWeb) -> Duration {
    Duration::from_secs(u64::from(cfg.rl_cua_so))
}

fn khoa_rl(cfg: &CauHinhWeb) -> Duration {
    Duration::from_secs(u64::from(cfg.rl_khoa))
}
