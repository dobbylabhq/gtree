//! 检测本机的 Tailscale:有没有装、连没连上、本机的 tailnet 地址(100.64.0.0/10)和 MagicDNS 名字。
//! Tailscale 自己已经加密,走它不需要中继;gtree 只是把服务也监听在这个地址上。
//!
//! **检测绝不执行 Tailscale.app 里的任何程序**(用户 2026-11-07 定):Mac 上带界面的版本,执行它包里的
//! `Contents/MacOS/Tailscale ip -4` 会把 App 拉起来,App 再按自己的设置连上 VPN —— 用户没打开过 Tailscale,
//! 活动监视器里却多了它的网络扩展。用户没自己打开的应用,gtree 不替他启动 / 连接。所以:
//! 1. 先读网卡(`getifaddrs`,不起进程)找 100.64/10 的地址,有就是在线;
//! 2. 只在已经有地址时,才用**独立安装的**命令行(Homebrew 等,真的二进制,不是 App 包里的、也不是转调 App 的
//!    软链 / 包装脚本,见 [`is_standalone_cli`])拿 MagicDNS 名字,拿不到就只给地址;
//! 3. 没有地址:只看 App / 命令行**在不在**(看路径,不执行),在就是「没连上」,不在就是「没装」。
//!
//! 只在用户选了 Tailscale 方式、或在设置里点「重新检测」时调(gtree-ui `remote::detect_tailscale`)。
//! 拿名字时会起子进程(最多等几秒),别在界面线程里调。

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// 在线:本机的 tailnet 地址,以及 MagicDNS 名字(拿得到的话,不带结尾的点)
    Ready { ip: Ipv4Addr, dns: Option<String> },
    /// 装了,但没连上(没打开 / 没登录)
    NotLoggedIn,
    /// 没找到
    NotInstalled,
}

/// 带界面的 App 可能装的位置(只看在不在,绝不执行里面的程序)
const APPS: [&str; 1] = ["/Applications/Tailscale.app"];

/// 从 Finder / Dock 起的 App 拿到的 PATH 很精简,常见的命令行位置另外看一遍
const EXTRA_BIN_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// 100.64.0.0/10(CGNAT 段,Tailscale 的地址都在这里)
pub fn is_tailnet_ip(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (64..128).contains(&o[1])
}

/// `tailscale status --json` 里 `Self.DNSName`(去掉结尾的点)。没开 MagicDNS 时为空串 → None。
pub fn parse_dns(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let n = v["Self"]["DNSName"].as_str()?.trim_end_matches('.');
    (!n.is_empty()).then(|| n.to_string())
}

/// 一组网卡地址里第一个 tailnet 地址。
pub fn pick_tailnet(addrs: impl IntoIterator<Item = Ipv4Addr>) -> Option<Ipv4Addr> {
    addrs.into_iter().find(|ip| is_tailnet_ip(*ip))
}

/// 本机网卡上所有 IPv4 地址(`getifaddrs`,不起进程)。
#[cfg(unix)]
fn interface_ipv4() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    // SAFETY: getifaddrs 成功后链表归我们,遍历完 freeifaddrs;只读 AF_INET 的 sockaddr_in
    unsafe {
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut head) != 0 {
            return out;
        }
        let mut cur = head;
        while !cur.is_null() {
            let a = (*cur).ifa_addr;
            if !a.is_null() && (*a).sa_family as i32 == libc::AF_INET {
                let sin = &*(a as *const libc::sockaddr_in);
                out.push(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
            }
            cur = (*cur).ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}
#[cfg(not(unix))]
fn interface_ipv4() -> Vec<Ipv4Addr> {
    Vec::new()
}

/// 判断一个 `tailscale` 命令是不是**独立安装**的命令行,能放心执行(纯逻辑,便于测试)。
/// `real` = 解开软链后的真实路径,`head` = 文件开头几个字节。
/// 不能用的:真实路径在某个 `.app` 包里(官方 App 装的软链);脚本(`#!` 开头 —— 官方 App 的「安装命令行」
/// 装的是转调 App 包里程序的包装脚本,执行它一样会把 App 拉起来)。只认真正的可执行文件。
pub fn is_standalone_cli(real: &Path, head: &[u8]) -> bool {
    let in_app = real.components().any(|c| c.as_os_str().to_str().is_some_and(|s| s.to_ascii_lowercase().ends_with(".app")));
    !in_app && !head.starts_with(b"#!")
}

/// PATH(加上常见位置)里所有叫 `tailscale` 的文件,按顺序、去重。只看在不在,不执行。
fn cli_candidates() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend(EXTRA_BIN_DIRS.iter().map(PathBuf::from));
    let mut seen = Vec::new();
    for d in dirs {
        let f = d.join("tailscale");
        if f.is_file() && !seen.contains(&f) {
            seen.push(f);
        }
    }
    seen
}

/// 第一个能放心执行的独立命令行(见 [`is_standalone_cli`])。
fn standalone_cli() -> Option<PathBuf> {
    cli_candidates().into_iter().find(|f| {
        let Ok(real) = std::fs::canonicalize(f) else { return false };
        let mut head = [0u8; 4];
        let n = std::fs::File::open(&real).and_then(|mut h| std::io::Read::read(&mut h, &mut head)).unwrap_or(0);
        is_standalone_cli(&real, &head[..n])
    })
}

