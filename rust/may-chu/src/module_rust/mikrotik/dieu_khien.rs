//! Điều khiển router: máy lạ chờ duyệt, chặn, giới hạn tốc độ, đặt tên, xoá máy. Chỉ có khi quản trị nhập tài khoản điều khiển riêng.
//!
//! Nguyên tắc: không việc nào ở đây được làm một máy ĐÃ được phép rớt mạng, kể cả khi web2api chết giữa chừng.
//! - Máy lạ vẫn được cấp địa chỉ và giữ WiFi, chỉ chưa ra Internet; duyệt xong là có mạng ngay, không phải tắt bật WiFi.
//! - Mọi thứ gắn với MAC qua bảng cấp địa chỉ của router. Thứ duy nhất ghi theo IP là chặn có hạn, và chỉ khi địa chỉ đó đã giữ riêng cho
//!   đúng máy; router tự gỡ khi hết hạn.
//! - Bật chờ duyệt thì duyệt sẵn mọi máy đang có TRƯỚC: lease không có danh sách riêng sẽ nhận danh sách chờ của máy chủ DHCP, kể cả lease
//!   tĩnh (đã đo trên RouterOS 7.20.5), nên làm ngược thứ tự là cả nhà mất mạng.
//! - Router tự tắt luật chờ duyệt nếu không gọi được web2api quá 90 giây; mất nhịp sống quá 3 phút thì lịch chạy trên router tự tắt
//!   luật chặn/chờ duyệt và bỏ giới hạn tốc độ mang dấu `w2a-td-`, giới hạn chủ nhà tự đặt còn nguyên.
//!
//! Trạng thái nằm trên router, không có bản sao ở đây để lệch.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::thoi_gian::unix_now_secs;

