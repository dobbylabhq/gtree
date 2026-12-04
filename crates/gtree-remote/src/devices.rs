//! 设备配对:连接码之外,每台手机还要在电脑上被允许一次(见 docs/mobile.md「设备配对」)。
//!
//! - 设备 id = 手机自己那把 Ed25519 公钥的哈希([`crate::ident`]),hello 里对这次握手签名、电脑验过才认;
//!   允许后记录里存下公钥,之后这条记录**只认这把钥匙**。升级前配对的手机(老 id 是随机串)第一次带签名来时,
//!   把老记录绑定到它的公钥(只绑一次);还没升级的旧手机照常放行,设置里标「旧版」([`Device::legacy`]);
//! - 第一次来 → 待确认(电脑上弹提示),允许后存进 `~/.gtree/remote-devices.json`(权限 600);
//! - 待确认 2 分钟不处理作废;被拒绝的 id 10 分钟内再来不再弹;同时待确认的最多 3 个;
//! - 全局限流:10 分钟内最多弹 3 次新提示(换着设备 id 来刷也一样),超出回 [`Verdict::Limited`];
//! - 校验码:电脑上的提示和手机上的等待页都显示,一致才该允许。新手机的由这次握手派生、两边各自算(每次连接都不同,
//!   [`crate::e2e::Binding::pair_check`]);旧手机不会算,用电脑给的 [`check_code`];
//! - 允许过的设备 30 天没用自动失效;设置里可单独移除(调用方据 [`Devices::version`] 断开它已有的连接)。
//! - 旧手机过渡期 [`LEGACY_GRACE`](30 天):从这台电脑**第一次**运行带签名功能的 gtree 起算(起点记进设备表,只记一次,
//!   不按每台设备各自算)。期内没签名的照旧能连 / 配对;到期后没签名的一律回 [`Verdict::Sunset`](手机上说「页面太旧,重新扫码配对」),
//!   老记录也不再凭老 id 绑钥匙(那等于继续信任老 id),要重新配对。判期限用「见过的最大时间」,时钟往回拨不会把期限延长。
//!
//! 时间一律是 unix 秒,带 `_at` 的方法可以注入「现在」,测试不用等。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

pub const PENDING_TTL: u64 = 120;
pub const DENY_TTL: u64 = 600;
pub const IDLE_EXPIRE: u64 = 30 * 24 * 3600;
pub const MAX_PENDING: usize = 3;
/// 全局限流:`PROMPT_WINDOW` 秒内最多弹 `MAX_PROMPTS` 次新提示
pub const PROMPT_WINDOW: u64 = 600;
pub const MAX_PROMPTS: usize = 3;
/// 旧手机(没签名)过渡期:从这台电脑第一次运行带签名功能的 gtree 起 30 天(用户 2026-11-07 定)
pub const LEGACY_GRACE: u64 = 30 * 24 * 3600;
/// 「最后使用」写盘的最小间隔(每个请求都写盘太频繁)
const SAVE_EVERY: u64 = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub allowed_at: u64,
    pub last_used: u64,
    /// 最后一次是哪种方式来的(`lan` / `tailscale` / `relay`)
    pub last_via: String,
    /// 这台手机交上来的 Web Push 订阅(B13 第 8 步;None = 没开推送)。跟着设备存:移除 / 清空 / 30 天失效时一起没了
    pub push: Option<crate::push::Subscription>,
    /// iOS App 交上来的推送登记(票 + 转发服务 + 推送密钥,阶段 3;None = 没开)。和 `push` 一样跟着设备存
    pub apns: Option<crate::apns::AppPush>,
    /// 绑定的公钥(B13 第 5 步)。None = 旧版手机(没签名),下次带签名来时绑定
    pub key: Option<[u8; 32]>,
    /// 电脑上关掉了「能从这台手机新开任务」(B19 第 5 步;默认能,存盘时只记关掉的)
    pub no_task: bool,
}

impl Device {
    /// 旧版:还没绑定钥匙(手机网页 / App 没升级)。设置里标出来,下次连接会自动升级。
    pub fn legacy(&self) -> bool {
        self.key.is_none()
    }

    /// 开着推送(网页的 Web Push 或 App 的转发服务,哪种都算)。设置里显示「推送已开」用
    pub fn push_on(&self) -> bool {
        self.push.is_some() || self.apns.is_some()
    }
}