/// 装没装(只看路径,不执行任何东西)
fn installed() -> bool {
    APPS.iter().any(|a| Path::new(a).exists())
        || std::env::var_os("HOME").is_some_and(|h| Path::new(&h).join("Applications/Tailscale.app").exists())
        || !cli_candidates().is_empty()
}

/// 跑一个命令,最多等 `wait`;超时杀掉。命令不存在返回 Err(NotFound)。成功才给输出。
fn run(bin: &str, args: &[&str], wait: Duration) -> std::io::Result<Option<String>> {
    let child = Command::new(bin).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(wait) {
        Ok(Ok(o)) if o.status.success() => Ok(Some(String::from_utf8_lossy(&o.stdout).to_string())),
        Ok(_) => Ok(None),
        Err(_) => {
            // SAFETY: 只发信号
            unsafe { libc_kill(pid) };
            Ok(None)
        }
    }
}

#[cfg(unix)]
unsafe fn libc_kill(pid: u32) {
    libc::kill(pid as i32, libc::SIGKILL);
}
#[cfg(not(unix))]
unsafe fn libc_kill(_pid: u32) {}

/// 调试 / 测试:`GTREE_TAILSCALE=missing|loggedout|100.x.y.z[,name]` 直接指定结果。
fn forced() -> Option<State> {
    let v = std::env::var("GTREE_TAILSCALE").ok()?;
    Some(match v.as_str() {
        "missing" => State::NotInstalled,
        "loggedout" => State::NotLoggedIn,
        other => {
            let (ip, dns) = other.split_once(',').map(|(a, b)| (a, Some(b.to_string()))).unwrap_or((other, None));
            State::Ready { ip: ip.parse().ok().filter(|i| is_tailnet_ip(*i))?, dns }
        }
    })
}

pub fn detect() -> State {
    if let Some(s) = forced() {
        return s;
    }
    if let Some(ip) = pick_tailnet(interface_ipv4()) {
        // 已经连上了才问名字;只用独立的命令行,App 包里的绝不碰
        let dns = standalone_cli().and_then(|cli| run(&cli.to_string_lossy(), &["status", "--json"], Duration::from_secs(3)).ok().flatten()).as_deref().and_then(parse_dns);
        return State::Ready { ip, dns };
    }
    if installed() {
        State::NotLoggedIn
    } else {
        State::NotInstalled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析() {
        assert_eq!(parse_dns(r#"{"Self":{"DNSName":"mac.tail1234.ts.net.","HostName":"mac"}}"#).as_deref(), Some("mac.tail1234.ts.net"));
        assert_eq!(parse_dns(r#"{"Self":{"DNSName":""}}"#), None);
        assert_eq!(parse_dns("garbage"), None);
        let ip = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        assert_eq!(pick_tailnet([ip("127.0.0.1"), ip("192.168.1.5"), ip("100.100.1.2")]), Some(ip("100.100.1.2")));
        // 100.64/10 之外的 100.x(普通公网段)不算
        assert_eq!(pick_tailnet([ip("100.63.0.1"), ip("100.128.0.1"), ip("10.0.0.1")]), None);
        assert!(is_tailnet_ip(ip("100.64.0.0")) && is_tailnet_ip(ip("100.127.255.255")));
    }

    #[test]
    fn 转调_app_的命令行不用() {
        let p = Path::new;
        // Homebrew 的真命令行(Mach-O / ELF)
        assert!(is_standalone_cli(p("/opt/homebrew/Cellar/tailscale/1.80.0/bin/tailscale"), b"\xcf\xfa\xed\xfe"));
        assert!(is_standalone_cli(p("/usr/local/bin/tailscale"), b"\x7fELF"));
        // 官方 App 装的软链:解开后在 App 包里
        assert!(!is_standalone_cli(p("/Applications/Tailscale.app/Contents/MacOS/Tailscale"), b"\xcf\xfa\xed\xfe"));
        assert!(!is_standalone_cli(p("/Users/x/Applications/Tailscale.APP/Contents/MacOS/Tailscale"), b"\xcf\xfa"));
        // 官方 App 的「安装命令行」装的包装脚本
        assert!(!is_standalone_cli(p("/usr/local/bin/tailscale"), b"#!/bin/sh\n/Applications/Tailscale.app/Contents/MacOS/Tailscale \"$@\"\n"));
        assert!(!is_standalone_cli(p("/usr/local/bin/tailscale"), b"#!"));
        // 读不出内容(空文件)不当脚本,但路径仍要过 .app 检查
        assert!(is_standalone_cli(p("/opt/homebrew/bin/tailscale"), b""));
    }

    #[test]
    fn 读网卡不起进程() {
        // 本机至少有回环地址;只验证 getifaddrs 能读出东西(不依赖 Tailscale 在不在)
        assert!(interface_ipv4().contains(&Ipv4Addr::LOCALHOST));
    }

    #[test]
    fn 命令不存在是错误_不是没登录() {
        assert!(run("/nonexistent/tailscale-xyz", &["ip"], Duration::from_secs(1)).is_err());
    }

    /// 本机实测(手动):`cargo test -p gtree-remote --lib tailscale::tests::本机检测 -- --ignored --nocapture`,
    /// 前后用 `ps -axo pid,command | grep -i tailscale` 对比,不该多出任何 Tailscale 进程。
    #[test]
    #[ignore]
    fn 本机检测() {
        println!("tailscale: {:?}", detect());
    }
}
