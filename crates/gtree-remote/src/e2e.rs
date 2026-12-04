//! 端到端加密:手机和这台电脑之间的一条加密通道(见 docs/mobile.md「端到端加密」)。中继和 Cloudflare 只看到密文。
//!
//! 握手(带连接码认证的 ECDH,每次会话新的临时密钥 → 前向保密;连接码永远不在网络上传):
//! ```text
//! msg1  手机→电脑  0x01 ‖ P(32, X25519 公钥) ‖ Np(32, 随机数)
//! msg2  电脑→手机  0x02 ‖ D(32)             ‖ Nd(32)
//! shared = X25519(自己的私钥, 对方公钥)                      (全零 = 拒绝)
//! salt   = SHA256("gtree-e2e-salt" ‖ 连接码的 UTF-8)
//! info   = "gtree-e2e v1" ‖ P ‖ D ‖ Np ‖ Nd
//! OKM    = HKDF-SHA256(ikm = shared, salt, info) 的前 96 字节 = k_c2s(32) ‖ k_s2c(32) ‖ k_conf(32)
//! msg3   手机→电脑  0x03 ‖ HMAC-SHA256(k_conf, "client" ‖ msg1 ‖ msg2)
//! msg4   电脑→手机  0x04 ‖ HMAC-SHA256(k_conf, "server" ‖ msg1 ‖ msg2)     (电脑验过 msg3 才发)
//! ```
//! 不知道连接码的一方(包括中继)算不出 `k_conf`,确认对不上就立刻断开。
//!
//! 数据帧(二进制):`0x10 ‖ ChaCha20-Poly1305(密文 ‖ 16 字节标签)`。nonce = 4 字节 0 ‖ 64 位大端计数器,
//! **计数器不上线**:每个方向各自从 0 数起,收到的帧只能用「下一个」计数器解开 —— 重放、乱序、丢帧、改一个字节
//! 全部解密失败,调用方直接断开。AAD = 单字节 `0x10`。帧内是 UTF-8 JSON(协议见 server.rs 的 `e2e_session`)。

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use x25519_dalek::{PublicKey, StaticSecret};

pub const MSG1: u8 = 1;
pub const MSG2: u8 = 2;
pub const MSG3: u8 = 3;
pub const MSG4: u8 = 4;
pub const DATA: u8 = 0x10;
/// 一帧明文上限
pub const MAX_PLAINTEXT: usize = 512 * 1024;

/// 通道里应用协议的版本号(握手后第一帧 hello / state 里互相告诉对方,B13 第 9 步)。改了帧格式 / 接口语义、
/// 老的一方没法正确处理时加一;只加字段、老的一方忽略也不出错时不用加。
/// 1 = 2026-11-07 之前(没有版本号);2 = 回答授权要带指纹(`/api/answer` 的 `fp`)、地址带 `a=`、回应体分块;
/// 3 = hello 带设备签名(`key` / `sig` / `ns`),配对校验码由这次握手派生、两边各自算(电脑 state 里的 `check` 新手机不看)。
/// 4 = state 带电脑签名(`host: {key, sig}`,见 ident.rs「电脑身份」)和这台电脑现在开着的所有路线(`routes`,
///     设备被允许后才带):手机据此同时试几条路、认出换了路还是同一台电脑(2026-12,iOS App 阶段 1)。
pub const PROTO: u32 = 4;
/// 对方至少要是几。手机比这个旧:电脑回 `phone_too_old` 断开;电脑比手机的 `min` 旧:手机提示升级电脑上的 gtree。
pub const MIN_PEER_PROTO: u32 = 1;

#[derive(Debug, PartialEq, Eq)]
pub enum E2eError {
    /// 消息长度 / 类型不对
    Malformed,
    /// 对方公钥是低阶点(共享密钥全零)
    BadKey,
    /// 确认对不上:连接码不对(或被篡改)
    BadConfirm,
    /// 解密失败:篡改 / 重放 / 乱序 / 丢帧
    BadFrame,
}

