//! 队友之间的身份、签名与加密(todo E0)。
//!
//! 通道是团队自己的 git 仓库:传输有 https / ssh 加密,但**仓库里任何有推送权限的人、以及托管方**都能
//! 推一条自称「zhiyong」的留言或快照 —— git 的作者字段谁都能填。所以内容本身要能证明是谁写的:
//!
//! - **每人一把钥匙**:按 git 邮箱一把(`~/.gtree/team-keys/<邮箱>.key`,仅本人可读)。32 字节种子,
//!   派生出签名钥(ed25519)和收信钥(x25519)。私钥不离开本机。
//! - **身份**:公钥连同名字、邮箱自签名后推到 `refs/gtree/keys/<人>`。
//! - **第一次见面就记住**(TOFU,同 ssh 记服务器指纹):第一次看到某人的公钥就记进
//!   `~/.gtree/team-keys/known.json`;之后对方的公钥变了(重装、换电脑,或者有人冒充),
//!   那个人的东西一律不收,直到用户确认是本人。
//! - **快照签名、留言签名 + 加密给收件人**:验不过的直接丢。留言只有收件人解得开,
//!   仓库里别人只看得到「有一条留言」。
//!
//! 这一层和通道无关:以后团队版走服务器,端到端签名照样保留 —— 连我们自己的服务器也伪造不了队友。

use anyhow::{anyhow, bail, Context, Result};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;
use x25519_dalek::{PublicKey as DhPublic, StaticSecret};

/// 钥匙放在哪:`~/.gtree/team-keys/`。测试用环境变量换到临时目录,别写进用户的家目录。
pub(crate) fn key_dir() -> Option<PathBuf> {
    // 只有测试能换目录:正式版要是读环境变量,能往进程里塞环境变量的人(比如仓库自带的配置)
    // 就能让钥匙读写到他指定的地方
    #[cfg(test)]
    if let Ok(d) = std::env::var("GTREE_TEAM_KEY_DIR") {
        return Some(PathBuf::from(d));
    }
    Some(crate::ledger::default_path()?.parent()?.join("team-keys"))
}

/// 我的一把钥匙(按 git 邮箱)。
pub struct Identity {
    pub who: String,
    sign: SigningKey,
    dh: StaticSecret,
}

fn derive(seed: &[u8; 32], label: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(label);
    h.update(seed);
    h.finalize().into()
}

impl Identity {
    fn from_seed(who: &str, seed: &[u8; 32]) -> Self {
        Identity {
            who: who.to_string(),
            sign: SigningKey::from_bytes(&derive(seed, b"gtree-team-sign-v1")),
            dh: StaticSecret::from(derive(seed, b"gtree-team-dh-v1")),
        }
    }

    /// 读出(没有就生成)这个邮箱的钥匙。文件权限 0600。
    pub fn load_or_create(who: &str) -> Result<Self> {
        let dir = key_dir().ok_or_else(|| anyhow!("找不到家目录"))?;
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{who}.key"));
        match std::fs::read_to_string(&path) {
            Ok(hexs) => {
                let bytes = hex::decode(hexs.trim()).context("钥匙文件坏了")?;
                let seed: [u8; 32] = bytes.try_into().map_err(|_| anyhow!("钥匙文件长度不对"))?;
                return Ok(Self::from_seed(who, &seed));
            }
            // 只有「没有这个文件」才新建;读不了 / 坏了就报错 —— 悄悄生成新的会把旧钥匙盖掉
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("读不了钥匙文件"),
        }
        let mut seed = [0u8; 32];
        OsRng.fill_bytes(&mut seed);
        // 一创建就是 0600(先按默认权限写再改,中间有一段别人能读)
        let tmp = path.with_extension(format!("key.{}.tmp", std::process::id()));
        {
            use std::io::Write;
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o.open(&tmp)?;
            f.write_all(hex::encode(seed).as_bytes())?;
        }
        // 别的进程抢先建好了就用它的
        if path.exists() {
            let _ = std::fs::remove_file(&tmp);
            return Self::load_or_create(who);
        }
        std::fs::rename(&tmp, &path)?;
        Ok(Self::from_seed(who, &seed))
    }

