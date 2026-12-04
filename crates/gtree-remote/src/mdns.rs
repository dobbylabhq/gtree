//! 局域网自动发现(Bonjour / mDNS,docs/mobile.md 第〇节「阶段 2」):电脑开着「局域网」这条路时注册 `_gtree._tcp`,
//! 手机 App 局域网地址连不上(电脑 DHCP 换了 IP)时浏览几秒,找到自己那台电脑的新地址 —— 不用中继、不用重新扫码。
//!
//! **广播出去的只有一个短标记**:实例名 = `HMAC-SHA256(连接码, "gtree-mdns v1")` 前 8 字节十六进制,TXT 只有 `v=1`。
//! 不放电脑名、不放连接码;只有拿着连接码(配过对)的手机认得出是哪台。换连接码标记跟着变。
//! 发现出来的地址只是「去哪试」的线索:连上照样走连接码握手、电脑签名、设备签名。
//!
//! 注册在后台线程里做(dns_sd 要和 mDNSResponder 来回一次,界面线程上不等),停的时候也不等。

use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// 服务类型(手机 App 的 Info.plist `NSBonjourServices` 里写的同一个)。
pub const SERVICE: &str = "_gtree._tcp";
const MARKER_INFO: &[u8] = b"gtree-mdns v1";

/// 由连接码单向算出的标记(16 个十六进制字符)。手机 `remote/mdns.ts` 的 `mdnsMarker` 必须一致(`mdns-vectors.json` 对拍)。
pub fn marker(code: &str) -> String {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(code.as_bytes()).expect("HMAC 接受任意长度密钥");
    m.update(MARKER_INFO);
    hex::encode(&m.finalize().into_bytes()[..8])
}

/// 固定向量(手机端 `remote/mdns.test.mjs` 逐项对拍)。
pub fn vectors() -> serde_json::Value {
    let codes = ["0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "the-code", ""];
    serde_json::json!({
        "description": "局域网发现标记的固定向量(gtree-remote mdns.rs 生成,手机端 mdns.ts 必须逐项一致)",
        "info": String::from_utf8_lossy(MARKER_INFO),
        "cases": codes.iter().map(|c| serde_json::json!({ "code": c, "marker": marker(c) })).collect::<Vec<_>>(),
    })
}

/// 正在广播的服务:活着就一直广播,丢掉即注销(在后台线程里释放,不等)。
pub struct Advert {
    slot: Arc<Mutex<Option<gtree_dnssd::Registration>>>,
    cancelled: Arc<AtomicBool>,
}

impl Advert {
    /// 在 `ip` 所在的那块网卡上注册(服务只听这个地址:别的网卡上的人解析到别的地址也连不上)。
    /// `GTREE_MDNS=0` 不广播;`GTREE_MDNS_LOCAL=1`(测试)只在本机可见。不支持的平台什么都不做。
    pub fn start(code: &str, ip: Ipv4Addr, port: u16) -> Option<Advert> {
        if std::env::var("GTREE_MDNS").is_ok_and(|v| v.trim() == "0") {
            return None;
        }
        let local = std::env::var("GTREE_MDNS_LOCAL").is_ok_and(|v| v.trim() == "1");
        let name = marker(code);
        let slot: Arc<Mutex<Option<gtree_dnssd::Registration>>> = Arc::default();
        let cancelled = Arc::new(AtomicBool::new(false));
        let (s, c) = (slot.clone(), cancelled.clone());
        let spawned = std::thread::Builder::new().name("gtree-mdns".into()).spawn(move || {
            let iface = if local { gtree_dnssd::LOCAL_ONLY } else { gtree_dnssd::interface_of(ip).unwrap_or(gtree_dnssd::ANY) };
            match gtree_dnssd::Registration::register(&name, SERVICE, port, &[("v", "1")], iface) {
                Ok(r) => {
                    let mut g = s.lock().unwrap_or_else(|e| e.into_inner());
                    // 注册回来之前已经停了:直接丢掉(注销)
                    if !c.load(Ordering::SeqCst) {
                        tracing::info!(port, iface, "remote: bonjour {SERVICE} registered");
                        *g = Some(r);
                    }
                }
                Err(e) => tracing::warn!("remote: bonjour register failed: {e}"),
            }
        });
        spawned.ok().map(|_| Advert { slot, cancelled })
    }
}

impl Drop for Advert {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let r = self.slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(r) = r {
            // 释放只是关一条到 mDNSResponder 的 socket,很快;仍放到后台,界面线程上不碰
            let _ = std::thread::Builder::new().name("gtree-mdns-stop".into()).spawn(move || drop(r));
            tracing::info!("remote: bonjour {SERVICE} unregistered");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 向量文件:`GTREE_MDNS_VECTORS_OUT=<路径> cargo test -p gtree-remote mdns::tests::固定向量` 重新生成。
    #[test]
    fn 固定向量() {
        let v = vectors();
        if let Ok(out) = std::env::var("GTREE_MDNS_VECTORS_OUT") {
            std::fs::write(out, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
        }
        // 钉死:改了算法要重新生成向量并同步手机端
        assert_eq!(marker("the-code"), "d8ee0985ec839c0e");
        // 和仓库里手机端用的那份一致
        let committed: serde_json::Value = serde_json::from_str(include_str!("../../../mobile/prototype/remote/mdns-vectors.json")).unwrap();
        assert_eq!(committed, v, "mobile/prototype/remote/mdns-vectors.json 过期了:用 GTREE_MDNS_VECTORS_OUT 重新生成");
    }

    #[test]
    fn 换连接码标记跟着变_不含连接码() {
        let a = marker("aaaa");
        let b = marker("aaab");
        assert_ne!(a, b);
        assert!(!a.contains("aaaa"));
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }

    /// 只在本机可见地注册(LOCAL_ONLY,不出这台机器),浏览得到;丢掉后浏览不到。
    #[cfg(target_os = "macos")]
    #[test]
    fn 注册与注销() {
        std::env::set_var("GTREE_MDNS_LOCAL", "1");
        let code = format!("test-{}", std::process::id());
        let ad = Advert::start(&code, Ipv4Addr::LOCALHOST, 45999).expect("advert");
        let want = vec![marker(&code)];
        let mut found = Vec::new();
        for _ in 0..20 {
            found = gtree_dnssd::browse(SERVICE, &want, std::time::Duration::from_millis(500), gtree_dnssd::LOCAL_ONLY).unwrap();
            if !found.is_empty() {
                break;
            }
        }
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].port, 45999);
        assert_eq!(found[0].txt, vec!["v=1".to_string()]);
        drop(ad);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let gone = gtree_dnssd::browse(SERVICE, &want, std::time::Duration::from_millis(800), gtree_dnssd::LOCAL_ONLY).unwrap();
        assert!(gone.is_empty(), "{gone:?}");
    }
}
