//! iOS App 的推送(阶段 3,方案见 docs/mobile-push-plan.md):电脑这头。
//!
//! App 收不了 Web Push,APNs 的密钥又不能发到每台电脑上,所以电脑把推送交给**推送转发服务**(`push-relay/`,
//! 默认 `https://push.dobbylab.com`,可以自建),由它转给 APNs:
//!
//! - 手机自己去转发服务注册,拿到一张**票**(设备令牌 + 这台电脑的公钥,转发服务的密钥加密;电脑解不开),
//!   连同**推送密钥** `k_push`(手机生成的 32 字节)和「票是哪个转发服务签的」经加密通道交给电脑 —— 存在设备表里([`AppPush`])。
//! - 推送时:内容(和 Web Push 同一份 [`crate::notify::payload`])用 `k_push` 加密成 `e`
//!   (`nonce(12) ‖ ChaCha20-Poly1305(k_push, 明文, aad = "gtree-push-e v1")`),和票、时间戳一起 POST 到
//!   `<转发服务>/v1/push`,头里带电脑 Ed25519 身份(`~/.gtree/remote-host-key`)对请求体原字节的签名
//!   (`X-Gtree-Sig = base64url(Ed25519("gtree-push v1\n" ‖ 请求体))`)。
//! - 转发服务回 410(票过期 / 设备令牌作废)→ [`ApnsError::Gone`],调用方删掉这张票,和 Web Push 的 Gone 一样。
//!
//! 转发服务地址是手机给的、不可信:只往 https 的域名发(不收 IP、端口、内网名字),连之前再查一遍解析出来的地址是公网的
//! ([`allowed_relay`]、[`public_ip`]),免得被拿来让电脑去请求内网。请求体、签名的格式和 `push-relay/test/vectors.json` 逐项对拍。

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand_core::{OsRng, RngCore};

use crate::ident::HostKey;

/// 默认的转发服务(DobbyLab 部署;App Store 版的 App 只能用它,自己签名的 App 可以自建)
pub const DEFAULT_RELAY: &str = "https://push.dobbylab.com";
pub const E_AAD: &[u8] = b"gtree-push-e v1";
pub const SIG_PREFIX: &[u8] = b"gtree-push v1\n";
/// 密文最长 2048 字节(转发服务的上限),减去 nonce 12 和标签 16
pub const MAX_PLAIN: usize = 2048 - 28;
/// 票的 base64url 最长多少字符(和转发服务一致)
pub const MAX_TICKET: usize = 1024;
/// 票的有效期最长 30 天;手机报的 `exp` 超过「现在 + 31 天」当作不对
pub const MAX_TICKET_TTL: u64 = 31 * 24 * 3600;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub enum ApnsError {
    /// 手机交上来的不合规(字段缺 / 格式不对 / 转发服务地址不收)
    Bad(&'static str),
    TooLarge,
    /// 票过期 / 设备令牌作废(转发服务回 410):调用方删掉这张票
    Gone,
    /// 转发服务限流(429)
    Limited,
    /// 转发服务拒了 / APNs 出错(其余非 2xx)
    Rejected(u16),
    Io(std::io::Error),
}

impl std::fmt::Display for ApnsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApnsError::Bad(w) => write!(f, "bad app push registration: {w}"),
            ApnsError::TooLarge => f.write_str("payload too large"),
            ApnsError::Gone => f.write_str("ticket gone"),
            ApnsError::Limited => f.write_str("rate limited"),
            ApnsError::Rejected(c) => write!(f, "push relay rejected: {c}"),
            ApnsError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ApnsError {}

impl From<std::io::Error> for ApnsError {
    fn from(e: std::io::Error) -> Self {
        ApnsError::Io(e)
    }
}

/// 一台 App 手机交上来的推送登记:票 + 签它的转发服务 + 推送密钥。
#[derive(Clone, PartialEq, Eq)]
pub struct AppPush {
    /// 转发服务的地址(`https://域名[/前缀]`,不带末尾斜杠)
    pub relay: String,
    pub ticket: String,
    key: [u8; 32],
    /// 票的过期时间(unix 秒,转发服务给的;电脑解不开票,靠它知道该不该再用)
    pub exp: u64,
}

impl std::fmt::Debug for AppPush {
    // 推送密钥不进日志
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppPush").field("relay", &self.relay).field("ticket_len", &self.ticket.len()).field("exp", &self.exp).finish()
    }
}

