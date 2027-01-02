//! Điều khiển router: máy lạ chờ duyệt, chặn, giới hạn tốc độ, đặt tên, xoá máy. Chỉ có khi quản trị nhập tài khoản điều khiển riêng.
//!
//! Nguyên tắc: không việc nào ở đây được làm một máy ĐÃ được phép rớt mạng, kể cả khi web2api chết giữa chừng.
//! - Máy lạ vẫn được cấp địa chỉ và giữ WiFi, chỉ chưa ra Internet; duyệt xong là có mạng ngay, không phải tắt bật WiFi.
//! - Mọi thứ gắn với MAC qua bảng cấp địa chỉ của router. Thứ duy nhất ghi theo IP là chặn có hạn, và chỉ khi địa chỉ đó đã giữ riêng cho
//!   đúng máy; router tự gỡ khi hết hạn.
//! - Bật chờ duyệt thì duyệt sẵn mọi máy đang có TRƯỚC: lease không có danh sách riêng sẽ nhận danh sách chờ của máy chủ DHCP, kể cả lease
//!   tĩnh (đã đo trên RouterOS 7.20.5), nên làm ngược thứ tự là cả nhà mất mạng.
//! - Router tự tắt luật chờ duyệt nếu không gọi được web2api quá 90 giây.
//!
//! Trạng thái nằm trên router, không có bản sao ở đây để lệch.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::thoi_gian::unix_now_secs;

use super::super::routeros::ghi::{CHAN, CHO, LenhGhi, Luat, MaDong, NHAN_CANH, NHAN_XOA, QUEN};
use super::super::routeros::{Hang, Lenh, LoiRos};
use super::nhom::{self, CaiDat, Nhom};
use super::{DuLieu, PhienRouter, Ruot, chu, dung_sai, giay, mac_chuan, ten_lease};

const HET_GIO: Duration = Duration::from_secs(90);
const TRAN_KET_NOI: usize = 500;

pub(super) struct TaiKhoan {
    pub ten: String,
    pub mat_khau: String,
    /// Địa chỉ web2api nhìn từ router, để router tự mở cổng khi web2api chết.
    pub may_chu: Option<(Ipv4Addr, u16)>,
}