struct Keys {
    c2s: [u8; 32],
    s2c: [u8; 32],
    conf: [u8; 32],
}

pub fn salt(code: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"gtree-e2e-salt");
    h.update(code.as_bytes());
    h.finalize().into()
}

fn info(p: &[u8], d: &[u8], np: &[u8], nd: &[u8]) -> Vec<u8> {
    let mut v = b"gtree-e2e v1".to_vec();
    for x in [p, d, np, nd] {
        v.extend_from_slice(x);
    }
    v
}

fn derive(shared: &[u8; 32], code: &str, msg1: &[u8], msg2: &[u8]) -> Keys {
    let hk = Hkdf::<Sha256>::new(Some(&salt(code)), shared);
    let mut okm = [0u8; 96];
    // msg = 类型字节 ‖ 公钥 ‖ 随机数
    hk.expand(&info(&msg1[1..33], &msg2[1..33], &msg1[33..65], &msg2[33..65]), &mut okm).expect("96 字节在 HKDF 上限内");
    let part = |i: usize| -> [u8; 32] { okm[i * 32..(i + 1) * 32].try_into().unwrap() };
    Keys { c2s: part(0), s2c: part(1), conf: part(2) }
}

fn confirm(conf: &[u8; 32], role: &str, msg1: &[u8], msg2: &[u8]) -> [u8; 32] {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(conf).expect("HMAC 接受任意长度密钥");
    m.update(role.as_bytes());
    m.update(msg1);
    m.update(msg2);
    m.finalize().into_bytes().into()
}

fn dh(secret: &StaticSecret, peer: &[u8]) -> Result<[u8; 32], E2eError> {
    let pk: [u8; 32] = peer.try_into().map_err(|_| E2eError::Malformed)?;
    let shared = secret.diffie_hellman(&PublicKey::from(pk));
    // 对方给了低阶点:共享密钥是全零,谁都能算出来
    if shared.as_bytes().ct_eq(&[0u8; 32]).into() {
        return Err(E2eError::BadKey);
    }
    Ok(*shared.as_bytes())
}

fn random32() -> [u8; 32] {
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    b
}

/// 一个方向一条的加密通道。
pub struct Channel {
    send: ChaCha20Poly1305,
    recv: ChaCha20Poly1305,
    send_ctr: u64,
    recv_ctr: u64,
    /// 这次握手的记录:设备签名、配对校验码都绑在它上面(B13 第 5 步)
    bind: Binding,
}

/// 一次握手独有的东西:`k_conf` 和 msg1 / msg2(双方的临时公钥、随机数)。每次连接都不同。
#[derive(Clone)]
pub struct Binding {
    conf: [u8; 32],
    msg1: Vec<u8>,
    msg2: Vec<u8>,
}

/// 设备签名的内容:`"gtree-device-sig v1" ‖ msg1 ‖ msg2 ‖ hello 里的 device 字段(UTF-8)`。
/// 签的是这一次握手的记录,别的连接(包括中间人和电脑那头的另一次握手)拿去用不了。
pub const SIG_LABEL: &[u8] = b"gtree-device-sig v1";
/// 手机在 msg1 里放的随机数 Np = SHA256(`COMMIT_LABEL` ‖ Ns):先承诺、hello 里再亮出 Ns。
/// 中间人当「电脑」时要先定 msg2 才看得到 Ns,当「手机」时要先发 msg1 才看到电脑的 msg2 —— 两边都没法挑出让两次连接校验码相同的值。
pub const COMMIT_LABEL: &[u8] = b"gtree-sas-commit";
/// 配对校验码:SHA256(`CHECK_LABEL` ‖ k_conf ‖ msg1 ‖ msg2 ‖ Ns) 前 4 字节大端 mod 10000,补成 4 位。
pub const CHECK_LABEL: &[u8] = b"gtree-pair-check v2";

