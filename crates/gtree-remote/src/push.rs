//! Web Push 的电脑这头(B13 第 8 步):agent 卡在「等你授权」时,电脑**直接**给手机浏览器发推送,不经中继。
//!
//! 三件事,都是标准协议,没有自己发明的东西:
//! - **VAPID 密钥**(RFC 8292):一把 P-256 私钥,存 `~/.gtree/push-vapid`(0600)。公钥给手机网页
//!   `pushManager.subscribe({ applicationServerKey })`,推送服务据此只认这台电脑发的推送;
//! - **加密**(RFC 8291 `aes128gcm`):推送内容用手机给的 `p256dh` / `auth` 端到端加密,推送服务(Apple / Google / Mozilla)看不到;
//! - **发送**(RFC 8030):HTTPS POST 到订阅里的 `endpoint`,带 `Authorization: vapid t=<JWT>, k=<公钥>`。
//!
//! 订阅是手机网页交上来的,`endpoint` 不可信:只往已知推送服务的 https 地址发([`allowed_endpoint`]),
//! 免得被拿来让电脑去请求内网地址。推送内容要短(只放「哪张卡在等你」的提示和卡片 id,点开再走加密通道拿详情)。
//!
//! 接进远程服务(手机网页上交订阅、agent 进入「在等你」时调 [`send`])在 `gtree-ui/src/remote.rs`,由手机远程那条线接。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine as _;
use hkdf::Hkdf;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint as _;
use p256::{PublicKey, SecretKey};
use rand_core::{OsRng, RngCore};
use sha2::Sha256;

/// 一条推送最多多少字节明文。协议上限是一条记录 4096 字节(含 16 字节标签、1 字节分隔、86 字节头),
/// 各家推送服务也按 4KB 收;留余量。
pub const MAX_PAYLOAD: usize = 3_800;

/// 记录大小(RFC 8188 的 rs)。只发一条记录。
const RECORD_SIZE: u32 = 4096;

/// 允许发往的推送服务(域名后缀,https)。手机浏览器给的 endpoint 都在这几家:
/// Safari(iOS / macOS)→ Apple,Chrome / Edge 安卓 → Google FCM,Firefox → Mozilla,Edge 桌面 → Windows。
const PUSH_HOSTS: &[&str] = &["push.apple.com", "fcm.googleapis.com", "push.services.mozilla.com", "notify.windows.com"];

#[derive(Debug)]
pub enum PushError {
    /// 订阅不合规(endpoint 不是已知推送服务 / 密钥格式不对)
    BadSubscription(&'static str),
    /// 内容太长
    TooLarge,
    /// 订阅已经失效(推送服务回 404 / 410):调用方要把它删掉
    Gone,
    /// 推送服务拒了(其余非 2xx),带状态码
    Rejected(u16),
    Io(std::io::Error),
}

impl std::fmt::Display for PushError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PushError::BadSubscription(w) => write!(f, "bad subscription: {w}"),
            PushError::TooLarge => f.write_str("payload too large"),
            PushError::Gone => f.write_str("subscription gone"),
            PushError::Rejected(c) => write!(f, "push service rejected: {c}"),
            PushError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PushError {}

impl From<std::io::Error> for PushError {
    fn from(e: std::io::Error) -> Self {
        PushError::Io(e)
    }
}

// ── VAPID 密钥 ────────────────────────────────────────────────────────────

/// 这台电脑的 VAPID 密钥。
pub struct Vapid {
    key: SigningKey,
}

impl Vapid {
    pub fn generate() -> Self {
        Self { key: SigningKey::from(SecretKey::random(&mut OsRng)) }
    }

    fn from_bytes(b: &[u8]) -> Option<Self> {
        SecretKey::from_slice(b).ok().map(|s| Self { key: SigningKey::from(s) })
    }

