//! Đường ra Internet: mạng chính, VPN và máy DNS của nhà.
//!
//! Đo trên RouterOS 7.20.5: giao diện WireGuard tắt thì tuyến của nó mất hiệu lực, máy tự về đường chính; giao diện bật mà không bắt
//! tay được thì mọi máy được đưa qua nó mất mạng. Nên VPN phải bắt tay xong mới đưa máy qua, không xong thì trả lại như cũ.

use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::time::Duration;

use serde_json::Value;
use tokio::time::{Instant, sleep};

use super::super::routeros::ghi::{LenhGhi, MangCon, NHAN_CANH_DNS, NHAN_DNS};
use super::super::routeros::{Hang, Lenh};
use super::dieu_khien::{Tay, dang_chay, ma, xong};
use super::{DuLieu, Ruot, WG_CON_NOI, chu, dung_sai, giay, sach};

const CHO_BAT_TAY: u64 = 15;

// Mỗi router và đường VPN có một sổ luật cần mở lại.
fn tep_luat(ruot: &Ruot, cong: &str) -> std::path::PathBuf {
    let khoa = crate::kho_web::bam_sha256(format!("{}\n{cong}", ruot.dia_chi).as_bytes());
    ruot.tep_so.with_file_name(format!("luat_vpn_{khoa}.json"))
}

/// Sổ luật NAT web2api tự bật khi mở VPN, để tắt VPN thì trả lại trạng thái tắt như trước.
fn tep_nat(ruot: &Ruot, cong: &str) -> std::path::PathBuf {
    let khoa = crate::kho_web::bam_sha256(format!("{}\n{cong}", ruot.dia_chi).as_bytes());
    ruot.tep_so.with_file_name(format!("nat_vpn_{khoa}.json"))
}

fn loi_tat_vpn(ten: &str, con_vpn_khac_dan: bool) -> String {
    if con_vpn_khac_dan {
        format!("Đã tắt VPN «{ten}». Vẫn còn VPN khác đang dẫn máy, nên máy trong nhà chưa hẳn ra bằng đường mạng chính.")
    } else {
        format!("Đã tắt VPN «{ten}». Máy trong nhà ra bằng đường mạng chính.")
    }
}

/// Chỉ tắt lại luật NAT web2api đã ghi sổ là tự bật và hiện đang chạy.
fn la_nat_da_mo(id: &str, dang_tat: bool, so: &HashSet<String>) -> bool {
    !dang_tat && so.contains(id)
}