/// 来的这台设备声称自己是谁。
#[derive(Clone, Copy, Debug)]
pub enum Claim<'a> {
    /// 加密通道里验过签名的(`key` 是它的公钥,`legacy` 是它升级前的老 id)
    Signed { key: &'a [u8; 32], legacy: Option<&'a str> },
    /// 没签名的旧手机,只有 id
    Unsigned(&'a str),
    /// 电脑自己的回环请求(加密通道里已经认过,带的是记录 id)
    Internal(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    /// 已经在等电脑上点「允许」(这次不用再弹)
    Pending,
    /// 第一次来:刚登记了待确认,调用方该去电脑上弹提示
    NewPending,
    /// 被拒绝过(10 分钟内)
    Denied,
    /// 最近新提示太多(全局限流 / 同时等待的太多):这次不弹,过一会儿再来
    Limited,
    /// 这条记录已经绑定了钥匙,来的却没签名(旧页面 / 冒充老 id):拒绝,但不记进「拒绝过」
    Rekeyed,
    /// 旧手机过渡期已过,来的没签名:拒绝,手机上该说「页面太旧,请重新扫码配对」(不记进「拒绝过」)
    Sunset,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDevice {
    pub id: String,
    pub name: String,
    pub via: String,
    pub ip: Option<String>,
    /// 签名设备的公钥:允许时存进记录
    pub key: Option<[u8; 32]>,
    /// 配对校验码(电脑上的提示显示它)。新手机每次连接都不同,手机断线重连后这里跟着换
    pub check: String,
}

struct Pending {
    info: PendingDevice,
    since: u64,
}

#[derive(Default)]
struct Inner {
    allowed: Vec<Device>,
    pending: Vec<Pending>,
    denied: Vec<(String, u64)>,
    /// 最近弹过新提示的时间(全局限流用)
    prompts: Vec<u64>,
    /// 上次把「最后使用」写盘的时间
    saved_at: u64,
    /// 旧手机过渡期的起点(这台电脑第一次运行带签名功能的 gtree 的时间)。None = 没起算(只在内存里的测试),不设期限
    sign_since: Option<u64>,
    /// 见过的最大「现在」:判过渡期用它和真实时间里大的那个,时钟往回拨不会把期限延长
    clock_max: u64,
}

impl Inner {
    /// 判过渡期用的「现在」:真实时间和见过的最大时间取大的(顺手记下)。
    fn grace_now(&mut self, now: u64) -> u64 {
        self.clock_max = self.clock_max.max(now);
        self.clock_max
    }

    /// 过渡期还在不在(没起算 = 一直在)。
    fn legacy_ok(&mut self, now: u64) -> bool {
        match self.sign_since {
            None => true,
            Some(t) => self.grace_now(now) < t.saturating_add(LEGACY_GRACE),
        }
    }
}

pub struct Devices {
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
    /// 移除 / 清空 / 拒绝时 +1:开着的 WS 看到变了就回来问「我还被允许吗」
    version: AtomicU64,
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// 设备 id:手机生成的随机串,只认 `[A-Za-z0-9_-]{16,64}`。
pub fn valid_id(id: &str) -> bool {
    (16..=64).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// 配对校验码:HMAC-SHA256(本进程的随机密钥, 设备 id) 前 4 字节取模成 4 位数。电脑上的提示和手机的等待页都显示它,
/// 同时有别人拿着连接码来请求时,用户能认出哪个是自己的手机(手机端不用算:电脑在 `device_pending` 的回应里带上)。
///
/// 带一把只在电脑内存里的随机密钥:以前是 SHA-256(固定前缀 ‖ id),设备 id 由手机自己定,拿到连接码的人可以离线挑一个
/// 校验码和受害手机相同的 id(1 万次以内),让「两边一致才允许」形同虚设。现在不连上电脑就算不出,而每次新来的 id 都要
/// 弹一次提示(全局 10 分钟最多 3 次),没法在线试。密钥每次启动换一个:待确认最多 2 分钟,重启后重新显示即可。
pub fn check_code(id: &str) -> String {
    use hmac::{Hmac, Mac};
    use rand_core::RngCore;
    static KEY: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    let key = KEY.get_or_init(|| {
        let mut k = [0u8; 32];
        rand_core::OsRng.fill_bytes(&mut k);
        k
    });
    let mut m = <Hmac<sha2::Sha256> as Mac>::new_from_slice(key).expect("HMAC 接受任意长度密钥");
    m.update(b"gtree-pair-check");
    m.update(id.as_bytes());
    let d = m.finalize().into_bytes();
    format!("{:04}", u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 10_000)
}

/// 设备名来自手机(不可信):解码 `%XX`、去掉控制字符和会破坏显示 / 脚本的符号、压缩空白、截到 48 个字符。
pub fn sanitize_name(raw: &str) -> String {
    let decoded = if raw.contains('%') { crate::http::percent_decode(raw) } else { raw.to_string() };
    let cleaned: String = decoded.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !c.is_control() && !matches!(c, '<' | '>' | '"' | '\\' | '`' | '&')).collect();
    let one: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = one.chars().take(48).collect();
    if cut.is_empty() {
        "?".to_string()
    } else {
        cut
    }
}

impl Devices {
    /// 带存盘的;文件里 30 天没用的在读出时就丢掉。
    pub fn open(path: PathBuf) -> Devices {
        let d = Devices { path: Some(path), inner: Mutex::new(Inner::default()), version: AtomicU64::new(0) };
        let t = now();
        d.load(t);
        d.start_grace_at(t);
        d
    }

    /// 旧手机过渡期起算:只在第一次时记下(已经记过就不动),并写盘。[`Devices::open`] 时调用 ——
    /// 设备表在 gtree 启动时就打开,所以「第一次打开设备表」就是「第一次运行带签名功能的 gtree」。
    pub fn start_grace_at(&self, now: u64) {
        let mut g = self.inner.lock().unwrap();
        let now = g.grace_now(now);
        if g.sign_since.is_none() {
            g.sign_since = Some(now);
            self.save(&g);
        }
    }

    /// 旧手机过渡期还剩几天(向上取整;0 = 已过,没签名的手机连不上了)。None = 没起算(不设期限)。
    pub fn legacy_days_left(&self) -> Option<u64> {
        self.legacy_days_left_at(now())
    }

    pub fn legacy_days_left_at(&self, now: u64) -> Option<u64> {
        let mut g = self.inner.lock().unwrap();
        let since = g.sign_since?;
        let left = since.saturating_add(LEGACY_GRACE).saturating_sub(g.grace_now(now));
        Some(left.div_ceil(24 * 3600))
    }

    /// 过渡期还在(没签名的旧手机还能连)。已经连着的旧手机会话靠它发现到期、断开。
    pub fn legacy_ok(&self) -> bool {
        self.legacy_ok_at(now())
    }

    pub fn legacy_ok_at(&self, now: u64) -> bool {
        self.inner.lock().unwrap().legacy_ok(now)
    }

    /// 只在内存里(测试)。
    pub fn in_memory() -> Devices {
        Devices { path: None, inner: Mutex::new(Inner::default()), version: AtomicU64::new(0) }
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    fn load(&self, now: u64) {
        let Some(p) = &self.path else { return };
        let Ok(text) = std::fs::read_to_string(p) else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return };
        let mut g = self.inner.lock().unwrap();
        g.sign_since = v["sign_since"].as_u64();
        g.clock_max = v["clock_max"].as_u64().unwrap_or(0);
        for d in v["devices"].as_array().into_iter().flatten() {
            let (Some(id), Some(name)) = (d["id"].as_str(), d["name"].as_str()) else { continue };
            let dev = Device {
                id: id.to_string(),
                name: sanitize_name(name),
                allowed_at: d["allowed_at"].as_u64().unwrap_or(0),
                last_used: d["last_used"].as_u64().unwrap_or(0),
                last_via: d["last_via"].as_str().unwrap_or("").to_string(),
                // 读盘时照样校验(文件可能被改过):不合规的订阅当没有
                push: d.get("push").filter(|p| !p.is_null()).and_then(|p| crate::push::Subscription::parse(p).ok()),
                // 票过期的读出来就丢掉(转发服务也不认了)
                apns: d.get("apns").filter(|p| !p.is_null()).and_then(|p| crate::apns::AppPush::parse(p).ok()).filter(|a| !a.expired_at(now)),
                key: d["key"].as_str().and_then(|k| hex::decode(k).ok()).and_then(|k| k.try_into().ok()),
                no_task: d["no_task"].as_bool().unwrap_or(false),
            };
            // 用过的时间都是当时的「现在」:一起算进见过的最大时间(老文件没有 clock_max 时也有个底)
            g.clock_max = g.clock_max.max(dev.last_used).max(dev.allowed_at);
            if valid_id(&dev.id) && now.saturating_sub(dev.last_used) <= IDLE_EXPIRE {
                g.allowed.push(dev);
            }
        }
        g.saved_at = now;
    }

    fn save(&self, g: &Inner) {
        let Some(p) = &self.path else { return };
        let list: Vec<_> = g
            .allowed
            .iter()
            .map(|d| {
                let mut v = serde_json::json!({ "id": d.id, "name": d.name, "allowed_at": d.allowed_at, "last_used": d.last_used, "last_via": d.last_via });
                if let Some(p) = &d.push {
                    v["push"] = p.to_json();
                }
                if let Some(a) = &d.apns {
                    v["apns"] = a.to_json();
                }
                if let Some(k) = &d.key {
                    v["key"] = hex::encode(k).into();
                }
                if d.no_task {
                    v["no_task"] = true.into();
                }
                v
            })
            .collect();
        let mut v = serde_json::json!({ "devices": list, "clock_max": g.clock_max });
        if let Some(t) = g.sign_since {
            v["sign_since"] = t.into();
        }
        let _ = crate::token::write_secret(p, &v.to_string());
    }

    /// 一个没签名的(旧手机)请求来了:这台设备现在是什么状态。校验码用 [`check_code`]。
    pub fn check(&self, id: &str, name: &str, via: &str, ip: Option<&str>) -> Verdict {
        self.check_at(id, name, via, ip, now())
    }

    pub fn check_at(&self, id: &str, name: &str, via: &str, ip: Option<&str>, now: u64) -> Verdict {
        self.check_claim_at(Claim::Unsigned(id), name, via, ip, &check_code(id), now).0
    }

    /// 一台设备来了:它现在是什么状态,以及它在设备表里的 id(签名设备是公钥算出的 id,迁移过的老手机是老 id)。
    /// `check` 是这次连接的配对校验码:待确认时存下(电脑上的提示显示它),和上次不同时回 [`Verdict::NewPending`] 让提示刷新。
    pub fn check_claim(&self, claim: Claim, name: &str, via: &str, ip: Option<&str>, check: &str) -> (Verdict, String) {
        self.check_claim_at(claim, name, via, ip, check, now())
    }

    pub fn check_claim_at(&self, claim: Claim, name: &str, via: &str, ip: Option<&str>, check: &str, now: u64) -> (Verdict, String) {
        let mut g = self.inner.lock().unwrap();
        g.denied.retain(|(_, t)| now.saturating_sub(*t) < DENY_TTL);
        g.pending.retain(|p| now.saturating_sub(p.since) < PENDING_TTL);
        let legacy_ok = g.legacy_ok(now);
        // 找它在设备表里的那条;`bind` = 找到的这条还要绑上这把钥匙
        let (rid, key, found, bind) = match claim {
            Claim::Signed { key, legacy } => {
                let kid = crate::ident::key_id(key);
                let by_key = g.allowed.iter().position(|d| d.key.as_ref() == Some(key));
                // id 就是公钥的哈希:没存钥匙的(允许时提示已过期)按 id 认,同样安全
                let by_id = || g.allowed.iter().position(|d| d.id == kid && d.key.is_none());
                // 升级前配对过的老手机:老记录还没绑钥匙时绑到这把上 —— 只有一次,之后这条记录只认这把钥匙
                // 过渡期过了就不再认老 id(那等于继续信任没签名的身份):当新手机,电脑上重新确认一次
                let by_legacy = || legacy.filter(|_| legacy_ok).and_then(|l| g.allowed.iter().position(|d| d.id == l && d.key.is_none()));
                match by_key {
                    Some(i) => (kid, Some(*key), Some(i), false),
                    None => match by_id().or_else(by_legacy) {
                        Some(i) => (kid, Some(*key), Some(i), true),
                        None => (kid, Some(*key), None, false),
                    },
                }
            }
            Claim::Unsigned(id) | Claim::Internal(id) => {
                let i = g.allowed.iter().position(|d| d.id == id);
                if let (Claim::Unsigned(_), Some(i)) = (claim, i) {
                    if g.allowed[i].key.is_some() {
                        return (Verdict::Rekeyed, id.to_string());
                    }
                }
                // 过渡期过了:没签名的一律不认(配过的旧手机、想新配对的旧页面都一样)
                if matches!(claim, Claim::Unsigned(_)) && !legacy_ok {
                    return (Verdict::Sunset, id.to_string());
                }
                (id.to_string(), None, i, false)
            }
        };
        if let Some(i) = found {
            if now.saturating_sub(g.allowed[i].last_used) > IDLE_EXPIRE {
                // 30 天没用:失效,当新设备
                g.allowed.remove(i);
                self.save(&g);
                self.version.fetch_add(1, Ordering::SeqCst);
            } else {
                let d = &mut g.allowed[i];
                let changed = d.last_via != via || bind;
                if bind {
                    d.key = key;
                }
                d.last_used = now;
                d.last_via = via.to_string();
                let record = d.id.clone();
                if changed || now.saturating_sub(g.saved_at) >= SAVE_EVERY {
                    g.saved_at = now;
                    self.save(&g);
                }
                return (Verdict::Allowed, record);
            }
        }
        if g.denied.iter().any(|(d, _)| *d == rid) {
            return (Verdict::Denied, rid);
        }
        if let Some(p) = g.pending.iter_mut().find(|p| p.info.id == rid) {
            // 手机断线重连了:新的一次握手,校验码变了 —— 让电脑上的提示换成新的(不算新提示,不占限流)
            if p.info.check != check {
                p.info.check = check.to_string();
                return (Verdict::NewPending, rid);
            }
            return (Verdict::Pending, rid);
        }
        g.prompts.retain(|t| now.saturating_sub(*t) < PROMPT_WINDOW);
        if g.pending.len() >= MAX_PENDING || g.prompts.len() >= MAX_PROMPTS {
            return (Verdict::Limited, rid);
        }
        g.prompts.push(now);
        g.pending.push(Pending {
            info: PendingDevice { id: rid.clone(), name: sanitize_name(name), via: via.to_string(), ip: ip.map(str::to_string), key, check: check.to_string() },
            since: now,
        });
        (Verdict::NewPending, rid)
    }

    /// 还在等确认的这一台(提示要显示的校验码等)。
    pub fn pending_one(&self, id: &str) -> Option<PendingDevice> {
        self.inner.lock().unwrap().pending.iter().find(|p| p.info.id == id).map(|p| p.info.clone())
    }

    /// 电脑上点了「允许」。`name` / `via` 用提示里那份(待确认已过期也照样允许 —— 人已经点了)。
    pub fn allow(&self, id: &str, name: &str, via: &str) {
        self.allow_at(id, name, via, now())
    }

    pub fn allow_at(&self, id: &str, name: &str, via: &str, now: u64) {
        let mut g = self.inner.lock().unwrap();
        // 签名设备:把提示里那把公钥存进记录(提示已过期也不要紧:id 就是公钥的哈希,下次来按 id 认、再绑上)
        let key = g.pending.iter().find(|p| p.info.id == id).and_then(|p| p.info.key);
        g.pending.retain(|p| p.info.id != id);
        g.denied.retain(|(d, _)| d != id);
        if !g.allowed.iter().any(|d| d.id == id) {
            g.allowed.push(Device { id: id.to_string(), name: sanitize_name(name), allowed_at: now, last_used: now, last_via: via.to_string(), push: None, apns: None, key, no_task: false });
        }
        g.saved_at = now;
        self.save(&g);
    }

    /// 电脑上点了「拒绝」:这个 id 10 分钟内不再弹。
    pub fn deny(&self, id: &str) {
        self.deny_at(id, now())
    }

    pub fn deny_at(&self, id: &str, now: u64) {
        let mut g = self.inner.lock().unwrap();
        g.pending.retain(|p| p.info.id != id);
        g.denied.retain(|(d, _)| d != id);
        g.denied.push((id.to_string(), now));
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    /// 设置里「移除」:从此要重新配对,开着的连接会被 [`Devices::is_allowed`] 发现后断开。
    pub fn remove(&self, id: &str) {
        let mut g = self.inner.lock().unwrap();
        g.allowed.retain(|d| d.id != id);
        self.save(&g);
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    /// 「重新生成连接码」= 清空全部设备。
    pub fn clear(&self) {
        let mut g = self.inner.lock().unwrap();
        // 过渡期的起点和见过的最大时间留着:清空设备不等于重新起算
        *g = Inner { sign_since: g.sign_since, clock_max: g.clock_max, ..Inner::default() };
        self.save(&g);
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    pub fn is_allowed(&self, id: &str) -> bool {
        self.inner.lock().unwrap().allowed.iter().any(|d| d.id == id)
    }

    /// 允许过、还没失效的设备(最近用过的在前)。30 天没用的不列(下次来要重新配对),一直开着的电脑上也一样。
    pub fn list(&self) -> Vec<Device> {
        self.list_at(now())
    }

    pub fn list_at(&self, now: u64) -> Vec<Device> {
        let mut v: Vec<Device> = self.inner.lock().unwrap().allowed.iter().filter(|d| now.saturating_sub(d.last_used) <= IDLE_EXPIRE).cloned().collect();
        v.sort_by_key(|d| std::cmp::Reverse(d.last_used));
        v
    }

    /// 存 / 删这台设备的推送订阅(只有允许过的设备能存;返回是否找到这台设备)。
    pub fn set_push(&self, id: &str, sub: Option<crate::push::Subscription>) -> bool {
        let mut g = self.inner.lock().unwrap();
        let Some(d) = g.allowed.iter_mut().find(|d| d.id == id) else { return false };
        if d.push == sub {
            return true;
        }
        d.push = sub;
        self.save(&g);
        true
    }

    /// 推送失效(推送服务回 404 / 410):只在订阅还是那一条时才删(期间手机可能已经交了新的)。
    pub fn drop_push(&self, id: &str, endpoint: &str) {
        let mut g = self.inner.lock().unwrap();
        let Some(d) = g.allowed.iter_mut().find(|d| d.id == id) else { return };
        if d.push.as_ref().is_some_and(|p| p.endpoint == endpoint) {
            d.push = None;
            self.save(&g);
        }
    }

    /// 存 / 删这台设备的 App 推送登记(只有允许过的设备能存;返回是否找到这台设备)。
    pub fn set_apns(&self, id: &str, reg: Option<crate::apns::AppPush>) -> bool {
        let mut g = self.inner.lock().unwrap();
        let Some(d) = g.allowed.iter_mut().find(|d| d.id == id) else { return false };
        if d.apns == reg {
            return true;
        }
        d.apns = reg;
        self.save(&g);
        true
    }

    /// 转发服务说票作废了(410):只在登记的还是这张票时才删(期间手机可能已经交了新的)。
    pub fn drop_apns(&self, id: &str, ticket: &str) {
        let mut g = self.inner.lock().unwrap();
        let Some(d) = g.allowed.iter_mut().find(|d| d.id == id) else { return };
        if d.apns.as_ref().is_some_and(|a| a.ticket == ticket) {
            d.apns = None;
            self.save(&g);
        }
    }

    pub fn has_apns(&self, id: &str) -> bool {
        self.inner.lock().unwrap().allowed.iter().any(|d| d.id == id && d.apns.is_some())
    }

    /// 这台设备 App 推送票的过期时间(手机据此判断要不要续票)
    pub fn apns_exp(&self, id: &str) -> Option<u64> {
        self.inner.lock().unwrap().allowed.iter().find(|d| d.id == id).and_then(|d| d.apns.as_ref().map(|a| a.exp))
    }

    /// 这台手机能不能新开任务(没这台设备 = 不能)。
    pub fn can_task(&self, id: &str) -> bool {
        self.inner.lock().unwrap().allowed.iter().any(|d| d.id == id && !d.no_task)
    }

    /// 电脑设置里开 / 关「能从这台手机新开任务」。
    pub fn set_can_task(&self, id: &str, on: bool) {
        let mut g = self.inner.lock().unwrap();
        let Some(d) = g.allowed.iter_mut().find(|d| d.id == id) else { return };
        if d.no_task != !on {
            d.no_task = !on;
            self.save(&g);
        }
    }

    pub fn has_push(&self, id: &str) -> bool {
        self.inner.lock().unwrap().allowed.iter().any(|d| d.id == id && d.push.is_some())
    }

    /// 还在等确认的(设置里不显示,给测试 / 调试看)。
    pub fn pending(&self) -> Vec<PendingDevice> {
        self.inner.lock().unwrap().pending.iter().map(|p| p.info.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn 推送订阅_存盘读回_坏的丢掉_只给允许过的设备() {
        use base64::Engine as _;
        let dir = std::env::temp_dir().join(format!("gtree-dev-push-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("remote-devices.json");
        let ua = p256::SecretKey::random(&mut rand_core::OsRng).public_key();
        let ua = p256::elliptic_curve::sec1::ToEncodedPoint::to_encoded_point(&ua, false);
        let b = |x: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(x);
        let sub = crate::push::Subscription::parse(&serde_json::json!({ "endpoint": "https://web.push.apple.com/q", "keys": { "p256dh": b(ua.as_bytes()), "auth": b(&[5u8; 16]) } })).unwrap();
        let d = Devices::open(path.clone());
        assert!(!d.set_push(A, Some(sub.clone())), "没允许过的设备存不了");
        d.allow(A, "iPhone", "relay");
        d.allow(B, "Android", "relay");
        assert!(d.set_push(A, Some(sub.clone())));
        assert!(d.has_push(A) && !d.has_push(B));
        // 读回来还在
        let d2 = Devices::open(path.clone());
        assert_eq!(d2.list().iter().find(|x| x.id == A).unwrap().push.as_ref(), Some(&sub));
        // 推送服务说失效:endpoint 对得上才删
        d2.drop_push(A, "https://web.push.apple.com/other");
        assert!(d2.has_push(A));
        d2.drop_push(A, "https://web.push.apple.com/q");
        assert!(!d2.has_push(A));
        // 文件里被改坏的订阅(endpoint 换成内网地址)读出来当没有
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        v["devices"][0]["push"] = serde_json::json!({ "endpoint": "https://10.0.0.1/x", "keys": { "p256dh": b(ua.as_bytes()), "auth": b(&[5u8; 16]) } });
        std::fs::write(&path, v.to_string()).unwrap();
        assert!(Devices::open(path.clone()).list().iter().all(|x| x.push.is_none()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn app推送登记_存盘读回_按票删_移除清空即删_过期的票读出来就丢() {
        use base64::Engine as _;
        let dir = std::env::temp_dir().join(format!("gtree-dev-apns-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("remote-devices.json");
        let mk = |ticket: &str, exp: u64| {
            crate::apns::AppPush::parse(&serde_json::json!({
                "relay": "https://push.example.com", "ticket": ticket,
                "key": base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([6u8; 32]), "exp": exp
            }))
            .unwrap()
        };
        let far = now() + 20 * 24 * 3600;
        let reg = mk(&"T".repeat(64), far);
        let d = Devices::open(path.clone());
        assert!(!d.set_apns(A, Some(reg.clone())), "没允许过的设备存不了");
        d.allow(A, "iPhone", "relay");
        d.allow(B, "iPad", "relay");
        assert!(d.set_apns(A, Some(reg.clone())));
        assert!(d.has_apns(A) && !d.has_apns(B));
        assert_eq!(d.apns_exp(A), Some(far));
        let a = d.list().into_iter().find(|x| x.id == A).unwrap();
        assert!(a.push_on() && a.push.is_none(), "App 推送也算「推送已开」");
        // 读回来还在、推送密钥也在(写盘的文件权限 600,同设备表)
        let d2 = Devices::open(path.clone());
        assert_eq!(d2.list().iter().find(|x| x.id == A).unwrap().apns.as_ref(), Some(&reg));
        // 转发服务说作废:票对得上才删(手机可能已经换了新票)
        d2.drop_apns(A, &"U".repeat(64));
        assert!(d2.has_apns(A));
        d2.drop_apns(A, &"T".repeat(64));
        assert!(!d2.has_apns(A));
        // 过期的票读出来就丢
        d2.set_apns(A, Some(mk(&"V".repeat(64), now() - 1)));
        assert!(Devices::open(path.clone()).list().iter().all(|x| x.apns.is_none()));
        // 移除设备 / 清空(换连接码):票一起没了
        let d3 = Devices::open(path.clone());
        d3.set_apns(A, Some(reg.clone()));
        d3.set_apns(B, Some(reg.clone()));
        d3.remove(A);
        assert!(!d3.has_apns(A) && d3.has_apns(B));
        d3.clear();
        assert!(!d3.has_apns(B));
        assert!(Devices::open(path.clone()).list().is_empty());
        // 文件里被改坏的登记(转发服务换成内网地址)读出来当没有
        let d4 = Devices::open(path.clone());
        d4.allow(A, "iPhone", "relay");
        d4.set_apns(A, Some(reg));
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        v["devices"][0]["apns"]["relay"] = serde_json::json!("https://10.0.0.1");
        std::fs::write(&path, v.to_string()).unwrap();
        assert!(Devices::open(path.clone()).list().iter().all(|x| x.apns.is_none()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn app推送登记_设备三十天没用失效时一起没了() {
        let d = Devices::in_memory();
        d.allow_at(A, "iPhone", "relay", 1_000);
        let reg = crate::apns::AppPush::parse(&serde_json::json!({ "ticket": "T".repeat(64), "key": "BgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgY", "exp": u64::MAX / 2 })).unwrap();
        d.set_apns(A, Some(reg));
        assert_eq!(d.list_at(1_000).len(), 1);
        assert!(d.list_at(1_000 + IDLE_EXPIRE + 1).is_empty(), "设置列表和推送目标都从 list 来,30 天没用的不再推");
    }

    #[test]
    fn 第一次来_待确认_只弹一次() {
        let d = Devices::in_memory();
        assert_eq!(d.check_at(A, "iPhone", "lan", Some("10.0.0.5"), 100), Verdict::NewPending);
        assert_eq!(d.check_at(A, "iPhone", "lan", Some("10.0.0.5"), 102), Verdict::Pending);
        assert_eq!(d.check_at(A, "iPhone", "lan", None, 104), Verdict::Pending);
        assert_eq!(d.pending().len(), 1);
        assert_eq!(d.pending()[0], PendingDevice { id: A.into(), name: "iPhone".into(), via: "lan".into(), ip: Some("10.0.0.5".into()), key: None, check: check_code(A) });
    }

    #[test]
    fn 允许后放行_记最后方式() {
        let d = Devices::in_memory();
        d.check_at(A, "iPhone", "lan", None, 100);
        d.allow_at(A, "iPhone", "lan", 105);
        assert_eq!(d.check_at(A, "iPhone", "relay", None, 110), Verdict::Allowed);
        let l = d.list_at(110);
        assert_eq!((l[0].last_via.as_str(), l[0].last_used, l[0].allowed_at), ("relay", 110, 105));
        assert!(d.pending().is_empty());
    }

    #[test]
    fn 拒绝后十分钟内不再弹_之后又弹() {
        let d = Devices::in_memory();
        d.check_at(A, "x", "lan", None, 100);
        d.deny_at(A, 110);
        assert_eq!(d.check_at(A, "x", "lan", None, 111), Verdict::Denied);
        assert_eq!(d.check_at(A, "x", "lan", None, 110 + DENY_TTL - 1), Verdict::Denied);
        assert_eq!(d.check_at(A, "x", "lan", None, 110 + DENY_TTL), Verdict::NewPending);
    }

    #[test]
    fn 待确认两分钟作废() {
        let d = Devices::in_memory();
        assert_eq!(d.check_at(A, "x", "lan", None, 100), Verdict::NewPending);
        assert_eq!(d.check_at(A, "x", "lan", None, 100 + PENDING_TTL - 1), Verdict::Pending);
        // 过期后再来 = 当新的,重新弹
        assert_eq!(d.check_at(A, "x", "lan", None, 100 + PENDING_TTL + 1), Verdict::NewPending);
    }

    #[test]
    fn 同时待确认最多三个_超出直接拒绝() {
        let d = Devices::in_memory();
        for (i, c) in ["c", "d", "e"].iter().enumerate() {
            assert_eq!(d.check_at(&c.repeat(20), "x", "lan", None, 100 + i as u64), Verdict::NewPending);
        }
        assert_eq!(d.check_at(&"f".repeat(20), "x", "lan", None, 110), Verdict::Limited);
        // 已经在等的还是 Pending;等的过期了有空位,但 10 分钟内已经弹过 3 次 —— 全局限流仍挡着
        assert_eq!(d.check_at(&"c".repeat(20), "x", "lan", None, 111), Verdict::Pending);
        assert_eq!(d.check_at(&"f".repeat(20), "x", "lan", None, 100 + PENDING_TTL + 5), Verdict::Limited);
        // 最早那次提示满 10 分钟后又能弹
        assert_eq!(d.check_at(&"f".repeat(20), "x", "lan", None, 100 + PROMPT_WINDOW), Verdict::NewPending);
    }

    #[test]
    fn 全局限流_十分钟三次_换id刷也没用() {
        let d = Devices::in_memory();
        // 每次都拒掉(不占「同时待确认」的名额),只看提示次数
        for (i, c) in ["g", "h", "i"].iter().enumerate() {
            let t = 1000 + i as u64 * 10;
            assert_eq!(d.check_at(&c.repeat(20), "x", "relay", None, t), Verdict::NewPending);
            d.deny_at(&c.repeat(20), t + 1);
        }
        assert_eq!(d.check_at(&"j".repeat(20), "x", "relay", None, 1050), Verdict::Limited);
        assert!(d.pending().is_empty());
        // 允许过的设备不受影响
        d.allow_at(A, "mine", "lan", 1050);
        assert_eq!(d.check_at(A, "mine", "lan", None, 1051), Verdict::Allowed);
        assert_eq!(d.check_at(&"j".repeat(20), "x", "relay", None, 1000 + PROMPT_WINDOW), Verdict::NewPending);
    }

    #[test]
    fn 校验码_四位_稳定_因设备而异() {
        let a = check_code(A);
        assert_eq!(a.len(), 4);
        assert!(a.bytes().all(|c| c.is_ascii_digit()));
        assert_eq!(a, check_code(A));
        // 带随机密钥,两个 id 恰好相同的概率 1/10000:看一批 id 不全相同
        let codes: std::collections::HashSet<String> = (0..20).map(|i| check_code(&format!("{A}{i}"))).collect();
        assert!(codes.len() > 10);
    }

    #[test]
    fn 校验码_外人离线算不出() {
        use sha2::{Digest, Sha256};
        // 旧算法(无密钥)谁都能算;现在的结果和它对不上(20 个 id 全碰巧相同的概率可忽略)
        let old = |id: &str| {
            let d = Sha256::new().chain_update(b"gtree-pair-check").chain_update(id.as_bytes()).finalize();
            format!("{:04}", u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 10_000)
        };
        let same = (0..20).map(|i| format!("{B}{i}")).filter(|id| old(id) == check_code(id)).count();
        assert!(same < 3, "校验码不该能用公开算法离线算出");
    }

    #[test]
    fn 三十天没用自动失效() {
        let d = Devices::in_memory();
        d.allow_at(A, "x", "lan", 1000);
        assert_eq!(d.check_at(A, "x", "lan", None, 1000 + IDLE_EXPIRE), Verdict::Allowed);
        // 用过一次就重新计时
        let t = 1000 + IDLE_EXPIRE;
        assert_eq!(d.check_at(A, "x", "lan", None, t + IDLE_EXPIRE), Verdict::Allowed);
        assert_eq!(d.check_at(A, "x", "lan", None, t + 2 * IDLE_EXPIRE + 5), Verdict::NewPending);
        assert!(!d.is_allowed(A));
    }

    #[test]
    fn 设置列表不显示已过三十天的() {
        let d = Devices::in_memory();
        d.allow_at(A, "a", "lan", 1000);
        d.allow_at(B, "b", "lan", 1000 + IDLE_EXPIRE);
        assert_eq!(d.list_at(1000 + IDLE_EXPIRE).len(), 2);
        let l = d.list_at(1000 + IDLE_EXPIRE + 1);
        assert_eq!((l.len(), l[0].id.as_str()), (1, B));
    }

    #[test]
    fn 移除和清空_版本号变_立即不再允许() {
        let d = Devices::in_memory();
        d.allow_at(A, "a", "lan", 1);
        d.allow_at(B, "b", "lan", 1);
        let v = d.version();
        d.remove(A);
        assert!(d.version() > v && !d.is_allowed(A) && d.is_allowed(B));
        assert_eq!(d.check_at(A, "a", "lan", None, 5), Verdict::NewPending);
        let v = d.version();
        d.clear();
        assert!(d.version() > v && !d.is_allowed(B) && d.list().is_empty() && d.pending().is_empty());
    }

    #[test]
    fn 新开任务_默认能_关掉存盘() {
        let dir = std::env::temp_dir().join(format!("gtree-remote-task-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("remote-devices.json");
        let d = Devices::open(p.clone());
        d.allow_at(A, "iPhone", "lan", now());
        assert!(d.can_task(A));
        assert!(!d.can_task(B), "没配对的设备不能");
        d.set_can_task(A, false);
        assert!(!Devices::open(p.clone()).can_task(A), "关掉的读回来还是关");
        d.set_can_task(A, true);
        assert!(Devices::open(p).can_task(A));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 存盘_权限600_重读_过期的丢掉() {
        let dir = std::env::temp_dir().join(format!("gtree-remote-dev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("remote-devices.json");
        let d = Devices::open(p.clone());
        let t = now();
        d.allow_at(A, "iPhone · Safari", "lan", t);
        d.allow_at(B, "old", "relay", t - IDLE_EXPIRE - 100);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let d2 = Devices::open(p);
        let l = d2.list();
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].id.as_str(), l[0].name.as_str(), l[0].last_via.as_str()), (A, "iPhone · Safari", "lan"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn signed(key: &[u8; 32], legacy: Option<&'static str>) -> Claim<'static> {
        // 测试里钥匙活得够久:泄漏一份拿 'static
        Claim::Signed { key: Box::leak(Box::new(*key)), legacy }
    }

    #[test]
    fn 签名设备_待确认带钥匙和校验码_允许后只认这把钥匙() {
        let d = Devices::in_memory();
        let k = [1u8; 32];
        let kid = crate::ident::key_id(&k);
        let (v, rid) = d.check_claim_at(signed(&k, None), "iPhone", "relay", None, "1234", 100);
        assert_eq!((v, rid.as_str()), (Verdict::NewPending, kid.as_str()));
        assert_eq!(d.pending_one(&kid).map(|p| (p.key, p.check)), Some((Some(k), "1234".to_string())));
        // 手机重连:新的握手、新的校验码 —— 提示要刷新(NewPending),但不占限流
        assert_eq!(d.check_claim_at(signed(&k, None), "iPhone", "relay", None, "1234", 101).0, Verdict::Pending);
        assert_eq!(d.check_claim_at(signed(&k, None), "iPhone", "relay", None, "5678", 102).0, Verdict::NewPending);
        assert_eq!(d.pending_one(&kid).unwrap().check, "5678");
        d.allow_at(&kid, "iPhone", "relay", 103);
        assert_eq!(d.list_at(103)[0].key, Some(k));
        assert!(!d.list_at(103)[0].legacy());
        assert_eq!(d.check_claim_at(signed(&k, None), "iPhone", "relay", None, "0000", 104), (Verdict::Allowed, kid.clone()));
        // 拿着这个 id 但没签名(冒充):拒绝
        assert_eq!(d.check_claim_at(Claim::Unsigned(&kid), "x", "relay", None, "0000", 105).0, Verdict::Rekeyed);
        // 别的钥匙:是另一台新设备
        assert_eq!(d.check_claim_at(signed(&[2u8; 32], None), "x", "relay", None, "0000", 106).0, Verdict::NewPending);
        // 电脑自己的回环请求按记录 id 认
        assert_eq!(d.check_claim_at(Claim::Internal(&kid), "", "relay", None, "", 107).0, Verdict::Allowed);
    }

    #[test]
    fn 提示过期后才允许_下次按id认并绑上钥匙() {
        let d = Devices::in_memory();
        let k = [3u8; 32];
        let kid = crate::ident::key_id(&k);
        d.check_claim_at(signed(&k, None), "iPhone", "lan", None, "1111", 100);
        d.allow_at(&kid, "iPhone", "lan", 100 + PENDING_TTL + 10);
        // 允许时提示已经作废,记录里没存到钥匙;id 是公钥的哈希,按 id 认出后绑上
        assert_eq!(d.check_claim_at(signed(&k, None), "iPhone", "lan", None, "2222", 400).0, Verdict::Allowed);
        assert_eq!(d.list_at(400)[0].key, Some(k));
    }

    #[test]
    fn 旧设备迁移_只绑一次() {
        let d = Devices::in_memory();
        d.allow_at(A, "老 iPhone", "lan", 100);
        assert!(d.list_at(100)[0].legacy());
        // 过渡期:没签名的旧手机照常放行
        assert_eq!(d.check_at(A, "老 iPhone", "lan", None, 101), Verdict::Allowed);
        // 第一次带签名来:老记录绑到这把钥匙,记录 id 不变(推送订阅等跟着走)
        let k = [4u8; 32];
        assert_eq!(d.check_claim_at(signed(&k, Some(A)), "iPhone", "lan", None, "1", 102), (Verdict::Allowed, A.to_string()));
        let l = d.list_at(102);
        assert_eq!((l.len(), l[0].id.as_str(), l[0].key), (1, A, Some(k)));
        // 之后:同一把钥匙照常;没签名拿老 id 来 → 拒绝;另一把钥匙拿老 id 来迁移 → 不认,当新设备待确认
        assert_eq!(d.check_claim_at(signed(&k, Some(A)), "iPhone", "lan", None, "1", 103), (Verdict::Allowed, A.to_string()));
        assert_eq!(d.check_at(A, "x", "lan", None, 104), Verdict::Rekeyed);
        let k2 = [5u8; 32];
        let (v, rid) = d.check_claim_at(signed(&k2, Some(A)), "x", "lan", None, "2", 105);
        assert_eq!((v, rid), (Verdict::NewPending, crate::ident::key_id(&k2)));
        assert_eq!(d.list_at(105).iter().find(|x| x.id == A).unwrap().key, Some(k), "老记录没被第二把钥匙抢走");
        assert!(!d.is_allowed(&crate::ident::key_id(&k2)));
    }

    #[test]
    fn 钥匙存盘读回() {
        let dir = std::env::temp_dir().join(format!("gtree-dev-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("remote-devices.json");
        let d = Devices::open(p.clone());
        let t = now();
        d.allow_at(A, "old", "lan", t);
        d.check_claim_at(signed(&[6u8; 32], Some(A)), "old", "lan", None, "1", t);
        d.allow_at(B, "legacy", "lan", t);
        let d2 = Devices::open(p);
        assert_eq!(d2.check_at(A, "x", "lan", None, t), Verdict::Rekeyed);
        assert_eq!(d2.check_claim_at(signed(&[6u8; 32], None), "x", "lan", None, "1", t), (Verdict::Allowed, A.to_string()));
        assert!(d2.list().iter().find(|x| x.id == B).unwrap().legacy());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 名字和id校验() {
        assert!(valid_id(A) && valid_id(&"a-_Z9".repeat(5)));
        assert!(!valid_id("short") && !valid_id(&"a".repeat(65)) && !valid_id("has space has space ") && !valid_id("../../etc/passwd/x"));
        assert_eq!(sanitize_name("iPhone%20%C2%B7%20Safari"), "iPhone · Safari");
        assert_eq!(sanitize_name("  a\n\tb  "), "a b");
        assert_eq!(sanitize_name("<script>\"x\"</script>"), "scriptx/script");
        assert_eq!(sanitize_name(&"长".repeat(100)).chars().count(), 48);
        assert_eq!(sanitize_name(""), "?");
        assert_eq!(sanitize_name("\u{7}\u{1b}[31m"), "[31m");
    }

    const DAY: u64 = 24 * 3600;

    #[test]
    fn 过渡期_起算点只记一次_重开和清空都不重新起算() {
        let dir = std::env::temp_dir().join(format!("gtree-dev-grace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("remote-devices.json");
        let d = Devices::open(p.clone());
        let first = d.legacy_days_left().unwrap();
        assert!(first == 30, "第一次运行:还剩 30 天,实际 {first}");
        let since = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&p).unwrap()).unwrap()["sign_since"].as_u64().unwrap();
        // 再起一次(下次启动):不改起点
        d.start_grace_at(since + 5 * DAY);
        let d2 = Devices::open(p.clone());
        d2.start_grace_at(since + 6 * DAY);
        assert_eq!(d2.legacy_days_left_at(since + 10 * DAY), Some(20));
        // 「重新生成连接码」清空设备:起点留着
        d2.clear();
        assert_eq!(d2.legacy_days_left_at(since + 10 * DAY), Some(20));
        assert_eq!(Devices::open(p).legacy_days_left_at(since + 10 * DAY), Some(20));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 过渡期_到期前旧手机照常_到期后一律拒() {
        let d = Devices::in_memory();
        // 没起算(只在内存里):不设期限
        assert_eq!(d.legacy_days_left_at(1000), None);
        let t0 = 1000;
        d.start_grace_at(t0);
        d.allow_at(A, "old", "lan", t0);
        // 期内:配过的旧手机放行,新的旧手机照常能配对
        assert_eq!(d.legacy_days_left_at(t0 + DAY / 2), Some(30));
        assert_eq!(d.check_at(A, "old", "lan", None, t0 + 20 * DAY), Verdict::Allowed);
        assert_eq!(d.legacy_days_left_at(t0 + 29 * DAY + 1), Some(1));
        assert_eq!(d.check_at(B, "new-old", "lan", None, t0 + LEGACY_GRACE - 1), Verdict::NewPending);
        // 到期:配过的、在等确认的、新来的,没签名的都拒(不记进「拒绝过」,设备记录还在)
        assert_eq!(d.legacy_days_left_at(t0 + LEGACY_GRACE), Some(0));
        assert_eq!(d.check_at(A, "old", "lan", None, t0 + LEGACY_GRACE), Verdict::Sunset);
        assert_eq!(d.check_at(B, "new-old", "lan", None, t0 + LEGACY_GRACE), Verdict::Sunset);
        assert_eq!(d.check_at(&"c".repeat(20), "x", "lan", None, t0 + LEGACY_GRACE + 1), Verdict::Sunset);
        assert!(!d.legacy_ok_at(t0 + LEGACY_GRACE));
        assert!(d.is_allowed(A) && d.list_at(t0 + LEGACY_GRACE)[0].legacy());
        // 加密通道里认过的回环请求不受影响(那边已经按签名 / 过渡期判过了)
        assert_eq!(d.check_claim_at(Claim::Internal(A), "old", "lan", None, "0", t0 + LEGACY_GRACE).0, Verdict::Allowed);
    }

    #[test]
    fn 过渡期_已绑定钥匙的设备不受影响_到期后不再凭老id绑钥匙() {
        let d = Devices::in_memory();
        let t0 = 1000;
        d.start_grace_at(t0);
        let k = [3u8; 32];
        let kid = crate::ident::key_id(&k);
        // 期内迁移过的老手机:到期后带签名照常
        d.allow_at(A, "migrated", "lan", t0);
        assert_eq!(d.check_claim_at(signed(&k, Some(A)), "x", "lan", None, "1", t0 + DAY), (Verdict::Allowed, A.to_string()));
        let end = t0 + LEGACY_GRACE;
        assert_eq!(d.check_claim_at(signed(&k, None), "x", "lan", None, "1", end + DAY), (Verdict::Allowed, A.to_string()));
        // 签名设备配对:到期后照常(待确认 → 允许 → 放行)
        let k2 = [4u8; 32];
        let kid2 = crate::ident::key_id(&k2);
        assert_eq!(d.check_claim_at(signed(&k2, None), "new", "lan", None, "2", end + DAY).0, Verdict::NewPending);
        d.allow_at(&kid2, "new", "lan", end + DAY);
        assert_eq!(d.check_claim_at(signed(&k2, None), "new", "lan", None, "2", end + DAY + 1), (Verdict::Allowed, kid2.clone()));
        // 到期时还没升级的老记录:升级后的手机拿老 id 来也不再绑,当新手机在电脑上确认一次
        d.allow_at(B, "late", "lan", end - DAY);
        let k3 = [5u8; 32];
        let (v, rid) = d.check_claim_at(signed(&k3, Some(B)), "late", "lan", None, "3", end + DAY);
        assert_eq!((v, rid.as_str()), (Verdict::NewPending, crate::ident::key_id(&k3).as_str()));
        assert!(d.list_at(end + DAY).iter().find(|x| x.id == B).unwrap().legacy());
        assert_ne!(kid, rid);
    }

    #[test]
    fn 过渡期_时钟往回拨不延长期限() {
        let d = Devices::in_memory();
        let t0 = 1_000_000;
        d.start_grace_at(t0);
        d.allow_at(A, "old", "lan", t0);
        assert_eq!(d.check_at(A, "old", "lan", None, t0 + LEGACY_GRACE + 10), Verdict::Sunset);
        // 时钟拨回 20 天前:还是到期
        assert_eq!(d.check_at(A, "old", "lan", None, t0 + 10 * DAY), Verdict::Sunset);
        assert_eq!(d.legacy_days_left_at(t0 + 10 * DAY), Some(0));
        // 期内看过的最大时间也算:看过第 25 天后拨回第 5 天,剩余天数不变多
        let d = Devices::in_memory();
        d.start_grace_at(t0);
        assert_eq!(d.legacy_days_left_at(t0 + 25 * DAY), Some(5));
        assert_eq!(d.legacy_days_left_at(t0 + 5 * DAY), Some(5));
        // 起算前时钟就被拨回过(第一次运行时见过更晚的时间):起点按见过的最大时间记
        let d = Devices::in_memory();
        d.legacy_ok_at(t0 + 10 * DAY);
        d.start_grace_at(t0);
        assert_eq!(d.legacy_days_left_at(t0), Some(30));
    }

    #[test]
    fn 过渡期_重开后见过的最大时间还在() {
        let dir = std::env::temp_dir().join(format!("gtree-dev-clock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("remote-devices.json");
        // 手写一份文件:起点和见过的最大时间都在「未来」(= 现在的时钟被拨回过)
        let t = now();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&p, serde_json::json!({ "devices": [], "sign_since": t - 10 * DAY, "clock_max": t + 25 * DAY }).to_string()).unwrap();
        let d = Devices::open(p.clone());
        assert_eq!(d.legacy_days_left(), Some(0));
        assert!(!d.legacy_ok());
        // 老文件没有 clock_max:设备的最后使用时间也算见过的时间
        std::fs::write(&p, serde_json::json!({ "devices": [{ "id": A, "name": "old", "allowed_at": t - DAY, "last_used": t + 21 * DAY, "last_via": "lan" }], "sign_since": t - 10 * DAY }).to_string()).unwrap();
        let d = Devices::open(p.clone());
        assert_eq!(d.legacy_days_left(), Some(0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
