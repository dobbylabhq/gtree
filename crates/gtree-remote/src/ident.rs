//! 设备用自己的密钥证身份(B13 第 5 步,见 docs/mobile.md「设备配对」)。
//!
//! 手机第一次打开时生成一把 Ed25519 密钥(私钥只在手机上,浏览器支持时用 WebCrypto 不可导出的密钥),
//! **设备 id = 公钥的哈希**([`key_id`]),所以 id 不再是谁都能冒充的随机串。握手后的 hello 里手机带上:
//!
//! ```text
//! key = 公钥(32 字节十六进制)
//! sig = Ed25519(私钥, "gtree-device-sig v1" ‖ msg1 ‖ msg2 ‖ device)   —— 签的是这一次握手的记录(e2e::Binding)
//! ns  = 配对校验码的随机数(msg1 里的 Np 是对它的承诺)
//! device = 老 id(升级前配对过的手机)或 key_id(新手机)
//! ```
//!
//! 电脑验过签才认这台设备;`device` ≠ `key_id` 时它是老 id,电脑把那条老记录绑定到这把公钥(只绑一次,见 devices.rs)。

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::e2e::Binding;

/// hello 里验过的设备身份。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    pub key: [u8; 32],
    /// 由公钥算出的设备 id
    pub id: String,
    /// hello 里的 `device` 和 `id` 不同:它是这台手机升级前的老 id(迁移用)
    pub legacy: Option<String>,
    /// 这次连接的配对校验码
    pub check: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum IdentError {
    /// 字段缺 / 长度不对
    Malformed,
    /// 签名对不上(不是这把钥匙签的、签的不是这次握手、被改过)
    BadSignature,
    /// `ns` 对不上 msg1 里的承诺
    BadCommit,
}

/// 设备 id = SHA256("gtree-device-id" ‖ 公钥) 前 16 字节的十六进制(32 个字符,和老 id 同样的格式)。
pub fn key_id(key: &[u8; 32]) -> String {
    let d = Sha256::new().chain_update(b"gtree-device-id").chain_update(key).finalize();
    hex::encode(&d[..16])
}

fn hex_n<const N: usize>(s: &str) -> Option<[u8; N]> {
    let v = hex::decode(s).ok()?;
    v.try_into().ok()
}

/// 验 hello 里的签名。`device` 是 hello 的 `device` 字段原样(签名覆盖它)。
pub fn verify(bind: &Binding, device: &str, key_hex: &str, sig_hex: &str, ns_hex: &str) -> Result<Signed, IdentError> {
    let key: [u8; 32] = hex_n(key_hex).ok_or(IdentError::Malformed)?;
    let sig: [u8; 64] = hex_n(sig_hex).ok_or(IdentError::Malformed)?;
    let ns: [u8; 32] = hex_n(ns_hex).ok_or(IdentError::Malformed)?;
    if !crate::devices::valid_id(device) {
        return Err(IdentError::Malformed);
    }
    // 弱公钥(小阶点)谁都能「签」:verify_strict 一并挡掉
    let vk = VerifyingKey::from_bytes(&key).map_err(|_| IdentError::Malformed)?;
    vk.verify_strict(&bind.sig_message(device), &Signature::from_bytes(&sig)).map_err(|_| IdentError::BadSignature)?;
    let check = bind.pair_check(&ns).ok_or(IdentError::BadCommit)?;
    let id = key_id(&key);
    let legacy = (device != id).then(|| device.to_string());
    Ok(Signed { key, id, legacy, check })
}

/// 手机一侧的 hello 字段(测试用;真手机在 mobile/prototype/remote/ident.ts)。
pub fn sign_hello(sk: &ed25519_dalek::SigningKey, bind: &Binding, device: &str) -> (String, String) {
    use ed25519_dalek::Signer;
    let sig = sk.sign(&bind.sig_message(device));
    (hex::encode(sk.verifying_key().as_bytes()), hex::encode(sig.to_bytes()))
}

// ───────────────────────── 电脑身份(2026-12,iOS App 阶段 1)─────────────────────────
//
// 手机可以同时从几条路(局域网 / Tailscale / 中继)连同一台电脑。连接码只证明「对面知道连接码」,
// 换路时还要认得出「还是那台电脑」(局域网 IP 换手后可能是另一台装了 gtree 的电脑,中继上也可能有人拿着旧码)。
// 所以电脑有一把固定的 Ed25519 密钥(`~/.gtree/remote-host-key`,换连接码不换),每次握手后的 state 里带
// `host: {key, sig}`,`sig = Ed25519("gtree-host-sig v1" ‖ msg1 ‖ msg2)` —— 签的是这一次握手,别的连接拿去用不了。
// 手机记下指纹([`host_fingerprint`]):二维码 / 链接 v2 里带 `h=<指纹>`(配对前就钉死),老链接在第一次连上时记下;
// 之后每条路都要验得过签名、指纹对得上,否则这条路作废(不退回「不验」)。

