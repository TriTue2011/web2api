//! Đường ra Internet: mạng chính, VPN và máy DNS của nhà.
//!
//! Đo trên RouterOS 7.20.5: giao diện WireGuard tắt thì tuyến của nó mất hiệu lực, máy tự về đường chính; giao diện bật mà không bắt
//! tay được thì mọi máy được đưa qua nó mất mạng. Nên VPN phải bắt tay xong mới đưa máy qua, không xong thì trả lại như cũ.

use std::net::Ipv4Addr;
use std::time::Duration;

use serde_json::Value;
use tokio::time::{Instant, sleep};

use super::super::routeros::ghi::{LenhGhi, MangCon, NHAN_CANH_DNS, NHAN_DNS};
use super::super::routeros::{Hang, Lenh};
use super::dieu_khien::{Tay, dang_chay, ma, xong};
use super::{DuLieu, WG_CON_NOI, chu, dung_sai, giay, sach};

const CHO_BAT_TAY: u64 = 15;

/// Một đường VPN ra ngoài: giao diện WireGuard có nơi để gọi tới. Giao diện chỉ chờ máy khác gọi vào thì không tính.
pub(super) struct Vpn {
    pub cong: String,
    pub ten: String,
    pub bat: bool,
    /// Có luật đang đưa máy qua đường này.
    pub dan: bool,
    pub bat_tay: Option<u64>,
}

fn peer_ra<'a>(peer: &'a [Hang], cong: &'a str) -> impl Iterator<Item = &'a Hang> {
    peer.iter().filter(move |p| chu(p, "interface") == cong && !chu(p, "endpoint-address").is_empty())
}

/// Bảng định tuyến nào ra bằng giao diện này.
fn bang_cua<'a>(tuyen: &'a [Hang], cong: &str) -> Vec<&'a str> {
    let duoi = format!("%{cong}");
    tuyen.iter().filter(|t| chu(t, "gateway") == cong || chu(t, "gateway").ends_with(&duoi)).map(|t| chu(t, "routing-table")).filter(|b| !matches!(*b, "" | "main")).collect()
}

fn luat_dan<'a>(danh_dau: &'a [Hang], bang: &'a [&str]) -> impl Iterator<Item = &'a Hang> {
    danh_dau.iter().filter(move |m| chu(m, "action") == "mark-routing" && bang.contains(&chu(m, "new-routing-mark")) && !dung_sai(m, "dynamic"))
}