    /// 读 `path`(私钥 32 字节的 base64url);没有或坏了就新建一把写进去(0600)。
    /// 换了密钥,手机上的旧订阅就收不到了(推送服务按公钥认),所以只在真读不出时才新建。
    pub fn load_or_create(path: &Path) -> std::io::Result<Self> {
        if let Ok(s) = std::fs::read_to_string(path) {
            if let Some(v) = B64.decode(s.trim()).ok().and_then(|b| Self::from_bytes(&b)) {
                return Ok(v);
            }
        }
        let v = Self::generate();
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("tmp");
        {
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o.open(&tmp)?;
            f.write_all(B64.encode(v.key.to_bytes()).as_bytes())?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(v)
    }

    /// 公钥(未压缩 65 字节)的 base64url —— 手机网页 `applicationServerKey` 用的就是它。
    pub fn public_key(&self) -> String {
        B64.encode(self.key.verifying_key().to_encoded_point(false).as_bytes())
    }

    /// VAPID 的 JWT(ES256):`aud` 是推送服务的源(`https://host`),`exp` 是 unix 秒(规范要求 24 小时以内)。
    pub fn jwt(&self, aud: &str, exp: u64, contact: &str) -> String {
        let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = B64.encode(serde_json::json!({ "aud": aud, "exp": exp, "sub": contact }).to_string());
        let input = format!("{header}.{claims}");
        let sig: Signature = self.key.sign(input.as_bytes());
        format!("{input}.{}", B64.encode(sig.to_bytes()))
    }
}

// ── 订阅 ─────────────────────────────────────────────────────────────────

/// 手机网页交上来的订阅(浏览器 `PushSubscription.toJSON()` 的样子:`{endpoint, keys: {p256dh, auth}}`)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    pub endpoint: String,
    /// 手机的 P-256 公钥(未压缩 65 字节)
    p256dh: Vec<u8>,
    /// 16 字节认证密钥
    auth: Vec<u8>,
}

impl Subscription {
    /// 解析并校验。endpoint 必须是已知推送服务的 https 地址。
    pub fn parse(json: &serde_json::Value) -> Result<Self, PushError> {
        let endpoint = json["endpoint"].as_str().ok_or(PushError::BadSubscription("endpoint"))?.to_string();
        if !allowed_endpoint(&endpoint) {
            return Err(PushError::BadSubscription("endpoint not a known push service"));
        }
        let dec = |k: &str| json["keys"][k].as_str().and_then(|s| B64.decode(s.trim_end_matches('=')).ok());
        let p256dh = dec("p256dh").ok_or(PushError::BadSubscription("p256dh"))?;
        let auth = dec("auth").ok_or(PushError::BadSubscription("auth"))?;
        if PublicKey::from_sec1_bytes(&p256dh).is_err() || p256dh.len() != 65 {
            return Err(PushError::BadSubscription("p256dh"));
        }
        if auth.len() != 16 {
            return Err(PushError::BadSubscription("auth"));
        }
        Ok(Self { endpoint, p256dh, auth })
    }

    /// 存盘用(和 [`Subscription::parse`] 收的是同一个样子)。
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "endpoint": self.endpoint, "keys": { "p256dh": B64.encode(&self.p256dh), "auth": B64.encode(&self.auth) } })
    }
}