/// Chỉ ghi vào danh sách khôi phục khi đã thật sự gửi lệnh đổi đường đó.
fn ghi_da_tat<'a>(da_tat: &mut Vec<&'a Vpn>, k: &'a Vpn, da_gui: bool) {
    if da_gui {
        da_tat.push(k);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum KhoiPhucDns {
    GiuCu,
    GiuMoi,
}

/// Bộ mới đã thêm đủ trước khi xoá bộ cũ; chỉ dọn bộ mới khi bộ cũ còn nguyên.
fn khoi_phuc_dns(so_cu_truoc: usize, so_cu_con: usize, so_moi: usize, so_cong: usize) -> KhoiPhucDns {
    if so_cu_truoc > 0 && so_cu_con == so_cu_truoc && so_moi >= 2 * (1 + so_cong) {
        KhoiPhucDns::GiuCu
    } else {
        KhoiPhucDns::GiuMoi
    }
}

fn doc_luat(tep: &std::path::Path) -> Result<HashSet<String>, String> {
    match std::fs::read(tep) {
        Ok(b) => serde_json::from_slice(&b).map_err(|_| "Sổ luật VPN không hợp lệ.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashSet::new()),
        Err(_) => Err("Không đọc được sổ luật VPN.".into()),
    }
}

fn ghi_luat(tep: &std::path::Path, luat: &HashSet<String>) -> Result<(), String> {
    let b = serde_json::to_vec(luat).map_err(|_| "Không lập được sổ luật VPN.")?;
    crate::kho::ghi_nguyen_tu_quyen(tep, &b, 0o600).map_err(|_| "Không ghi được sổ luật VPN.".into())
}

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
    async fn dan_may(&mut self, cong: &str, bat: bool, da_gui: &mut bool) -> Result<(usize, usize), String> {
        let (tuyen, dau) = (self.doc(Lenh::Tuyen).await?, self.doc(Lenh::DanhDau).await?);
        let bang = bang_cua(&tuyen, cong);
        let tep = tep_luat(self.ruot, cong);
        let mut luat = doc_luat(&tep)?;
        if !bat {
            // Router có thể đã tắt luật dù chưa trả lời. Giữ cả luật của lượt dở trước.
            let cu = luat.len();
            for m in luat_dan(&dau, &bang).filter(|m| !dung_sai(m, "disabled")) {
                ma(m)?;
                luat.insert(chu(m, ".id").into());
            }
            if luat.len() != cu {
                ghi_luat(&tep, &luat)?;
            }
        }
        let (mut so, mut giu) = (0, 0);
        for m in luat_dan(&dau, &bang) {
            let id = chu(m, ".id");
            if bat {
                if dung_sai(m, "disabled") {
                    if !luat.contains(id) {
                        giu += 1;
                        continue;
                    }
                    let ma_luat = ma(m)?;
                    // Đánh dấu trước khi gửi: router có thể đã làm rồi mới trả lỗi.
                    *da_gui = true;
                    self.ghi(LenhGhi::DanhDauDat(ma_luat, true)).await?;
                }
                so += 1;
            } else if !dung_sai(m, "disabled") {
                let ma_luat = ma(m)?;
                *da_gui = true;
                self.ghi(LenhGhi::DanhDauDat(ma_luat, false)).await?;
            }
        }
        if bat && !luat.is_empty() {
            let sau = self.doc(Lenh::DanhDau).await?;
            if luat_dan(&sau, &bang).any(|m| luat.contains(chu(m, ".id")) && dung_sai(m, "disabled")) {
                return Err("Router chưa bật lại đủ luật dẫn máy qua VPN.".into());
            }
            std::fs::remove_file(&tep).map_err(|_| "Không xoá được sổ luật VPN đã khôi phục.")?;
        }
        // Luật đi kèm (ép cỡ gói) chỉ có ích khi đường đang chạy; tắt đường thì để nguyên, vô hại.
        for m in dau.iter().filter(|m| bat && chu(m, "action") != "mark-routing" && chu(m, "out-interface") == cong && dung_sai(m, "disabled")) {
            let ma_luat = ma(m)?;
            *da_gui = true;
            self.ghi(LenhGhi::DanhDauDat(ma_luat, true)).await?;
        }
        Ok((so, giu))
    }

    async fn dat_giao_dien(&mut self, cong: &str, bat: bool, da_gui: &mut bool) -> Result<(), String> {
        for g in self.doc(Lenh::GiaoDienWg).await?.iter().filter(|g| chu(g, "name") == cong) {
            let ma_giao_dien = ma(g)?;
            *da_gui = true;
            self.ghi(LenhGhi::WgDat(ma_giao_dien, bat)).await?;
        }
        Ok(())
    }

    /// Thôi đưa máy qua trước, rồi mới tắt đường và trả lại luật NAT đã tự bật.
    async fn tat_vpn(&mut self, cong: &str, da_gui: &mut bool) -> Result<(), String> {
        self.dan_may(cong, false, da_gui).await?;
        self.dat_giao_dien(cong, false, da_gui).await?;
        let tep = tep_nat(self.ruot, cong);
        let so = doc_luat(&tep)?;
        if !so.is_empty() {
            for n in self.doc(Lenh::Nat).await?.iter().filter(|n| la_nat_da_mo(chu(n, ".id"), dung_sai(n, "disabled"), &so)) {
                let ma_nat = ma(n)?;
                *da_gui = true;
                self.ghi(LenhGhi::NatDat(ma_nat, false)).await?;
            }
            match std::fs::remove_file(&tep) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("Không xoá được sổ luật NAT của VPN.".into()),
            }
        }
        Ok(())
    }

    /// Bật đường và chờ bắt tay. Chưa máy nào đi qua ở bước này.
    async fn mo_vpn(&mut self, cong: &str) -> Result<bool, String> {
        // Luật có thể đang bật sẵn trong lúc giao diện tắt.
        self.dan_may(cong, false, &mut false).await?;
        // Ghi sổ trước khi bật luật NAT đang tắt, để tắt VPN còn trả lại được trạng thái cũ.
        let nat_tat: Vec<_> = self.doc(Lenh::Nat).await?.into_iter().filter(|n| chu(n, "out-interface") == cong && dung_sai(n, "disabled")).collect();
        if !nat_tat.is_empty() {
            let tep = tep_nat(self.ruot, cong);
            let mut so = doc_luat(&tep)?;
            for n in &nat_tat {
                ma(n)?;
                so.insert(chu(n, ".id").into());
            }
            ghi_luat(&tep, &so)?;
            for n in &nat_tat {
                self.ghi(LenhGhi::NatDat(ma(n)?, true)).await?;
            }
        }
        let dau = Instant::now();
        self.dat_giao_dien(cong, true, &mut false).await?;
        while dau.elapsed() < Duration::from_secs(CHO_BAT_TAY) {
            sleep(Duration::from_secs(1)).await;
            let peer = self.doc(Lenh::WireGuard).await?;
            // Bắt tay của lần bật trước không tính.
            if peer_ra(&peer, cong).filter(|p| !dung_sai(p, "disabled")).filter_map(|p| giay(chu(p, "last-handshake"))).any(|g| g <= dau.elapsed().as_secs() + 1) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn khoi_phuc_vpn(&mut self, v: &Vpn) -> Result<bool, String> {
        if !self.mo_vpn(&v.cong).await? {
            return Ok(false);
        }
        if v.dan {
            self.dan_may(&v.cong, true, &mut false).await?;
        }
        Ok(true)
    }

    pub(super) async fn dat_vpn(&mut self, cong: &str, bat: bool, song_song: bool) -> Result<Value, String> {
        let ds = self.doc_vpn().await?;
        let v = ds.iter().find(|v| v.cong == cong).ok_or("Router không còn đường VPN này.")?;
        if !bat {
            let con_khac = ds.iter().any(|k| k.cong != cong && k.bat && k.dan);
            self.tat_vpn(cong, &mut false).await?;
            return Ok(xong(&loi_tat_vpn(&v.ten, con_khac)));
        }
        if v.bat && v.dan && v.bat_tay.is_some_and(|s| s <= WG_CON_NOI) && doc_luat(&tep_luat(self.ruot, cong))?.is_empty() {
            return Ok(xong(&format!("VPN «{}» đang chạy rồi.", v.ten)));
        }
        let khac: Vec<&Vpn> = ds.iter().filter(|k| !song_song && k.bat && k.cong != cong).collect();
        let mut da_tat = Vec::new();
        let mut da_mo = false;
        let mo = async {
            for &k in &khac {
                // Chỉ khôi phục khi đã thật sự gửi lệnh đổi đường này; lỗi lúc đọc thì chưa đụng gì.
                let mut da_gui = false;
                let kq = self.tat_vpn(&k.cong, &mut da_gui).await;
                ghi_da_tat(&mut da_tat, k, da_gui);
                kq?;
            }
            da_mo = true;
            if !self.mo_vpn(cong).await? {
                return Err(format!("VPN «{}» không trả lời sau {CHO_BAT_TAY} giây nên chưa đưa máy nào đi qua.", v.ten));
            }
            let dem = self.dan_may(cong, true, &mut false).await?;
            if dem.0 == 0 && dem.1 > 0 {
                return Err(format!("VPN «{}» chưa đưa máy nào đi qua vì mọi luật dẫn máy đang tắt và web2api không nhớ luật nào cần bật. Hãy bật đúng luật cần dùng trên router một lần rồi thử lại.", v.ten));
            }
            Ok(dem)
        }.await;
        let (so, giu) = match mo {
            Ok(dem) => dem,
            Err(mut loi) => {
                if da_mo {
                    if v.bat {
                        da_tat.push(v);
                    } else if self.tat_vpn(cong, &mut false).await.is_err() && (self.noi_lai().await.is_err() || self.tat_vpn(cong, &mut false).await.is_err()) {
                        loi += " Chưa tắt được VPN vừa mở.";
                    }
                }
                for k in da_tat {
                    let mut lai = self.khoi_phuc_vpn(k).await;
                    if lai.is_err() && self.noi_lai().await.is_ok() {
                        lai = self.khoi_phuc_vpn(k).await;
                    }
                    if !matches!(lai, Ok(true)) {
                        let tat = self.tat_vpn(&k.cong, &mut false).await.is_ok();
                        loi += &format!(" Không khôi phục được VPN «{}»{}.", k.ten, if tat { " nên đã tắt" } else { ", chưa xác định được trạng thái" });
                    }
                }
                return Err(loi);
            }
        };
        let tat = if khac.is_empty() { String::new() } else { format!(" Đã tắt {}.", khac.iter().map(|k| format!("«{}»", k.ten)).collect::<Vec<_>>().join(", ")) };
        let luu_y = if (so, giu) == (0, 0) { " Router chưa có luật nào đưa máy đi qua đường này." } else { "" };
        Ok(xong(&format!("Đã bật VPN «{}», đã nối được tới máy chủ.{tat}{luu_y}", v.ten)))
    }

    async fn go_ep_dns(&mut self) -> Result<(), String> {
        // Còn luật thì phải còn bộ canh để tự tắt khi máy DNS chết.
        for h in self.doc(Lenh::Nat).await?.iter().filter(|h| chu(h, "comment") == NHAN_DNS) {
            self.ghi(LenhGhi::NatXoa(ma(h)?)).await?;
        }
        self.go_canh_dns(&HashSet::new()).await
    }

    async fn go_canh_dns(&mut self, giu: &HashSet<String>) -> Result<(), String> {
        for h in self.doc(Lenh::Canh).await?.iter().filter(|h| chu(h, "comment") == NHAN_CANH_DNS && !giu.contains(chu(h, ".id"))) {
            self.ghi(LenhGhi::CanhXoa(ma(h)?)).await?;
        }
        Ok(())
    }

    /// Router có gọi được máy DNS không. Hỏi bằng một bộ canh riêng rồi gỡ, chưa đụng gì tới ép DNS đang có.
    async fn goi_duoc_dns(&mut self, dns: Ipv4Addr) -> Result<bool, String> {
        let cu: HashSet<String> = self.doc(Lenh::Canh).await?.iter().map(|h| chu(h, ".id").into()).collect();
        let kq = self.hoi_dns(dns, &cu).await;
        // Mất kết nối thì nối lại để gỡ.
        if kq.is_err() {
            let _ = self.noi_lai().await;
        }
        self.go_canh_dns(&cu).await?;
        kq
    }

    async fn hoi_dns(&mut self, dns: Ipv4Addr, cu: &HashSet<String>) -> Result<bool, String> {
        self.ghi(LenhGhi::CanhDnsThu(dns)).await?;
        for _ in 0..15 {
            sleep(Duration::from_secs(1)).await;
            if self.doc(Lenh::Canh).await?.iter().any(|h| chu(h, "comment") == NHAN_CANH_DNS && !cu.contains(chu(h, ".id")) && chu(h, "status") == "up") {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Chỉ thêm luật NAT đang tắt, chưa thêm bộ canh: bộ canh cũ còn đó thì luật cũ vẫn được tự bật/tắt như trước.
    async fn them_ep_dns(&mut self, dns: Ipv4Addr, dai: MangCon, cong: &[String]) -> Result<(), String> {
        for tcp in [false, true] {
            self.ghi(LenhGhi::DnsVe { tcp, dns, mang: dai }).await?;
            for c in cong {
                self.ghi(LenhGhi::DnsChuyen { tcp, dns, cong: c.clone() }).await?;
            }
        }
        Ok(())
    }

    /// Xoá luật ép DNS không nằm trong `giu`.
    async fn xoa_luat_dns(&mut self, giu: &HashSet<String>) -> Result<(), String> {
        for h in self.doc(Lenh::Nat).await?.iter().filter(|h| chu(h, "comment") == NHAN_DNS && !giu.contains(chu(h, ".id"))) {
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
        if !self.goi_duoc_dns(dns).await? {
            return Err(format!("Router không gọi được máy DNS {dns} nên chưa bật; mạng trong nhà vẫn như trước."));
        }
        // Hoán đổi theo ảnh chụp: giữ bộ cũ tới khi luật mới thêm đủ, hỏng thì chỉ dọn phần mới dở dang.
        let cu: HashSet<String> = self.doc(Lenh::Nat).await?.iter().filter(|h| chu(h, "comment") == NHAN_DNS).map(|h| chu(h, ".id").into()).collect();
        if let Err(e) = self.them_ep_dns(dns, dai, &cong).await {
            let _ = self.noi_lai().await;
            return Err(match self.xoa_luat_dns(&cu).await {
                Ok(()) => format!("{e} Vẫn giữ nguyên cấu hình ép DNS cũ."),
                Err(e2) => format!("{e} Chưa dọn được luật mới dở dang: {e2}"),
            });
        }
        let moi: HashSet<String> = self.doc(Lenh::Nat).await?.iter().filter(|h| chu(h, "comment") == NHAN_DNS && !cu.contains(chu(h, ".id"))).map(|h| chu(h, ".id").into()).collect();
        if let Err(e) = self.xoa_luat_dns(&moi).await {
            // Mất kết nối giữa lúc xoá luật cũ: bộ cũ còn nguyên thì dọn bộ mới, đã mất một phần thì giữ bộ mới đã đủ.
            let _ = self.noi_lai().await;
            let cu_con = self.doc(Lenh::Nat).await.map(|nat| nat.iter().filter(|h| chu(h, "comment") == NHAN_DNS && cu.contains(chu(h, ".id"))).count()).unwrap_or(0);
            return Err(match khoi_phuc_dns(cu.len(), cu_con, moi.len(), cong.len()) {
                KhoiPhucDns::GiuCu => match self.xoa_luat_dns(&cu).await {
                    Ok(()) => format!("{e} Chưa đổi được cấu hình ép DNS; vẫn giữ nguyên bộ luật và bộ canh cũ."),
                    Err(e2) => format!("{e} Chưa dọn được luật mới dở dang: {e2}"),
                },
                // Giữ cả bộ mới lẫn phần luật cũ còn lại cùng bộ canh cũ: xoá nốt phần cũ ở đây là mất luật cũ mà bộ canh cũ đang giữ.
                KhoiPhucDns::GiuMoi => format!("{e} Chưa đổi được cấu hình ép DNS; đã giữ bộ luật mới đầy đủ và bộ canh cũ, bật lại để dọn phần luật cũ còn lại."),
            });
        }
        // Luật cũ đã đi, giờ mới gỡ bộ canh cũ rồi đặt bộ canh mới (luật mới đang tắt, router tự bật khi gọi được máy DNS).
        if let Err(e) = self.go_canh_dns(&HashSet::new()).await {
            return Err(format!("{e} Luật ép DNS mới đã đặt nhưng chưa gỡ được bộ canh cũ; bật lại để đặt lại."));
        }
        if let Err(e) = self.ghi(LenhGhi::CanhDnsThem(dns)).await {
            return Err(format!("{e} Luật ép DNS mới đã đặt nhưng chưa thêm được bộ canh; bật lại để đặt lại."));
        }
        let mut song = false;
        for _ in 0..15 {
            sleep(Duration::from_secs(1)).await;
            song = tinh_ep_dns(&self.doc(Lenh::Nat).await?) == EpDns::Bat;
            if song {
                break;
            }
        }
        if !song {
            return Ok(xong(&format!("Đã đặt xong nhưng máy DNS {dns} vừa ngừng trả lời; router tự bật khi máy DNS sống lại.")));
        }
        Ok(xong(&format!(
            "Đã bật. Máy nào tự đặt DNS riêng cũng được đưa về máy DNS của nhà ({dns}). Máy DNS chết thì router tự bỏ luật này, sống lại thì tự bật \
             lại. Máy dùng DNS mã hoá (DNS riêng tư, DNS trong trình duyệt) thì không đưa về được."
        )))
    }
}

#[cfg(test)]
mod thu {
    use super::*;

    #[test]
    fn tat_vpn_con_duong_khac_khong_khang_dinh_duong_chinh() {
        assert!(loi_tat_vpn("A", true).contains("Vẫn còn VPN khác"));
        assert!(loi_tat_vpn("A", false).contains("ra bằng đường mạng chính"));
    }

    #[test]
    fn chua_gui_lenh_tat_thi_khong_khoi_phuc() {
        let v = Vpn { cong: "a".into(), ten: "A".into(), bat: true, dan: true, bat_tay: None };
        let mut da_tat = Vec::new();
        ghi_da_tat(&mut da_tat, &v, false);
        assert!(da_tat.is_empty());
        ghi_da_tat(&mut da_tat, &v, true);
        assert_eq!(da_tat.len(), 1);
    }

    #[test]
    fn chi_tat_lai_nat_da_ghi_so() {
        let so: HashSet<String> = ["*1".to_string()].into_iter().collect();
        assert!(la_nat_da_mo("*1", false, &so));
        assert!(!la_nat_da_mo("*1", true, &so));
        assert!(!la_nat_da_mo("*2", false, &so));
    }

    #[test]
    fn xoa_luat_dns_cu_do_dang_thi_giu_bo_moi() {
        assert_eq!(khoi_phuc_dns(4, 4, 4, 1), KhoiPhucDns::GiuCu);
        assert_eq!(khoi_phuc_dns(4, 3, 4, 1), KhoiPhucDns::GiuMoi);
        assert_eq!(khoi_phuc_dns(0, 0, 4, 1), KhoiPhucDns::GiuMoi);
        assert_eq!(khoi_phuc_dns(4, 4, 3, 1), KhoiPhucDns::GiuMoi);
    }
}