impl AppPush {
    /// 解析并校验 `{ relay?, ticket, key, exp }`(`relay` 不给 = 默认的转发服务)。
    pub fn parse(v: &serde_json::Value) -> Result<Self, ApnsError> {
        let relay = match v.get("relay") {
            None | Some(serde_json::Value::Null) => DEFAULT_RELAY.to_string(),
            Some(r) => r.as_str().ok_or(ApnsError::Bad("relay"))?.trim_end_matches('/').to_string(),
        };
        if !allowed_relay(&relay) {
            return Err(ApnsError::Bad("relay"));
        }
        let ticket = v["ticket"].as_str().ok_or(ApnsError::Bad("ticket"))?.to_string();
        if ticket.len() < 40 || ticket.len() > MAX_TICKET || !ticket.bytes().all(b64url_char) {
            return Err(ApnsError::Bad("ticket"));
        }
        let key: [u8; 32] = v["key"].as_str().and_then(|k| B64.decode(k).ok()).and_then(|k| k.try_into().ok()).ok_or(ApnsError::Bad("key"))?;
        let exp = v["exp"].as_u64().filter(|e| *e > 0).ok_or(ApnsError::Bad("exp"))?;
        Ok(Self { relay, ticket, key, exp })
    }

    /// 存盘用(和 [`AppPush::parse`] 收的是同一个样子)。
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "relay": self.relay, "ticket": self.ticket, "key": B64.encode(self.key), "exp": self.exp })
    }

    pub fn expired_at(&self, now: u64) -> bool {
        self.exp <= now
    }
}

fn b64url_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-' || c == b'_'
}

/// 转发服务地址:`https://<域名>[/路径前缀]`。不收 IP、端口、用户名、`localhost` / `.local` 这类内网名字、查询串。
pub fn allowed_relay(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    if url.len() > 200 || rest.is_empty() {
        return false;
    }
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let host = host.to_ascii_lowercase();
    let labels_ok = host.split('.').all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'));
    if !labels_ok || !host.contains('.') || host.parse::<std::net::Ipv4Addr>().is_ok() {
        return false;
    }
    // 只有数字和点的(`127.1` 这种简写 IP)也不收
    if host.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
        return false;
    }
    const INTERNAL: &[&str] = &["localhost", "local", "internal", "lan", "home", "arpa", "localdomain", "intranet", "corp"];
    let tld = host.rsplit('.').next().unwrap_or("");
    if INTERNAL.contains(&tld) || host.starts_with("localhost.") {
        return false;
    }
    path.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'-' | b'_' | b'.')) && !path.contains("..") && !path.contains("//")
}

/// 解析出来的地址是不是公网的(转发服务地址要过这一关,免得解析到内网)。
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_documentation()
                || v.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64/10 运营商 NAT(也是 Tailscale 的地址段)
                || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18/15 基准测试
                || o[0] >= 240)
        }
        IpAddr::V6(v) => {
            if let Some(v4) = v.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            let s = v.segments();
            !(v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // fc00::/7 唯一本地
                || (s[0] & 0xffc0) == 0xfe80 // fe80::/10 链路本地
                || (s[0] == 0x2001 && s[1] == 0x0db8)) // 文档
        }
    }
}

// ── 内容加密 ─────────────────────────────────────────────────────────────

