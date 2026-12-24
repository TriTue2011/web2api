//! Tìm những cài đặt trên router làm điện thoại có WiFi mà không có mạng. Chỉ đọc.
//!
//! Từng mục đều đã tái hiện trên RouterOS 7.20.5: cài đặt nằm trên router nên phần mềm đặt ra nó tắt rồi thì lỗi vẫn còn.

use super::super::routeros::{Hang, Lenh};
use super::{DuLieu, chu, dung_sai, giay, sach, ten_lease};

pub(super) struct CanhBao {
    pub ma: &'static str,
    pub chu: String,
    /// Lệnh gõ trên router để sửa; rỗng nếu phải tự chọn cách sửa.
    pub lenh: String,
}

const TEN_TOI_DA: usize = 6;

/// Hạn thuê ngắn hơn mức này thì điện thoại ngủ một lúc là quá hạn.
const HAN_THUE_NGAN: u64 = 10 * 60;

fn ke_ten(ds: &[String]) -> String {
    let them = ds.len().saturating_sub(TEN_TOI_DA);
    let dau = ds.iter().take(TEN_TOI_DA).map(|t| format!("«{t}»")).collect::<Vec<_>>().join(", ");
    if them > 0 { format!("{dau} và {them} máy nữa") } else { dau }
}

/// Luật đang chặn đường ra của máy trong một danh sách địa chỉ: tên danh sách. Danh sách phủ định (`!x`) là «mọi máy trừ x», không tính.
pub(super) fn danh_sach_bi_chan(luat: &[Hang]) -> Vec<String> {
    let mut ra: Vec<String> = luat
        .iter()
        .filter(|h| chu(h, "chain") == "forward" && matches!(chu(h, "action"), "drop" | "reject") && !dung_sai(h, "disabled"))
        .map(|h| chu(h, "src-address-list").to_string())
        .filter(|t| !t.is_empty() && !t.starts_with('!'))
        .collect();
    ra.sort();
    ra.dedup();
    ra
}