fn vpn(giao_dien: &[Hang], peer: &[Hang], tuyen: &[Hang], danh_dau: &[Hang]) -> Vec<Vpn> {
    let mot = |g: &Hang| {
        let cong = chu(g, "name").to_string();
        let ds: Vec<&Hang> = peer_ra(peer, &cong).collect();
        let dau = ds.first()?;
        let ten = Some(sach(chu(dau, "comment"), 40)).filter(|s| !s.is_empty()).unwrap_or_else(|| sach(&cong, 40));
        let bat_tay = ds.iter().filter(|p| !dung_sai(p, "disabled")).filter_map(|p| giay(chu(p, "last-handshake"))).min();
        let dan = dang_chay(&luat_dan(danh_dau, &bang_cua(tuyen, &cong)).cloned().collect::<Vec<_>>()).next().is_some();
        Some(Vpn { bat: !dung_sai(g, "disabled"), ten, dan, bat_tay, cong })
    };
    giao_dien.iter().filter_map(mot).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EpDns {
    Tat,
    Bat,
    /// Router đã tự tắt luật vì máy DNS không trả lời.
    TamBo,
}

impl DuLieu {
    pub(super) fn vpn(&self) -> Vec<Vpn> {
        vpn(self.hang(Lenh::GiaoDienWg), self.hang(Lenh::WireGuard), self.hang(Lenh::Tuyen), self.hang(Lenh::DanhDau))
    }

    /// Đường ra mặc định đang dùng: `Some(None)` là không còn đường nào, `None` là chưa đọc được.
    pub(super) fn duong_chinh(&self) -> Option<Option<String>> {
        let n = self.nguon.get(&Lenh::Tuyen).filter(|n| n.luc.is_some() && n.loi.is_none())?;
        // Có đường ra thì máy nào cũng dùng được, dù nó nằm ở dòng nào.
        Some(n.hang.iter().find(|t| matches!(chu(t, "routing-table"), "" | "main") && dung_sai(t, "active")).map(|t| sach(chu(t, "gateway"), 40)))
    }

    /// Ghi lại VPN nào có máy đang gửi đi mà không nhận về. Bắt tay cũ thôi chưa đủ: đường không ai dùng cũng để bắt tay cũ đi.
    pub(super) fn xet_vpn(&mut self) {
        let dem = |p: &Hang, k| chu(p, k).parse::<u64>().unwrap_or(0);
        let mut mau = std::collections::HashMap::new();
        let mut chet = std::collections::BTreeSet::new();
        for v in self.vpn().into_iter().filter(|v| v.bat && v.dan) {
            let (rx, tx) = peer_ra(self.hang(Lenh::WireGuard), &v.cong).fold((0, 0), |(r, t), p| (r + dem(p, "rx"), t + dem(p, "tx")));
            let cu = self.mau_vpn.get(&v.cong);
            if v.bat_tay.is_none_or(|s| s > WG_CON_NOI) && cu.is_some_and(|(r, t)| rx == *r && tx > *t) {
                chet.insert(v.cong.clone());
            }
            mau.insert(v.cong, (rx, tx));
        }
        (self.mau_vpn, self.vpn_chet) = (mau, chet);
    }

    pub(super) fn ep_dns(&self) -> EpDns {
        tinh_ep_dns(self.hang(Lenh::Nat))
    }
}

fn tinh_ep_dns(nat: &[Hang]) -> EpDns {
    let mut ds = nat.iter().filter(|h| chu(h, "comment") == NHAN_DNS).peekable();
    if ds.peek().is_none() {
        EpDns::Tat
    } else if ds.any(|h| !dung_sai(h, "disabled")) {
        EpDns::Bat
    } else {
        EpDns::TamBo
    }
}

/// Máy DNS của nhà và dải mạng chứa nó: máy đầu tiên mạng DHCP phát cho mọi người mà không phải chính router.
pub(super) fn may_dns(mang: &[Hang]) -> Option<(Ipv4Addr, MangCon)> {
    mang.iter().find_map(|h| {
        let m = MangCon::doc(chu(h, "address"))?;
        let ip = chu(h, "dns-server").split(',').next()?.trim().parse::<Ipv4Addr>().ok()?;
        (m.co(ip) && chu(h, "gateway") != ip.to_string()).then_some((ip, m))
    })
}

/// Cổng LAN của những mạng được phát máy DNS này. Mạng khác (WiFi khách tách riêng) có thể không tới được nó, ép vào là mất mạng.
fn cong_dung_dns(mang: &[Hang], dns: Ipv4Addr, may_chu: &[Hang], lease: &[Hang]) -> Vec<String> {
    let dns = dns.to_string();
    let dai: Vec<MangCon> = mang.iter().filter(|h| chu(h, "dns-server").split(',').any(|s| s.trim() == dns)).filter_map(|h| MangCon::doc(chu(h, "address"))).collect();
    let dung = |s: &Hang| {
        lease.iter().filter(|l| chu(l, "server") == chu(s, "name")).filter_map(|l| chu(l, "address").parse().ok()).any(|ip| dai.iter().any(|d| d.co(ip)))
    };
    let mut ra: Vec<String> = dang_chay(may_chu).filter(|s| dung(s)).map(|s| chu(s, "interface").to_string()).filter(|c| !c.is_empty()).collect();
    ra.dedup();
    ra
}

impl Tay<'_> {
    async fn doc_vpn(&mut self) -> Result<Vec<Vpn>, String> {
        let (g, p, t, d) = (self.doc(Lenh::GiaoDienWg).await?, self.doc(Lenh::WireGuard).await?, self.doc(Lenh::Tuyen).await?, self.doc(Lenh::DanhDau).await?);
        Ok(vpn(&g, &p, &t, &d))
    }

    /// Đưa máy qua đường này, hoặc thôi.
    async fn dan_may(&mut self, cong: &str, bat: bool) -> Result<usize, String> {
        let (tuyen, dau) = (self.doc(Lenh::Tuyen).await?, self.doc(Lenh::DanhDau).await?);
        let bang = bang_cua(&tuyen, cong);
        let mut so = 0;
        for m in luat_dan(&dau, &bang) {
            self.ghi(LenhGhi::DanhDauDat(ma(m)?, bat)).await?;
            so += 1;
        }
        // Luật đi kèm (ép cỡ gói) chỉ có ích khi đường đang chạy; tắt đường thì để nguyên, vô hại.
        for m in dau.iter().filter(|m| bat && chu(m, "out-interface") == cong && dung_sai(m, "disabled")) {
            self.ghi(LenhGhi::DanhDauDat(ma(m)?, true)).await?;
        }
        Ok(so)
    }

    async fn dat_giao_dien(&mut self, cong: &str, bat: bool) -> Result<(), String> {
        for g in self.doc(Lenh::GiaoDienWg).await?.iter().filter(|g| chu(g, "name") == cong) {
            self.ghi(LenhGhi::WgDat(ma(g)?, bat)).await?;
        }
        Ok(())
    }

    /// Thôi đưa máy qua trước, rồi mới tắt đường.
    async fn tat_vpn(&mut self, cong: &str) -> Result<(), String> {
        self.dan_may(cong, false).await?;
        self.dat_giao_dien(cong, false).await
    }

    /// Bật đường và chờ bắt tay. Chưa máy nào đi qua ở bước này.
    async fn mo_vpn(&mut self, cong: &str) -> Result<bool, String> {
        // Luật có thể đang bật sẵn trong lúc giao diện tắt.
        self.dan_may(cong, false).await?;
        for p in peer_ra(&self.doc(Lenh::WireGuard).await?, cong).filter(|p| dung_sai(p, "disabled")) {
            self.ghi(LenhGhi::PeerDat(ma(p)?, true)).await?;
        }
        for n in self.doc(Lenh::Nat).await?.iter().filter(|n| chu(n, "out-interface") == cong && dung_sai(n, "disabled")) {
            self.ghi(LenhGhi::NatDat(ma(n)?, true)).await?;
        }
        let dau = Instant::now();
        self.dat_giao_dien(cong, true).await?;
        while dau.elapsed() < Duration::from_secs(CHO_BAT_TAY) {
            sleep(Duration::from_secs(1)).await;
            let peer = self.doc(Lenh::WireGuard).await?;
            // Bắt tay của lần bật trước không tính.
            if peer_ra(&peer, cong).filter_map(|p| giay(chu(p, "last-handshake"))).any(|g| g <= dau.elapsed().as_secs() + 1) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) async fn dat_vpn(&mut self, cong: &str, bat: bool, song_song: bool) -> Result<Value, String> {
        let ds = self.doc_vpn().await?;
        let v = ds.iter().find(|v| v.cong == cong).ok_or("Router không còn đường VPN này.")?;
        if !bat {
            self.tat_vpn(cong).await?;
            return Ok(xong(&format!("Đã tắt VPN «{}». Máy trong nhà ra bằng đường mạng chính.", v.ten)));
        }
        if v.bat && v.dan && v.bat_tay.is_some_and(|s| s <= WG_CON_NOI) {
            return Ok(xong(&format!("VPN «{}» đang chạy rồi.", v.ten)));
        }
        let khac: Vec<&Vpn> = ds.iter().filter(|k| !song_song && k.bat && k.cong != cong).collect();
        for k in &khac {
            self.tat_vpn(&k.cong).await?;
        }
        if !self.mo_vpn(cong).await? {
            self.tat_vpn(cong).await?;
            let mut hong = String::new();
            for k in &khac {
                if !self.mo_vpn(&k.cong).await? {
                    self.tat_vpn(&k.cong).await?;
                    hong = format!(" «{}» đang chạy trước đó cũng không nối lại được nên đã tắt, máy trong nhà ra bằng đường mạng chính.", k.ten);
                } else if k.dan {
                    self.dan_may(&k.cong, true).await?;
                }
            }
            return Err(format!("VPN «{}» không trả lời sau {CHO_BAT_TAY} giây nên chưa đưa máy nào đi qua.{hong}", v.ten));
        }
        let so = self.dan_may(cong, true).await?;
        let tat = if khac.is_empty() { String::new() } else { format!(" Đã tắt {}.", khac.iter().map(|k| format!("«{}»", k.ten)).collect::<Vec<_>>().join(", ")) };
        let luu_y = if so == 0 { " Router chưa có luật nào đưa máy đi qua đường này." } else { "" };
        Ok(xong(&format!("Đã bật VPN «{}», đã nối được tới máy chủ.{tat}{luu_y}", v.ten)))
    }

    async fn go_ep_dns(&mut self) -> Result<(), String> {
        for h in self.doc(Lenh::Canh).await?.iter().filter(|h| chu(h, "comment") == NHAN_CANH_DNS) {
            self.ghi(LenhGhi::CanhXoa(ma(h)?)).await?;
        }
        for h in self.doc(Lenh::Nat).await?.iter().filter(|h| chu(h, "comment") == NHAN_DNS) {
            self.ghi(LenhGhi::NatXoa(ma(h)?)).await?;
        }
        Ok(())
    }

    pub(super) async fn dat_ep_dns(&mut self, bat: bool) -> Result<Value, String> {
        if !bat {
            self.go_ep_dns().await?;
            return Ok(xong("Đã tắt. Máy tự đặt DNS riêng lại hỏi thẳng ra ngoài."));
        }
        let mang = self.doc(Lenh::MangDhcp).await?;
        let (dns, dai) = may_dns(&mang).ok_or("Router đang tự làm máy DNS, hoặc máy DNS không nằm trong mạng nhà, nên không có gì để đưa về.")?;
        let cong = cong_dung_dns(&mang, dns, &self.doc(Lenh::MayChuDhcp).await?, &self.doc(Lenh::Lease).await?);
        if cong.is_empty() {
            return Err(format!("Chưa máy nào nhận địa chỉ ở mạng dùng máy DNS {dns} nên chưa biết áp cho cổng nào."));
        }
        self.go_ep_dns().await?;
        for tcp in [false, true] {
            self.ghi(LenhGhi::DnsVe { tcp, dns, mang: dai }).await?;
            for c in &cong {
                self.ghi(LenhGhi::DnsChuyen { tcp, dns, cong: c.clone() }).await?;
            }
        }
        // Luật đang tắt; chính router bật nó khi gọi được máy DNS, nên không có lúc nào luật bật mà máy DNS chết.
        self.ghi(LenhGhi::CanhDnsThem(dns)).await?;
        let mut song = false;
        for _ in 0..15 {
            sleep(Duration::from_secs(1)).await;
            song = tinh_ep_dns(&self.doc(Lenh::Nat).await?) == EpDns::Bat;
            if song {
                break;
            }
        }
        if !song {
            self.go_ep_dns().await?;
            return Err(format!("Router không gọi được máy DNS {dns} nên chưa bật; mạng trong nhà vẫn như trước."));
        }
        Ok(xong(&format!(
            "Đã bật. Máy nào tự đặt DNS riêng cũng được đưa về máy DNS của nhà ({dns}). Máy DNS chết thì router tự bỏ luật này, sống lại thì tự bật \
             lại. Máy dùng DNS mã hoá (DNS riêng tư, DNS trong trình duyệt) thì không đưa về được."
        )))
    }
}