/// 电脑的固定身份。
pub struct HostKey(ed25519_dalek::SigningKey);

impl HostKey {
    /// 读 / 建(文件里是 32 字节种子的十六进制,和连接码同样的格式与权限 600)。
    pub fn load_or_create(path: &std::path::Path) -> std::io::Result<HostKey> {
        let seed = crate::token::load_or_create(path)?;
        let b: [u8; 32] = hex::decode(seed).ok().and_then(|v| v.try_into().ok()).ok_or_else(|| std::io::Error::other("bad host key"))?;
        Ok(HostKey(ed25519_dalek::SigningKey::from_bytes(&b)))
    }

    pub fn from_seed(seed: [u8; 32]) -> HostKey {
        HostKey(ed25519_dalek::SigningKey::from_bytes(&seed))
    }

    pub fn public(&self) -> [u8; 32] {
        *self.0.verifying_key().as_bytes()
    }

    /// 指纹(放进二维码 / 链接的 `h=`)。
    pub fn fingerprint(&self) -> String {
        host_fingerprint(&self.public())
    }

    /// 对任意字节签名(iOS App 推送:电脑对发给转发服务的请求签名,见 [`crate::apns`];调用方自己加用途前缀)。
    pub fn sign_bytes(&self, msg: &[u8]) -> [u8; 64] {
        use ed25519_dalek::Signer;
        self.0.sign(msg).to_bytes()
    }

    /// 对这次握手签名:state 里的 `host` 字段。
    pub fn sign(&self, bind: &Binding) -> serde_json::Value {
        use ed25519_dalek::Signer;
        let sig = self.0.sign(&bind.host_message());
        serde_json::json!({ "key": hex::encode(self.public()), "sig": hex::encode(sig.to_bytes()) })
    }
}

/// 电脑指纹 = SHA256("gtree-host-id" ‖ 公钥) 前 16 字节的十六进制(32 个字符)。
pub fn host_fingerprint(key: &[u8; 32]) -> String {
    let d = Sha256::new().chain_update(b"gtree-host-id").chain_update(key).finalize();
    hex::encode(&d[..16])
}

/// 手机这头验 state 里的 `host`(手机真正的实现在 mobile/prototype/remote/ident.ts 的 `verifyHost`,这里给测试和向量用):
/// 签名对这次握手成立、`expect`(钉住的指纹)给了就要一致。成功返回指纹。
pub fn verify_host(bind: &Binding, host: &serde_json::Value, expect: Option<&str>) -> Result<String, IdentError> {
    let key: [u8; 32] = host["key"].as_str().and_then(hex_n::<32>).ok_or(IdentError::Malformed)?;
    let sig: [u8; 64] = host["sig"].as_str().and_then(hex_n::<64>).ok_or(IdentError::Malformed)?;
    let vk = VerifyingKey::from_bytes(&key).map_err(|_| IdentError::Malformed)?;
    vk.verify_strict(&bind.host_message(), &Signature::from_bytes(&sig)).map_err(|_| IdentError::BadSignature)?;
    let fp = host_fingerprint(&key);
    if expect.is_some_and(|e| !e.eq_ignore_ascii_case(&fp)) {
        return Err(IdentError::BadSignature);
    }
    Ok(fp)
}

