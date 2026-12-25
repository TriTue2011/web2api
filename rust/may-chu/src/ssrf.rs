//! Kiểm tra chống SSRF và phân giải/ghim IP cho module từ xa.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

fn la_ipv4_hop_le(ip: Ipv4Addr, cho_phep_loopback: bool) -> bool {
    let o = ip.octets();
    // Unspecified (0.0.0.0/8)
    if ip.is_unspecified() || o[0] == 0 {
        return false;
    }
    // Multicast (224.0.0.0/4), broadcast (255.255.255.255), reserved future (240.0.0.0/4)
    if ip.is_multicast() || ip.is_broadcast() || o[0] >= 240 {
        return false;
    }
    // Loopback (127.0.0.0/8)
    if ip.is_loopback() {
        return cho_phep_loopback;
    }
    // Link-local / cloud metadata (169.254.0.0/16)
    if ip.is_link_local() {
        return false;
    }
    // CGNAT (100.64.0.0/10)
    if o[0] == 100 && (o[1] & 0b1100_0000) == 64 {
        return false;
    }
    // IETF protocol assignments 192.0.0.0/24 và BENCHMARK 198.18.0.0/15 hay DOCUMENTATION
    if ip.is_documentation()
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
    {
        return false;
    }
    // Cho phép RFC 1918 (10/8, 172.16/12, 192.168/16) và IP công cộng.
    true
}

fn la_ipv4_cong_khai_hop_le(ip: Ipv4Addr, cho_phep_loopback: bool) -> bool {
    if !la_ipv4_hop_le(ip, cho_phep_loopback) {
        return false;
    }
    if ip.is_loopback() {
        return cho_phep_loopback;
    }
    // Chặn dải nội bộ RFC 1918 (10/8, 172.16/12, 192.168/16)
    !ip.is_private()
}

fn la_ipv6_hop_le(ip: Ipv6Addr, cho_phep_loopback: bool) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return la_ipv4_hop_le(v4, cho_phep_loopback);
    }

    let seg = ip.segments();
    let oct = ip.octets();

    // 6to4 (2002::/16): nhúng IPv4 ở byte 2..6
    if seg[0] == 0x2002 {
        let v4 = Ipv4Addr::new(oct[2], oct[3], oct[4], oct[5]);
        if !la_ipv4_hop_le(v4, cho_phep_loopback) {
            return false;
        }
    }

    // Teredo (2001:0000::/32): nhúng server IPv4 (byte 4..8) và client IPv4 đảo bit (byte 12..16)
    if seg[0] == 0x2001 && seg[1] == 0x0000 {
        let server_v4 = Ipv4Addr::new(oct[4], oct[5], oct[6], oct[7]);
        let client_v4 = Ipv4Addr::new(
            oct[12] ^ 0xff,
            oct[13] ^ 0xff,
            oct[14] ^ 0xff,
            oct[15] ^ 0xff,
        );
        if !la_ipv4_hop_le(server_v4, cho_phep_loopback)
            || !la_ipv4_hop_le(client_v4, cho_phep_loopback)
        {
            return false;
        }
    }

    if ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    if ip.is_loopback() {
        return cho_phep_loopback;
    }
    // Link-local fe80::/10
    if (seg[0] & 0xffc0) == 0xfe80 {
        return false;
    }
    // IPv4-compatible ::/96 lỗi thời
    if seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0 {
        return false;
    }
    // Documentation 2001:db8::/32
    if seg[0] == 0x2001 && seg[1] == 0x0db8 {
        return false;
    }

    // ULA fc00::/7 và IPv6 định tuyến công cộng
    let la_ula = (oct[0] & 0xfe) == 0xfc;
    let la_global_unicast = (seg[0] & 0xe000) == 0x2000;
    la_ula || la_global_unicast
}