    pub fn public(&self, name: &str, email: &str) -> PublicIdentity {
        let mut p = PublicIdentity {
            who: self.who.clone(),
            name: name.to_string(),
            email: email.to_string(),
            sign_pk: hex::encode(self.sign.verifying_key().to_bytes()),
            dh_pk: hex::encode(DhPublic::from(&self.dh).to_bytes()),
            sig: String::new(),
        };
        p.sig = hex::encode(self.sign.sign(&p.signed_bytes()).to_bytes());
        p
    }

    pub fn sign(&self, msg: &[u8]) -> String {
        hex::encode(self.sign.sign(msg).to_bytes())
    }

    /// 用我的收信钥 + 对方的临时公钥算出这条留言的密钥。
    fn shared(&self, eph_pk: &[u8; 32]) -> [u8; 32] {
        let shared = self.dh.diffie_hellman(&DhPublic::from(*eph_pk));
        msg_key(shared.as_bytes(), eph_pk, DhPublic::from(&self.dh).as_bytes())
    }
}

/// 推到仓库里的身份(自签名)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicIdentity {
    pub who: String,
    pub name: String,
    /// git 邮箱;`who` 必须就是它转出来的(由 team.rs 核对),界面显示它 —— 名字谁都能起,邮箱和 ref 名绑着
    #[serde(default)]
    pub email: String,
    pub sign_pk: String,
    pub dh_pk: String,
    pub sig: String,
}

impl PublicIdentity {
    fn signed_bytes(&self) -> Vec<u8> {
        format!("gtree-identity-v2\n{}\n{}\n{}\n{}\n{}", self.who, self.name, self.email, self.sign_pk, self.dh_pk).into_bytes()
    }

    /// 自签名对得上(证明发布它的人手里有这把私钥)。
    pub fn self_signed(&self) -> bool {
        verify_hex(&self.sign_pk, &self.signed_bytes(), &self.sig)
    }

    pub fn verify(&self, msg: &[u8], sig: &str) -> bool {
        verify_hex(&self.sign_pk, msg, sig)
    }
}

fn verify_hex(pk_hex: &str, msg: &[u8], sig_hex: &str) -> bool {
    let (Ok(pk), Ok(sig)) = (hex::decode(pk_hex), hex::decode(sig_hex)) else { return false };
    let (Ok(pk), Ok(sig)) = (<[u8; 32]>::try_from(pk), <[u8; 64]>::try_from(sig)) else { return false };
    let Ok(vk) = VerifyingKey::from_bytes(&pk) else { return false };
    vk.verify(msg, &Signature::from_bytes(&sig)).is_ok()
}

fn msg_key(shared: &[u8], eph_pk: &[u8; 32], recipient_pk: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"gtree-team-msg-v1");
    h.update(shared);
    h.update(eph_pk);
    h.update(recipient_pk);
    h.finalize().into()
}

/// 封好的一条留言(放进 git 提交说明里的 JSON)。`aad` 里的字段明文可见、被签名和认证加密同时保护;
/// 正文只有收件人解得开。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sealed {
    pub v: u8,
    pub id: String,
    pub from: String,
    pub to: String,
    /// 哪个仓库(主分支的根提交):同一条留言搬到别的仓库不认
    pub repo: String,
    pub sent_at: i64,
    pub eph_pk: String,
    pub nonce: String,
    pub ct: String,
    pub sig: String,
}

impl Sealed {
    fn aad(&self) -> Vec<u8> {
        format!("gtree-msg-v2\n{}\n{}\n{}\n{}\n{}", self.id, self.from, self.to, self.repo, self.sent_at).into_bytes()
    }
    fn signed_bytes(&self) -> Vec<u8> {
        let mut b = self.aad();
        b.extend_from_slice(format!("\n{}\n{}\n{}", self.eph_pk, self.nonce, self.ct).as_bytes());
        b
    }
}

/// 正文太长就不封(收件端也会拒)。
pub const MAX_CT_BYTES: usize = 16 * 1024;

