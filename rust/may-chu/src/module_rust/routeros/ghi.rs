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

/// Ghi chú của mục giữ địa chỉ cũ của máy vừa bị xoá, tới khi hết hạn thuê.
pub const NHAN_XOA: &str = "w2a: may vua xoa";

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
}

/// Script Netwatch chạy khi không gọi được máy chủ. Chờ 90 giây rồi kiểm lại, để khởi động lại máy chủ không làm mở cổng. Chỉ TẮT luật
/// chờ duyệt và thả địa chỉ của máy vừa xoá; máy bị chặn vẫn bị chặn.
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
        let kbit = |n: u32| if n == 0 { "0".to_string() } else { format!("{n}k") };
        match self {
            Self::LeaseTinh(m) => vec!["/ip/dhcp-server/lease/make-static".into(), id(m)],
            Self::LeaseDanhSach(m, ds) => vec!["/ip/dhcp-server/lease/set".into(), id(m), format!("=address-lists={}", ds.join(","))],
            Self::LeaseTocDo(m, t) => {
                let v = t.map_or_else(String::new, |(len, xuong)| format!("{}/{}", kbit(len), kbit(xuong)));
                vec!["/ip/dhcp-server/lease/set".into(), id(m), format!("=rate-limit={v}")]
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
            LenhGhi::LeaseTen(m(), "Điện thoại\n=.id=*2".into()), LenhGhi::LeaseThoiTuChoi(m()), LenhGhi::LeaseXoa(m()),
            LenhGhi::MayChuDanhSach(m(), vec![CHO.into()]), LenhGhi::CauArpThuong(m()), LenhGhi::LuatThem(Luat::ChoDuyet, Some(m())),
            LenhGhi::LuatThem(Luat::Chan, None), LenhGhi::LuatBat(m()), LenhGhi::LuatXoa(m()), LenhGhi::MucThem { danh_sach: CHAN, ip: Ipv4Addr::new(192, 0, 2, 9), giay: 60, ghi_chu: NHAN_XOA },
            LenhGhi::MucXoa(m()), LenhGhi::KetNoiXoa(m()), LenhGhi::CanhThem { ip: Ipv4Addr::new(192, 0, 2, 1), cong: 3031 }, LenhGhi::CanhXoa(m()),
        ]
    }

    #[test]
    fn khong_lenh_nao_dung_toi_quyen_nguoi_dung_hay_khoa_cap_dia_chi() {
        for l in moi_lenh() {
            let c = l.cau();
            let duong = &c[0];
            assert!(
                ["/ip/dhcp-server/", "/interface/bridge/set", "/ip/firewall/filter/", "/ip/firewall/address-list/", "/ip/firewall/connection/remove", "/tool/netwatch/"]
                    .iter().any(|p| duong.starts_with(p)),
                "{duong}"
            );
            // Ba thứ làm điện thoại có WiFi mà mất mạng: không bao giờ được đặt.
            assert!(!c.iter().any(|t| t.contains("static-only") || t.contains("reply-only") || t.contains("block-access=yes")), "{c:?}");
            assert!(c[1..].iter().all(|t| t.starts_with('=') && !t.contains('\n')), "{c:?}");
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