fn la_ipv6_cong_khai_hop_le(ip: Ipv6Addr, cho_phep_loopback: bool) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return la_ipv4_cong_khai_hop_le(v4, cho_phep_loopback);
    }

    let seg = ip.segments();
    let oct = ip.octets();

    // 6to4 (2002::/16): nhúng IPv4 ở byte 2..6
    if seg[0] == 0x2002 {
        let v4 = Ipv4Addr::new(oct[2], oct[3], oct[4], oct[5]);
        if !la_ipv4_cong_khai_hop_le(v4, cho_phep_loopback) {
            return false;
        }
    }

    // Teredo (2001:0000::/32): nhúng server IPv4 (byte 4..8) và client IPv4 đảo bit (byte 12..16)
    if seg[0] == 0x2001 && seg[1] == 0x0000 {
        let server_v4 = Ipv4Addr::new(oct[4], oct[5], oct[6], oct[7]);
        let client_v4 = Ipv4Addr::new(
            oct[12] ^ 0xff,
            oct[13] ^ 0xff,
            oct[14] ^ 0xff,
            oct[15] ^ 0xff,
        );
        if !la_ipv4_cong_khai_hop_le(server_v4, cho_phep_loopback)
            || !la_ipv4_cong_khai_hop_le(client_v4, cho_phep_loopback)
        {
            return false;
        }
    }

    if ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    if ip.is_loopback() {
        return cho_phep_loopback;
    }
    // Link-local fe80::/10
    if (seg[0] & 0xffc0) == 0xfe80 {
        return false;
    }
    // IPv4-compatible ::/96 lỗi thời
    if seg[0] == 0 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0 {
        return false;
    }
    // Documentation 2001:db8::/32
    if seg[0] == 0x2001 && seg[1] == 0x0db8 {
        return false;
    }
    // Chặn ULA fc00::/7; chỉ cho phép IPv6 định tuyến toàn cầu 2000::/3
    (seg[0] & 0xe000) == 0x2000
}

/// Kiểm tra một địa chỉ IP có được phép kết nối tới cho module từ xa hay không.
pub fn la_ip_hop_le(ip: IpAddr, cho_phep_loopback: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => la_ipv4_hop_le(v4, cho_phep_loopback),
        IpAddr::V6(v6) => la_ipv6_hop_le(v6, cho_phep_loopback),
    }
}

/// Kiểm tra một địa chỉ IP có phải địa chỉ công cộng an toàn cho luồng gửi ra ngoài
/// (chặn cả RFC 1918 `10/8`, `172.16/12`, `192.168/16`, IPv6 ULA `fc00::/7`, link-local, metadata, CGNAT).
pub fn la_ip_cong_khai_hop_le(ip: IpAddr, cho_phep_loopback: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => la_ipv4_cong_khai_hop_le(v4, cho_phep_loopback),
        IpAddr::V6(v6) => la_ipv6_cong_khai_hop_le(v6, cho_phep_loopback),
    }
}

fn tach_url_ssrf(raw: &str) -> Result<(reqwest::Url, String, u16), String> {
    let trimmed = raw.trim();
    let url = reqwest::Url::parse(trimmed)
        .map_err(|e| format!("URL không hợp lệ: {e}"))?;

    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err("URL chỉ chấp nhận giao thức http hoặc https".to_string());
    }

    if !url.username().is_empty() || url.password().is_some() {
        return Err("URL không được chứa tài khoản/mật khẩu (userinfo)".to_string());
    }

    let host_raw = url
        .host_str()
        .ok_or_else(|| "URL thiếu tên máy chủ".to_string())?;
    let host_sach = host_raw.trim_start_matches('[').trim_end_matches(']').to_string();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "URL thiếu cổng hợp lệ".to_string())?;

    Ok((url, host_sach, port))
}

fn kiem_ds_ip_voi_bo_loc<F>(
    host_sach: &str,
    ds_addr: &[std::net::SocketAddr],
    cho_phep_loopback: bool,
    hop_le: F,
) -> Result<IpAddr, String>
where
    F: Fn(IpAddr, bool) -> bool,
{
    if ds_addr.is_empty() {
        return Err(format!("Không tìm thấy địa chỉ IP cho {host_sach}"));
    }

    for addr in ds_addr {
        if !hop_le(addr.ip(), cho_phep_loopback) {
            return Err(format!(
                "Tên máy {host_sach} phân giải ra IP bị chặn ({})",
                addr.ip()
            ));
        }
    }

    Ok(ds_addr[0].ip())
}