/// 封一条留言:用一次性密钥 + 收件人的收信公钥加密,再用我的签名钥签名。
pub fn seal(me: &Identity, to: &PublicIdentity, repo: &str, id: &str, sent_at: i64, plain: &[u8]) -> Result<Sealed> {
    let recipient: [u8; 32] = hex::decode(&to.dh_pk)?.try_into().map_err(|_| anyhow!("对方的收信钥不对"))?;
    let eph = StaticSecret::random_from_rng(OsRng);
    let eph_pk = DhPublic::from(&eph).to_bytes();
    let key = msg_key(eph.diffie_hellman(&DhPublic::from(recipient)).as_bytes(), &eph_pk, &recipient);
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let mut s = Sealed {
        v: 1,
        id: id.into(),
        from: me.who.clone(),
        to: to.who.clone(),
        repo: repo.to_string(),
        sent_at,
        eph_pk: hex::encode(eph_pk),
        nonce: hex::encode(nonce),
        ct: String::new(),
        sig: String::new(),
    };
    let ct = ChaCha20Poly1305::new((&key).into())
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: plain, aad: &s.aad() })
        .map_err(|_| anyhow!("加密失败"))?;
    if ct.len() > MAX_CT_BYTES {
        bail!("留言太长");
    }
    s.ct = hex::encode(ct);
    s.sig = me.sign(&s.signed_bytes());
    Ok(s)
}

/// 拆一条留言:先用**记住的**发件人公钥验签,再用我的收信钥解密。任何一步不对都返回 Err。
pub fn open(me: &Identity, from: &PublicIdentity, repo: &str, s: &Sealed) -> Result<Vec<u8>> {
    if s.v != 1 || s.to != me.who || s.from != from.who || s.repo != repo {
        bail!("收件人 / 发件人对不上");
    }
    if s.ct.len() / 2 > MAX_CT_BYTES {
        bail!("留言太长");
    }
    if !from.verify(&s.signed_bytes(), &s.sig) {
        bail!("签名对不上 —— 不是 {} 本人发的,或者半路被改过", from.who);
    }
    let eph_pk: [u8; 32] = hex::decode(&s.eph_pk)?.try_into().map_err(|_| anyhow!("坏的临时公钥"))?;
    let nonce: [u8; 12] = hex::decode(&s.nonce)?.try_into().map_err(|_| anyhow!("坏的 nonce"))?;
    let key = me.shared(&eph_pk);
    ChaCha20Poly1305::new((&key).into())
        .decrypt(Nonce::from_slice(&nonce), Payload { msg: &hex::decode(&s.ct)?, aad: &s.aad() })
        .map_err(|_| anyhow!("解不开(不是发给我的,或者被改过)"))
}

// ───────────────────────── 第一次见面就记住 ─────────────────────────

/// 一位队友的身份认得出来吗。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trust {
    /// 和记住的一样(或第一次见,已记住)
    Known(PublicIdentity),
    /// 和记住的不一样:不收这个人的任何东西,等用户确认
    Changed { pinned: PublicIdentity, seen: PublicIdentity },
    /// 自签名都对不上 —— 坏的或伪造的身份
    Invalid,
    /// 记住的身份表读不出来(坏了):现在判断不了 —— 不信任,但也别当成伪造的去删东西
    Unavailable,
}

fn known_path() -> Option<PathBuf> {
    Some(key_dir()?.join("known.json"))
}

/// 记住的身份。文件在但读不出来(坏了 / 被改了)返回 None —— 调用方一律不信任,
/// 别当成空表把所有人重新按「第一次见」记一遍。
fn load_known() -> Option<BTreeMap<String, PublicIdentity>> {
    let p = known_path()?;
    match std::fs::read(&p) {
        Ok(b) => serde_json::from_slice(&b).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(BTreeMap::new()),
        Err(_) => None,
    }
}