/// 手机生成 msg1 里的随机数:对 Ns 的承诺。
pub fn commit(ns: &[u8; 32]) -> [u8; 32] {
    Sha256::new().chain_update(COMMIT_LABEL).chain_update(ns).finalize().into()
}

/// 电脑签名的内容:`"gtree-host-sig v1" ‖ msg1 ‖ msg2`(见 ident.rs「电脑身份」)。和设备签名的标签不同,
/// 两种签名不能互相顶替。
pub const HOST_SIG_LABEL: &[u8] = b"gtree-host-sig v1";

impl Binding {
    /// 电脑要签的内容(见 [`HOST_SIG_LABEL`])。
    pub fn host_message(&self) -> Vec<u8> {
        let mut v = HOST_SIG_LABEL.to_vec();
        v.extend_from_slice(&self.msg1);
        v.extend_from_slice(&self.msg2);
        v
    }

    /// 设备要签的内容(见 [`SIG_LABEL`])。
    pub fn sig_message(&self, device: &str) -> Vec<u8> {
        let mut v = SIG_LABEL.to_vec();
        v.extend_from_slice(&self.msg1);
        v.extend_from_slice(&self.msg2);
        v.extend_from_slice(device.as_bytes());
        v
    }

    /// 手机在 hello 里亮出的 Ns 对得上 msg1 里的承诺,就算出这次连接的 4 位校验码;对不上 None。
    pub fn pair_check(&self, ns: &[u8; 32]) -> Option<String> {
        if !bool::from(commit(ns).ct_eq(&self.msg1[33..65])) {
            return None;
        }
        let d = Sha256::new().chain_update(CHECK_LABEL).chain_update(self.conf).chain_update(&self.msg1).chain_update(&self.msg2).chain_update(ns).finalize();
        Some(format!("{:04}", u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 10_000))
    }
}

fn nonce(ctr: u64) -> Nonce {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&ctr.to_be_bytes());
    *Nonce::from_slice(&n)
}

impl Channel {
    fn new(send: &[u8; 32], recv: &[u8; 32], bind: Binding) -> Channel {
        Channel {
            send: ChaCha20Poly1305::new(Key::from_slice(send)),
            recv: ChaCha20Poly1305::new(Key::from_slice(recv)),
            send_ctr: 0,
            recv_ctr: 0,
            bind,
        }
    }

    /// 这次握手的记录(验设备签名、算配对校验码用)。
    pub fn binding(&self) -> &Binding {
        &self.bind
    }

