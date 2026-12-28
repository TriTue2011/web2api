//! Giao thức API của RouterOS (câu gồm các từ có độ dài đứng trước, câu kết thúc bằng từ rỗng), chỉ phần ĐỌC.
//!
//! Chỉ đọc theo cấu tạo: ngoài `/login`, câu gửi đi ở tệp này chỉ dựng được từ [`Lenh`], mà mỗi `Lenh` là một đường `…/print` cùng tập
//! trường được hỏi. Không có hàm nào nhận chuỗi lệnh. Trường ngoài tập (kể cả khi router tự gửi thêm) bị bỏ.
//! Lệnh ghi nằm riêng ở [`ghi`], cũng là một bảng đóng, và chỉ `mikrotik::dieu_khien` dùng.
//! Tài liệu: <https://manual.mikrotik.com/docs/developer-guides/api/>

pub mod ghi;

use std::collections::HashMap;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

/// Trần cho một từ và cho cả câu trả lời của một lệnh. Kiểm TRƯỚC khi cấp bộ nhớ.
const TRAN_TU: usize = 64 * 1024;
const TRAN_TRA_LOI: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lenh {
    Cong,
    KidControl,
    TaiNguyen,
    SucKhoe,
    WireGuard,
    Lease,
    Host,
    MayChuDhcp,
    MangDhcp,
    Cau,
    Luat,
    HangDoi,
    /// Mục của một danh sách địa chỉ; phải nêu tên danh sách, vì danh sách theo quốc gia có thể dài hàng nghìn dòng.
    DanhSach,
    /// Kết nối đang mở của một máy; phải nêu địa chỉ IP.
    KetNoi,
    Canh,
    Ipv6,
    /// Đường ra mặc định, mỗi bảng định tuyến một dòng. Chỉ hỏi `0.0.0.0/0`: router lớn có cả triệu tuyến.
    Tuyen,
    GiaoDienWg,
    /// Luật đánh dấu, để biết máy nào được đưa qua VPN nào.
    DanhDau,
    Nat,
    DnsRouter,
    /// Ai đang đăng nhập router: để biết router thấy máy chủ này ở địa chỉ nào.
    DangNhap,
    /// Lịch chạy tự gỡ giới hạn khi mất nhịp sống.
    Lich,
}

impl Lenh {
    fn dac_ta(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Cong => ("/interface/print", &["name", "running", "disabled", "rx-byte", "tx-byte"]),
            Self::KidControl => ("/ip/kid-control/device/print", &["mac-address", "name", "rate-down", "rate-up"]),
            Self::TaiNguyen => ("/system/resource/print", &["uptime", "cpu-load", "free-memory", "total-memory"]),
            // RouterOS 7 trả mỗi số đo một câu (name/value/type); bản 6 trả một câu có sẵn trường nhiệt độ.
            Self::SucKhoe => ("/system/health/print", &["name", "value", "temperature", "cpu-temperature"]),
            Self::WireGuard => ("/interface/wireguard/peers/print", &[
                ".id", "name", "comment", "public-key", "last-handshake", "disabled", "interface", "endpoint-address", "rx", "tx",
            ]),
            Self::Lease => ("/ip/dhcp-server/lease/print", &[
                ".id", "mac-address", "address", "host-name", "comment", "status", "last-seen", "expires-after", "dynamic", "server",
                "address-lists", "rate-limit", "block-access",
            ]),
            Self::Host => ("/interface/bridge/host/print", &["mac-address", "on-interface", "local"]),
            Self::MayChuDhcp => (
                "/ip/dhcp-server/print",
                &[".id", "name", "interface", "address-pool", "address-lists", "add-arp", "lease-time", "disabled"],
            ),
            Self::MangDhcp => ("/ip/dhcp-server/network/print", &["address", "gateway", "dns-server"]),
            Self::Cau => ("/interface/bridge/print", &[".id", "name", "arp"]),
            Self::Luat => (
                "/ip/firewall/filter/print",
                &[".id", "chain", "action", "comment", "disabled", "dynamic", "src-address-list"],
            ),
            Self::HangDoi => ("/queue/simple/print", &["name", "target", "max-limit", "dynamic", "disabled"]),
            Self::DanhSach => ("/ip/firewall/address-list/print", &[".id", "list", "address", "timeout", "comment", "dynamic", "disabled"]),
            Self::KetNoi => ("/ip/firewall/connection/print", &[".id"]),
            Self::Canh => ("/tool/netwatch/print", &[".id", "comment", "host", "port", "status"]),
            Self::Ipv6 => ("/ipv6/address/print", &["address", "interface", "disabled"]),
            Self::Tuyen => ("/ip/route/print", &["dst-address", "gateway", "active", "disabled", "routing-table"]),
            Self::GiaoDienWg => ("/interface/wireguard/print", &[".id", "name", "disabled"]),
            Self::DanhDau => ("/ip/firewall/mangle/print", &[".id", "action", "new-routing-mark", "out-interface", "dynamic", "disabled"]),
            Self::Nat => ("/ip/firewall/nat/print", &[".id", "out-interface", "comment", "dynamic", "disabled"]),
            Self::DnsRouter => ("/ip/dns/print", &["allow-remote-requests"]),
            Self::DangNhap => ("/user/active/print", &["name", "address"]),
            Self::Lich => ("/system/scheduler/print", &[".id", "name", "comment", "disabled", "interval", "start-time", "policy", "on-event"]),
        }
    }

    /// Trường phải lọc theo khi hỏi lệnh này.
    fn khoa_loc(self) -> Option<&'static str> {
        match self {
            Self::DanhSach => Some("list"),
            Self::KetNoi => Some("src-address"),
            _ => None,
        }
    }

    fn loc_san(self) -> Option<&'static str> {
        (self == Self::Tuyen).then_some("?dst-address=0.0.0.0/0")
    }

    /// Router có thể không có tính năng này: bị từ chối thì coi là «không có», không phải lỗi.
    pub fn tuy_chon(self) -> bool {
        !matches!(self, Self::Cong | Self::TaiNguyen | Self::Lease | Self::Host)
    }
}

