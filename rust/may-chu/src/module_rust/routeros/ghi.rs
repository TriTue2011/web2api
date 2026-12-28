//! Mọi thứ web2api được phép ghi lên router, và chỉ những thứ này.
//!
//! [`LenhGhi`] là bảng đóng: không có biến thể nào nhận đường lệnh hay tên thuộc tính từ bên ngoài. Tài khoản router có quyền ghi thì tự
//! nó tạo được cả script lẫn lịch chạy (đã thử trên RouterOS 7.20.5), nên hàng rào thật là bảng này chứ không phải nhóm quyền.
//!
//! Danh sách và luật web2api tạo đều mang tên bắt đầu bằng `w2a`; luật và mục của người khác không bao giờ bị sửa hay xoá.

use std::net::Ipv4Addr;

use tokio::io::{AsyncRead, AsyncWrite};

use super::{Hang, LoiRos, Phien};
use crate::module_rust::sach;

/// Máy lạ chờ duyệt: có địa chỉ, có WiFi, chưa ra Internet.
pub const CHO: &str = "w2a-cho";
pub const QUEN: &str = "w2a-quen";
pub const CHAN: &str = "w2a-chan";
/// Nhãn của mục Netwatch tự mở cổng khi máy chủ web2api chết.
pub const NHAN_CANH: &str = "w2a: tu mo khi may chu chet";
/// Danh sách nhịp sống: mục tạm 180 giây, mất nhịp quá 3 phút router tự gỡ giới hạn.
pub const NHIP: &str = "w2a-nhip";
pub const NHAN_LICH: &str = "w2a: tu go khi mat nhip";
/// Dấu tốc độ trên lease: `w2a-td-<lên>k-<xuống>k`.
pub const DAU_TOC_DO: &str = "w2a-td-";

/// Ghi chú của mục giữ địa chỉ cũ của máy vừa bị xoá, tới khi hết hạn thuê.
pub const NHAN_XOA: &str = "w2a: may vua xoa";

/// Luật đưa câu hỏi DNS gửi đi nơi khác về máy DNS của nhà.
pub const NHAN_DNS: &str = "w2a: chuyen dns";
/// Nhãn của mục Netwatch tắt các luật đó khi máy DNS chết.
pub const NHAN_CANH_DNS: &str = "w2a: canh may dns";

/// Mã một dòng trên router (`*1F`). Chỉ lấy được từ chính câu trả lời của router.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaDong(String);