/// `https://<已知推送服务>/…`,不带端口、用户名、IP。
pub fn allowed_endpoint(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.contains(['@', ':']) || url.len() > 2048 || url.bytes().any(|c| !c.is_ascii_graphic()) {
        return false;
    }
    let host = host.to_ascii_lowercase();
    PUSH_HOSTS.iter().any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

// ── 加密(RFC 8291)───────────────────────────────────────────────────────

/// 用随机的一次性密钥和 salt 加密成 `aes128gcm` 内容体。
pub fn encrypt(payload: &[u8], sub: &Subscription) -> Result<Vec<u8>, PushError> {
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    encrypt_with(payload, &sub.p256dh, &sub.auth, &SecretKey::random(&mut OsRng), &salt)
}

fn encrypt_with(payload: &[u8], ua_public: &[u8], auth: &[u8], as_secret: &SecretKey, salt: &[u8; 16]) -> Result<Vec<u8>, PushError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(PushError::TooLarge);
    }
    let ua = PublicKey::from_sec1_bytes(ua_public).map_err(|_| PushError::BadSubscription("p256dh"))?;
    let as_public = as_secret.public_key().to_encoded_point(false);
    let shared = p256::ecdh::diffie_hellman(as_secret.to_nonzero_scalar(), ua.as_affine());
    // IKM = HKDF(salt = auth, ikm = ECDH, info = "WebPush: info\0" || ua_public || as_public)
    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(as_public.as_bytes());
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes()).expand(&key_info, &mut ikm).map_err(|_| PushError::TooLarge)?;
    let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let (mut cek, mut nonce) = ([0u8; 16], [0u8; 12]);
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek).map_err(|_| PushError::TooLarge)?;
    prk.expand(b"Content-Encoding: nonce\0", &mut nonce).map_err(|_| PushError::TooLarge)?;
    // 只有一条记录:明文后面跟分隔符 0x02(最后一条)
    let mut plain = payload.to_vec();
    plain.push(2);
    let cipher = Aes128Gcm::new_from_slice(&cek).map_err(|_| PushError::TooLarge)?;
    let ct = cipher.encrypt(Nonce::from_slice(&nonce), plain.as_slice()).map_err(|_| PushError::TooLarge)?;
    // 头:salt(16) || rs(4,大端) || idlen(1) || keyid(= 一次性公钥,65)
    let mut body = Vec::with_capacity(86 + ct.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(as_public.as_bytes().len() as u8);
    body.extend_from_slice(as_public.as_bytes());
    body.extend_from_slice(&ct);
    Ok(body)
}

// ── 发送 ─────────────────────────────────────────────────────────────────

/// 一条推送要带的选项。
#[derive(Debug, Clone)]
pub struct Options {
    /// 推送服务替手机存多久(秒):手机离线这么久还没上线就丢掉。「在等你」过了一天就没意义了
    pub ttl: u32,
    /// `high` 会尽快唤醒手机(「在等你授权」用它);`normal` 可能被省电策略延后
    pub urgency: &'static str,
    /// 同一个 topic 的新推送替换还没送达的旧推送(只许 base64url 字符,最长 32)。同一张卡反复提醒时用
    pub topic: Option<String>,
    /// VAPID 的联系方式(`mailto:` 或 `https:`),推送服务出问题时找人用
    pub contact: String,
}

impl Default for Options {
    fn default() -> Self {
        Self { ttl: 6 * 3600, urgency: "high", topic: None, contact: "https://dobbylab.com".into() }
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// 拼 HTTP 请求(不含 body)。拆出来好测。
fn request_head(vapid: &Vapid, sub: &Subscription, body_len: usize, opt: &Options, now: u64) -> Result<(String, String), PushError> {
    let rest = sub.endpoint.strip_prefix("https://").ok_or(PushError::BadSubscription("endpoint"))?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let jwt = vapid.jwt(&format!("https://{host}"), now + 12 * 3600, &opt.contact);
    let mut h = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nTTL: {}\r\nUrgency: {}\r\nContent-Encoding: aes128gcm\r\nContent-Type: application/octet-stream\r\nContent-Length: {body_len}\r\nAuthorization: vapid t={jwt}, k={}\r\nConnection: close\r\n",
        opt.ttl,
        opt.urgency,
        vapid.public_key()
    );
    if let Some(t) = opt.topic.as_deref().filter(|t| !t.is_empty() && t.len() <= 32 && t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')) {
        h.push_str(&format!("Topic: {t}\r\n"));
    }
    h.push_str("\r\n");
    Ok((host.to_string(), h))
}

/// 发一条推送(阻塞,要放后台线程)。成功 = 推送服务收下了(2xx),不代表手机已经显示。
/// [`PushError::Gone`] 时调用方要删掉这条订阅(用户在手机上关了通知 / 清了网站数据)。
pub fn send(vapid: &Vapid, sub: &Subscription, payload: &[u8], opt: &Options) -> Result<(), PushError> {
    if !allowed_endpoint(&sub.endpoint) {
        return Err(PushError::BadSubscription("endpoint not a known push service"));
    }
    let body = encrypt(payload, sub)?;
    let (host, head) = request_head(vapid, sub, body.len(), opt, now_secs())?;
    let timeout = Duration::from_secs(10);
    let addr = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), 443))?
        .next()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "dns"))?;
    let tcp = TcpStream::connect_timeout(&addr, timeout)?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    let conn = native_tls::TlsConnector::new().map_err(|e| std::io::Error::other(e.to_string()))?;
    let mut s = conn.connect(&host, tcp).map_err(|e| std::io::Error::other(e.to_string()))?;
    deliver(&mut s, &head, &body)
}