pub type Hang = HashMap<&'static str, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoiRos {
    /// `!trap`: router hiểu nhưng không làm. Phiên vẫn dùng tiếp được.
    TuChoi(String),
    /// Kết nối đứt, `!fatal`, hoặc dữ liệu sai khuôn. Phiên này bỏ.
    Dut,
    QuaLon,
    /// RouterOS trước 6.43 đòi kiểu đăng nhập thử thách bằng MD5.
    QuaCu,
}

pub struct Phien<S> {
    s: BufReader<S>,
}

fn ma_do_dai(n: usize, ra: &mut Vec<u8>) {
    let n = u32::try_from(n).unwrap_or(u32::MAX);
    let b = n.to_be_bytes();
    match n {
        0..0x80 => ra.push(b[3]),
        0x80..0x4000 => ra.extend([b[2] | 0x80, b[3]]),
        0x4000..0x20_0000 => ra.extend([b[1] | 0xC0, b[2], b[3]]),
        0x20_0000..0x1000_0000 => ra.extend([b[0] | 0xE0, b[1], b[2], b[3]]),
        _ => ra.extend([0xF0, b[0], b[1], b[2], b[3]]),
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Phien<S> {
    pub fn moi(s: S) -> Self {
        Self { s: BufReader::new(s) }
    }

    async fn doc_tu(&mut self, con_lai: &mut usize) -> Result<String, LoiRos> {
        let dau = self.s.read_u8().await.map_err(|_| LoiRos::Dut)?;
        let (them, cao) = match dau {
            0..0x80 => (0, dau),
            0x80..0xC0 => (1, dau & 0x3F),
            0xC0..0xE0 => (2, dau & 0x1F),
            0xE0..0xF0 => (3, dau & 0x0F),
            0xF0 => (4, 0),
            // Byte điều khiển, tài liệu bảo bỏ kết nối khi gặp.
            _ => return Err(LoiRos::Dut),
        };
        let mut n = usize::from(cao);
        for _ in 0..them {
            n = n << 8 | usize::from(self.s.read_u8().await.map_err(|_| LoiRos::Dut)?);
        }
        if n > TRAN_TU {
            return Err(LoiRos::QuaLon);
        }
        // Từ rỗng cũng tính, để dòng câu rỗng vô tận vẫn chạm trần.
        *con_lai = con_lai.checked_sub(n + 1).ok_or(LoiRos::QuaLon)?;
        let mut b = vec![0; n];
        self.s.read_exact(&mut b).await.map_err(|_| LoiRos::Dut)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }

    /// Gửi một câu rồi đọc tới `!done`. Trả các câu `!re` và giá trị `=ret=` của `!done`.
    async fn hoi(&mut self, cau: &[&str]) -> Result<(Vec<HashMap<String, String>>, Option<String>), LoiRos> {
        let mut gui = Vec::new();
        for t in cau {
            ma_do_dai(t.len(), &mut gui);
            gui.extend(t.as_bytes());
        }
        gui.push(0);
        self.s.write_all(&gui).await.map_err(|_| LoiRos::Dut)?;
        self.s.flush().await.map_err(|_| LoiRos::Dut)?;

        let (mut hang, mut tu_choi, mut con_lai) = (Vec::new(), None, TRAN_TRA_LOI);
        loop {
            let loai = self.doc_tu(&mut con_lai).await?;
            if loai.is_empty() {
                continue;
            }
            let mut truong = HashMap::new();
            loop {
                let t = self.doc_tu(&mut con_lai).await?;
                if t.is_empty() {
                    break;
                }
                if let Some((k, v)) = t.strip_prefix('=').and_then(|t| t.split_once('=')) {
                    truong.insert(k.to_string(), v.to_string());
                }
            }
            match loai.as_str() {
                "!re" => hang.push(truong),
                // Sau `!trap` router vẫn gửi `!done`; đọc hết để câu sau không lẫn.
                "!trap" => tu_choi = Some(super::sach(truong.get("message").map_or("", String::as_str), 120)),
                "!done" => return tu_choi.map_or_else(|| Ok((hang, truong.remove("ret"))), |m| Err(LoiRos::TuChoi(m))),
                "!fatal" => return Err(LoiRos::Dut),
                // `!empty` (bảng rỗng) và loại mới sau này: vẫn có `!done` theo sau.
                _ => {}
            }
        }
    }

    pub async fn dang_nhap(&mut self, ten: &str, mat_khau: &str) -> Result<(), LoiRos> {
        let (_, ret) = self.hoi(&["/login", &format!("=name={ten}"), &format!("=password={mat_khau}")]).await?;
        if ret.is_some() { Err(LoiRos::QuaCu) } else { Ok(()) }
    }

    pub async fn doc(&mut self, lenh: Lenh) -> Result<Vec<Hang>, LoiRos> {
        debug_assert!(lenh.khoa_loc().is_none(), "lệnh này phải lọc");
        self.doc_loc(lenh, lenh.loc_san().map(String::from)).await
    }

    /// Đọc các dòng có trường lọc đúng bằng `gia_tri`.
    pub async fn doc_theo(&mut self, lenh: Lenh, gia_tri: &str) -> Result<Vec<Hang>, LoiRos> {
        let khoa = lenh.khoa_loc().ok_or(LoiRos::Dut)?;
        self.doc_loc(lenh, Some(format!("?{khoa}={gia_tri}"))).await
    }

    async fn doc_loc(&mut self, lenh: Lenh, loc: Option<String>) -> Result<Vec<Hang>, LoiRos> {
        let (duong, truong) = lenh.dac_ta();
        let hoi = format!("=.proplist={}", truong.join(","));
        let cau: Vec<&str> = [duong, &hoi].into_iter().chain(loc.as_deref()).collect();
        let (hang, _) = self.hoi(&cau).await?;
        Ok(hang.into_iter().map(|mut h| truong.iter().filter_map(|k| Some((*k, h.remove(*k)?))).collect()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moi_lenh_chi_doc_va_khong_hoi_bi_mat() {
        for l in [
            Lenh::Cong, Lenh::KidControl, Lenh::TaiNguyen, Lenh::SucKhoe, Lenh::WireGuard, Lenh::Lease, Lenh::Host, Lenh::MayChuDhcp,
            Lenh::MangDhcp, Lenh::Cau, Lenh::Luat, Lenh::HangDoi, Lenh::DanhSach, Lenh::KetNoi, Lenh::Canh, Lenh::Ipv6, Lenh::DangNhap,
            Lenh::Tuyen, Lenh::GiaoDienWg, Lenh::DanhDau, Lenh::Nat, Lenh::DnsRouter,
        ] {
            let (duong, truong) = l.dac_ta();
            assert!(duong.starts_with('/') && duong.ends_with("/print"), "{duong}");
            assert!(!truong.iter().any(|t| t.contains("private") || t.contains("shared") || t.contains("password")), "{duong}");
        }
    }

    #[test]
    fn do_dai_dung_bien_cua_tai_lieu() {
        for (n, ra) in [
            (0, vec![0]), (0x7F, vec![0x7F]), (0x80, vec![0x80, 0x80]), (0x3FFF, vec![0xBF, 0xFF]), (0x4000, vec![0xC0, 0x40, 0]),
            (0x1F_FFFF, vec![0xDF, 0xFF, 0xFF]), (0x20_0000, vec![0xE0, 0x20, 0, 0]), (0x1000_0000, vec![0xF0, 0x10, 0, 0, 0]),
        ] {
            let mut b = Vec::new();
            ma_do_dai(n, &mut b);
            assert_eq!(b, ra, "{n:x}");
        }
    }

    #[tokio::test]
    async fn router_tra_do_dai_khong_lo_thi_dung_som() {
        let (a, mut b) = tokio::io::duplex(4096);
        b.write_all(&[0xF0, 0xFF, 0xFF, 0xFF, 0xFF]).await.expect("ghi");
        assert_eq!(Phien::moi(a).doc(Lenh::Cong).await, Err(LoiRos::QuaLon));
    }
}