    /// 加密一帧明文,返回要发出去的二进制帧(`0x10 ‖ 密文`)。
    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, E2eError> {
        if plaintext.len() > MAX_PLAINTEXT {
            return Err(E2eError::Malformed);
        }
        let ct = self.send.encrypt(&nonce(self.send_ctr), Payload { msg: plaintext, aad: &[DATA] }).map_err(|_| E2eError::BadFrame)?;
        self.send_ctr += 1;
        let mut out = Vec::with_capacity(1 + ct.len());
        out.push(DATA);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// 解一帧。失败(篡改 / 重放 / 乱序)返回错误,**调用方必须断开连接**。
    pub fn open(&mut self, frame: &[u8]) -> Result<Vec<u8>, E2eError> {
        if frame.first() != Some(&DATA) || frame.len() < 1 + 16 || frame.len() > MAX_PLAINTEXT + 64 {
            return Err(E2eError::Malformed);
        }
        let pt = self.recv.decrypt(&nonce(self.recv_ctr), Payload { msg: &frame[1..], aad: &[DATA] }).map_err(|_| E2eError::BadFrame)?;
        self.recv_ctr += 1;
        Ok(pt)
    }
}

// ───────────────────────── 手机一侧(测试 / 将来的桌面互连也用得上) ─────────────────────────

pub struct ClientStart {
    pub msg1: Vec<u8>,
    secret: StaticSecret,
}

pub struct ClientAwait {
    keys: Keys,
    transcript: (Vec<u8>, Vec<u8>),
}

pub fn client_start() -> ClientStart {
    client_start_with(random32(), random32())
}

/// 新手机的开法:Np 是对 `ns` 的承诺(见 [`COMMIT_LABEL`]),`ns` 之后在 hello 里亮出。
pub fn client_start_committed(ns: &[u8; 32]) -> ClientStart {
    client_start_with(random32(), commit(ns))
}

/// 固定私钥 / 随机数(测试向量)。
pub fn client_start_with(secret: [u8; 32], np: [u8; 32]) -> ClientStart {
    let secret = StaticSecret::from(secret);
    let mut msg1 = vec![MSG1];
    msg1.extend_from_slice(PublicKey::from(&secret).as_bytes());
    msg1.extend_from_slice(&np);
    ClientStart { msg1, secret }
}

impl ClientStart {
    /// 收到 msg2:算出密钥,返回要发的 msg3。
    pub fn on_msg2(self, code: &str, msg2: &[u8]) -> Result<(Vec<u8>, ClientAwait), E2eError> {
        if msg2.len() != 65 || msg2[0] != MSG2 {
            return Err(E2eError::Malformed);
        }
        let shared = dh(&self.secret, &msg2[1..33])?;
        let keys = derive(&shared, code, &self.msg1, msg2);
        let mut msg3 = vec![MSG3];
        msg3.extend_from_slice(&confirm(&keys.conf, "client", &self.msg1, msg2));
        Ok((msg3, ClientAwait { keys, transcript: (self.msg1, msg2.to_vec()) }))
    }
}

impl ClientAwait {
    /// 收到 msg4:验电脑的确认,通过才得到通道。
    pub fn on_msg4(self, msg4: &[u8]) -> Result<Channel, E2eError> {
        if msg4.len() != 33 || msg4[0] != MSG4 {
            return Err(E2eError::Malformed);
        }
        let want = confirm(&self.keys.conf, "server", &self.transcript.0, &self.transcript.1);
        if !bool::from(want.ct_eq(&msg4[1..])) {
            return Err(E2eError::BadConfirm);
        }
        let bind = Binding { conf: self.keys.conf, msg1: self.transcript.0, msg2: self.transcript.1 };
        Ok(Channel::new(&self.keys.c2s, &self.keys.s2c, bind))
    }
}

// ───────────────────────── 电脑一侧 ─────────────────────────

pub struct ServerAwait {
    keys: Keys,
    msg1: Vec<u8>,
    msg2: Vec<u8>,
}

pub fn server_accept(code: &str, msg1: &[u8]) -> Result<(Vec<u8>, ServerAwait), E2eError> {
    server_accept_with(code, msg1, random32(), random32())
}

pub fn server_accept_with(code: &str, msg1: &[u8], secret: [u8; 32], nd: [u8; 32]) -> Result<(Vec<u8>, ServerAwait), E2eError> {
    if msg1.len() != 65 || msg1[0] != MSG1 {
        return Err(E2eError::Malformed);
    }
    let secret = StaticSecret::from(secret);
    let shared = dh(&secret, &msg1[1..33])?;
    let mut msg2 = vec![MSG2];
    msg2.extend_from_slice(PublicKey::from(&secret).as_bytes());
    msg2.extend_from_slice(&nd);
    let keys = derive(&shared, code, msg1, &msg2);
    Ok((msg2.clone(), ServerAwait { keys, msg1: msg1.to_vec(), msg2 }))
}

impl ServerAwait {
    /// 收到 msg3:验手机的确认(连接码不对在这里露馅),通过才回 msg4 并得到通道。
    pub fn on_msg3(self, msg3: &[u8]) -> Result<(Vec<u8>, Channel), E2eError> {
        if msg3.len() != 33 || msg3[0] != MSG3 {
            return Err(E2eError::Malformed);
        }
        let want = confirm(&self.keys.conf, "client", &self.msg1, &self.msg2);
        if !bool::from(want.ct_eq(&msg3[1..])) {
            return Err(E2eError::BadConfirm);
        }
        let mut msg4 = vec![MSG4];
        msg4.extend_from_slice(&confirm(&self.keys.conf, "server", &self.msg1, &self.msg2));
        let bind = Binding { conf: self.keys.conf, msg1: self.msg1, msg2: self.msg2 };
        Ok((msg4, Channel::new(&self.keys.s2c, &self.keys.c2s, bind)))
    }
}

/// 测试向量:固定输入 → 全部中间值与输出(十六进制),手机端用 noble 算一遍要逐项相等。
pub fn vectors() -> serde_json::Value {
    use serde_json::json;
    let code = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let (cpriv, spriv) = ([0x11u8; 32], [0x22u8; 32]);
    let (np, nd) = ([0x33u8; 32], [0x44u8; 32]);
    fn h<T: AsRef<[u8]>>(b: T) -> String {
        hex::encode(b)
    }
    let cs = client_start_with(cpriv, np);
    let msg1 = cs.msg1.clone();
    let (msg2, sa) = server_accept_with(code, &msg1, spriv, nd).unwrap();
    let shared = dh(&StaticSecret::from(spriv), &msg1[1..33]).unwrap();
    let keys = derive(&shared, code, &msg1, &msg2);
    let (msg3, ca) = cs.on_msg2(code, &msg2).unwrap();
    let (msg4, mut srv) = sa.on_msg3(&msg3).unwrap();
    let mut cli = ca.on_msg4(&msg4).unwrap();
    let plain = [
        r#"{"t":"hello","device":"0123456789abcdef0123456789abcdef","name":"iPhone · Safari"}"#,
        r#"{"t":"req","id":"1","method":"GET","path":"/api/hello"}"#,
        "中文 ✓",
    ];
    // 手机 → 电脑:计数器 0、1、2;电脑 → 手机:计数器 0、1
    let c2s: Vec<_> = plain.iter().enumerate().map(|(i, p)| json!({ "counter": i, "nonce": h(&nonce(i as u64)[..]), "plaintext": p, "frame": h(cli.seal(p.as_bytes()).unwrap()) })).collect();
    for (i, f) in c2s.iter().enumerate() {
        assert_eq!(srv.open(&hex::decode(f["frame"].as_str().unwrap()).unwrap()).unwrap(), plain[i].as_bytes());
    }
    let reply = [r#"{"t":"state","state":"allowed"}"#, r#"{"t":"res","id":"1","status":200,"headers":{"content-type":"application/json"}}"#];
    let s2c: Vec<_> = reply.iter().enumerate().map(|(i, p)| json!({ "counter": i, "nonce": h(&nonce(i as u64)[..]), "plaintext": p, "frame": h(srv.seal(p.as_bytes()).unwrap()) })).collect();
    json!({
        "description": "gtree-e2e v1 握手 / 帧的固定测试向量(桌面 Rust 生成,手机端 noble 必须逐项一致)。所有 *_hex 都是小写十六进制。",
        "spec": {
            "handshake": "msg1 = 0x01||P||Np; msg2 = 0x02||D||Nd; shared = X25519; salt = SHA256('gtree-e2e-salt'||code); info = 'gtree-e2e v1'||P||D||Np||Nd; OKM = HKDF-SHA256(ikm=shared, salt, info, 96) = k_c2s||k_s2c||k_conf; msg3 = 0x03||HMAC-SHA256(k_conf, 'client'||msg1||msg2); msg4 = 0x04||HMAC-SHA256(k_conf, 'server'||msg1||msg2)",
            "frame": "0x10 || ChaCha20-Poly1305(key = 发送方向的密钥, nonce = 4 字节 0 || 64 位大端计数器(每方向从 0 起,不上线), aad = 0x10, plaintext = UTF-8 JSON)",
            "transport": "二进制 WS 消息;握手 4 条 + 数据帧都是一条 WS 二进制消息"
        },
        "code": code,
        "client_private_hex": h(cpriv),
        "server_private_hex": h(spriv),
        "np_hex": h(np),
        "nd_hex": h(nd),
        "client_public_hex": h(&msg1[1..33]),
        "server_public_hex": h(&msg2[1..33]),
        "shared_hex": h(shared),
        "salt_hex": h(salt(code)),
        "info_hex": h(info(&msg1[1..33], &msg2[1..33], &msg1[33..65], &msg2[33..65])),
        "k_c2s_hex": h(keys.c2s),
        "k_s2c_hex": h(keys.s2c),
        "k_conf_hex": h(keys.conf),
        "msg1_hex": h(&msg1),
        "msg2_hex": h(&msg2),
        "msg3_hex": h(&msg3),
        "msg4_hex": h(&msg4),
        "c2s_frames": c2s,
        "s2c_frames": s2c,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn pair() -> (Channel, Channel) {
        let cs = client_start();
        let (msg2, sa) = server_accept(CODE, &cs.msg1).unwrap();
        let (msg3, ca) = cs.on_msg2(CODE, &msg2).unwrap();
        let (msg4, srv) = sa.on_msg3(&msg3).unwrap();
        (ca.on_msg4(&msg4).unwrap(), srv)
    }

    #[test]
    fn 握手后双向收发() {
        let (mut c, mut s) = pair();
        for i in 0..5 {
            let f = c.seal(format!("up {i}").as_bytes()).unwrap();
            assert_eq!(s.open(&f).unwrap(), format!("up {i}").as_bytes());
            let g = s.seal(format!("down {i}").as_bytes()).unwrap();
            assert_eq!(c.open(&g).unwrap(), format!("down {i}").as_bytes());
        }
        // 空帧、大帧
        assert_eq!(s.open(&c.seal(b"").unwrap()).unwrap(), b"");
        let big = vec![7u8; 200_000];
        assert_eq!(s.open(&c.seal(&big).unwrap()).unwrap(), big);
    }

    #[test]
    fn 错误的连接码_握手失败() {
        let cs = client_start();
        let (msg2, sa) = server_accept(CODE, &cs.msg1).unwrap();
        // 手机用了另一个码:它自己的 msg3 对不上,电脑在这一步拒绝,不会回 msg4
        let (msg3, _) = cs.on_msg2(&CODE.replace('0', "1"), &msg2).unwrap();
        assert!(matches!(sa.on_msg3(&msg3), Err(E2eError::BadConfirm)));
        // 冒充电脑的一方(不知道码):手机验 msg4 对不上
        let cs = client_start();
        let (msg2, _) = server_accept("another code", &cs.msg1).unwrap();
        let (msg3, ca) = cs.on_msg2(CODE, &msg2).unwrap();
        let _ = msg3;
        let mut fake4 = vec![MSG4];
        fake4.extend_from_slice(&[9u8; 32]);
        assert!(matches!(ca.on_msg4(&fake4), Err(E2eError::BadConfirm)));
    }

    #[test]
    fn 篡改握手消息_失败() {
        let cs = client_start();
        let mut m1 = cs.msg1.clone();
        m1[40] ^= 1; // 改了随机数 Np:双方 info 不同,确认对不上
        let (msg2, sa) = server_accept(CODE, &m1).unwrap();
        let (msg3, _) = cs.on_msg2(CODE, &msg2).unwrap();
        assert!(sa.on_msg3(&msg3).is_err());
        // 长度 / 类型不对
        assert_eq!(server_accept(CODE, &[1u8; 10]).err(), Some(E2eError::Malformed));
        let mut bad = client_start().msg1;
        bad[0] = 9;
        assert_eq!(server_accept(CODE, &bad).err(), Some(E2eError::Malformed));
    }

    #[test]
    fn 低阶公钥_被拒() {
        let mut m1 = vec![MSG1];
        m1.extend_from_slice(&[0u8; 32]);
        m1.extend_from_slice(&[1u8; 32]);
        assert_eq!(server_accept(CODE, &m1).err(), Some(E2eError::BadKey));
    }

    #[test]
    fn 篡改一个字节_断开() {
        let (mut c, mut s) = pair();
        let mut f = c.seal(b"hello").unwrap();
        let last = f.len() - 1;
        f[last] ^= 1;
        assert_eq!(s.open(&f), Err(E2eError::BadFrame));
        // 改前缀字节
        let (mut c, mut s) = pair();
        let mut f = c.seal(b"hello").unwrap();
        f[0] = 0x11;
        assert!(s.open(&f).is_err());
        // 每个位置都试一遍:任何一个字节被改都解不开
        for i in 1..c.seal(b"x").unwrap().len() {
            let (mut c, mut s) = pair();
            let mut f = c.seal(b"x").unwrap();
            f[i] ^= 0x80;
            assert!(s.open(&f).is_err(), "第 {i} 字节被改还能解开");
        }
    }

    #[test]
    fn 重放和乱序_断开() {
        let (mut c, mut s) = pair();
        let (f0, f1, f2) = (c.seal(b"0").unwrap(), c.seal(b"1").unwrap(), c.seal(b"2").unwrap());
        assert!(s.open(&f0).is_ok());
        // 重放 f0
        assert_eq!(s.open(&f0), Err(E2eError::BadFrame));
        // 一个新通道:乱序(先收 f1)
        let (mut c, mut s) = pair();
        let (_f0, f1b) = (c.seal(b"0").unwrap(), c.seal(b"1").unwrap());
        assert_eq!(s.open(&f1b), Err(E2eError::BadFrame));
        let _ = (f1, f2);
    }

    #[test]
    fn 方向隔离_自己发的帧不能当对方的收() {
        let (mut c, mut s) = pair();
        let f = c.seal(b"x").unwrap();
        // 手机发的帧喂回手机自己的接收端:密钥不同,失败
        assert!(c.open(&f).is_err());
        assert!(s.open(&f).is_ok());
    }

    #[test]
    fn 过大的帧_拒绝() {
        let (mut c, _) = pair();
        assert_eq!(c.seal(&vec![0u8; MAX_PLAINTEXT + 1]), Err(E2eError::Malformed));
    }

    /// 固定向量:手机端(noble)必须算出同样的值。向量文件由 `GTREE_E2E_VECTORS_OUT=<路径> cargo test … 写向量` 生成,
    /// 改了协议要重新生成并通知手机端;这里把关键输出钉死,防止悄悄变了。
    #[test]
    fn 固定向量() {
        let v = vectors();
        if let Ok(out) = std::env::var("GTREE_E2E_VECTORS_OUT") {
            std::fs::write(out, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
        }
        assert_eq!(v["k_c2s_hex"], "1e4115d975e70c13649ba1caf020ee08017dedffe337fddd50c2d33b19537b9e");
        assert_eq!(v["msg2_hex"], "020faa684ed28867b97f4a6a2dee5df8ce974e76b7018e3f22a1c4cf2678570f204444444444444444444444444444444444444444444444444444444444444444");
        assert_eq!(v["msg4_hex"], "04126618d1ec2253766fdfc6a75af527858180525e0b8d6c1e57f4afe5b783023b");
        assert_eq!(
            v["c2s_frames"][0]["frame"],
            "103203bd8d1f841e717067c1b0fde410fd5cf065bc3643e28a6bc3f2047ac0ede4951f3de197a8512cf6efc61db27ae23d550d879bc09a6ffe7cef80f363a0372c074278ca1c21eb5eb27037070a01b8a7767bbf1cb097ef5f66f02ab3de2810b3aeae30"
        );
    }
}