async fn kiem_va_phan_giai_url_voi_bo_loc<F>(
    raw: &str,
    cho_phep_loopback: bool,
    hop_le: F,
) -> Result<(reqwest::Url, String, u16, IpAddr), String>
where
    F: Fn(IpAddr, bool) -> bool,
{
    let (url, host_sach, port) = tach_url_ssrf(raw)?;

    if let Ok(ip) = host_sach.parse::<IpAddr>() {
        if !hop_le(ip, cho_phep_loopback) {
            return Err(format!("Địa chỉ IP {ip} bị chặn theo chính sách chống SSRF"));
        }
        return Ok((url, host_sach, port, ip));
    }

    let ds_addr: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host_sach.as_str(), port))
        .await
        .map_err(|e| format!("Không phân giải được tên máy {host_sach}: {e}"))?
        .collect();

    let ip = kiem_ds_ip_voi_bo_loc(&host_sach, &ds_addr, cho_phep_loopback, hop_le)?;
    Ok((url, host_sach, port, ip))
}

/// Kiểm tra URL và phân giải DNS đồng bộ (`ToSocketAddrs`), dùng khi bên gọi tự chạy
/// bên trong `spawn_blocking` để giữ slot đồng thời tới khi phân giải DNS xong thật.
pub fn kiem_va_phan_giai_url_blocking(
    raw: &str,
    cho_phep_loopback: bool,
) -> Result<(reqwest::Url, String, u16, IpAddr), String> {
    let (url, host_sach, port) = tach_url_ssrf(raw)?;

    if let Ok(ip) = host_sach.parse::<IpAddr>() {
        if !la_ip_hop_le(ip, cho_phep_loopback) {
            return Err(format!("Địa chỉ IP {ip} bị chặn theo chính sách chống SSRF"));
        }
        return Ok((url, host_sach, port, ip));
    }

    let ds_addr: Vec<std::net::SocketAddr> =
        std::net::ToSocketAddrs::to_socket_addrs(&(host_sach.as_str(), port))
            .map_err(|e| format!("Không phân giải được tên máy {host_sach}: {e}"))?
            .collect();

    let ip = kiem_ds_ip_voi_bo_loc(&host_sach, &ds_addr, cho_phep_loopback, la_ip_hop_le)?;
    Ok((url, host_sach, port, ip))
}

/// Kiểm tra URL (chỉ `http`/`https`, không userinfo) và phân giải/kiểm tra mọi IP đích.
pub async fn kiem_va_phan_giai_url(
    raw: &str,
    cho_phep_loopback: bool,
) -> Result<(reqwest::Url, String, u16, IpAddr), String> {
    kiem_va_phan_giai_url_voi_bo_loc(raw, cho_phep_loopback, la_ip_hop_le).await
}

/// Kiểm tra URL gửi ra ngoài (chặn thêm mọi IP nội bộ RFC 1918 / ULA) và phân giải/kiểm tra mọi IP đích.
pub async fn kiem_va_phan_giai_url_cong_khai(
    raw: &str,
    cho_phep_loopback: bool,
) -> Result<(reqwest::Url, String, u16, IpAddr), String> {
    kiem_va_phan_giai_url_voi_bo_loc(raw, cho_phep_loopback, la_ip_cong_khai_hop_le).await
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};

    use super::kiem_va_phan_giai_url_blocking;

    #[test]
    fn blocking_kiem_loopback_metadata_scheme_va_userinfo() {
        let (_url, host, port, ip) =
            kiem_va_phan_giai_url_blocking("http://127.0.0.1:8010", true).unwrap();
        assert_eq!(host, "127.0.0.1");
        assert_eq!(port, 8010_u16);
        assert_eq!(ip, IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert!(kiem_va_phan_giai_url_blocking("http://127.0.0.1:8010", false).is_err());

        let (_url_lh, host_lh, port_lh, ip_lh) =
            kiem_va_phan_giai_url_blocking("http://localhost:8010", true).unwrap();
        assert_eq!(host_lh, "localhost");
        assert_eq!(port_lh, 8010_u16);
        assert!(ip_lh.is_loopback());
        assert!(kiem_va_phan_giai_url_blocking("http://localhost:8010", false).is_err());

        assert!(kiem_va_phan_giai_url_blocking("http://169.254.169.254/", true).is_err());
        assert!(kiem_va_phan_giai_url_blocking("http://169.254.169.254/", false).is_err());

        assert!(kiem_va_phan_giai_url_blocking("ftp://example.com", true).is_err());
        assert!(kiem_va_phan_giai_url_blocking("file:///etc/passwd", true).is_err());

        assert!(kiem_va_phan_giai_url_blocking("http://user:pass@127.0.0.1:8010", true).is_err());
    }
}