/// `nonce(12) ‖ ChaCha20-Poly1305(key, plain, aad = "gtree-push-e v1")`(nonce 随机)。
pub fn encrypt(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, ApnsError> {
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    encrypt_with(key, &nonce, plain)
}

pub fn encrypt_with(key: &[u8; 32], nonce: &[u8; 12], plain: &[u8]) -> Result<Vec<u8>, ApnsError> {
    if plain.len() > MAX_PLAIN {
        return Err(ApnsError::TooLarge);
    }
    let ct = ChaCha20Poly1305::new(key.into()).encrypt(Nonce::from_slice(nonce), Payload { msg: plain, aad: E_AAD }).map_err(|_| ApnsError::TooLarge)?;
    let mut out = Vec::with_capacity(12 + ct.len());
    out.extend_from_slice(nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// 手机这头解(测试 / 对拍用;App 的实现照这个写)。
pub fn decrypt(key: &[u8; 32], e: &[u8]) -> Option<Vec<u8>> {
    if e.len() < 28 {
        return None;
    }
    ChaCha20Poly1305::new(key.into()).decrypt(Nonce::from_slice(&e[..12]), Payload { msg: &e[12..], aad: E_AAD }).ok()
}

// ── 请求 ─────────────────────────────────────────────────────────────────

/// `/v1/push` 的请求体。字段顺序固定(和 push-relay 的向量一致);值都是 base64url / 数字 / [A-Za-z0-9_-],不用转义。
/// `collapse` 不合规就不带(免得拼出坏 JSON)。
pub fn request_body(ticket: &str, ts: u64, collapse: Option<&str>, e: &[u8]) -> String {
    let collapse = collapse.filter(|c| !c.is_empty() && c.len() <= 64 && c.bytes().all(b64url_char));
    let mut s = format!("{{\"v\":1,\"ticket\":\"{ticket}\",\"ts\":{ts}");
    if let Some(c) = collapse {
        s.push_str(&format!(",\"collapse\":\"{c}\""));
    }
    s.push_str(&format!(",\"e\":\"{}\"}}", B64.encode(e)));
    s
}

/// `X-Gtree-Sig`:电脑身份对 `"gtree-push v1\n" ‖ 请求体` 的 Ed25519 签名,base64url。
pub fn signature(host: &HostKey, body: &[u8]) -> String {
    let mut m = Vec::with_capacity(SIG_PREFIX.len() + body.len());
    m.extend_from_slice(SIG_PREFIX);
    m.extend_from_slice(body);
    B64.encode(host.sign_bytes(&m))
}

/// 拼 HTTP 请求头(不含 body)。返回(域名, 请求头)。
fn request_head(reg: &AppPush, body_len: usize, sig: &str) -> Result<(String, String), ApnsError> {
    if !allowed_relay(&reg.relay) {
        return Err(ApnsError::Bad("relay"));
    }
    let rest = &reg.relay["https://".len()..];
    let (host, prefix) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let head = format!(
        "POST {prefix}/v1/push HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {body_len}\r\nX-Gtree-Sig: {sig}\r\nUser-Agent: gtree\r\nConnection: close\r\n\r\n"
    );
    Ok((host.to_string(), head))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// 发一条推送(阻塞,要放后台线程;连接 / 读写各 10 秒超时)。`payload` 是 [`crate::notify::payload`] 那份 JSON,
/// `collapse` 是它的 topic(同一张卡在手机上合成一条)。
pub fn send(host: &HostKey, reg: &AppPush, payload: &[u8], collapse: &str) -> Result<(), ApnsError> {
    let now = now_secs();
    if reg.expired_at(now) {
        return Err(ApnsError::Gone);
    }
    let e = encrypt(&reg.key, payload)?;
    let body = request_body(&reg.ticket, now, Some(collapse), &e);
    let sig = signature(host, body.as_bytes());
    let (dns, head) = request_head(reg, body.len(), &sig)?;
    // 只连公网地址(地址是手机给的;域名可能被指到内网)
    let addr: SocketAddr = std::net::ToSocketAddrs::to_socket_addrs(&(dns.as_str(), 443))?
        .find(|a| public_ip(a.ip()))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "relay has no public address"))?;
    let tcp = TcpStream::connect_timeout(&addr, TIMEOUT)?;
    tcp.set_read_timeout(Some(TIMEOUT))?;
    tcp.set_write_timeout(Some(TIMEOUT))?;
    let conn = native_tls::TlsConnector::new().map_err(|e| std::io::Error::other(e.to_string()))?;
    let mut s = conn.connect(&dns, tcp).map_err(|e| std::io::Error::other(e.to_string()))?;
    deliver(&mut s, &head, body.as_bytes())
}

/// 在已经连好的连接上发出请求、读回状态(TLS 之外的部分;测试里接本地的假转发服务)。
fn deliver<S: Read + Write>(s: &mut S, head: &str, body: &[u8]) -> Result<(), ApnsError> {
    s.write_all(head.as_bytes())?;
    s.write_all(body)?;
    s.flush()?;
    let mut raw = Vec::new();
    let _ = s.take(16 * 1024).read_to_end(&mut raw);
    status_result(&raw)
}

fn status_result(raw: &[u8]) -> Result<(), ApnsError> {
    let mut hdrs = [httparse::EMPTY_HEADER; 32];
    let mut resp = httparse::Response::new(&mut hdrs);
    let code = match resp.parse(raw) {
        Ok(_) => resp.code.unwrap_or(0),
        Err(_) => 0,
    };
    match code {
        200..=299 => Ok(()),
        410 => Err(ApnsError::Gone),
        429 => Err(ApnsError::Limited),
        c => Err(ApnsError::Rejected(c)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// push-relay 的固定向量(node:crypto 生成;转发服务的测试读同一份)。
    fn vectors() -> Value {
        serde_json::from_str(include_str!("../../../push-relay/test/vectors.json")).unwrap()
    }

    fn arr<const N: usize>(hex_s: &str) -> [u8; N] {
        hex::decode(hex_s).unwrap().try_into().unwrap()
    }

    #[test]
    fn 和转发服务的向量逐项一致_密文_请求体_签名() {
        let v = vectors();
        let host = HostKey::from_seed(arr::<32>(v["host_seed_hex"].as_str().unwrap()));
        assert_eq!(B64.encode(host.public()), v["host_pub_b64"].as_str().unwrap(), "电脑公钥");
        let key: [u8; 32] = B64.decode(v["push_key_b64"].as_str().unwrap()).unwrap().try_into().unwrap();
        let e = encrypt_with(&key, &arr::<12>(v["e_nonce_hex"].as_str().unwrap()), v["plain"].as_str().unwrap().as_bytes()).unwrap();
        assert_eq!(B64.encode(&e), v["e"].as_str().unwrap(), "密文");
        assert_eq!(decrypt(&key, &e).unwrap(), v["plain"].as_str().unwrap().as_bytes());
        let body = request_body(v["ticket"].as_str().unwrap(), v["ts"].as_u64().unwrap(), v["collapse"].as_str(), &e);
        assert_eq!(body, v["body"].as_str().unwrap(), "请求体逐字节");
        assert_eq!(signature(&host, body.as_bytes()), v["sig_b64"].as_str().unwrap(), "签名(Ed25519 确定性)");
        // 请求体是合法 JSON、字段对
        let b: Value = serde_json::from_str(&body).unwrap();
        assert_eq!((b["v"].as_u64(), b["ts"].as_u64()), (Some(1), v["ts"].as_u64()));
    }

    #[test]
    fn 密文_改一位或换钥匙就解不开_太长不发() {
        let key = [7u8; 32];
        let e = encrypt(&key, b"{\"card\":\"s1\"}").unwrap();
        assert_eq!(decrypt(&key, &e).unwrap(), b"{\"card\":\"s1\"}");
        assert_ne!(encrypt(&key, b"x").unwrap()[..12], encrypt(&key, b"x").unwrap()[..12], "nonce 每次随机");
        let mut bad = e.clone();
        bad[20] ^= 1;
        assert!(decrypt(&key, &bad).is_none());
        assert!(decrypt(&[8u8; 32], &e).is_none());
        assert!(decrypt(&key, &e[..10]).is_none());
        assert!(matches!(encrypt(&key, &vec![b'x'; MAX_PLAIN + 1]), Err(ApnsError::TooLarge)));
        assert_eq!(encrypt(&key, &vec![b'x'; MAX_PLAIN]).unwrap().len(), 2048, "正好是转发服务收的上限");
    }

    #[test]
    fn 请求体_collapse不合规就不带() {
        let b = request_body("TICKET", 5, Some("a\"b"), &[1, 2]);
        assert_eq!(b, "{\"v\":1,\"ticket\":\"TICKET\",\"ts\":5,\"e\":\"AQI\"}");
        assert!(!request_body("T", 5, Some(&"x".repeat(65)), &[1]).contains("collapse"));
        assert!(request_body("T", 5, Some("card-1_X"), &[1]).contains("\"collapse\":\"card-1_X\""));
        assert!(!request_body("T", 5, None, &[1]).contains("collapse"));
    }

    fn reg_json(relay: Option<&str>) -> Value {
        let mut v = json!({ "ticket": "A".repeat(300), "key": B64.encode([3u8; 32]), "exp": 2_000_000_000u64 });
        if let Some(r) = relay {
            v["relay"] = json!(r);
        }
        v
    }

    #[test]
    fn 登记_校验与存取() {
        let a = AppPush::parse(&reg_json(None)).unwrap();
        assert_eq!(a.relay, DEFAULT_RELAY);
        assert_eq!(AppPush::parse(&a.to_json()).unwrap(), a, "存盘再读回一样");
        let b = AppPush::parse(&reg_json(Some("https://push.example.com/"))).unwrap();
        assert_eq!(b.relay, "https://push.example.com", "末尾斜杠去掉");
        assert!(!format!("{a:?}").contains(&B64.encode([3u8; 32])), "Debug 里不出推送密钥");
        let bad = |f: &dyn Fn(&mut Value)| {
            let mut v = reg_json(None);
            f(&mut v);
            AppPush::parse(&v).is_err()
        };
        assert!(bad(&|v| v["ticket"] = json!("short")));
        assert!(bad(&|v| v["ticket"] = json!("A".repeat(MAX_TICKET + 1))));
        assert!(bad(&|v| v["ticket"] = json!(format!("{}\"}}", "A".repeat(50)))), "票里有引号(会拼坏请求体)");
        assert!(bad(&|v| v["key"] = json!(B64.encode([1u8; 16]))));
        assert!(bad(&|v| v["key"] = json!(5)));
        assert!(bad(&|v| v["exp"] = json!(0)));
        assert!(bad(&|v| v["exp"] = json!("soon")));
        assert!(bad(&|v| v["relay"] = json!("http://push.example.com")));
        assert!(bad(&|v| v["relay"] = json!(7)));
        assert!(AppPush::parse(&reg_json(None)).unwrap().expired_at(2_000_000_000));
        assert!(!AppPush::parse(&reg_json(None)).unwrap().expired_at(1_999_999_999));
    }

    #[test]
    fn 转发服务地址_只收https域名() {
        for ok in ["https://push.dobbylab.com", "https://push.example.com/gtree", "https://a-b.example.co.uk/x/y_z", "https://gtree-push.someone.workers.dev"] {
            assert!(allowed_relay(ok), "{ok}");
        }
        for bad in [
            "http://push.example.com",
            "https://127.0.0.1",
            "https://127.1",
            "https://10.0.0.8/x",
            "https://[::1]/",
            "https://localhost",
            "https://localhost.example.com",
            "https://printer.local",
            "https://svc.internal",
            "https://nas.lan",
            "https://push.example.com:8443",
            "https://user@push.example.com",
            "https://push.example.com?x=1",
            "https://push.example.com/#x",
            "https://push.example.com/../x",
            "https://push.example.com//x",
            "https://push",
            "https://-bad.example.com",
            "https://push.example.com/a b",
            "https://",
        ] {
            assert!(!allowed_relay(bad), "{bad}");
        }
        assert!(!allowed_relay(&format!("https://{}.com", "a".repeat(200))));
    }

    #[test]
    fn 解析出的地址只认公网() {
        for ip in ["1.1.1.1", "104.16.1.1", "2606:4700::1111"] {
            assert!(public_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.1.1", "100.100.1.1", "0.0.0.0", "255.255.255.255", "198.18.0.1", "::1", "fd00::1", "fe80::1", "::ffff:192.168.1.1", "224.0.0.1"] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn 请求头_地址带前缀_签名在头里() {
        let a = AppPush::parse(&reg_json(Some("https://push.example.com/gt"))).unwrap();
        let (host, h) = request_head(&a, 123, "SIG").unwrap();
        assert_eq!(host, "push.example.com");
        assert!(h.starts_with("POST /gt/v1/push HTTP/1.1\r\nHost: push.example.com\r\n"));
        assert!(h.contains("Content-Length: 123\r\n") && h.contains("X-Gtree-Sig: SIG\r\n") && h.contains("Content-Type: application/json\r\n"));
        assert!(h.ends_with("\r\n\r\n"));
        let d = AppPush::parse(&reg_json(None)).unwrap();
        assert!(request_head(&d, 1, "S").unwrap().1.starts_with("POST /v1/push HTTP/1.1\r\nHost: push.dobbylab.com\r\n"));
    }

    #[test]
    fn 状态码映射() {
        assert!(status_result(b"HTTP/1.1 200 OK\r\n\r\n").is_ok());
        assert!(matches!(status_result(b"HTTP/1.1 410 Gone\r\n\r\n"), Err(ApnsError::Gone)));
        assert!(matches!(status_result(b"HTTP/1.1 429 Too Many\r\n\r\n"), Err(ApnsError::Limited)));
        assert!(matches!(status_result(b"HTTP/1.1 502 Bad Gateway\r\n\r\n"), Err(ApnsError::Rejected(502))));
        assert!(matches!(status_result(b"HTTP/1.1 401 Unauthorized\r\n\r\n"), Err(ApnsError::Rejected(401))));
        assert!(matches!(status_result(b"garbage"), Err(ApnsError::Rejected(0))));
    }

    #[test]
    fn 过期的票不发() {
        let mut v = reg_json(None);
        v["exp"] = json!(1);
        let a = AppPush::parse(&v).unwrap();
        assert!(matches!(send(&HostKey::from_seed([1; 32]), &a, b"{}", "c"), Err(ApnsError::Gone)));
    }

    /// 端到端:本地起一个假转发服务(明文 TCP 代替 TLS),按转发服务的做法验签、手机的做法解密。
    #[test]
    fn 假转发服务_验签_解密_回410认作作废() {
        use std::net::TcpListener;
        let host = HostKey::from_seed([9; 32]);
        let pubk = host.public();
        let key = [4u8; 32];
        let reg = AppPush::parse(&json!({ "relay": "https://push.example.com", "ticket": "T".repeat(64), "key": B64.encode(key), "exp": 4_000_000_000u64 })).unwrap();
        let msg = "{\"title\":\"wt 在等你授权\",\"card\":\"s1\"}".as_bytes();
        for (status, want_ok) in [(200u16, true), (410, false)] {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = l.local_addr().unwrap();
            let srv = std::thread::spawn(move || {
                let (mut c, _) = l.accept().unwrap();
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let (head_len, clen) = loop {
                    let n = c.read(&mut tmp).unwrap();
                    buf.extend_from_slice(&tmp[..n]);
                    let mut hs = [httparse::EMPTY_HEADER; 32];
                    let mut r = httparse::Request::new(&mut hs);
                    if let Ok(httparse::Status::Complete(h)) = r.parse(&buf) {
                        let cl = r.headers.iter().find(|h| h.name.eq_ignore_ascii_case("content-length")).map(|h| std::str::from_utf8(h.value).unwrap().parse::<usize>().unwrap()).unwrap();
                        break (h, cl);
                    }
                };
                while buf.len() < head_len + clen {
                    let n = c.read(&mut tmp).unwrap();
                    buf.extend_from_slice(&tmp[..n]);
                }
                let mut hs = [httparse::EMPTY_HEADER; 32];
                let mut r = httparse::Request::new(&mut hs);
                r.parse(&buf).unwrap();
                assert_eq!((r.method, r.path), (Some("POST"), Some("/v1/push")));
                let sig = r.headers.iter().find(|h| h.name.eq_ignore_ascii_case("x-gtree-sig")).map(|h| String::from_utf8_lossy(h.value).to_string()).unwrap();
                let body = buf[head_len..head_len + clen].to_vec();
                // 转发服务这样验:公钥来自票(这里直接用),签的是前缀 + 请求体原字节
                let vk = ed25519_dalek::VerifyingKey::from_bytes(&pubk).unwrap();
                let mut m = SIG_PREFIX.to_vec();
                m.extend_from_slice(&body);
                let sig: [u8; 64] = B64.decode(sig).unwrap().try_into().unwrap();
                vk.verify_strict(&m, &ed25519_dalek::Signature::from_bytes(&sig)).unwrap();
                let v: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(v["ticket"], "T".repeat(64));
                assert_eq!(v["collapse"], "card-s1");
                let now = now_secs();
                assert!(v["ts"].as_u64().unwrap().abs_diff(now) < 5);
                // 手机这样解
                let e = B64.decode(v["e"].as_str().unwrap()).unwrap();
                let plain = decrypt(&key, &e).unwrap();
                let reason = if status == 200 { "OK" } else { "Gone" };
                c.write_all(format!("HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\n\r\n").as_bytes()).unwrap();
                plain
            });
            let e = encrypt(&key, msg).unwrap();
            let body = request_body(&reg.ticket, now_secs(), Some("card-s1"), &e);
            let (_, head) = request_head(&reg, body.len(), &signature(&host, body.as_bytes())).unwrap();
            let mut c = TcpStream::connect(addr).unwrap();
            let r = deliver(&mut c, &head, body.as_bytes());
            assert_eq!(srv.join().unwrap(), msg, "转发服务转给手机、手机解开的就是发的那份");
            if want_ok {
                assert!(r.is_ok(), "{r:?}");
            } else {
                assert!(matches!(r, Err(ApnsError::Gone)), "{r:?}");
            }
        }
    }
}