impl MaDong {
    pub fn cua(h: &Hang) -> Option<Self> {
        let s = h.get(".id")?;
        let hex = s.strip_prefix('*')?;
        (!hex.is_empty() && hex.len() <= 16 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| Self(s.clone()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Luat {
    ChoDuyet,
    Chan,
}

impl Luat {
    pub fn nhan(self) -> &'static str {
        match self {
            Self::ChoDuyet => "w2a: cho duyet",
            Self::Chan => "w2a: chan may",
        }
    }

    fn danh_sach(self) -> &'static str {
        match self {
            Self::ChoDuyet => CHO,
            Self::Chan => CHAN,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LenhGhi {
    /// Giữ địa chỉ đang dùng cho riêng máy này.
    LeaseTinh(MaDong),
    /// Danh sách riêng của máy, thay cho danh sách chung của máy chủ DHCP. Theo MAC nên máy đổi địa chỉ vẫn đúng.
    LeaseDanhSach(MaDong, Vec<String>),
    /// (tải lên, tải xuống) tính bằng kbit/s; 0 là không giới hạn chiều đó; `None` là bỏ giới hạn.
    LeaseTocDo(MaDong, Option<(u32, u32)>),
    /// Danh sách (kèm dấu tốc độ) và tốc độ trong cùng một lệnh ghi: không có khoảnh khắc nào
    /// giới hạn còn trên router mà dấu đã mất, hay dấu còn mà tốc độ chưa áp.
    LeaseDanhSachTocDo(MaDong, Vec<String>, Option<(u32, u32)>),
    LeaseTen(MaDong, String),
    LeaseThoiTuChoi(MaDong),
    LeaseXoa(MaDong),
    MayChuDanhSach(MaDong, Vec<String>),
    CauArpThuong(MaDong),
    LuatThem(Luat, Option<MaDong>),
    LuatBat(MaDong),
    LuatXoa(MaDong),
    /// Mục tự hết hạn trên chính router, kể cả khi web2api không chạy.
    MucThem { danh_sach: &'static str, ip: Ipv4Addr, giay: u32, ghi_chu: &'static str },
    MucXoa(MaDong),
    KetNoiXoa(MaDong),
    CanhThem { ip: Ipv4Addr, cong: u16 },
    CanhXoa(MaDong),
    /// Bật (`true`) hoặc tắt một dòng có sẵn. Không đổi gì khác của nó.
    WgDat(MaDong, bool),
    PeerDat(MaDong, bool),
    DanhDauDat(MaDong, bool),
    NatDat(MaDong, bool),
    /// Câu hỏi DNS từ cổng LAN này gửi ra ngoài thì đưa về máy DNS của nhà. Hỏi chính router thì không đụng. Thêm ở trạng thái TẮT:
    /// `CanhDnsThem` để router tự bật khi thấy máy DNS trả lời.
    DnsChuyen { tcp: bool, dns: Ipv4Addr, cong: String },
    /// Đi kèm: máy cùng mạng với máy DNS thì câu trả lời phải quay lại qua router, không thì máy hỏi không nhận.
    DnsVe { tcp: bool, dns: Ipv4Addr, mang: MangCon },
    NatXoa(MaDong),
    CanhDnsThem(Ipv4Addr),
    /// Lịch chạy mỗi phút tự gỡ giới hạn khi mất nhịp; script cố định, không nhận từ ngoài.
    LichThem,
    LichXoa(MaDong),
    /// Gia hạn mục nhịp sống thêm 180 giây.
    NhipGiaHan(MaDong),
}

/// Dải địa chỉ dạng `192.0.2.0/24`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MangCon(Ipv4Addr, u32);

impl MangCon {
    pub fn doc(s: &str) -> Option<Self> {
        let (ip, dai) = s.trim().split_once('/')?;
        let dai = dai.parse().ok().filter(|d| (1..=32).contains(d))?;
        Some(Self(ip.parse().ok()?, dai))
    }

    pub fn co(self, ip: Ipv4Addr) -> bool {
        let cat = |a: Ipv4Addr| u32::from(a) >> (32 - self.1);
        cat(self.0) == cat(ip)
    }
}

/// Script Netwatch bật tắt luật đưa DNS về nhà. Luật chỉ xét kết nối mới, nên phải dọn kết nối DNS đang mở: máy nào hỏi mãi từ một cổng sẽ
/// kẹt vào máy DNS đã chết dù luật đã tắt. Luật đổi xong chừng một giây mới có hiệu lực nên phải chờ rồi mới dọn (đo trên RouterOS 7.20.5).
fn script_dns(tat: &str) -> String {
    format!(
        ":foreach i in=[/ip/firewall/nat/find comment=\"{NHAN_DNS}\"] do={{ /ip/firewall/nat/set $i disabled={tat} }}; :delay 2s; /ip/firewall/connection/remove \
         [find dst-port=53]"
    )
}

/// Script lịch chạy: mất nhịp thì tắt luật chặn/chờ duyệt và bỏ rate-limit của lease có dấu tốc độ.
pub(crate) fn script_tu_go() -> &'static str {
    ":if ([:len [/ip/firewall/address-list/find list=\"w2a-nhip\"]] = 0) do={ :foreach i in=[/ip/firewall/filter/find (comment=\"w2a: chan may\" or comment=\"w2a: cho duyet\") and !disabled] do={ /ip/firewall/filter/set $i disabled=yes }; :foreach i in=[/ip/dhcp-server/lease/find] do={ :local l [:tostr [/ip/dhcp-server/lease/get $i address-lists]]; :local t [:tostr [/ip/dhcp-server/lease/get $i rate-limit]]; :if (([:typeof [:find $l \"w2a-td-\"]] = \"num\") && ([:len $t] > 0)) do={ /ip/dhcp-server/lease/set $i rate-limit=\"\" } } }"
}

/// Netwatch chờ 90 giây rồi kiểm lại, chỉ tắt luật chờ duyệt và thả địa chỉ của máy vừa xoá.
/// Lịch tự gỡ xử lý riêng luật chặn và tốc độ khi mất nhịp quá 3 phút.
fn script_mo() -> String {
    format!(
        ":delay 90s; :if ([/tool/netwatch/get [find comment=\"{NHAN_CANH}\"] status] = \"down\") do={{ /ip/firewall/filter/set [find \
         comment=\"{}\"] disabled=yes; /ip/firewall/address-list/remove [find comment=\"{NHAN_XOA}\"]; :log warning \"w2a: khong goi duoc may chu, tam mo cong cho duyet\" }}",
        Luat::ChoDuyet.nhan()
    )
}

impl LenhGhi {
    fn cau(&self) -> Vec<String> {
        let id = |m: &MaDong| format!("=.id={}", m.0);
        let dat = |duong: &str, m: &MaDong, bat: bool| vec![duong.into(), id(m), format!("=disabled={}", if bat { "no" } else { "yes" })];
        let giao_thuc = |tcp: bool| format!("=protocol={}", if tcp { "tcp" } else { "udp" });
        let kbit = |n: u32| if n == 0 { "0".to_string() } else { format!("{n}k") };
        match self {
            Self::LeaseTinh(m) => vec!["/ip/dhcp-server/lease/make-static".into(), id(m)],
            Self::LeaseDanhSach(m, ds) => vec!["/ip/dhcp-server/lease/set".into(), id(m), format!("=address-lists={}", ds.join(","))],
            Self::LeaseTocDo(m, t) => {
                let v = t.map_or_else(String::new, |(len, xuong)| format!("{}/{}", kbit(len), kbit(xuong)));
                vec!["/ip/dhcp-server/lease/set".into(), id(m), format!("=rate-limit={v}")]
            }
            Self::LeaseDanhSachTocDo(m, ds, t) => {
                let v = t.map_or_else(String::new, |(len, xuong)| format!("{}/{}", kbit(len), kbit(xuong)));
                vec!["/ip/dhcp-server/lease/set".into(), id(m), format!("=address-lists={}", ds.join(",")), format!("=rate-limit={v}")]
            }
            Self::LeaseTen(m, ten) => vec!["/ip/dhcp-server/lease/set".into(), id(m), format!("=comment={}", sach(ten, 60))],
            Self::LeaseThoiTuChoi(m) => vec!["/ip/dhcp-server/lease/set".into(), id(m), "=block-access=no".into()],
            Self::LeaseXoa(m) => vec!["/ip/dhcp-server/lease/remove".into(), id(m)],
            Self::MayChuDanhSach(m, ds) => vec!["/ip/dhcp-server/set".into(), id(m), format!("=address-lists={}", ds.join(","))],
            Self::CauArpThuong(m) => vec!["/interface/bridge/set".into(), id(m), "=arp=enabled".into()],
            Self::LuatThem(l, truoc) => {
                let mut c = vec![
                    "/ip/firewall/filter/add".into(),
                    "=chain=forward".into(),
                    "=action=reject".into(),
                    "=reject-with=icmp-admin-prohibited".into(),
                    format!("=src-address-list={}", l.danh_sach()),
                    format!("=comment={}", l.nhan()),
                ];
                c.extend(truoc.as_ref().map(|m| format!("=place-before={}", m.0)));
                c
            }
            Self::LuatBat(m) => vec!["/ip/firewall/filter/set".into(), id(m), "=disabled=no".into()],
            Self::LuatXoa(m) => vec!["/ip/firewall/filter/remove".into(), id(m)],
            Self::MucThem { danh_sach, ip, giay, ghi_chu } => vec![
                "/ip/firewall/address-list/add".into(),
                format!("=list={danh_sach}"),
                format!("=address={ip}"),
                format!("=timeout={giay}s"),
                format!("=comment={ghi_chu}"),
            ],
            Self::MucXoa(m) => vec!["/ip/firewall/address-list/remove".into(), id(m)],
            Self::KetNoiXoa(m) => vec!["/ip/firewall/connection/remove".into(), id(m)],
            Self::CanhThem { ip, cong } => vec![
                "/tool/netwatch/add".into(),
                format!("=comment={NHAN_CANH}"),
                format!("=host={ip}"),
                format!("=port={cong}"),
                "=type=http-get".into(),
                // Có trả lời là máy chủ còn sống; trang gốc có thể chuyển hướng.
                "=http-codes=100-499".into(),
                "=interval=30s".into(),
                "=timeout=5s".into(),
                format!("=down-script={}", script_mo()),
            ],
            Self::CanhXoa(m) => vec!["/tool/netwatch/remove".into(), id(m)],
            Self::WgDat(m, bat) => dat("/interface/wireguard/set", m, *bat),
            Self::PeerDat(m, bat) => dat("/interface/wireguard/peers/set", m, *bat),
            Self::DanhDauDat(m, bat) => dat("/ip/firewall/mangle/set", m, *bat),
            Self::NatDat(m, bat) => dat("/ip/firewall/nat/set", m, *bat),
            Self::DnsChuyen { tcp, dns, cong } => vec![
                "/ip/firewall/nat/add".into(),
                "=chain=dstnat".into(),
                "=action=dst-nat".into(),
                format!("=to-addresses={dns}"),
                giao_thuc(*tcp),
                "=dst-port=53".into(),
                format!("=in-interface={cong}"),
                format!("=src-address=!{dns}"),
                format!("=dst-address=!{dns}"),
                "=dst-address-type=!local".into(),
                "=disabled=yes".into(),
                format!("=comment={NHAN_DNS}"),
            ],
            Self::DnsVe { tcp, dns, mang } => vec![
                "/ip/firewall/nat/add".into(),
                "=chain=srcnat".into(),
                "=action=masquerade".into(),
                giao_thuc(*tcp),
                "=dst-port=53".into(),
                format!("=src-address={}/{}", mang.0, mang.1),
                format!("=dst-address={dns}"),
                "=disabled=yes".into(),
                format!("=comment={NHAN_DNS}"),
            ],
            Self::NatXoa(m) => vec!["/ip/firewall/nat/remove".into(), id(m)],
            Self::LichThem => vec![
                "/system/scheduler/add".into(),
                "=name=w2a-tu-go".into(),
                "=interval=1m".into(),
                "=start-time=startup".into(),
                "=policy=read,write".into(),
                format!("=comment={NHAN_LICH}"),
                format!("=on-event={}", script_tu_go()),
            ],
            Self::LichXoa(m) => vec!["/system/scheduler/remove".into(), id(m)],
            Self::NhipGiaHan(m) => vec!["/ip/firewall/address-list/set".into(), id(m), "=timeout=180s".into()],
            Self::CanhDnsThem(dns) => vec![
                "/tool/netwatch/add".into(),
                format!("=comment={NHAN_CANH_DNS}"),
                format!("=host={dns}"),
                "=port=53".into(),
                "=type=tcp-conn".into(),
                "=interval=10s".into(),
                "=timeout=3s".into(),
                "=startup-delay=0s".into(),
                format!("=down-script={}", script_dns("yes")),
                format!("=up-script={}", script_dns("no")),
            ],
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Phien<S> {
    pub async fn ghi(&mut self, lenh: &LenhGhi) -> Result<(), LoiRos> {
        let cau = lenh.cau();
        self.hoi(&cau.iter().map(String::as_str).collect::<Vec<_>>()).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moi_lenh() -> Vec<LenhGhi> {
        let m = || MaDong("*1F".into());
        vec![
            LenhGhi::LeaseTinh(m()), LenhGhi::LeaseDanhSach(m(), vec![QUEN.into()]), LenhGhi::LeaseTocDo(m(), Some((512, 0))),
            LenhGhi::LeaseDanhSachTocDo(m(), vec![QUEN.into(), "w2a-td-512k-0k".into()], Some((512, 0))),
            LenhGhi::LeaseTen(m(), "Điện thoại\n=.id=*2".into()), LenhGhi::LeaseThoiTuChoi(m()), LenhGhi::LeaseXoa(m()),
            LenhGhi::MayChuDanhSach(m(), vec![CHO.into()]), LenhGhi::CauArpThuong(m()), LenhGhi::LuatThem(Luat::ChoDuyet, Some(m())),
            LenhGhi::LuatThem(Luat::Chan, None), LenhGhi::LuatBat(m()), LenhGhi::LuatXoa(m()), LenhGhi::MucThem { danh_sach: CHAN, ip: Ipv4Addr::new(192, 0, 2, 9), giay: 60, ghi_chu: NHAN_XOA },
            LenhGhi::MucXoa(m()), LenhGhi::KetNoiXoa(m()), LenhGhi::CanhThem { ip: Ipv4Addr::new(192, 0, 2, 1), cong: 3031 }, LenhGhi::CanhXoa(m()),
            LenhGhi::WgDat(m(), true), LenhGhi::PeerDat(m(), true), LenhGhi::DanhDauDat(m(), false), LenhGhi::NatDat(m(), true), LenhGhi::NatXoa(m()),
            LenhGhi::DnsChuyen { tcp: false, dns: Ipv4Addr::new(192, 0, 2, 5), cong: "lan".into() },
            LenhGhi::DnsVe { tcp: true, dns: Ipv4Addr::new(192, 0, 2, 5), mang: MangCon(Ipv4Addr::new(192, 0, 2, 0), 24) },
            LenhGhi::CanhDnsThem(Ipv4Addr::new(192, 0, 2, 5)),
            LenhGhi::LichThem, LenhGhi::LichXoa(m()), LenhGhi::NhipGiaHan(m()),
        ]
    }

    #[test]
    fn khong_lenh_nao_dung_toi_quyen_nguoi_dung_hay_khoa_cap_dia_chi() {
        for l in moi_lenh() {
            let c = l.cau();
            let duong = &c[0];
            assert!(
                ["/ip/dhcp-server/", "/interface/bridge/set", "/ip/firewall/filter/", "/ip/firewall/address-list/", "/ip/firewall/connection/remove", "/tool/netwatch/",
                    "/interface/wireguard/set", "/interface/wireguard/peers/set", "/ip/firewall/mangle/set", "/ip/firewall/nat/", "/system/scheduler/add", "/system/scheduler/remove"]
                    .iter().any(|p| duong.starts_with(p)),
                "{duong}"
            );
            // Ba thứ làm điện thoại có WiFi mà mất mạng: không bao giờ được đặt.
            assert!(!c.iter().any(|t| t.contains("static-only") || t.contains("reply-only") || t.contains("block-access=yes")), "{c:?}");
            assert!(c[1..].iter().all(|t| t.starts_with('=') && !t.contains('\n')), "{c:?}");
        }
    }

    #[test]
    fn dai_dia_chi() {
        let m = MangCon::doc("192.0.2.0/25").expect("đúng khuôn");
        assert!(m.co(Ipv4Addr::new(192, 0, 2, 5)) && !m.co(Ipv4Addr::new(192, 0, 2, 200)));
        for s in ["", "192.0.2.0", "192.0.2.0/0", "192.0.2.0/33", "192.0.2/24", "2001:db8::/32"] {
            assert_eq!(MangCon::doc(s), None, "{s}");
        }
    }

    #[test]
    fn ma_dong_chi_nhan_dung_khuon() {
        let h = |s: &str| MaDong::cua(&Hang::from([(".id", s.to_string())]));
        assert!(h("*1F").is_some());
        for s in ["", "*", "1F", "*xyz", "*1 =disabled=yes", "[find]"] {
            assert!(h(s).is_none(), "{s}");
        }
    }

    #[test]
    fn toc_do_ghi_dung_chieu() {
        let c = |t| LenhGhi::LeaseTocDo(MaDong("*1".into()), t).cau()[2].clone();
        assert_eq!((c(Some((512, 20_000))), c(Some((0, 5000))), c(None)), ("=rate-limit=512k/20000k".into(), "=rate-limit=0/5000k".into(), "=rate-limit=".into()));
    }
}