/// 固定向量(手机端 ident.test.mjs 逐项对拍):固定种子 / 握手 / Ns → 公钥、设备 id、承诺、签名、校验码。
pub fn vectors() -> serde_json::Value {
    use crate::e2e;
    let code = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let ns = [0x55u8; 32];
    let seed = [0x66u8; 32];
    let cs = e2e::client_start_with([0x11; 32], e2e::commit(&ns));
    let msg1 = cs.msg1.clone();
    let (msg2, sa) = e2e::server_accept_with(code, &msg1, [0x22; 32], [0x44; 32]).unwrap();
    let (msg3, ca) = cs.on_msg2(code, &msg2).unwrap();
    let (msg4, srv) = sa.on_msg3(&msg3).unwrap();
    let cli = ca.on_msg4(&msg4).unwrap();
    let sk = ed25519_dalek::SigningKey::from_bytes(&seed);
    let pubk = *sk.verifying_key().as_bytes();
    let legacy = "0123456789abcdef0123456789abcdef";
    let (_, sig_new) = sign_hello(&sk, cli.binding(), &key_id(&pubk));
    let (_, sig_legacy) = sign_hello(&sk, cli.binding(), legacy);
    let host = HostKey::from_seed([0x77; 32]);
    let host_state = host.sign(srv.binding());
    serde_json::json!({
        "description": "设备签名 / 配对校验码的固定向量(gtree-remote ident.rs 生成,手机端 ident.ts 必须逐项一致)",
        "code": code,
        "msg1_hex": hex::encode(&msg1),
        "msg2_hex": hex::encode(&msg2),
        "ns_hex": hex::encode(ns),
        "commit_hex": hex::encode(e2e::commit(&ns)),
        "client_private_hex": hex::encode([0x11u8; 32]),
        "seed_hex": hex::encode(seed),
        "pub_hex": hex::encode(pubk),
        "key_id": key_id(&pubk),
        "legacy": legacy,
        "sig_new_hex": sig_new,
        "sig_legacy_hex": sig_legacy,
        "check": srv.binding().pair_check(&ns).unwrap(),
        "host_seed_hex": hex::encode([0x77u8; 32]),
        "host_key_hex": host_state["key"],
        "host_sig_hex": host_state["sig"],
        "host_fp": host.fingerprint(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::e2e;
    use ed25519_dalek::SigningKey;

    const CODE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// 一次完整握手,返回(手机那头的通道, 电脑那头的通道)。手机用承诺开头。
    fn pair(ns: &[u8; 32]) -> (e2e::Channel, e2e::Channel) {
        let cs = e2e::client_start_committed(ns);
        let (msg2, sa) = e2e::server_accept(CODE, &cs.msg1).unwrap();
        let (msg3, ca) = cs.on_msg2(CODE, &msg2).unwrap();
        let (msg4, srv) = sa.on_msg3(&msg3).unwrap();
        (ca.on_msg4(&msg4).unwrap(), srv)
    }

    fn sk(b: u8) -> SigningKey {
        SigningKey::from_bytes(&[b; 32])
    }

    #[test]
    fn 签名验签_设备id是公钥哈希() {
        let ns = [7u8; 32];
        let (cli, srv) = pair(&ns);
        let k = sk(1);
        let id = key_id(k.verifying_key().as_bytes());
        let (key, sig) = sign_hello(&k, cli.binding(), &id);
        let s = verify(srv.binding(), &id, &key, &sig, &hex::encode(ns)).unwrap();
        assert_eq!((s.id.as_str(), s.legacy.as_deref()), (id.as_str(), None));
        assert!(crate::devices::valid_id(&s.id) && s.id.len() == 32);
        // 老 id:签名覆盖 device 字段,电脑认出是迁移
        let old = "0123456789abcdef0123456789abcdef";
        let (key, sig) = sign_hello(&k, cli.binding(), old);
        let s = verify(srv.binding(), old, &key, &sig, &hex::encode(ns)).unwrap();
        assert_eq!((s.id.as_str(), s.legacy.as_deref()), (id.as_str(), Some(old)));
    }

    #[test]
    fn 篡改被拒() {
        let ns = [7u8; 32];
        let (cli, srv) = pair(&ns);
        let k = sk(1);
        let id = key_id(k.verifying_key().as_bytes());
        let (key, sig) = sign_hello(&k, cli.binding(), &id);
        let nsh = hex::encode(ns);
        // 签名改一位
        let mut bad = hex::decode(&sig).unwrap();
        bad[5] ^= 1;
        assert_eq!(verify(srv.binding(), &id, &key, &hex::encode(bad), &nsh), Err(IdentError::BadSignature));
        // 换 device 字段(想把签名挪给另一条老记录)
        assert_eq!(verify(srv.binding(), "ffffffffffffffffffffffffffffffff", &key, &sig, &nsh), Err(IdentError::BadSignature));
        // 换公钥(冒充别的设备)
        let other = hex::encode(sk(2).verifying_key().as_bytes());
        assert_eq!(verify(srv.binding(), &id, &other, &sig, &nsh), Err(IdentError::BadSignature));
        // 别的一次握手里的签名拿来重放
        let (_, srv2) = pair(&ns);
        assert_eq!(verify(srv2.binding(), &id, &key, &sig, &nsh), Err(IdentError::BadSignature));
        // ns 对不上承诺
        assert_eq!(verify(srv.binding(), &id, &key, &sig, &hex::encode([8u8; 32])), Err(IdentError::BadCommit));
        // 格式
        assert_eq!(verify(srv.binding(), &id, "zz", &sig, &nsh), Err(IdentError::Malformed));
        assert_eq!(verify(srv.binding(), &id, &key, &sig[..10], &nsh), Err(IdentError::Malformed));
        // 小阶点公钥(全零签名对任何消息都「成立」的那种)
        let mut weak = [0u8; 32];
        weak[0] = 1; // 单位元
        assert!(verify(srv.binding(), &id, &hex::encode(weak), &hex::encode([0u8; 64]), &nsh).is_err());
    }

    #[test]
    fn 校验码_两边一致_每次连接不同() {
        let ns = [9u8; 32];
        let mut seen = std::collections::HashSet::new();
        let mut binds = Vec::new();
        for _ in 0..20 {
            let (cli, srv) = pair(&ns);
            let a = cli.binding().pair_check(&ns).unwrap();
            let b = srv.binding().pair_check(&ns).unwrap();
            assert_eq!(a, b, "手机和电脑各自算的要一致");
            assert!(a.len() == 4 && a.bytes().all(|c| c.is_ascii_digit()));
            seen.insert(a);
            binds.push(srv);
        }
        // 同一台手机、同一个 ns,每次握手(临时密钥 / 随机数)不同,校验码就不同(20 次全撞上的概率可忽略)
        assert!(seen.len() > 15, "{seen:?}");
    }

    #[test]
    fn 电脑签名_验得过_篡改换握手换钥匙都断() {
        let ns = [7u8; 32];
        let (cli, srv) = pair(&ns);
        let host = HostKey::from_seed([3; 32]);
        let h = host.sign(srv.binding());
        // 手机那头的握手记录和电脑的一样
        assert_eq!(verify_host(cli.binding(), &h, None).unwrap(), host.fingerprint());
        assert_eq!(verify_host(cli.binding(), &h, Some(&host.fingerprint().to_uppercase())).unwrap(), host.fingerprint());
        // 指纹钉的是另一台电脑
        let other = HostKey::from_seed([4; 32]);
        assert_eq!(verify_host(cli.binding(), &h, Some(&other.fingerprint())), Err(IdentError::BadSignature));
        // 签名改一位
        let mut bad = h.clone();
        let mut sig = hex::decode(h["sig"].as_str().unwrap()).unwrap();
        sig[0] ^= 1;
        bad["sig"] = serde_json::json!(hex::encode(sig));
        assert_eq!(verify_host(cli.binding(), &bad, None), Err(IdentError::BadSignature));
        // 换成另一把钥匙的公钥(签名不变)
        let mut swapped = h.clone();
        swapped["key"] = serde_json::json!(hex::encode(other.public()));
        assert_eq!(verify_host(cli.binding(), &swapped, None), Err(IdentError::BadSignature));
        // 别的一次握手里的签名拿来重放(中继上拿到旧帧的人冒充电脑)
        let (cli2, _) = pair(&ns);
        assert_eq!(verify_host(cli2.binding(), &h, None), Err(IdentError::BadSignature));
        // 设备签名不能当电脑签名用(标签不同)
        let (key, dsig) = sign_hello(&SigningKey::from_bytes(&[3; 32]), cli.binding(), "x");
        assert_eq!(verify_host(cli.binding(), &serde_json::json!({ "key": key, "sig": dsig }), None), Err(IdentError::BadSignature));
        // 缺字段
        assert_eq!(verify_host(cli.binding(), &serde_json::json!({}), None), Err(IdentError::Malformed));
    }

    #[test]
    fn 电脑身份_存下来_重开还是同一把() {
        let dir = std::env::temp_dir().join(format!("gtree-hostkey-{}", std::process::id()));
        let p = dir.join("remote-host-key");
        let a = HostKey::load_or_create(&p).unwrap();
        let b = HostKey::load_or_create(&p).unwrap();
        assert_eq!(a.public(), b.public());
        assert_eq!(a.fingerprint().len(), 32);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 向量文件:`GTREE_IDENT_VECTORS_OUT=<路径> cargo test -p gtree-remote ident::tests::固定向量` 重新生成。
    #[test]
    fn 固定向量() {
        let v = vectors();
        if let Ok(out) = std::env::var("GTREE_IDENT_VECTORS_OUT") {
            std::fs::write(out, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
        }
        // 电脑这边按向量验得过
        // 钉死:改了算法要重新生成向量并同步手机端
        assert_eq!(v["check"], "0609");
        assert_eq!(v["key_id"], "9fbfdf1a33c1ce7875599a411f85f1c7");
        assert_eq!(v["commit_hex"], "7478aa41c34dacc3282843116b06b8d111a538c5e4b26aaf7e19cb24551b0b72");
    }
}