/// 在已经连好的连接上发出请求、读回状态(TLS 之外的部分;测试里接本地的假推送服务)。
fn deliver<S: Read + Write>(s: &mut S, head: &str, body: &[u8]) -> Result<(), PushError> {
    s.write_all(head.as_bytes())?;
    s.write_all(body)?;
    s.flush()?;
    let mut raw = Vec::new();
    let _ = s.take(16 * 1024).read_to_end(&mut raw);
    status_result(&raw)
}

fn status_result(raw: &[u8]) -> Result<(), PushError> {
    let mut hdrs = [httparse::EMPTY_HEADER; 32];
    let mut resp = httparse::Response::new(&mut hdrs);
    let code = match resp.parse(raw) {
        Ok(_) => resp.code.unwrap_or(0),
        Err(_) => 0,
    };
    match code {
        200..=299 => Ok(()),
        404 | 410 => Err(PushError::Gone),
        c => Err(PushError::Rejected(c)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier as _;

    fn b(s: &str) -> Vec<u8> {
        B64.decode(s).unwrap()
    }

    /// 和独立实现对拍:同样的密钥、salt,Mozilla 的 Python `http_ece`(`encrypt(.., version="aes128gcm")`)算出的内容体逐字节一致。
    /// 生成脚本:as 私钥 = 字节 1..=32、ua 私钥 = 33..=64、auth = 100..116、salt = 200..216,明文同 RFC 8291 附录 A。
    #[test]
    fn matches_independent_implementation() {
        let as_secret = SecretKey::from_slice(&b("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA")).unwrap();
        let ua_public = b("BB8UAUa_sbJR-E9N2-DUzc_Xev2YSpUg41eUAh-DErue7JlaCLH6dwTfPcwLUKlmUmP7dxH5X5-KRJxQluR8iSs");
        let auth: Vec<u8> = (100u8..116).collect();
        let salt: [u8; 16] = (200u8..216).collect::<Vec<_>>().try_into().unwrap();
        let body = encrypt_with(b"When I grow up, I want to be a watermelon", &ua_public, &auth, &as_secret, &salt).unwrap();
        assert_eq!(
            B64.encode(body),
            "yMnKy8zNzs_Q0dLT1NXW1wAAEABBBFFcPW6545a5BNP-yn9U_c0MwemXvzddylFa0KbDtANfRTa-OlDzGPv5pUdZAqIhUCvvDVfgjFOyzApW8X2fk1R-nnKHXEFmps0i7emkFeo8GDNNgV4RsLr-Sb8o3BfQfrOKRxU74NYHNHR98HlFKsBxiCxU4EDSAjmD"
        );
    }

    /// 手机那头(拿 ua 私钥)按 RFC 8291 解得开,内容一致。
    #[test]
    fn roundtrip_decrypt() {
        let ua = SecretKey::random(&mut OsRng);
        let ua_pub = ua.public_key().to_encoded_point(false).as_bytes().to_vec();
        let auth = [7u8; 16];
        let sub = Subscription::parse(&serde_json::json!({
            "endpoint": "https://web.push.apple.com/QGx",
            "keys": { "p256dh": B64.encode(&ua_pub), "auth": B64.encode(auth) }
        }))
        .unwrap();
        let msg = "{\"card\":\"abc\",\"title\":\"gtree · 在等你授权\"}".as_bytes();
        let body = encrypt(msg, &sub).unwrap();
        // 解析头
        let salt = &body[..16];
        assert_eq!(u32::from_be_bytes(body[16..20].try_into().unwrap()), RECORD_SIZE);
        let idlen = body[20] as usize;
        let as_pub = PublicKey::from_sec1_bytes(&body[21..21 + idlen]).unwrap();
        let shared = p256::ecdh::diffie_hellman(ua.to_nonzero_scalar(), as_pub.as_affine());
        let mut key_info = b"WebPush: info\0".to_vec();
        key_info.extend_from_slice(&ua_pub);
        key_info.extend_from_slice(&body[21..21 + idlen]);
        let mut ikm = [0u8; 32];
        Hkdf::<Sha256>::new(Some(&auth), shared.raw_secret_bytes()).expand(&key_info, &mut ikm).unwrap();
        let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
        let (mut cek, mut nonce) = ([0u8; 16], [0u8; 12]);
        prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek).unwrap();
        prk.expand(b"Content-Encoding: nonce\0", &mut nonce).unwrap();
        let plain = Aes128Gcm::new_from_slice(&cek).unwrap().decrypt(Nonce::from_slice(&nonce), &body[21 + idlen..]).unwrap();
        assert_eq!(plain.last(), Some(&2));
        assert_eq!(&plain[..plain.len() - 1], msg);
        // 太长不发
        assert!(matches!(encrypt(&vec![b'x'; MAX_PAYLOAD + 1], &sub), Err(PushError::TooLarge)));
    }

    #[test]
    fn vapid_jwt_verifies() {
        let v = Vapid::generate();
        let jwt = v.jwt("https://web.push.apple.com", 1_700_000_000, "https://dobbylab.com");
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let claims: serde_json::Value = serde_json::from_slice(&b(parts[1])).unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        assert_eq!(claims["exp"], 1_700_000_000u64);
        let sig = Signature::from_slice(&b(parts[2])).unwrap();
        let pk = p256::ecdsa::VerifyingKey::from_sec1_bytes(&b(&v.public_key())).unwrap();
        assert!(pk.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).is_ok());
        assert_eq!(b(&v.public_key()).len(), 65);
    }

    #[test]
    fn key_file_persists_and_is_private() {
        let dir = std::env::temp_dir().join(format!("gtree-vapid-{}", std::process::id()));
        let p = dir.join("push-vapid");
        let _ = std::fs::remove_dir_all(&dir);
        let a = Vapid::load_or_create(&p).unwrap();
        let b2 = Vapid::load_or_create(&p).unwrap();
        assert_eq!(a.public_key(), b2.public_key(), "第二次读回同一把");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // 坏了才新建
        std::fs::write(&p, "garbage").unwrap();
        assert_ne!(Vapid::load_or_create(&p).unwrap().public_key(), a.public_key());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn endpoints_are_allowlisted() {
        for ok in [
            "https://web.push.apple.com/QGx7",
            "https://fcm.googleapis.com/fcm/send/abc:def",
            "https://updates.push.services.mozilla.com/wpush/v2/gAAA",
            "https://wns2-par02p.notify.windows.com/w/?token=x",
        ] {
            assert!(allowed_endpoint(ok), "{ok}");
        }
        for bad in [
            "http://web.push.apple.com/x",
            "https://127.0.0.1/x",
            "https://localhost/x",
            "https://evilpush.apple.com.attacker.net/x",
            "https://notpush.apple.com/x",
            "https://web.push.apple.com:8443/x",
            "https://user@web.push.apple.com/x",
            "https://web.push.apple.com/a b",
            "https://192.168.1.10/fcm.googleapis.com",
        ] {
            assert!(!allowed_endpoint(bad), "{bad}");
        }
    }

    #[test]
    fn subscription_validation() {
        let ua = SecretKey::random(&mut OsRng).public_key().to_encoded_point(false).as_bytes().to_vec();
        let mk = |ep: &str, p: &[u8], a: &[u8]| serde_json::json!({ "endpoint": ep, "keys": { "p256dh": B64.encode(p), "auth": B64.encode(a) } });
        let s = Subscription::parse(&mk("https://web.push.apple.com/x", &ua, &[1; 16])).unwrap();
        assert_eq!(Subscription::parse(&s.to_json()).unwrap(), s);
        assert!(Subscription::parse(&mk("https://10.0.0.1/x", &ua, &[1; 16])).is_err());
        assert!(Subscription::parse(&mk("https://web.push.apple.com/x", &ua[..33], &[1; 16])).is_err());
        assert!(Subscription::parse(&mk("https://web.push.apple.com/x", &[4; 65], &[1; 16])).is_err(), "不在曲线上的点");
        assert!(Subscription::parse(&mk("https://web.push.apple.com/x", &ua, &[1; 8])).is_err());
    }

    #[test]
    fn request_head_shape() {
        let v = Vapid::generate();
        let ua = SecretKey::random(&mut OsRng).public_key().to_encoded_point(false).as_bytes().to_vec();
        let sub = Subscription::parse(&serde_json::json!({ "endpoint": "https://fcm.googleapis.com/fcm/send/abc", "keys": { "p256dh": B64.encode(&ua), "auth": B64.encode([1u8; 16]) } })).unwrap();
        let opt = Options { topic: Some("card-1".into()), ..Default::default() };
        let (host, h) = request_head(&v, &sub, 123, &opt, 1_000).unwrap();
        assert_eq!(host, "fcm.googleapis.com");
        assert!(h.starts_with("POST /fcm/send/abc HTTP/1.1\r\nHost: fcm.googleapis.com\r\n"));
        assert!(h.contains("Content-Length: 123\r\n") && h.contains("Content-Encoding: aes128gcm\r\n") && h.contains("Urgency: high\r\n"));
        assert!(h.contains(&format!(", k={}\r\n", v.public_key())));
        assert!(h.contains("Topic: card-1\r\n"));
        // 不合规的 topic 不带(免得拼出新的请求头)
        let bad = Options { topic: Some("a\r\nX: 1".into()), ..Default::default() };
        assert!(!request_head(&v, &sub, 1, &bad, 1_000).unwrap().1.contains("Topic"));
        assert!(h.ends_with("\r\n\r\n"));
    }

    /// 端到端:本地起一个假推送服务(明文 TCP,代替 TLS),收下电脑发的请求 —— 按推送服务的做法验 VAPID 签名、
    /// 再以手机的身份(拿 ua 私钥)解密,内容和发的一致;回 201 时发送成功,回 410 时认作订阅失效。
    #[test]
    fn fake_push_service_end_to_end() {
        use std::net::TcpListener;
        let vapid = Vapid::generate();
        let ua = SecretKey::random(&mut OsRng);
        let ua_pub = ua.public_key().to_encoded_point(false).as_bytes().to_vec();
        let auth = [9u8; 16];
        let sub = Subscription::parse(&serde_json::json!({
            "endpoint": "https://fcm.googleapis.com/fcm/send/xyz",
            "keys": { "p256dh": B64.encode(&ua_pub), "auth": B64.encode(auth) }
        }))
        .unwrap();
        let msg = "{\"title\":\"wt 在等你\",\"card\":\"s1\"}".as_bytes();
        for (status, want_ok) in [(201u16, true), (410, false)] {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = l.local_addr().unwrap();
            let (ua2, ua_pub2, vpub) = (ua.clone(), ua_pub.clone(), vapid.public_key());
            let srv = std::thread::spawn(move || {
                let (mut c, _) = l.accept().unwrap();
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                // 读到头 + Content-Length 那么多正文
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
                assert_eq!((r.method, r.path), (Some("POST"), Some("/fcm/send/xyz")));
                let h = |n: &str| r.headers.iter().find(|x| x.name.eq_ignore_ascii_case(n)).map(|x| String::from_utf8_lossy(x.value).to_string()).unwrap_or_default();
                assert_eq!(h("content-encoding"), "aes128gcm");
                assert_eq!(h("topic"), "card-s1");
                // 推送服务这样验 VAPID:k= 是公钥,t= 的 JWT 要用它验得过、aud 是自己的源
                let a = h("authorization");
                let (t, k) = (a.split("t=").nth(1).unwrap().split(',').next().unwrap().trim().to_string(), a.split("k=").nth(1).unwrap().trim().to_string());
                assert_eq!(k, vpub);
                let parts: Vec<&str> = t.split('.').collect();
                let pk = p256::ecdsa::VerifyingKey::from_sec1_bytes(&b(&k)).unwrap();
                pk.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &Signature::from_slice(&b(parts[2])).unwrap()).unwrap();
                let claims: serde_json::Value = serde_json::from_slice(&b(parts[1])).unwrap();
                assert_eq!(claims["aud"], "https://fcm.googleapis.com");
                // 手机这头解密
                let body = &buf[head_len..head_len + clen];
                let salt = &body[..16];
                let idlen = body[20] as usize;
                let as_pub = PublicKey::from_sec1_bytes(&body[21..21 + idlen]).unwrap();
                let shared = p256::ecdh::diffie_hellman(ua2.to_nonzero_scalar(), as_pub.as_affine());
                let mut info = b"WebPush: info\0".to_vec();
                info.extend_from_slice(&ua_pub2);
                info.extend_from_slice(&body[21..21 + idlen]);
                let mut ikm = [0u8; 32];
                Hkdf::<Sha256>::new(Some(&auth), shared.raw_secret_bytes()).expand(&info, &mut ikm).unwrap();
                let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
                let (mut cek, mut nonce) = ([0u8; 16], [0u8; 12]);
                prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek).unwrap();
                prk.expand(b"Content-Encoding: nonce\0", &mut nonce).unwrap();
                let plain = Aes128Gcm::new_from_slice(&cek).unwrap().decrypt(Nonce::from_slice(&nonce), &body[21 + idlen..]).unwrap();
                let reason = if status == 201 { "Created" } else { "Gone" };
                c.write_all(format!("HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\n\r\n").as_bytes()).unwrap();
                plain[..plain.len() - 1].to_vec()
            });
            let body = encrypt(msg, &sub).unwrap();
            let opt = Options { topic: Some("card-s1".into()), ..Default::default() };
            let (_, head) = request_head(&vapid, &sub, body.len(), &opt, now_secs()).unwrap();
            let mut c = TcpStream::connect(addr).unwrap();
            let r = deliver(&mut c, &head, &body);
            assert_eq!(srv.join().unwrap(), msg, "推送服务转给手机、手机解开的就是发的那份");
            if want_ok {
                assert!(r.is_ok(), "{r:?}");
            } else {
                assert!(matches!(r, Err(PushError::Gone)), "{r:?}");
            }
        }
    }

    #[test]
    fn status_mapping() {
        assert!(status_result(b"HTTP/1.1 201 Created\r\n\r\n").is_ok());
        assert!(matches!(status_result(b"HTTP/1.1 410 Gone\r\n\r\n"), Err(PushError::Gone)));
        assert!(matches!(status_result(b"HTTP/1.1 404 Not Found\r\n\r\n"), Err(PushError::Gone)));
        assert!(matches!(status_result(b"HTTP/1.1 429 Too Many\r\n\r\n"), Err(PushError::Rejected(429))));
        assert!(matches!(status_result(b"garbage"), Err(PushError::Rejected(0))));
    }
}
