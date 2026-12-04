//! 局域网地址:只在局域网接口上监听,不碰公网接口。

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

/// 局域网(含 Tailscale 的 CGNAT 段)、回环、链路本地:允许连进来的来源。
pub fn is_private(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private() || ip.is_loopback() || ip.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]))
}

/// 来源地址能不能连(只认私有网段;IPv6 只认回环,本服务只监听 IPv4)。
pub fn peer_allowed(addr: &SocketAddr) -> bool {
    match addr.ip() {
        IpAddr::V4(v4) => is_private(v4),
        IpAddr::V6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(is_private),
    }
}

/// 这台电脑在局域网里的地址。按「对外发包会走哪块网卡」取(UDP connect 不发包),
/// 离线时退回常见的 Wi-Fi / 网线接口。拿到的不是私有地址(直接插公网)就当没有。
pub fn lan_ip() -> Option<Ipv4Addr> {
    let routed = UdpSocket::bind("0.0.0.0:0").ok().and_then(|s| {
        s.connect("192.0.2.1:9").ok()?;
        match s.local_addr().ok()?.ip() {
            IpAddr::V4(v4) => Some(v4),
            _ => None,
        }
    });
    let found = routed.filter(|ip| is_private(*ip) && !ip.is_loopback()).or_else(|| {
        ["en0", "en1", "en2"].iter().find_map(|i| {
            let out = std::process::Command::new("ipconfig").args(["getifaddr", i]).output().ok()?;
            String::from_utf8_lossy(&out.stdout).trim().parse::<Ipv4Addr>().ok()
        })
    });
    found.filter(|ip| is_private(*ip) && !ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 私有网段() {
        for ok in ["192.168.1.5", "10.0.0.2", "172.16.3.4", "172.31.255.1", "169.254.1.1", "127.0.0.1", "100.64.0.1", "100.127.1.1"] {
            assert!(is_private(ok.parse().unwrap()), "{ok}");
        }
        for no in ["8.8.8.8", "172.32.0.1", "100.63.0.1", "100.128.0.1", "1.1.1.1"] {
            assert!(!is_private(no.parse().unwrap()), "{no}");
        }
    }

    #[test]
    fn 来源检查() {
        assert!(peer_allowed(&"192.168.1.9:5000".parse().unwrap()));
        assert!(!peer_allowed(&"203.0.113.9:5000".parse().unwrap()));
        assert!(peer_allowed(&"[::1]:5000".parse().unwrap()));
        assert!(!peer_allowed(&"[2001:db8::1]:5000".parse().unwrap()));
    }
}