pub(super) fn soi(d: &DuLieu) -> Vec<CanhBao> {
    let mut ra = Vec::new();
    let lease = d.hang(Lenh::Lease);
    let may_o = |ip: &str| lease.iter().find(|h| !ip.is_empty() && chu(h, "address") == ip);
    let trich = |s: &str| s.replace(['"', '\\', '$'], "");

    for s in d.hang(Lenh::MayChuDhcp).iter().filter(|s| !dung_sai(s, "disabled")) {
        let (ten, cong) = (sach(chu(s, "name"), 40), sach(chu(s, "interface"), 40));
        let han = giay(chu(s, "lease-time"));
        if d.hang(Lenh::Cau).iter().any(|c| chu(c, "name") == chu(s, "interface") && chu(c, "arp") == "reply-only") {
            ra.push(CanhBao {
                ma: "arp_reply_only",
                chu: format!(
                    "Cổng LAN «{cong}» đang để ARP kiểu «reply-only»: điện thoại ngủ quá hạn thuê địa chỉ ({}), hoặc vừa bị xoá khỏi bảng cấp \
                     địa chỉ, thì vẫn có WiFi mà không có mạng cho tới khi tắt bật WiFi.",
                    sach(chu(s, "lease-time"), 20)
                ),
                lenh: format!("/interface/bridge/set [find name=\"{}\"] arp=enabled", trich(&cong)),
            });
        }
        if chu(s, "address-pool") == "static-only" {
            ra.push(CanhBao {
                ma: "chi_cap_may_da_khai",
                chu: format!(
                    "Máy chủ DHCP «{ten}» chỉ cấp địa chỉ cho máy đã khai. iPhone và Android tự đổi địa chỉ MAC thì không được cấp, máy tự \
                     ngắt WiFi. Hãy trỏ lại về một dải địa chỉ, rồi dùng «Máy lạ phải chờ duyệt» nếu cần chặn người lạ."
                ),
                lenh: String::new(),
            });
        }
        if let Some(g) = han.filter(|g| *g < HAN_THUE_NGAN) {
            ra.push(CanhBao {
                ma: "han_thue_ngan",
                chu: format!("Máy chủ DHCP «{ten}» cho thuê địa chỉ chỉ {} phút: điện thoại ngủ một lúc là quá hạn.", g.div_ceil(60)),
                lenh: format!("/ip/dhcp-server/set [find name=\"{}\"] lease-time=1d", trich(&ten)),
            });
        }
    }

    for h in d.hang(Lenh::MangDhcp) {
        let (dns, router) = (sach(chu(h, "dns-server"), 40), sach(chu(h, "gateway"), 20));
        if dns.contains(',') || super::duong_ra::may_dns(std::slice::from_ref(h)).is_none() {
            continue;
        }
        // Chỉ gợi ý dùng router làm máy thứ hai khi nó đang trả lời DNS sẵn: tự mở cho router trả lời có thể mở luôn ra Internet.
        let co_san = d.hang(Lenh::DnsRouter).iter().any(|r| dung_sai(r, "allow-remote-requests"));
        ra.push(CanhBao {
            ma: "mot_may_dns",
            chu: format!("Cả nhà chỉ có một máy DNS ({dns}). Máy đó tắt thì điện thoại vẫn có WiFi mà báo không có Internet; nên phát thêm máy DNS thứ hai."),
            lenh: if co_san { format!("/ip/dhcp-server/network/set [find dns-server=\"{0}\"] dns-server={0},{router}", trich(&dns)) } else { String::new() },
        });
    }

    let tu_choi: Vec<String> = lease.iter().filter(|h| dung_sai(h, "block-access")).map(ten_lease).collect();
    if !tu_choi.is_empty() {
        ra.push(CanhBao {
            ma: "tu_choi_dia_chi",
            chu: format!("Router đang từ chối cấp địa chỉ cho {} máy: {}. Máy bị vậy tự ngắt WiFi.", tu_choi.len(), ke_ten(&tu_choi)),
            lenh: String::new(),
        });
    }

    for (danh_sach, muc) in d.danh_sach.iter().filter(|(t, _)| !t.starts_with("w2a-")) {
        let bi: Vec<String> = muc.iter().filter(|m| !dung_sai(m, "disabled")).filter_map(|m| may_o(chu(m, "address"))).map(ten_lease).collect();
        if !bi.is_empty() {
            ra.push(CanhBao {
                ma: "chan_theo_ip",
                chu: format!(
                    "Danh sách chặn «{}» đang chặn {} máy theo địa chỉ IP: {}. Địa chỉ đổi chủ thì máy khác bị chặn oan.",
                    sach(danh_sach, 40),
                    bi.len(),
                    ke_ten(&bi)
                ),
                lenh: format!("/ip/firewall/address-list/print where list=\"{}\"", trich(danh_sach)),
            });
        }
    }

    // Hàng đợi đặt tay cho đúng một địa chỉ: địa chỉ đổi chủ thì máy khác bị bóp tốc độ.
    let bop: Vec<String> = d
        .hang(Lenh::HangDoi)
        .iter()
        .filter(|q| !dung_sai(q, "dynamic") && !dung_sai(q, "disabled"))
        .filter_map(|q| may_o(chu(q, "target").strip_suffix("/32")?).map(|h| format!("{} ({})", ten_lease(h), sach(chu(q, "max-limit"), 30))))
        .collect();
    if !bop.is_empty() {
        ra.push(CanhBao {
            ma: "bop_toc_do_theo_ip",
            chu: format!("{} máy đang bị giới hạn tốc độ theo địa chỉ IP: {}. Địa chỉ đổi chủ thì máy khác bị chậm oan.", bop.len(), ke_ten(&bop)),
            lenh: "/queue/simple/print where !dynamic".into(),
        });
    }
    ra
}