use super::super::routeros::ghi::{CHAN, CHO, DAU_TOC_DO, LenhGhi, Luat, MaDong, NHAN_CANH, NHAN_LICH, NHAN_XOA, NHIP, QUEN, script_tu_go};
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
    /// Áp tốc độ mới của nhóm cho mọi máy trong nhóm; chỉ lưu cấu hình khi áp thành công.
    TocDoNhom(&'static Nhom, (u32, u32)),
    /// (máy hết giờ dùng nhờ, máy lâu không dùng)
    Don(Vec<String>, Vec<String>),
    /// Nhịp sống 60 giây và đặt lại giới hạn sau khi router tự gỡ.
    Nhip,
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

/// Đổi quyền và nhóm, giữ danh sách của nhà và dấu tốc độ.
fn dat_lai(h: &Hang, moi: impl IntoIterator<Item = String>) -> Vec<String> {
    danh_sach_rieng(h).into_iter().filter(|t| ![CHO, QUEN, CHAN].contains(&t.as_str()) && !nhom::thuoc_nhom(t)).chain(moi).collect()
}

/// Dấu tốc độ đang có trên lease: (lên, xuống) kbit/s.
pub(super) fn dau_toc_do(h: &Hang) -> Option<(u32, u32)> {
    danh_sach_rieng(h).iter().find_map(|t| {
        let (len, xuong) = t.strip_prefix(DAU_TOC_DO)?.split_once('-')?;
        Some((len.strip_suffix('k')?.parse().ok()?, xuong.strip_suffix('k')?.parse().ok()?))
    })
}

fn ten_dau(len: u32, xuong: u32) -> String {
    format!("{DAU_TOC_DO}{len}k-{xuong}k")
}

/// Chỉ được đổi tốc độ do web2api đặt.
fn kiem_toc_do(h: &Hang) -> Result<(), String> {
    if !chu(h, "rate-limit").is_empty() && dau_toc_do(h).is_none() {
        return Err("Máy này đang có giới hạn tốc độ do người khác đặt trên router, web2api không ghi đè.".into());
    }
    Ok(())
}

fn lich_dung(h: &Hang) -> bool {
    chu(h, "name") == "w2a-tu-go"
        && chu(h, "comment") == NHAN_LICH
        && !dung_sai(h, "disabled")
        && giay(chu(h, "interval")) == Some(60)
        && chu(h, "start-time") == "startup"
        && matches!(chu(h, "policy"), "read,write" | "write,read")
        && chu(h, "on-event") == script_tu_go()
}

fn nhip_dung(h: &Hang) -> bool {
    chu(h, "list") == NHIP
        && chu(h, "address") == "192.0.2.1"
        && chu(h, "comment") == NHAN_LICH
        && !dung_sai(h, "disabled")
        && giay(chu(h, "timeout")).is_some_and(|g| (1..=180).contains(&g))
}

/// Danh sách riêng không kể dấu tốc độ: dấu một mình không phải đã duyệt.
fn danh_sach_khong_dau(h: &Hang) -> Vec<String> {
    danh_sach_rieng(h).into_iter().filter(|t| !t.starts_with(DAU_TOC_DO)).collect()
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
        let cho_chung = self.cong() != Cong::Tat && danh_sach_khong_dau(lease).is_empty();
        if dung_sai(lease, "block-access") {
            ("tu_choi_dia_chi", None)
        } else if co(lease, CHAN) {
            ("chan", None)
        } else if let Some(m) = han.filter(|m| chu(m, "comment") != NHAN_XOA) {
            ("chan", giay(chu(m, "timeout")))
        } else if co(lease, CHO) || cho_chung || han.is_some() {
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
}

impl Tay<'_> {
    pub(super) async fn doc(&mut self, l: Lenh) -> Result<Vec<Hang>, String> {
        self.p.doc(l).await.map_err(cau_loi)
    }

    pub(super) async fn ghi(&mut self, l: LenhGhi) -> Result<(), String> {
        self.p.ghi(&l).await.map_err(cau_loi)
    }

    /// Đọc lại cả lịch và nhịp trước khi giới hạn. Trả về việc lịch đã có nhưng nhịp đã mất.
    async fn dam_bao_tu_go(&mut self) -> Result<bool, String> {
        let lich = self.doc(Lenh::Lich).await?;
        let da_co = lich.iter().any(lich_dung);
        if !da_co {
            if lich.iter().any(|h| chu(h, "name") == "w2a-tu-go") {
                return Err("Lịch tự gỡ trên router đang tắt hoặc sai cấu hình nên chưa đặt giới hạn.".into());
            }
            self.ghi(LenhGhi::LichThem).await.map_err(|_| "Chưa dựng được lịch tự gỡ trên router nên chưa đặt giới hạn.")?;
        }
        let muc = self.p.doc_theo(Lenh::DanhSach, NHIP).await.map_err(cau_loi)?;
        match muc.as_slice() {
            [m] if nhip_dung(m) => self.ghi(LenhGhi::NhipGiaHan(ma(m)?)).await,
            [] => self.ghi(LenhGhi::MucThem { danh_sach: NHIP, ip: Ipv4Addr::new(192, 0, 2, 1), giay: 180, ghi_chu: NHAN_LICH }).await,
            _ => return Err("Danh sách nhịp sống trên router có mục không đúng nên chưa đặt giới hạn.".into()),
        }.map_err(|_| "Chưa gửi được nhịp sống tới router nên chưa đặt giới hạn.")?;
        let co_lich = self.doc(Lenh::Lich).await?.iter().any(lich_dung);
        let doc_lai = self.p.doc_theo(Lenh::DanhSach, NHIP).await.map_err(cau_loi)?;
        if !co_lich || !matches!(doc_lai.as_slice(), [m] if nhip_dung(m) && giay(chu(m, "timeout")).is_some_and(|g| g > 120)) {
            return Err("Chưa xác nhận được lịch tự gỡ và nhịp sống trên router nên chưa đặt giới hạn.".into());
        }
        Ok(da_co && muc.is_empty())
    }

    /// Bỏ luật chặn khi không còn máy bị chặn theo MAC hay mục chặn có hạn.
    async fn don_luat_chan(&mut self, lease: &[Hang], luat: &mut Vec<Hang>) -> Result<(), String> {
        let la_chan = |h: &Hang| chu(h, "comment") == Luat::Chan.nhan();
        if !luat.iter().any(la_chan) || lease.iter().any(|h| co(h, CHAN)) {
            return Ok(());
        }
        if !self.p.doc_theo(Lenh::DanhSach, CHAN).await.map_err(cau_loi)?.is_empty() {
            return Ok(());
        }
        for h in luat.iter().filter(|h| la_chan(h)) {
            self.ghi(LenhGhi::LuatXoa(ma(h)?)).await?;
        }
        luat.retain(|h| !la_chan(h));
        Ok(())
    }

    /// Không còn dấu tốc độ hay luật w2a nào thì xoá lịch và nhịp.
    async fn don_tu_go_neu_trong(&mut self) -> Result<(), String> {
        let lease = self.doc(Lenh::Lease).await?;
        let mut luat = self.doc(Lenh::Luat).await?;
        self.don_luat_chan(&lease, &mut luat).await?;
        if lease.iter().any(|h| dau_toc_do(h).is_some())
            || luat.iter().any(|h| [Luat::Chan.nhan(), Luat::ChoDuyet.nhan()].contains(&chu(h, "comment")))
        {
            return Ok(());
        }
        self.xoa_tu_go().await
    }

    async fn xoa_tu_go(&mut self) -> Result<(), String> {
        for h in self.doc(Lenh::Lich).await?.iter().filter(|h| chu(h, "name") == "w2a-tu-go" && chu(h, "comment") == NHAN_LICH) {
            self.ghi(LenhGhi::LichXoa(ma(h)?)).await?;
        }
        for m in self.p.doc_theo(Lenh::DanhSach, NHIP).await.map_err(cau_loi)?.iter().filter(|m| nhip_dung(m)) {
            self.ghi(LenhGhi::MucXoa(ma(m)?)).await?;
        }
        Ok(())
    }

    /// Lượt nền: gửi nhịp trước, rồi đặt lại rate-limit theo dấu và bật lại luật đã bị lịch tắt.
    async fn nhip(&mut self) -> Result<Value, String> {
        let lease = self.doc(Lenh::Lease).await?;
        let mut luat = self.doc(Lenh::Luat).await?;
        self.don_luat_chan(&lease, &mut luat).await?;
        let co_viec = lease.iter().any(|h| dau_toc_do(h).is_some())
            || luat.iter().any(|h| [Luat::Chan.nhan(), Luat::ChoDuyet.nhan()].contains(&chu(h, "comment")));
        if !co_viec {
            self.xoa_tu_go().await?;
            return Ok(xong("Không có giới hạn nào."));
        }
        // Gia hạn nhịp tách khỏi phục hồi: mỗi lượt đều đối chiếu trạng thái cần có và thử lại,
        // không phụ thuộc việc nhịp vừa mất hay router có Netwatch.
        self.dam_bao_tu_go().await?;
        for h in &lease {
            if let Some(t) = dau_toc_do(h)
                && chu(h, "rate-limit").is_empty()
            {
                self.ghi(LenhGhi::LeaseTocDo(ma(h)?, Some(t))).await?;
            }
        }
        for h in luat.iter().filter(|h| chu(h, "comment") == Luat::Chan.nhan() && dung_sai(h, "disabled")) {
            self.ghi(LenhGhi::LuatBat(ma(h)?)).await?;
        }
        // Máy chủ DHCP còn mang danh sách chờ là dấu ý định cổng đang bật; luật chờ đang tắt
        // trong trạng thái đó là do lịch/Netwatch tự mở, bật lại mỗi lượt cho tới khi thành công.
        let cho = |h: &Hang| chu(h, "comment") == Luat::ChoDuyet.nhan() && dung_sai(h, "disabled");
        if luat.iter().any(cho) && dang_chay(&self.doc(Lenh::MayChuDhcp).await?).any(|s| co(s, CHO)) {
            for h in luat.iter().filter(|h| cho(h)) {
                self.ghi(LenhGhi::LuatBat(ma(h)?)).await?;
            }
        }
        Ok(xong("Đã gửi nhịp."))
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
    /// Chốt lịch/nhịp trước mọi lần thêm hay bật luật, kể cả đường tạm mở và xoá máy.
    async fn co_luat(&mut self, luat: Luat) -> Result<(), String> {
        self.dam_bao_tu_go().await?;
        let ds = self.doc(Lenh::Luat).await?;
        match ds.iter().find(|h| chu(h, "comment") == luat.nhan()) {
            Some(h) if !dung_sai(h, "disabled") => Ok(()),
            Some(h) => self.ghi(LenhGhi::LuatBat(ma(h)?)).await,
            None => {
                let dau = ds.iter().find(|h| !dung_sai(h, "dynamic")).and_then(MaDong::cua);
                self.ghi(LenhGhi::LuatThem(luat, dau)).await
            }
        }
    }

    /// Giữ địa chỉ đang dùng cho riêng máy này. Máy đang chờ duyệt thì ghi rõ là đang chờ, để lần bật cổng sau không duyệt nhầm.
    async fn giu_dia_chi(&mut self, h: &Hang) -> Result<MaDong, String> {
        let m = ma(h)?;
        if dung_sai(h, "dynamic") {
            self.ghi(LenhGhi::LeaseTinh(m.clone())).await?;
            if danh_sach_khong_dau(h).is_empty() && self.cong().await? != Cong::Tat {
                let mut ds = vec![CHO.to_string()];
                ds.extend(danh_sach_rieng(h).into_iter().filter(|t| t.starts_with(DAU_TOC_DO)));
                self.ghi(LenhGhi::LeaseDanhSach(m.clone(), ds)).await?;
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
            return Ok(Some("Chưa khai địa chỉ web2api nên không có Netwatch mở sớm; mất nhịp quá 3 phút thì router tự mở."));
        };
        let cu = self.doc(Lenh::Canh).await?;
        for h in cu.iter().filter(|h| chu(h, "comment") == NHAN_CANH) {
            if chu(h, "host") == ip.to_string() && chu(h, "port") == cong.to_string() {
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
        match self.cong().await? {
            Cong::Bat => return Ok(xong("Đang bật rồi.")),
            Cong::TamMo => {
                self.co_luat(Luat::ChoDuyet).await?;
                return Ok(xong("Đã bật lại. Máy lạ vào trong lúc tạm mở vẫn phải chờ duyệt."));
            }
            Cong::Tat => {}
        }
        let may_chu: Vec<Hang> = dang_chay(&self.doc(Lenh::MayChuDhcp).await?).cloned().collect();
        if may_chu.is_empty() {
            return Err("Router này không cấp địa chỉ (DHCP) nên không biết máy nào mới vào.".into());
        }
        let luu_y = self.dat_canh().await?;
        self.dam_bao_tu_go().await?;

        let mut da_duyet = 0;
        // Máy mới vào đúng lúc đang duyệt thì lượt sau duyệt nốt.
        for luot in 0.. {
            let con: Vec<Hang> = self.doc(Lenh::Lease).await?.into_iter().filter(|h| danh_sach_khong_dau(h).is_empty()).collect();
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
                let mut ds = vec![QUEN.to_string()];
                ds.extend(danh_sach_rieng(h).into_iter().filter(|t| t.starts_with(DAU_TOC_DO)));
                self.ghi(LenhGhi::LeaseDanhSach(m, ds)).await?;
                da_duyet += 1;
            }
        }
        self.co_luat(Luat::ChoDuyet).await?;
        // Bước cuối cùng: từ đây máy mới mới bị xếp vào hàng chờ.
        for s in &may_chu {
            self.ghi(LenhGhi::MayChuDanhSach(ma(s)?, thay(s, &[], CHO))).await?;
        }
        if self.cong().await? != Cong::Bat {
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
        self.don_tu_go_neu_trong().await?;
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
        self.don_tu_go_neu_trong().await?;
        let vao = nhom.map(|n| format!(", nhóm «{}»", n.ten)).unwrap_or_default();
        Ok(xong(&format!("«{}» được ra Internet{vao}.", ten_lease(&h))))
    }

    /// Máy trong nhóm thì theo tốc độ của nhóm, không còn giới hạn riêng.
    /// Không ghi danh sách trung gian: kiểm quyền sở hữu tốc độ trước, rồi ghi một lệnh duy nhất.
    async fn vao_nhom(&mut self, h: &Hang, m: &MaDong, n: &Nhom, quyen: &str) -> Result<(), String> {
        let ds = dat_lai(h, std::iter::once(quyen.to_string()).chain(n.danh_sach(&self.cd, unix_now_secs())));
        self.toc_do_theo(h, m.clone(), n, ds, false).await
    }

    async fn toc_do_theo(&mut self, h: &Hang, m: MaDong, n: &Nhom, ds: Vec<String>, da_dam_bao: bool) -> Result<(), String> {
        self.ghi_toc_do(h, m, ds, Some(self.cd.toc_do(n)), da_dam_bao).await
    }

    /// `None` là hết giờ: vẫn đổi quyền nhưng không xoá tốc độ của người khác.
    async fn ghi_toc_do(&mut self, h: &Hang, m: MaDong, mut ds: Vec<String>, dat: Option<(u32, u32)>, da_dam_bao: bool) -> Result<(), String> {
        if let Err(e) = kiem_toc_do(h) {
            if dat.is_some() {
                return Err(e);
            }
            return self.ghi(LenhGhi::LeaseDanhSach(m, ds)).await;
        }
        ds.retain(|t| !t.starts_with(DAU_TOC_DO));
        let toc = dat.filter(|t| *t != (0, 0));
        if let Some((len, xuong)) = toc {
            if !da_dam_bao {
                self.dam_bao_tu_go().await?;
            }
            ds.push(ten_dau(len, xuong));
        }
        self.ghi(LenhGhi::LeaseDanhSachTocDo(m, ds, toc)).await?;
        if toc.is_none() && dat.is_some() {
            self.don_tu_go_neu_trong().await?;
        }
        Ok(())
    }

    async fn xep_nhom(&mut self, mac: &str, n: &Nhom) -> Result<Value, String> {
        let h = self.lease(mac).await?;
        kiem_toc_do(&h)?;
        let m = self.giu_dia_chi(&h).await?;
        // Đổi nhóm không đổi quyền ra mạng.
        let (quyen, them) = if co(&h, CHAN) {
            (CHAN, ", vẫn đang bị chặn")
        } else if co(&h, CHO) || danh_sach_khong_dau(&h).is_empty() && self.cong().await? != Cong::Tat {
            (CHO, ", vẫn đang chờ duyệt")
        } else {
            (QUEN, "")
        };
        self.vao_nhom(&h, &m, n, quyen).await?;
        Ok(xong(&format!("«{}» vào nhóm «{}»{them}.", ten_lease(&h), n.ten)))
    }

    async fn toc_do_nhom(&mut self, n: &'static Nhom) -> Result<Value, String> {
        let ds: Vec<Hang> = self.doc(Lenh::Lease).await?.into_iter().filter(|h| Nhom::cua(h) == Some(n)).collect();
        for h in &ds {
            kiem_toc_do(h)?;
        }
        // Nhóm rỗng chỉ lưu cấu hình; có máy cần giới hạn mới xác nhận lịch/nhịp một lần.
        if !ds.is_empty() && self.cd.toc_do(n) != (0, 0) {
            self.dam_bao_tu_go().await?;
        }
        for h in &ds {
            self.toc_do_theo(h, ma(h)?, n, danh_sach_rieng(h), true).await?;
        }
        Ok(xong(&format!("Đã đổi tốc độ nhóm «{}», {} máy trong nhóm theo ngay. Tắt web2api quá 3 phút thì router tự bỏ.", n.ten, ds.len())))
    }

    /// Trả máy về như lúc mới vào: chờ duyệt, hoặc bị chặn nếu nhà không bật chờ duyệt.
    async fn het_gio(&mut self, mac: &str) -> Result<(), String> {
        let h = self.lease(mac).await?;
        // Vừa được gia hạn hay đổi nhóm thì thôi.
        if nhom::het_han_luc(&h).is_none_or(|t| t > unix_now_secs()) || co(&h, CHAN) {
            return Ok(());
        }
        let ip = dia_chi(&h)?;
        self.khong_phai_may_chu(ip).await?;
        let ve = if self.cong().await? == Cong::Tat { CHAN } else { CHO };
        if ve == CHAN {
            self.co_luat(Luat::Chan).await?;
        } else {
            self.dam_bao_tu_go().await?;
        }
        self.ghi_toc_do(&h, ma(&h)?, dat_lai(&h, [ve.to_string()]), None, false).await?;
        self.cat_ket_noi(ip).await?;
        self.don_tu_go_neu_trong().await
    }

    async fn don(&mut self, het: &[String], xoa: &[String]) -> Result<Value, String> {
        for m in het {
            match self.het_gio(m).await {
                Ok(()) => tracing::info!("mikrotik: một máy dùng nhờ hết giờ"),
                Err(e) => tracing::warn!(ly_do = %e, "mikrotik: chưa ngắt được máy dùng nhờ hết giờ"),
            }
        }
        for m in xoa {
            // Vừa vào lại mạng thì thôi.
            let vang = self.lease(m).await.is_ok_and(|h| chu(&h, "status") != "bound");
            if vang && let Err(e) = self.xoa(m).await {
                tracing::warn!(ly_do = %e, "mikrotik: chưa xoá được máy lâu không dùng");
            }
        }
        Ok(xong("Đã dọn."))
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
        Ok(xong(&format!("«{}» không ra được Internet {toi}. Máy vẫn giữ WiFi. Tắt web2api quá 3 phút thì router tự bỏ.", ten_lease(&h))))
    }

    async fn toc_do(&mut self, mac: &str, xuong: u32, len: u32) -> Result<Value, String> {
        let h = self.lease(mac).await?;
        if let Some(n) = Nhom::cua(&h) {
            return Err(format!("Máy này theo tốc độ của nhóm «{}». Đổi tốc độ ở «Nhóm máy», hoặc xếp máy sang nhóm khác.", n.ten));
        }
        kiem_toc_do(&h)?;
        let m = self.giu_dia_chi(&h).await?;
        let bo = xuong == 0 && len == 0;
        let mut ds = danh_sach_khong_dau(&h);
        if ds.is_empty() && self.cong().await? != Cong::Tat {
            ds.push(CHO.into());
        }
        self.ghi_toc_do(&h, m, ds, Some((len, xuong)), false).await?;
        Ok(xong(&format!("«{}» {}.{}", ten_lease(&h), if bo { "không còn bị giới hạn tốc độ" } else { "đã được giới hạn tốc độ" }, if bo { "" } else { " Tắt web2api quá 3 phút thì router tự bỏ." })))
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
        self.don_tu_go_neu_trong().await?;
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
            let mut t = Tay { p, tk, cd: self.cai_dat() };
            let viec = async {
                match &viec {
                    Viec::BatChoDuyet => t.bat_cho_duyet().await,
                    Viec::TatChoDuyet => t.tat_cho_duyet().await,
                    Viec::SuaArp => t.sua_arp().await,
                    Viec::ChoPhep(m, n) => t.cho_phep(m, *n).await,
                    Viec::XepNhom(m, n) => t.xep_nhom(m, n).await,
                    Viec::TocDoNhom(n, moi) => {
                        t.cd.dat_toc_do(n, *moi);
                        let kq = t.toc_do_nhom(n).await;
                        if kq.is_ok() {
                            self.cai_dat.sua(|c| c.dat_toc_do(n, *moi))?;
                        }
                        kq
                    }
                    Viec::Don(het, xoa) => t.don(het, xoa).await,
                    Viec::Nhip => t.nhip().await,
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
