//! Bonjour(dns_sd)的最小封装,两头共用(docs/mobile.md 第〇节「阶段 2」):
//! - 电脑:`Registration::register` 注册 `_gtree._tcp`(gtree-remote 的 `mdns.rs`),丢掉即注销;
//! - 手机 App:`browse` 浏览 + 解析 + 取地址,只解析名字对得上的那几个(mobile/prototype/native)。
//!
//! 用的是系统自带的 dns_sd(macOS / iOS 的 libSystem 里,跟 mDNSResponder 说话),不引入别的库、不要额外权限:
//! iOS 上浏览要 Info.plist 的 `NSBonjourServices` + 本地网络授权(`NSLocalNetworkUsageDescription`),
//! **不用**需要 `com.apple.developer.networking.multicast` 授权的原始多播。别的平台一律 `Unsupported`。

use std::net::IpAddr;

/// 所有网卡(`kDNSServiceInterfaceIndexAny`)。
pub const ANY: u32 = 0;
/// 只在本机(`kDNSServiceInterfaceIndexLocalOnly`):不出这台机器,测试用。
pub const LOCAL_ONLY: u32 = u32::MAX;

/// 浏览找到的一个服务。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// 实例名(电脑注册的标记;重名时 mDNSResponder 自动改成「名字 (2)」)
    pub name: String,
    /// SRV 指向的主机名(`xxx.local.`)
    pub host: String,
    pub port: u16,
    /// 解析出的地址(IPv4 在前)
    pub addrs: Vec<IpAddr>,
    /// TXT 记录(`k=v`)
    pub txt: Vec<String>,
}

/// 实例名是不是 `want`:一样,或者是被自动改名的「want (2)」。
pub fn name_matches(name: &str, want: &str) -> bool {
    name == want || name.strip_prefix(want).is_some_and(|rest| rest.starts_with(" (") && rest.ends_with(')'))
}

/// TXT 记录的线上格式:每条一个长度字节 + `k=v`(超过 255 字节的条目丢掉)。
pub fn txt_record(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in entries {
        let e = format!("{k}={v}");
        if e.len() <= 255 {
            out.push(e.len() as u8);
            out.extend_from_slice(e.as_bytes());
        }
    }
    out
}

/// 解析 TXT 记录(线上格式 → `k=v` 列表)。
pub fn parse_txt(raw: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let n = raw[i] as usize;
        let end = (i + 1 + n).min(raw.len());
        if n > 0 {
            out.push(String::from_utf8_lossy(&raw[i + 1..end]).into_owned());
        }
        i = end;
    }
    out
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use apple::{browse, interface_of, Registration};

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
mod other {
    use super::*;
    use std::io;
    use std::time::Duration;

    /// 注册着的服务(这个平台没有 Bonjour)。
    pub struct Registration;

    impl Registration {
        pub fn register(_name: &str, _regtype: &str, _port: u16, _txt: &[(&str, &str)], _iface: u32) -> io::Result<Registration> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "no Bonjour on this platform"))
        }
    }

    pub fn browse(_regtype: &str, _wanted: &[String], _timeout: Duration, _iface: u32) -> io::Result<Vec<Found>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "no Bonjour on this platform"))
    }

    pub fn interface_of(_ip: std::net::Ipv4Addr) -> Option<u32> {
        None
    }
}
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub use other::{browse, interface_of, Registration};

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use std::time::Duration;

    #[test]
    fn 名字匹配含自动改名() {
        assert!(name_matches("0123abcd0123abcd", "0123abcd0123abcd"));
        assert!(name_matches("0123abcd0123abcd (2)", "0123abcd0123abcd"));
        assert!(!name_matches("0123abcd0123abcdX", "0123abcd0123abcd"));
        assert!(!name_matches("0123abcd0123abc", "0123abcd0123abcd"));
        assert!(!name_matches("0123abcd0123abcd (2", "0123abcd0123abcd"));
    }

    #[test]
    fn txt_来回() {
        let raw = txt_record(&[("v", "1"), ("x", "")]);
        assert_eq!(raw, b"\x03v=1\x02x=".to_vec());
        assert_eq!(parse_txt(&raw), vec!["v=1".to_string(), "x=".to_string()]);
        // 截断的不越界
        assert_eq!(parse_txt(b"\x09v=1"), vec!["v=1".to_string()]);
        assert!(parse_txt(b"").is_empty());
    }

    /// 本机注册一个只在本机可见的服务(LOCAL_ONLY,不出这台机器),再按名字浏览、解析回来。
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[test]
    fn 本机注册再浏览回来() {
        let name = format!("gtree-test-{}", std::process::id());
        let reg = Registration::register(&name, "_gtreetest._tcp", 45678, &[("v", "1")], LOCAL_ONLY).expect("register");
        let found = browse("_gtreetest._tcp", std::slice::from_ref(&name), Duration::from_secs(5), LOCAL_ONLY).expect("browse");
        let f = found.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("not found: {found:?}"));
        assert_eq!(f.port, 45678);
        assert!(f.txt.contains(&"v=1".to_string()), "{f:?}");
        // 没要的名字不解析
        let none = browse("_gtreetest._tcp", &["nobody".to_string()], Duration::from_millis(800), LOCAL_ONLY).expect("browse");
        assert!(none.is_empty(), "{none:?}");
        drop(reg);
        // 注销之后找不到了
        let gone = browse("_gtreetest._tcp", std::slice::from_ref(&name), Duration::from_millis(800), LOCAL_ONLY).expect("browse");
        assert!(gone.is_empty(), "{gone:?}");
    }
}