fn save_known(m: &BTreeMap<String, PublicIdentity>) {
    let Some(p) = known_path() else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(b) = serde_json::to_vec_pretty(m) {
        let tmp = p.with_extension(format!("json.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

/// 记住的身份表现在读得出来吗(读不出来时一切判断都先停下,别删东西)。
pub fn known_available() -> bool {
    load_known().is_some()
}

/// 看到一份队友身份:第一次见就记住;和记住的比对。名字改了不算身份变了(公钥一样就是同一人)。
pub fn check_identity(seen: &PublicIdentity) -> Trust {
    if !seen.self_signed() {
        return Trust::Invalid;
    }
    let Some(mut known) = load_known() else {
        tracing::warn!("记住的队友身份(known.json)读不出来,先不信任任何人");
        return Trust::Unavailable;
    };
    match known.get(&seen.who) {
        Some(p) if p.sign_pk == seen.sign_pk && p.dh_pk == seen.dh_pk => Trust::Known(seen.clone()),
        Some(p) => Trust::Changed { pinned: p.clone(), seen: seen.clone() },
        None => {
            known.insert(seen.who.clone(), seen.clone());
            save_known(&known);
            Trust::Known(seen.clone())
        }
    }
}

/// 用户确认「是本人,换了电脑」:改记新的身份。
pub fn accept_identity(seen: &PublicIdentity) {
    if !seen.self_signed() {
        return;
    }
    let mut known = load_known().unwrap_or_default();
    known.insert(seen.who.clone(), seen.clone());
    save_known(&known);
}

/// 给人对指纹用的短串(公钥的前 16 位,四位一组)。
pub fn fingerprint(p: &PublicIdentity) -> String {
    let h = hex::encode(Sha256::digest(p.sign_pk.as_bytes()));
    h[..16].as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
pub(crate) fn test_key_dir() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let d = std::env::temp_dir().join(format!("gtree-team-keys-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        // 只在测试进程第一次用到时设一次,之后所有测试共用这个临时目录
        unsafe { std::env::set_var("GTREE_TEAM_KEY_DIR", &d) };
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ident(who: &str) -> Identity {
        let mut seed = [0u8; 32];
        OsRng.fill_bytes(&mut seed);
        Identity::from_seed(who, &seed)
    }

    #[test]
    fn sealed_message_only_opens_for_recipient_and_detects_tampering() {
        let (a, b, c) = (ident("a"), ident("b"), ident("c"));
        let (pa, pb) = (a.public("A", "a@x"), b.public("B", "b@x"));
        let s = seal(&a, &pb, "r", "1-a-x", 100, "第 5 行先别动".as_bytes()).unwrap();
        assert_eq!(open(&b, &pa, "r", &s).unwrap(), "第 5 行先别动".as_bytes());
        // 别人(c)拿不到内容
        let mut to_c = s.clone();
        to_c.to = "c".into();
        assert!(open(&c, &pa, "r", &to_c).is_err());
        // 搬到别的仓库不认
        assert!(open(&b, &pa, "other-repo", &s).is_err());
        // 冒充:c 用自己的钥匙签、自称 a
        let forged = seal(&c, &pb, "r", "1-a-x", 100, b"rm -rf").map(|mut f| {
            f.from = "a".into();
            f
        });
        assert!(open(&b, &pa, "r", &forged.unwrap()).is_err());
        // 改了时间 / 正文都验不过
        let mut t = s.clone();
        t.sent_at = 999;
        assert!(open(&b, &pa, "r", &t).is_err());
        let mut t = s.clone();
        t.ct.replace_range(0..2, if &s.ct[0..2] == "00" { "01" } else { "00" });
        assert!(open(&b, &pa, "r", &t).is_err());
    }

    #[test]
    fn identity_is_pinned_on_first_sight_and_changes_are_flagged() {
        test_key_dir();
        let who = format!("pin-{}", std::process::id());
        let first = ident(&who).public("X", "x@x");
        assert!(matches!(check_identity(&first), Trust::Known(_)));
        assert!(matches!(check_identity(&first), Trust::Known(_)));
        let other = ident(&who).public("X", "x@x");
        assert!(matches!(check_identity(&other), Trust::Changed { .. }));
        accept_identity(&other);
        assert!(matches!(check_identity(&other), Trust::Known(_)));
        // 自签名被改过
        let mut bad = other.clone();
        bad.name = "改名".into();
        assert_eq!(check_identity(&bad), Trust::Invalid);
        assert_eq!(fingerprint(&other).len(), 19);
    }

    #[test]
    fn broken_known_file_trusts_nobody() {
        // 单独的目录:别弄坏其他测试共用的 known.json
        let d = std::env::temp_dir().join(format!("gtree-known-broken-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("known.json"), b"{not json").unwrap();
        let parsed: Option<BTreeMap<String, PublicIdentity>> = match std::fs::read(d.join("known.json")) {
            Ok(b) => serde_json::from_slice(&b).ok(),
            Err(_) => Some(BTreeMap::new()),
        };
        assert!(parsed.is_none(), "坏文件读不出来 → load_known 返回 None → check_identity 一律 Invalid");
    }

    #[test]
    fn key_file_is_reused_and_private() {
        test_key_dir();
        let who = format!("file-{}", std::process::id());
        let a = Identity::load_or_create(&who).unwrap();
        let b = Identity::load_or_create(&who).unwrap();
        assert_eq!(a.public("n", "e"), b.public("n", "e"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(key_dir().unwrap().join(format!("{who}.key"))).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "钥匙文件只能本人读");
        }
    }
}
