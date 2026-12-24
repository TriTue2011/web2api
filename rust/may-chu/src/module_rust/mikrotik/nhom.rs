//! Nhóm máy, hạn dùng nhờ và việc tự xoá máy lâu không dùng.
//!
//! Máy thuộc nhóm nào, được dùng nhờ tới bao giờ đều ghi trong danh sách riêng của máy trên router; ở đây chỉ giữ cài đặt chung.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::super::routeros::ghi::{CHAN, CHO};
use super::super::routeros::{Hang, Lenh};
use super::dieu_khien::danh_sach_rieng;
use super::{DuLieu, NGAY, chu, dung_sai, mac_chuan};

const DAU: &str = "w2a-n-";
/// Theo sau là phút Unix lúc hết hạn dùng nhờ.
const DAU_HAN: &str = "w2a-han-";
/// Mỗi vòng dọn tối đa ngần này máy: đồng hồ hay dữ liệu sai thì cũng không quét sạch cả nhà trong một lượt.
const TRAN_MOT_VONG: usize = 10;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Nhom {
    pub ma: &'static str,
    pub ten: &'static str,
    /// (tải lên, tải xuống) kbit/s khi chưa ai đổi; 0 là không giới hạn.
    mac_dinh: (u32, u32),
}

pub(super) const NHOM: [Nhom; 6] = [
    Nhom { ma: "chu", ten: "Chủ nhà", mac_dinh: (0, 0) },
    Nhom { ma: "nha", ten: "Người nhà", mac_dinh: (0, 0) },
    Nhom { ma: "khach", ten: "Khách", mac_dinh: (5_000, 20_000) },
    Nhom { ma: "iot", ten: "IoT", mac_dinh: (512, 2_000) },
    Nhom { ma: "camera", ten: "Camera", mac_dinh: (0, 0) },
    Nhom { ma: "nho", ten: "Dùng nhờ", mac_dinh: (2_000, 5_000) },
];

impl Nhom {
    pub fn tim(s: &str) -> Option<&'static Self> {
        NHOM.iter().find(|n| n.ten == s || n.ma == s)
    }

    pub fn cua(h: &Hang) -> Option<&'static Self> {
        danh_sach_rieng(h).iter().find_map(|t| Self::tim(t.strip_prefix(DAU)?))
    }

    /// Các danh sách riêng của một máy vào nhóm này từ lúc `nay`.
    pub fn danh_sach(&self, cd: &CaiDat, nay: i64) -> Vec<String> {
        let han = (self.ma == "nho" && cd.nho_gio > 0).then(|| format!("{DAU_HAN}{}", nay / 60 + i64::from(cd.nho_gio) * 60));
        std::iter::once(format!("{DAU}{}", self.ma)).chain(han).collect()
    }
}

/// Danh sách này nói máy thuộc nhóm nào, tới bao giờ (khác với danh sách nói máy được ra mạng hay không).
pub(super) fn thuoc_nhom(t: &str) -> bool {
    t.starts_with(DAU) || t.starts_with(DAU_HAN)
}

/// Giây Unix lúc hết hạn dùng nhờ.
pub(super) fn het_han_luc(h: &Hang) -> Option<i64> {
    danh_sach_rieng(h).iter().find_map(|t| t.strip_prefix(DAU_HAN)?.parse::<i64>().ok()?.checked_mul(60))
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct CaiDat {
    /// Tốc độ đã đổi của từng nhóm: (tải lên, tải xuống) kbit/s.
    toc_do: BTreeMap<String, (u32, u32)>,
    /// Máy dùng nhờ tự hết hạn sau ngần này giờ; 0 là không hết hạn.
    pub nho_gio: u32,
    /// Tự xoá máy vắng quá số ngày này; 0 là không xoá.
    pub vang_ngay: u32,
    /// Tự xoá máy đang chờ duyệt mà đã rời mạng quá số giờ này; 0 là không xoá.
    pub cho_gio: u32,
    pub vpn_song_song: bool,
    pub vpn_tu_ve: bool,
}

impl Default for CaiDat {
    fn default() -> Self {
        Self { toc_do: BTreeMap::new(), nho_gio: 24, vang_ngay: 0, cho_gio: 0, vpn_song_song: false, vpn_tu_ve: false }
    }
}

impl CaiDat {
    pub fn toc_do(&self, n: &Nhom) -> (u32, u32) {
        self.toc_do.get(n.ma).copied().unwrap_or(n.mac_dinh)
    }

    pub fn dat_toc_do(&mut self, n: &Nhom, len_xuong: (u32, u32)) {
        self.toc_do.insert(n.ma.into(), len_xuong);
    }
}

/// Việc dọn tới hạn: (máy hết giờ dùng nhờ, máy lâu không dùng). Máy bị chặn thì để yên, kẻo xoá xong nó vào lại như máy mới.
pub(super) fn toi_han(d: &DuLieu, cd: &CaiDat, nay: i64) -> (Vec<String>, Vec<String>) {
    let (mut het, mut xoa) = (Vec::new(), Vec::new());
    for h in d.hang(Lenh::Lease) {
        let ds = danh_sach_rieng(h);
        let co = |t: &str| ds.iter().any(|x| x == t);
        let Some(mac) = mac_chuan(chu(h, "mac-address")).filter(|_| !co(CHAN)) else { continue };
        if het_han_luc(h).is_some_and(|t| t <= nay) {
            het.push(mac);
            continue;
        }
        let vang = d.thay_cuoi.get(&mac).map_or(0, |t| nay - t);
        let qua = |so: u32, moi: i64| so > 0 && vang > i64::from(so) * moi;
        let cua_minh = !dung_sai(h, "dynamic") && ds.iter().any(|t| t.starts_with("w2a-"));
        if cua_minh && !d.dang_noi.contains(&mac) && (qua(cd.vang_ngay, NGAY) || co(CHO) && qua(cd.cho_gio, 3600)) {
            xoa.push(mac);
        }
    }
    het.truncate(TRAN_MOT_VONG);
    xoa.truncate(TRAN_MOT_VONG);
    (het, xoa)
}