pub(super) enum Viec {
    BatChoDuyet,
    TatChoDuyet,
    SuaArp,
    ChoPhep(String, Option<&'static Nhom>),
    XepNhom(String, &'static Nhom),
    /// Áp tốc độ đang đặt của nhóm cho mọi máy trong nhóm.
    TocDoNhom(&'static Nhom),
    /// (máy hết giờ dùng nhờ, máy lâu không dùng)
    Don(Vec<String>, Vec<String>),
    /// Tên giao diện, bật hay tắt.
    Vpn(String, bool),
    EpDns(bool),
    Chan(String, u32),
    /// MAC, tải xuống, tải lên (kbit/s; 0 là không giới hạn).
    TocDo(String, u32, u32),
    DatTen(String, String),
    Xoa(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cong {
    Tat,
    Bat,
    /// Đã bật nhưng luật đang tắt: router từng không gọi được web2api nên tự mở.
    TamMo,
}

pub(super) fn danh_sach_rieng(h: &Hang) -> Vec<String> {
    chu(h, "address-lists").split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// Danh sách riêng của máy sau khi bỏ mọi thứ web2api từng đặt, thêm `moi`. Danh sách của người khác đặt thì giữ.
fn dat_lai(h: &Hang, moi: impl IntoIterator<Item = String>) -> Vec<String> {
    danh_sach_rieng(h).into_iter().filter(|t| ![CHO, QUEN, CHAN].contains(&t.as_str()) && !nhom::thuoc_nhom(t)).chain(moi).collect()
}

fn thay(h: &Hang, bo: &[&str], them: &str) -> Vec<String> {
    let mut ds: Vec<String> = danh_sach_rieng(h).into_iter().filter(|t| !bo.contains(&t.as_str()) && t != them).collect();
    ds.push(them.into());
    ds
}

fn co(h: &Hang, ten: &str) -> bool {
    danh_sach_rieng(h).iter().any(|t| t == ten)
}

pub(super) fn dang_chay(ds: &[Hang]) -> impl Iterator<Item = &Hang> {
    ds.iter().filter(|h| !dung_sai(h, "disabled"))
}

/// Câu thêm khi xếp nhóm: chặn có hạn nằm ở mục theo IP, không nằm trên lease, vẫn phải nói rõ.
fn them_xep_nhom(chan: bool, cho: bool, chan_co_han: bool) -> &'static str {
    match (chan, cho, chan_co_han) {
        (true, _, _) => ", vẫn đang bị chặn",
        (false, true, true) => ", vẫn đang chờ duyệt và bị chặn có hạn",
        (false, true, false) => ", vẫn đang chờ duyệt",
        (false, false, true) => ", vẫn đang bị chặn có hạn",
        (false, false, false) => "",
    }
}

fn tinh_cong(may_chu: &[Hang], luat: &[Hang]) -> Cong {
    if !dang_chay(may_chu).any(|s| co(s, CHO)) {
        Cong::Tat
    } else if dang_chay(luat).any(|l| chu(l, "comment") == Luat::ChoDuyet.nhan()) {
        Cong::Bat
    } else {
        Cong::TamMo
    }
}

impl DuLieu {
    pub(super) fn cong(&self) -> Cong {
        tinh_cong(self.hang(Lenh::MayChuDhcp), self.hang(Lenh::Luat))
    }

    /// Máy này đang được router cho đi đâu, và còn bao nhiêu giây nếu chặn có hạn.
    pub(super) fn quyen_ra_mang(&self, lease: &Hang) -> (&'static str, Option<u64>) {
        let ip = chu(lease, "address");
        let han = self.danh_sach.get(CHAN).into_iter().flatten().find(|m| chu(m, "address") == ip && !chu(m, "timeout").is_empty());
        let cho = dang_chay(self.hang(Lenh::Luat)).any(|l| chu(l, "comment") == Luat::ChoDuyet.nhan())
            && (co(lease, CHO) || danh_sach_rieng(lease).is_empty()
                && dang_chay(self.hang(Lenh::MayChuDhcp)).any(|s| chu(s, "name") == chu(lease, "server") && co(s, CHO)));
        if dung_sai(lease, "block-access") {
            ("tu_choi_dia_chi", None)
        } else if co(lease, CHAN) {
            ("chan", None)
        } else if let Some(m) = han.filter(|m| chu(m, "comment") != NHAN_XOA) {
            ("chan", giay(chu(m, "timeout")))
        } else if cho || han.is_some() {
            ("cho_duyet", None)
        } else {
            ("duoc_phep", None)
        }
    }
}

fn cau_loi(e: LoiRos) -> String {
    match e {
        LoiRos::TuChoi(m) => format!("Router từ chối: {m}. Tài khoản điều khiển cần quyền read, write và api."),
        LoiRos::QuaLon => "Router trả dữ liệu lớn hơn mức cho phép.".into(),
        LoiRos::Dut | LoiRos::QuaCu => "Mất kết nối với router giữa chừng; mở lại trang để xem kết quả.".into(),
    }
}

/// Một phiên đăng nhập bằng tài khoản điều khiển.
pub(super) struct Tay<'a> {
    p: PhienRouter,
    tk: &'a TaiKhoan,
    cd: CaiDat,
    pub(super) ruot: &'a Arc<Ruot>,
}

impl Tay<'_> {
    pub(super) async fn doc(&mut self, l: Lenh) -> Result<Vec<Hang>, String> {
        self.p.doc(l).await.map_err(cau_loi)
    }

    pub(super) async fn ghi(&mut self, l: LenhGhi) -> Result<(), String> {
        self.p.ghi(&l).await.map_err(cau_loi)
    }

    pub(super) async fn noi_lai(&mut self) -> Result<(), String> {
        let (p, _) = self.ruot.mo_voi(false, &self.tk.ten, &self.tk.mat_khau).await?;
        self.p = p;
        Ok(())
    }

    async fn cong(&mut self) -> Result<Cong, String> {
        Ok(tinh_cong(&self.doc(Lenh::MayChuDhcp).await?, &self.doc(Lenh::Luat).await?))
    }

    async fn lease(&mut self, mac: &str) -> Result<Hang, String> {
        let ds = self.doc(Lenh::Lease).await?;
        ds.into_iter().find(|h| mac_chuan(chu(h, "mac-address")).as_deref() == Some(mac)).ok_or_else(|| {
            "Router chưa cấp địa chỉ cho máy này (máy tự đặt địa chỉ, hoặc đã rời mạng) nên không điều khiển được.".to_string()
        })
    }

    /// Có luật này và đang chạy. Đặt trên cùng để không bị luật cho qua nào đứng trước.
    async fn co_luat(&mut self, luat: Luat) -> Result<(), String> {
        let ds = self.doc(Lenh::Luat).await?;
        let dau = ds.iter().find(|h| !dung_sai(h, "dynamic"));
        match ds.iter().find(|h| chu(h, "comment") == luat.nhan()) {
            Some(h) if !dung_sai(h, "disabled") => Ok(()),
            Some(h) if dau.is_some_and(|d| std::ptr::eq(d, h)) => self.ghi(LenhGhi::LuatBat(ma(h)?)).await,
            Some(h) => {
                let cu = ma(h)?;
                // Đặt luật mới đúng chỗ trước khi bỏ luật đang tắt.
                self.ghi(LenhGhi::LuatThem(luat, dau.map(ma).transpose()?)).await?;
                self.ghi(LenhGhi::LuatXoa(cu)).await
            }
            None => self.ghi(LenhGhi::LuatThem(luat, dau.map(ma).transpose()?)).await,
        }
    }

    /// Giữ địa chỉ đang dùng cho riêng máy này. Máy đang chờ duyệt thì ghi rõ là đang chờ, để lần bật cổng sau không duyệt nhầm.
    async fn giu_dia_chi(&mut self, h: &Hang) -> Result<MaDong, String> {
        let m = ma(h)?;
        if dung_sai(h, "dynamic") {
            self.ghi(LenhGhi::LeaseTinh(m.clone())).await?;
            if danh_sach_rieng(h).is_empty() && self.cong().await? != Cong::Tat {
                self.ghi(LenhGhi::LeaseDanhSach(m.clone(), vec![CHO.into()])).await?;
            }
        }
        Ok(m)
    }

    /// Gỡ các mục chặn có hạn của một địa chỉ.
    async fn go_muc(&mut self, ip: &str) -> Result<(), String> {
        let muc = self.p.doc_theo(Lenh::DanhSach, CHAN).await.map_err(cau_loi)?;
        for m in muc.iter().filter(|m| chu(m, "address") == ip && !chu(m, "timeout").is_empty()) {
            self.ghi(LenhGhi::MucXoa(ma(m)?)).await?;
        }
        Ok(())
    }

    /// Luật chỉ xét gói mới; kết nối đang mở phải cắt riêng.
    async fn cat_ket_noi(&mut self, ip: Ipv4Addr) -> Result<(), String> {
        let ds = self.p.doc_theo(Lenh::KetNoi, &ip.to_string()).await.map_err(cau_loi)?;
        for h in ds.iter().take(TRAN_KET_NOI) {
            match self.p.ghi(&LenhGhi::KetNoiXoa(ma(h)?)).await {
                // Kết nối tự đóng trong lúc đang cắt.
                Ok(()) | Err(LoiRos::TuChoi(_)) => {}
                Err(e) => return Err(cau_loi(e)),
            }
        }
        Ok(())
    }

    /// Chặn nhầm một trong các máy này là cả nhà mất mạng hoặc mất luôn đường sửa.
    async fn khong_phai_may_chu(&mut self, ip: Ipv4Addr) -> Result<(), String> {
        let mang = self.doc(Lenh::MangDhcp).await?;
        let cung: Vec<IpAddr> = mang.iter().flat_map(|h| [chu(h, "gateway"), chu(h, "dns-server")]).flat_map(|s| s.split(',')).filter_map(|s| s.trim().parse().ok()).collect();
        if cung.contains(&ip.into()) {
            return Err("Cả nhà đang dùng máy này làm máy chủ DNS hoặc cổng ra mạng, chặn là cả nhà mất mạng.".into());
        }
        let ds = match self.p.doc(Lenh::DangNhap).await {
            Ok(ds) => ds,
            Err(LoiRos::TuChoi(_)) => Vec::new(),
            Err(e) => return Err(cau_loi(e)),
        };
        let minh = ds.iter().filter(|h| chu(h, "name") == self.tk.ten).any(|h| chu(h, "address").parse() == Ok(ip));
        if minh || self.tk.may_chu.is_some_and(|(m, _)| m == ip) {
            return Err("Đây là máy đang chạy web2api, chặn là mất đường điều khiển router.".into());
        }
        Ok(())
    }

    async fn dat_canh(&mut self) -> Result<Option<&'static str>, String> {
        let Some((ip, cong)) = self.tk.may_chu else {
            return Ok(Some("Chưa khai địa chỉ web2api nên router không tự mở được nếu web2api chết: máy mới sẽ phải chờ tới khi web2api chạy lại."));
        };
        let cu = self.doc(Lenh::Canh).await?;
        for h in cu.iter().filter(|h| chu(h, "comment") == NHAN_CANH) {
            // Mục cũ đúng địa chỉ nhưng đang «down» thì chưa xác nhận gọi được: gỡ và đặt lại để kiểm như mục mới.
            if chu(h, "host") == ip.to_string() && chu(h, "port") == cong.to_string() && chu(h, "status") != "down" {
                return Ok(None);
            }
            self.ghi(LenhGhi::CanhXoa(ma(h)?)).await?;
        }
        self.ghi(LenhGhi::CanhThem { ip, cong }).await?;
        for _ in 0..12 {
            sleep(Duration::from_secs(1)).await;
            let ds = self.doc(Lenh::Canh).await?;
            let Some(h) = ds.iter().find(|h| chu(h, "comment") == NHAN_CANH) else { break };
            match chu(h, "status") {
                "up" => return Ok(None),
                "down" => {
                    self.ghi(LenhGhi::CanhXoa(ma(h)?)).await?;
                    return Err(format!("Router không gọi được web2api ở {ip}:{cong}. Sửa «Địa chỉ web2api» rồi bật lại; chưa đổi gì trên router."));
                }
                _ => {}
            }
        }
        Ok(Some("Router vừa khởi động nên chưa kiểm được đường tới web2api; vài phút nữa router tự kiểm."))
    }

    async fn bat_cho_duyet(&mut self) -> Result<Value, String> {
        let may_chu: Vec<Hang> = dang_chay(&self.doc(Lenh::MayChuDhcp).await?).cloned().collect();
        if may_chu.is_empty() {
            return Err("Router này không cấp địa chỉ (DHCP) nên không biết máy nào mới vào.".into());
        }
        let cong = tinh_cong(&may_chu, &self.doc(Lenh::Luat).await?);
        let thieu: Vec<&Hang> = may_chu.iter().filter(|s| !co(s, CHO)).collect();
        if thieu.is_empty() {
            if cong == Cong::Bat {
                return Ok(xong("Đang bật rồi."));
            }
            self.co_luat(Luat::ChoDuyet).await?;
            return Ok(xong("Đã bật lại. Máy lạ vào trong lúc tạm mở vẫn phải chờ duyệt."));
        }
        let luu_y = self.dat_canh().await?;

        let mut da_duyet = 0;
        // Máy mới vào đúng lúc đang duyệt thì lượt sau duyệt nốt.
        for luot in 0.. {
            // Không duyệt nhầm máy mới ở máy chủ đã bật chờ từ lượt trước.
            let con: Vec<Hang> = self.doc(Lenh::Lease).await?.into_iter().filter(|h| {
                danh_sach_rieng(h).is_empty() && (cong == Cong::Tat || thieu.iter().any(|s| chu(s, "name") == chu(h, "server")))
            }).collect();
            if con.is_empty() {
                break;
            }
            if luot == 3 {
                return Err("Chưa duyệt sẵn được hết máy đang có nên chưa bật: bật lúc này là có máy mất mạng.".into());
            }
            for h in &con {
                let m = ma(h)?;
                if dung_sai(h, "dynamic") {
                    self.ghi(LenhGhi::LeaseTinh(m.clone())).await?;
                }
                self.ghi(LenhGhi::LeaseDanhSach(m, vec![QUEN.into()])).await?;
                da_duyet += 1;
            }
        }
        self.co_luat(Luat::ChoDuyet).await?;
        // Bước cuối cùng: từ đây máy mới mới bị xếp vào hàng chờ.
        for s in thieu {
            self.ghi(LenhGhi::MayChuDanhSach(ma(s)?, thay(s, &[], CHO))).await?;
        }
        let sau = self.doc(Lenh::MayChuDhcp).await?;
        if tinh_cong(&sau, &self.doc(Lenh::Luat).await?) != Cong::Bat || dang_chay(&sau).any(|s| !co(s, CHO)) {
            return Err("Router nhận lệnh nhưng chưa ở trạng thái chờ duyệt; mở lại trang để kiểm.".into());
        }
        let them = if da_duyet > 0 { format!(", trong đó {da_duyet} máy vừa được duyệt sẵn") } else { String::new() };
        let mut cau = format!("Đã bật. Mọi máy đang có vẫn vào Internet như trước{them}; từ giờ máy mới có WiFi nhưng chờ bạn duyệt mới ra Internet.");
        let ipv6 = self.p.doc(Lenh::Ipv6).await.unwrap_or_default();
        if dang_chay(&ipv6).any(|h| co_ipv6_ra_mang(chu(h, "address"))) {
            cau += " Lưu ý: router có IPv6, máy chờ duyệt vẫn ra được bằng IPv6.";
        }
        if let Some(l) = luu_y {
            cau = format!("{cau} {l}");
        }
        Ok(xong(&cau))
    }

    async fn tat_cho_duyet(&mut self) -> Result<Value, String> {
        for s in self.doc(Lenh::MayChuDhcp).await?.iter().filter(|s| co(s, CHO)) {
            let con = danh_sach_rieng(s).into_iter().filter(|t| t != CHO).collect();
            self.ghi(LenhGhi::MayChuDanhSach(ma(s)?, con)).await?;
        }
        for h in self.doc(Lenh::Luat).await?.iter().filter(|h| chu(h, "comment") == Luat::ChoDuyet.nhan()) {
            self.ghi(LenhGhi::LuatXoa(ma(h)?)).await?;
        }
        for h in self.doc(Lenh::Canh).await?.iter().filter(|h| chu(h, "comment") == NHAN_CANH) {
            self.ghi(LenhGhi::CanhXoa(ma(h)?)).await?;
        }
        for m in self.p.doc_theo(Lenh::DanhSach, CHAN).await.map_err(cau_loi)?.iter().filter(|m| chu(m, "comment") == NHAN_XOA) {
            self.ghi(LenhGhi::MucXoa(ma(m)?)).await?;
        }
        Ok(xong("Đã tắt. Máy mới vào WiFi là có Internet ngay. Máy bạn đã chặn vẫn bị chặn."))
    }

    async fn sua_arp(&mut self) -> Result<Value, String> {
        let may_chu = self.doc(Lenh::MayChuDhcp).await?;
        let cau = self.doc(Lenh::Cau).await?;
        let can: Vec<&Hang> = cau.iter().filter(|c| chu(c, "arp") == "reply-only" && may_chu.iter().any(|s| chu(s, "interface") == chu(c, "name"))).collect();
        for c in &can {
            self.ghi(LenhGhi::CauArpThuong(ma(c)?)).await?;
        }
        Ok(xong(if can.is_empty() { "Không có cổng LAN nào cần sửa." } else { "Đã sửa. Điện thoại ngủ dậy có mạng ngay, không phải tắt bật WiFi." }))
    }

    async fn cho_phep(&mut self, mac: &str, nhom: Option<&Nhom>) -> Result<Value, String> {
        let h = self.lease(mac).await?;
        let m = ma(&h)?;
        if dung_sai(&h, "dynamic") {
            self.ghi(LenhGhi::LeaseTinh(m.clone())).await?;
        }
        if dung_sai(&h, "block-access") {
            self.ghi(LenhGhi::LeaseThoiTuChoi(m.clone())).await?;
        }
        // Không chọn nhóm thì giữ nhóm cũ; máy dùng nhờ được tính giờ lại từ lần cho phép này.
        match nhom.or_else(|| Nhom::cua(&h)) {
            Some(n) => self.vao_nhom(&h, &m, n, QUEN).await?,
            None => self.ghi(LenhGhi::LeaseDanhSach(m, thay(&h, &[CHO, CHAN], QUEN))).await?,
        }
        self.go_muc(chu(&h, "address")).await?;
        let vao = nhom.map(|n| format!(", nhóm «{}»", n.ten)).unwrap_or_default();
        Ok(xong(&format!("«{}» được ra Internet{vao}.", ten_lease(&h))))
    }

    /// Máy trong nhóm thì theo tốc độ của nhóm, không còn giới hạn riêng.
    async fn vao_nhom(&mut self, h: &Hang, m: &MaDong, n: &Nhom, quyen: &str) -> Result<(), String> {
        let ds = dat_lai(h, std::iter::once(quyen.to_string()).chain(n.danh_sach(&self.cd, unix_now_secs())));
        self.ghi(LenhGhi::LeaseDanhSach(m.clone(), ds)).await?;
        self.toc_do_theo(m.clone(), n).await
    }

    async fn toc_do_theo(&mut self, m: MaDong, n: &Nhom) -> Result<(), String> {
        let t = self.cd.toc_do(n);
        self.ghi(LenhGhi::LeaseTocDo(m, (t != (0, 0)).then_some(t))).await
    }

    async fn xep_nhom(&mut self, mac: &str, n: &Nhom) -> Result<Value, String> {
        let h = self.lease(mac).await?;
        let m = self.giu_dia_chi(&h).await?;
        // Đổi nhóm không đổi quyền ra mạng; chặn có hạn theo IP cũng không bị gỡ khi xếp nhóm.
        let chan_co_han = match dia_chi(&h) {
            Ok(ip) => self.p.doc_theo(Lenh::DanhSach, CHAN).await.map_err(cau_loi)?.iter()
                .any(|m| chu(m, "address") == ip.to_string() && !chu(m, "timeout").is_empty() && chu(m, "comment") != NHAN_XOA),
            Err(_) => false,
        };
        let (quyen, them) = if co(&h, CHAN) {
            (CHAN, them_xep_nhom(true, false, chan_co_han))
        } else if co(&h, CHO) || danh_sach_rieng(&h).is_empty() && self.cong().await? != Cong::Tat {
            (CHO, them_xep_nhom(false, true, chan_co_han))
        } else {
            (QUEN, them_xep_nhom(false, false, chan_co_han))
        };
        self.vao_nhom(&h, &m, n, quyen).await?;
        Ok(xong(&format!("«{}» vào nhóm «{}»{them}.", ten_lease(&h), n.ten)))
    }

    async fn toc_do_nhom(&mut self, n: &'static Nhom) -> Result<Value, String> {
        let ds: Vec<Hang> = self.doc(Lenh::Lease).await?.into_iter().filter(|h| Nhom::cua(h) == Some(n)).collect();
        for h in &ds {
            self.toc_do_theo(ma(h)?, n).await?;
        }
        Ok(xong(&format!("Đã đổi tốc độ nhóm «{}», {} máy trong nhóm theo ngay.", n.ten, ds.len())))
    }

    /// Trả máy về như lúc mới vào: chờ duyệt, hoặc bị chặn nếu nhà không bật chờ duyệt.
    async fn het_gio(&mut self, mac: &str) -> Result<bool, String> {
        let h = self.lease(mac).await?;
        // Vừa được gia hạn hay đổi nhóm thì thôi.
        if nhom::het_han_luc(&h).is_none_or(|t| t > unix_now_secs()) || co(&h, CHAN) {
            return Ok(false);
        }
        let ip = dia_chi(&h)?;
        self.khong_phai_may_chu(ip).await?;
        let ve = if self.cong().await? == Cong::Tat { CHAN } else { CHO };
        if ve == CHAN {
            self.co_luat(Luat::Chan).await?;
        }
        let m = ma(&h)?;
        self.ghi(LenhGhi::LeaseDatLai(m, dat_lai(&h, [ve.to_string()]))).await?;
        self.cat_ket_noi(ip).await?;
        Ok(true)
    }

    async fn don(&mut self, het: &[String], xoa: &[String]) -> Result<Value, String> {
        let (mut da_don, mut bo_qua, mut loi) = (0, 0, 0);
        for m in het {
            match self.het_gio(m).await {
                Ok(true) => da_don += 1,
                Ok(false) => bo_qua += 1,
                Err(_) => loi += 1,
            }
        }
        for m in xoa {
            match self.lease(m).await {
                Err(_) => loi += 1,
                // Vừa vào lại mạng thì thôi.
                Ok(h) if chu(&h, "status") == "bound" => bo_qua += 1,
                Ok(_) => match self.xoa(m).await {
                    Ok(_) => da_don += 1,
                    Err(_) => loi += 1,
                },
            }
        }
        ket_qua_don(da_don, bo_qua, loi)
    }

    async fn chan(&mut self, mac: &str, phut: u32) -> Result<Value, String> {
        let h = self.lease(mac).await?;
        let ip = dia_chi(&h)?;
        self.khong_phai_may_chu(ip).await?;
        self.co_luat(Luat::Chan).await?;
        let m = self.giu_dia_chi(&h).await?;
        self.go_muc(&ip.to_string()).await?;
        if phut == 0 {
            self.ghi(LenhGhi::LeaseDanhSach(m, thay(&h, &[CHO, QUEN], CHAN))).await?;
        } else {
            self.ghi(LenhGhi::MucThem { danh_sach: CHAN, ip, giay: phut * 60, ghi_chu: "" }).await?;
        }
        self.cat_ket_noi(ip).await?;
        let toi = if phut == 0 { "cho tới khi bạn cho phép lại".to_string() } else { format!("trong {phut} phút, router tự mở lại") };
        Ok(xong(&format!("«{}» không ra được Internet {toi}. Máy vẫn giữ WiFi.", ten_lease(&h))))
    }

    async fn toc_do(&mut self, mac: &str, xuong: u32, len: u32) -> Result<Value, String> {
        let h = self.lease(mac).await?;
        if let Some(n) = Nhom::cua(&h) {
            return Err(format!("Máy này theo tốc độ của nhóm «{}». Đổi tốc độ ở «Nhóm máy», hoặc xếp máy sang nhóm khác.", n.ten));
        }
        let m = self.giu_dia_chi(&h).await?;
        let bo = xuong == 0 && len == 0;
        self.ghi(LenhGhi::LeaseTocDo(m, (!bo).then_some((len, xuong)))).await?;
        Ok(xong(&format!("«{}» {}.", ten_lease(&h), if bo { "không còn bị giới hạn tốc độ" } else { "đã được giới hạn tốc độ" })))
    }

    async fn dat_ten(&mut self, mac: &str, ten: &str) -> Result<Value, String> {
        let h = self.lease(mac).await?;
        let m = self.giu_dia_chi(&h).await?;
        self.ghi(LenhGhi::LeaseTen(m, ten.into())).await?;
        Ok(xong("Đã đặt tên."))
    }

    /// Xoá máy khỏi bảng cấp địa chỉ để vào lại từ đầu. Máy còn giữ địa chỉ cũ tới hết hạn thuê, nên cổng đang bật thì chặn địa chỉ đó
    /// trong quãng ấy; không thì xoá xong máy lại ra mạng mà không phải chờ duyệt.
    async fn xoa(&mut self, mac: &str) -> Result<Value, String> {
        let h = self.lease(mac).await?;
        let cong = self.cong().await?;
        if let Ok(ip) = dia_chi(&h) {
            self.khong_phai_may_chu(ip).await?;
            self.go_muc(&ip.to_string()).await?;
            if cong != Cong::Tat && chu(&h, "status") == "bound" {
                self.co_luat(Luat::Chan).await?;
                let con = giay(chu(&h, "expires-after")).and_then(|g| u32::try_from(g).ok()).unwrap_or(600).clamp(60, 86_400);
                self.ghi(LenhGhi::MucThem { danh_sach: CHAN, ip, giay: con, ghi_chu: NHAN_XOA }).await?;
            }
        }
        self.ghi(LenhGhi::LeaseXoa(ma(&h)?)).await?;
        if let Ok(ip) = dia_chi(&h) {
            self.cat_ket_noi(ip).await?;
        }
        Ok(xong(&format!("Đã xoá «{}» khỏi router. Vào lại thì {}.", ten_lease(&h), if cong == Cong::Tat { "được cấp địa chỉ mới" } else { "phải chờ duyệt như máy lạ" })))
    }
}

/// Địa chỉ IPv6 công cộng (2000::/3); địa chỉ nội bộ thì máy không ra Internet bằng nó được.
fn co_ipv6_ra_mang(s: &str) -> bool {
    s.split('/').next().and_then(|a| a.parse::<std::net::Ipv6Addr>().ok()).is_some_and(|a| a.segments()[0] & 0xe000 == 0x2000)
}

pub(super) fn xong(cau: &str) -> Value {
    json!({"ok": true, "thong_bao": cau})
}

fn ket_qua_don(da_don: usize, bo_qua: usize, loi: usize) -> Result<Value, String> {
    let cau = format!("Đã dọn {da_don} máy, bỏ qua {bo_qua}, thất bại {loi}.");
    if loi > 0 {
        Err(cau)
    } else {
        Ok(xong(&cau))
    }
}

#[test]
fn xep_nhom_noi_ro_chan_co_han() {
    assert_eq!(them_xep_nhom(false, false, true), ", vẫn đang bị chặn có hạn");
    assert_eq!(them_xep_nhom(false, true, true), ", vẫn đang chờ duyệt và bị chặn có hạn");
    assert_eq!(them_xep_nhom(false, false, false), "");
}

#[test]
fn don_hong_khong_bao_thanh_cong() {
    assert_eq!(ket_qua_don(0, 0, 2).unwrap_err(), "Đã dọn 0 máy, bỏ qua 0, thất bại 2.");
    assert_eq!(ket_qua_don(1, 2, 3).unwrap_err(), "Đã dọn 1 máy, bỏ qua 2, thất bại 3.");
    assert_eq!(ket_qua_don(1, 2, 0).unwrap()["thong_bao"], "Đã dọn 1 máy, bỏ qua 2, thất bại 0.");
}

#[tokio::test]
async fn don_mat_ket_noi_khi_doc_lease_phai_bao_loi_ca_hai_nhom() {
    use super::{KhoTep, MaHoa, Phien};
    let (kenh, router) = tokio::io::duplex(1024);
    drop(router);
    let tk = TaiKhoan { ten: "gia".into(), mat_khau: String::new(), may_chu: None };
    let ruot = Arc::new(Ruot {
        dia_chi: (Ipv4Addr::LOCALHOST, 0).into(),
        tai_khoan: String::new(),
        mat_khau: String::new(),
        ma_hoa: MaHoa::ChuTron,
        nhanh: Duration::ZERO,
        cham: Duration::ZERO,
        giu_giay: 0,
        kid_control: false,
        tep_so: Default::default(),
        du_lieu: Default::default(),
        luot: Default::default(),
        la: Default::default(),
        dieu_khien: None,
        cai_dat: KhoTep::moi(Default::default()),
        phien: Default::default(),
        luot_ghi: Default::default(),
    });
    let p: PhienRouter = Phien::moi(Box::new(kenh));
    let mut tay = Tay { p, tk: &tk, cd: CaiDat::default(), ruot: &ruot };
    let loi = tay.don(&["het-gio".into()], &["lau-khong-dung".into()]).await.unwrap_err();
    assert_eq!(loi, "Đã dọn 0 máy, bỏ qua 0, thất bại 2.");
}

#[tokio::test]
async fn viec_don_mat_ket_noi_sau_dang_nhap_khong_bao_da_don() {
    use super::{KhoTep, MaHoa};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let nghe = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let dia_chi = nghe.local_addr().unwrap();
    let router = tokio::spawn(async move {
        let (mut s, _) = nghe.accept().await.unwrap();
        drop(nghe);
        // Nhận câu đăng nhập rồi ngắt khi bắt đầu đọc lease.
        loop {
            let n = s.read_u8().await.unwrap();
            if n == 0 {
                break;
            }
            s.read_exact(&mut vec![0; usize::from(n)]).await.unwrap();
        }
        s.write_all(b"\x05!done\x00").await.unwrap();
        let n = s.read_u8().await.unwrap();
        let mut lenh = vec![0; usize::from(n)];
        s.read_exact(&mut lenh).await.unwrap();
        assert_eq!(lenh, b"/ip/dhcp-server/lease/print");
    });
    let ruot = Arc::new(Ruot {
        dia_chi,
        tai_khoan: String::new(),
        mat_khau: String::new(),
        ma_hoa: MaHoa::ChuTron,
        nhanh: Duration::ZERO,
        cham: Duration::ZERO,
        giu_giay: 0,
        kid_control: false,
        tep_so: Default::default(),
        du_lieu: Default::default(),
        luot: Default::default(),
        la: Default::default(),
        dieu_khien: Some(TaiKhoan { ten: "gia".into(), mat_khau: "gia".into(), may_chu: None }),
        cai_dat: KhoTep::moi(Default::default()),
        phien: Default::default(),
        luot_ghi: Default::default(),
    });
    let loi = ruot.lam(Viec::Don(vec!["het-gio".into()], vec!["lau-khong-dung".into()])).await.unwrap_err();
    router.await.unwrap();
    assert_eq!(loi, "Đã dọn 0 máy, bỏ qua 0, thất bại 2.");
}

pub(super) fn ma(h: &Hang) -> Result<MaDong, String> {
    MaDong::cua(h).ok_or_else(|| "Router trả dòng không có mã nên không sửa được.".into())
}

fn dia_chi(h: &Hang) -> Result<Ipv4Addr, String> {
    chu(h, "address").trim().parse().map_err(|_| "Máy này chưa có địa chỉ IP.".into())
}

impl Ruot {
    /// Chạy ở tác vụ riêng: người bấm đóng trang giữa chừng thì việc trên router vẫn làm trọn.
    pub(super) async fn lam(self: &Arc<Self>, viec: Viec) -> Result<Value, String> {
        let r = self.clone();
        tokio::spawn(async move { r.lam_that(viec).await }).await.unwrap_or_else(|_| Err("Việc trên router bị ngắt giữa chừng.".into()))
    }

    async fn lam_that(self: Arc<Self>, viec: Viec) -> Result<Value, String> {
        let tk = self.dieu_khien.as_ref().ok_or("Chưa nhập tài khoản điều khiển ở Cài đặt nên module chỉ xem.")?;
        let kq = {
            let _giu = self.luot_ghi.lock().await;
            let (p, _) = self.mo_voi(false, &tk.ten, &tk.mat_khau).await?;
            let mut t = Tay { p, tk, cd: self.cai_dat(), ruot: &self };
            let viec = async {
                match &viec {
                    Viec::BatChoDuyet => t.bat_cho_duyet().await,
                    Viec::TatChoDuyet => t.tat_cho_duyet().await,
                    Viec::SuaArp => t.sua_arp().await,
                    Viec::ChoPhep(m, n) => t.cho_phep(m, *n).await,
                    Viec::XepNhom(m, n) => t.xep_nhom(m, n).await,
                    Viec::TocDoNhom(n) => t.toc_do_nhom(n).await,
                    Viec::Don(het, xoa) => t.don(het, xoa).await,
                    Viec::Vpn(c, bat) => t.dat_vpn(c, *bat, t.cd.vpn_song_song).await,
                    Viec::EpDns(bat) => t.dat_ep_dns(*bat).await,
                    Viec::Chan(m, phut) => t.chan(m, *phut).await,
                    Viec::TocDo(m, xuong, len) => t.toc_do(m, *xuong, *len).await,
                    Viec::DatTen(m, ten) => t.dat_ten(m, ten).await,
                    Viec::Xoa(m) => t.xoa(m).await,
                }
            };
            timeout(HET_GIO, viec).await.unwrap_or_else(|_| Err("Router trả lời quá chậm; mở lại trang để xem kết quả.".into()))
        };
        // Hỏng giữa chừng cũng đọc lại: trang phải hiện đúng thứ đang có trên router.
        self.khoa().han_cham = None;
        self.lam_moi().await;
        kq
    }
}
