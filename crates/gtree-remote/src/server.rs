//! 服务本体:监听、鉴权、路由、WebSocket。每个连接一个线程(上限 [`MAX_CONNS`]),全部同步。
//!
//! 为什么不用 tiny_http:它的 `upgrade()` 交出来的是一个不透明的 `Box<dyn Read + Write>`,没法设读超时,
//! 也没法拆成读写两半 —— WebSocket 要「等手机输入的同时随时往外推帧」,只能一个线程里读超时轮询。
//! 所以这里自己收请求(`httparse` 只解析)、握手(`tungstenite::handshake::derive_accept_key`),
//! 帧的编解码仍交给 tungstenite。

use std::io;
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tungstenite::protocol::{Role, WebSocketConfig};
use tungstenite::{Message, WebSocket};

use crate::http::{self, Request};
use crate::devices::{self, Devices, PendingDevice, Verdict};
use crate::{files, images, token, AnswerError, DelegateError, Host, TaskError, TermConn, TermError, TermOut};

/// 同时处理的连接数上限(手机一个 events + 几个终端,绰绰有余;挡住乱连的)
const MAX_CONNS: usize = 64;
/// 同一个(非本机)IP 最多同时占几条连接。手机现在只开一条加密通道 + 偶尔取静态文件;
/// 不设的话局域网里任何一台设备开 64 条慢连接就把连接位占满(本机回环不限:中继隧道和加密通道的回环都从 127.0.0.1 来)
const MAX_CONNS_PER_IP: usize = 16;
/// WS 读超时 = 推送的最大额外延迟(帧本身每秒最多 30 个,够用)
/// WS 线程读一次等多久(也是往外发的最长延迟)。平时 30ms;手机刚发过消息(按键)的 0.4 秒里降到 10ms,回显少等一截 ——
/// 一直 10ms 的话每条连接每秒醒 100 次,一台手机常开着 3 条
const WS_POLL: Duration = Duration::from_millis(30);
/// 2026-12 量过:一条「手机 → 电脑 → 手机」的消息要穿过 加密通道线程(读超时 30ms 才发外发队列)→ 回环桥(读超时 15ms 才转手机来的)
/// → 本机 WS 线程(读超时 30ms 才推),三段轮询叠起来平均多 30–60ms(走中继时每个来回都多这一截)。
/// 现在三段都是「有动静后 2 秒内 2ms 一轮,安静了退回原来的间隔」:打字、点按钮这类连续操作几乎不等;
/// 安静时每条连接每秒仍只醒 30–60 次
const WS_POLL_FAST: Duration = Duration::from_millis(2);
const WS_FAST_FOR: Duration = Duration::from_millis(2000);

/// 调试版对比用:`GTREE_DEBUG_OLD_POLL=1` 用改之前的间隔(快拍 10ms、0.4 秒;通道和回环桥不提速)。
pub(crate) fn old_poll() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| cfg!(debug_assertions) && std::env::var("GTREE_DEBUG_OLD_POLL").is_ok_and(|v| v == "1"))
}

/// 读超时:最近 `WS_FAST_FOR` 内有过动静就快拍。
pub(crate) fn poll_for(last_activity: Option<Instant>, idle: Duration) -> Duration {
    if old_poll() {
        return if idle == WS_POLL && last_activity.is_some_and(|t| t.elapsed() < Duration::from_millis(400)) { Duration::from_millis(10) } else { idle };
    }
    if last_activity.is_some_and(|t| t.elapsed() < WS_FAST_FOR) {
        WS_POLL_FAST
    } else {
        idle
    }
}
const PING_EVERY: Duration = Duration::from_secs(15);
/// 这么久没收到对方任何东西(含 pong)就断开
const DEAD_AFTER: Duration = Duration::from_secs(60);
/// 终端 WS 单条消息上限
const MAX_WS_MSG: usize = 256 * 1024;
/// accept 线程多久看一次 stop(也是新连接的最大额外延迟)
const ACCEPT_POLL: Duration = Duration::from_millis(40);
/// 停服务时最多等 accept 线程这么久(drop 在界面线程上)
const STOP_WAIT: Duration = Duration::from_millis(500);

pub struct Config {
    /// 监听哪些地址:局域网 IP、只听 127.0.0.1(给以后的隧道客户端转发用)、或两个一起。至少一个
    pub binds: Vec<SocketAddr>,
    pub token: String,
    /// 手机网页所在目录(`GET /` 和静态文件);None 时 `/` 给一页说明
    pub web_root: Option<PathBuf>,
    /// 请求体上限
    pub max_body: usize,
    /// 每个监听地址是哪种方式(`lan` / `tailscale` / `relay`),和 `binds` 一一对应;设备配对的提示里要写
    pub labels: Vec<String>,
    /// 设备配对用的设备表(界面持有,服务重启不丢);None = 内存里新建一份
    pub devices: Option<Arc<Devices>>,
    /// 不再接受明文 `/api/*`(只留 /healthz 和静态页),接口一律走 `/__e2e__` 加密通道
    pub require_e2e: bool,
    /// `/api/*` 要求设备已被允许(设备 id 只认 `X-Gtree-Device` 头 —— 网址里的会进日志 / 浏览历史,也更容易被伪造)
    pub require_device: bool,
    /// Web Push 的 VAPID 公钥(`GET /api/push` 交给手机订阅用);None = 这台电脑不提供推送
    pub push_key: Option<String>,
    /// 电脑的固定身份:加密通道的 state 里对这次握手签名(见 ident.rs「电脑身份」)。None = 不签(老行为 / 测试)
    pub host_key: Option<Arc<crate::ident::HostKey>>,
    /// 这台电脑现在开着的所有路线(`{kind:"lan"|"tailscale"|"relay", base}`):设备被允许后在 state 里交给手机,
    /// 手机下次同时试这几条(见 docs/mobile.md 第六节「几条路同时开」)。只是「去哪试」的线索,连上照样要验连接码和电脑签名
    pub routes: Vec<Value>,
}

impl Config {
    pub fn new(bind: SocketAddr, token: String) -> Self {
        Self {
            binds: vec![bind],
            token,
            web_root: None,
            max_body: 64 * 1024,
            labels: vec!["lan".into()],
            devices: None,
            require_e2e: false,
            require_device: false,
            push_key: None,
            host_key: None,
            routes: Vec::new(),
        }
    }
}

/// 有没有手机连着。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Activity {
    /// 开着的 WebSocket 数(手机网页开着时有一条 events,每个打开的终端再加一条)
    pub ws: usize,
    /// 最近一次带着对的连接码的请求距今多久
    pub last_auth: Option<Duration>,
}

struct Shared {
    token: RwLock<String>,
    /// 连接码换过一次就 +1:开着的 WS 看到变了就断开(「重新生成 = 踢掉所有手机」)
    token_ver: AtomicU64,
    host: Arc<dyn Host>,
    web_root: Option<PathBuf>,
    max_body: usize,
    devices: Arc<Devices>,
    require_e2e: bool,
    require_device: bool,
    /// 加密通道把解密出的请求回环给自己时带的暗号(每次启动随机,只在本机内部传):有它的请求不受「禁止明文」限制
    internal: String,
    /// (agents 的 JSON, 带 `t:"agents"` 的推送文本)
    agents: Mutex<(Value, String)>,
    subs: Mutex<Vec<Sender<String>>>,
    stop: AtomicBool,
    conns: AtomicUsize,
    /// 每个非本机 IP 正占着几条连接(见 [`MAX_CONNS_PER_IP`])
    per_ip: Mutex<HashMap<std::net::IpAddr, usize>>,
    /// 最近开过的任务(手机给的请求 id → 标签):断线重发、点两下都只开一个
    task_rids: Mutex<std::collections::VecDeque<(String, String)>>,
    ws_count: AtomicUsize,
    /// 最近一次鉴权通过的时间(unix 毫秒,0 = 从来没有)
    last_auth_ms: AtomicU64,
    push_key: Option<String>,
    host_key: Option<Arc<crate::ident::HostKey>>,
    routes: RwLock<Vec<Value>>,
    /// 开着的事件连接:连接序号 → (设备 id, 手机说自己可见)。「手机正开着在前台」时不推送
    fg: Mutex<HashMap<u64, (String, bool)>>,
    fg_seq: AtomicU64,
}

pub struct Server {
    shared: Arc<Shared>,
    addrs: Vec<SocketAddr>,
    accepts: Vec<std::thread::JoinHandle<()>>,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// agent 状态推送的指纹(state 里带着,手机开事件连接时带回 `?have=`,一样就不再整份推一遍)。
pub(crate) fn agents_sig(msg: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(msg.as_bytes())[..8])
}

fn agents_push(v: &Value) -> String {
    let mut m = match v {
        Value::Object(o) => o.clone(),
        _ => serde_json::Map::new(),
    };
    m.insert("t".into(), json!("agents"));
    Value::Object(m).to_string()
}

impl Server {
    pub fn start(cfg: Config, host: Arc<dyn Host>) -> io::Result<Server> {
        if cfg.binds.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "no bind address"));
        }
        let listeners = cfg.binds.iter().map(TcpListener::bind).collect::<io::Result<Vec<_>>>()?;
        let addrs = listeners.iter().map(|l| l.local_addr()).collect::<io::Result<Vec<_>>>()?;
        let empty = json!({ "projects": [] });
        let shared = Arc::new(Shared {
            token: RwLock::new(cfg.token),
            token_ver: AtomicU64::new(0),
            host,
            web_root: cfg.web_root,
            max_body: cfg.max_body,
            devices: cfg.devices.unwrap_or_else(|| Arc::new(Devices::in_memory())),
            require_e2e: cfg.require_e2e,
            require_device: cfg.require_device,
            internal: token::generate(),
            agents: Mutex::new((empty.clone(), agents_push(&empty))),
            subs: Mutex::new(Vec::new()),
            stop: AtomicBool::new(false),
            conns: AtomicUsize::new(0),
            per_ip: Mutex::new(HashMap::new()),
            task_rids: Mutex::new(Default::default()),
            ws_count: AtomicUsize::new(0),
            last_auth_ms: AtomicU64::new(0),
            push_key: cfg.push_key,
            host_key: cfg.host_key,
            routes: RwLock::new(cfg.routes),
            fg: Mutex::new(HashMap::new()),
            fg_seq: AtomicU64::new(0),
        });
        // 先有 Server 再起线程:起到一半失败时 `?` 把它 drop 掉,已起的 accept 线程跟着停
        let mut srv = Server { shared, addrs, accepts: Vec::new() };
        for (i, l) in listeners.into_iter().enumerate() {
            l.set_nonblocking(true)?;
            let sh = srv.shared.clone();
            let via = cfg.labels.get(i).cloned().unwrap_or_else(|| "lan".into());
            srv.accepts.push(std::thread::Builder::new().name("gtree-remote-accept".into()).spawn(move || accept_loop(l, sh, via))?);
        }
        Ok(srv)
    }

    /// 换「这台电脑开着的路线」(监听的端口要起来之后才知道,所以起服务后再设;之后连上的手机拿到新的)。
    pub fn set_routes(&self, v: Vec<Value>) {
        *self.shared.routes.write().unwrap() = v;
    }

    /// 第一个监听地址(端口 0 时是系统分配的)。
    pub fn addr(&self) -> SocketAddr {
        self.addrs[0]
    }

    pub fn addrs(&self) -> &[SocketAddr] {
        &self.addrs
    }

    /// 设备表(设置里列出 / 移除设备用)。
    pub fn devices(&self) -> Arc<Devices> {
        self.shared.devices.clone()
    }

    /// 换连接码:之后只认新的,开着的 WS 全部断开。
    pub fn set_token(&self, token: String) {
        *self.shared.token.write().unwrap() = token;
        self.shared.token_ver.fetch_add(1, Ordering::SeqCst);
    }

    /// 界面把最新的 agent 状态整份交过来(`{ projects: [...] }`)。没变不推。
    pub fn set_agents(&self, v: Value) {
        let msg = agents_push(&v);
        {
            let mut cur = self.shared.agents.lock().unwrap();
            if cur.0 == v {
                return;
            }
            *cur = (v, msg.clone());
        }
        self.shared.subs.lock().unwrap().retain(|s| s.send(msg.clone()).is_ok());
    }

    /// 现在开着「等你」页(事件连接开着、手机说自己可见)的设备 id。推送据此跳过它们(见 [`crate::notify::targets`])。
    pub fn foreground(&self) -> Vec<String> {
        let g = self.shared.fg.lock().unwrap();
        let mut v: Vec<String> = g.values().filter(|(_, vis)| *vis).map(|(d, _)| d.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn activity(&self) -> Activity {
        let last = self.shared.last_auth_ms.load(Ordering::Relaxed);
        Activity {
            ws: self.shared.ws_count.load(Ordering::Relaxed),
            last_auth: (last != 0).then(|| Duration::from_millis(now_ms().saturating_sub(last))),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // 在界面线程上跑(设置里开关一下就重启服务),绝不能无限等。accept 线程每 ACCEPT_POLL 看一次 stop,
        // 正常几十毫秒内就退了;以前靠「连自己一下」唤醒阻塞的 accept,.app 里那次连接到不了(本地网络权限 / VPN),
        // join 永远等不到 —— 整个界面卡死。到点还没退的不再等(线程分离,自己看到 stop 会退)。
        self.shared.stop.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + STOP_WAIT;
        for h in self.accepts.drain(..) {
            while !h.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if h.is_finished() {
                let _ = h.join();
            }
        }
    }
}

/// 非阻塞 accept + 轮询 stop:停服务不依赖任何「唤醒」,线程最多 ACCEPT_POLL 后自己退出。
fn accept_loop(listener: TcpListener, sh: Arc<Shared>, via: String) {
    while !sh.stop.load(Ordering::SeqCst) {
        let (stream, peer) = match listener.accept() {
            Ok(x) => x,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => {
                // WouldBlock(没有新连接)或暂时性错误(fd 用完等):歇一下再看
                std::thread::sleep(ACCEPT_POLL);
                continue;
            }
        };
        // accept 出来的连接可能继承监听的非阻塞(BSD 系),后面的处理是按阻塞 + 超时写的
        if stream.set_nonblocking(false).is_err() {
            continue;
        }
        let ip = (!peer.ip().is_loopback()).then(|| peer.ip());
        if !take_slot(&sh, ip) {
            continue;
        }
        let (s2, via2) = (sh.clone(), via.clone());
        let spawned = std::thread::Builder::new().name("gtree-remote-conn".into()).spawn(move || {
            struct Done(Arc<Shared>, Option<std::net::IpAddr>);
            impl Drop for Done {
                fn drop(&mut self) {
                    give_slot(&self.0, self.1);
                }
            }
            let _done = Done(s2.clone(), ip);
            handle(&s2, stream, &via2);
        });
        if spawned.is_err() {
            give_slot(&sh, ip);
        }
    }
}

/// 占一个连接位(总数 + 这个 IP 的);满了返回 false,调用方直接丢掉连接。`ip` 为 None = 本机回环,不按 IP 限。
fn take_slot(sh: &Shared, ip: Option<std::net::IpAddr>) -> bool {
    if sh.conns.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
        sh.conns.fetch_sub(1, Ordering::SeqCst);
        return false;
    }
    if let Some(ip) = ip {
        let mut m = sh.per_ip.lock().unwrap();
        let n = m.entry(ip).or_insert(0);
        if *n >= MAX_CONNS_PER_IP {
            drop(m);
            sh.conns.fetch_sub(1, Ordering::SeqCst);
            return false;
        }
        *n += 1;
    }
    true
}

fn give_slot(sh: &Shared, ip: Option<std::net::IpAddr>) {
    if let Some(ip) = ip {
        let mut m = sh.per_ip.lock().unwrap();
        if let Some(n) = m.get_mut(&ip) {
            *n -= 1;
            if *n == 0 {
                m.remove(&ip);
            }
        }
    }
    sh.conns.fetch_sub(1, Ordering::SeqCst);
}

fn handle(sh: &Arc<Shared>, mut stream: TcpStream, via: &str) {
    // 不看来源 IP / Host:监听地址本身就是范围(局域网 IP 或回环),鉴权只认连接码,
    // 这样中继隧道转来的请求(来源是 127.0.0.1、Host 是中继的域名)走同一套处理
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_nodelay(true);
    let req = match http::read_request(&mut stream, sh.max_body) {
        Ok(r) => r,
        Err(http::ReadError::Status(c)) => {
            err(&mut stream, c, "bad_request");
            return;
        }
        Err(http::ReadError::Closed) => return,
    };
    let (Ok(local), Ok(peer)) = (stream.local_addr(), stream.peer_addr()) else { return };
    let ctx = Ctx { via: via.to_string(), ip: peer.ip().to_string(), local };
    route(sh, stream, req, &ctx);
}

/// 一个连接的背景:从哪个监听地址(哪种方式)进来、对方 IP、本机那个监听地址(加密通道回环用)。
pub(crate) struct Ctx {
    pub via: String,
    pub ip: String,
    pub local: SocketAddr,
}

fn err(stream: &mut TcpStream, status: u16, code: &str) {
    http::respond_json(stream, status, &json!({ "error": code }));
}

fn authorized(sh: &Shared, req: &Request) -> bool {
    let given = req
        .header("authorization")
        .and_then(|v| v.get(..7).filter(|p| p.eq_ignore_ascii_case("bearer ")).map(|_| v[7..].trim()))
        .or_else(|| req.query_get("k"));
    let Some(given) = given else { return false };
    token::matches(&sh.token.read().unwrap(), given)
}

/// 隧道前缀:`/c/<路由键>/api/...` → `/api/...`(路由键是中继用来找到这台电脑的,本服务不认它,鉴权仍只看连接码)。
fn strip_prefix(path: &str) -> &str {
    if let Some(rest) = path.strip_prefix("/c/") {
        if let Some(i) = rest.find('/') {
            return &rest[i..];
        }
        return "/";
    }
    path
}

fn route(sh: &Arc<Shared>, mut stream: TcpStream, mut req: Request, ctx: &Ctx) {
    req.path = strip_prefix(&req.path).to_string();
    if req.path == "/healthz" {
        // 允许跨源读:中继模式下手机网页不是电脑发的,连不上时要靠它判断「电脑在不在线」(只有版本号,没有要保密的)
        let body = json!({ "ok": true, "edition": "gtree-desktop", "version": env!("CARGO_PKG_VERSION") });
        let extra = [("Cache-Control", "no-store".to_string()), ("Access-Control-Allow-Origin", "*".to_string())];
        return http::respond(&mut stream, 200, "application/json; charset=utf-8", &extra, body.to_string().as_bytes(), false);
    }
    if req.path == "/__e2e__" {
        // 加密通道:不带连接码(连接码从不在网络上传),握手里用它认证
        return session::e2e_session(sh, stream, &req, ctx);
    }
    if req.path.starts_with("/api/") {
        let internal = req.header("x-gtree-internal").is_some_and(|v| token::matches(&sh.internal, v));
        if sh.require_e2e && !internal {
            http::respond(
                &mut stream,
                403,
                "application/json; charset=utf-8",
                &[("Cache-Control", "no-store".into())],
                json!({ "error": "e2e_required", "message": "This computer only accepts encrypted connections. Update the phone web page. / 这台电脑只接受加密连接,请更新手机网页。" })
                    .to_string()
                    .as_bytes(),
                false,
            );
            return;
        }
        if !authorized(sh, &req) {
            http::respond(
                &mut stream,
                401,
                "application/json; charset=utf-8",
                &[("WWW-Authenticate", "Bearer".into()), ("Cache-Control", "no-store".into())],
                br#"{"error":"unauthorized"}"#,
                false,
            );
            return;
        }
        sh.last_auth_ms.store(now_ms(), Ordering::Relaxed);
        // 设备配对:连接码对了还要这台设备被允许过
        let mut dev: Option<String> = None;
        if sh.require_device {
            let id = req.header("x-gtree-device").unwrap_or("");
            if !devices::valid_id(id) {
                return err(&mut stream, 403, "device_required");
            }
            let name = req.header("x-gtree-device-name").unwrap_or("");
            // 回环请求来自加密通道(那里已经验过签名、认过设备),带的是设备表里的 id;别的都当没签名的旧手机
            let claim = if internal { devices::Claim::Internal(id) } else { devices::Claim::Unsigned(id) };
            match check_device(sh, claim, name, &devices::check_code(id), ctx).0 {
                Verdict::Allowed => dev = Some(id.to_string()),
                Verdict::Pending | Verdict::NewPending => {
                    let check = sh.devices.pending_one(id).map(|p| p.check).unwrap_or_else(|| devices::check_code(id));
                    return http::respond_json(&mut stream, 403, &json!({ "error": "device_pending", "check": check }));
                }
                Verdict::Denied | Verdict::Rekeyed => return err(&mut stream, 403, "device_denied"),
                Verdict::Limited => return err(&mut stream, 403, "device_limited"),
                // 旧手机过渡期过了:和「手机太旧」同一个码,老页面认得它(提示重新扫码打开最新的页面)
                Verdict::Sunset => return err(&mut stream, 426, "phone_too_old"),
            }
        }
        api(sh, stream, req, dev);
    } else {
        static_file(sh, stream, req);
    }
}

/// 问设备表这台设备怎么样(返回结论和它在设备表里的 id);第一次来 / 校验码换了就通知电脑上弹(刷新)提示。
pub(crate) fn check_device(sh: &Shared, claim: devices::Claim, name: &str, check: &str, ctx: &Ctx) -> (Verdict, String) {
    let ip = (ctx.via != "relay").then_some(ctx.ip.as_str());
    let (v, rid) = sh.devices.check_claim(claim, name, &ctx.via, ip, check);
    if v == Verdict::NewPending {
        let p = sh.devices.pending_one(&rid).unwrap_or_else(|| PendingDevice {
            id: rid.clone(),
            name: devices::sanitize_name(name),
            via: ctx.via.clone(),
            ip: ip.map(str::to_string),
            key: None,
            check: check.to_string(),
        });
        sh.host.device_pending(&p);
    }
    (v, rid)
}

fn api(sh: &Arc<Shared>, mut stream: TcpStream, req: Request, dev: Option<String>) {
    let get = req.method == "GET";
    match req.path.as_str() {
        "/api/hello" if get => {
            let h = sh.host.hello();
            http::respond_json(&mut stream, 200, &json!({ "name": h.name, "version": h.version, "lang": h.lang }));
        }
        "/api/agents" if get => {
            let v = sh.agents.lock().unwrap().0.clone();
            http::respond_json(&mut stream, 200, &v);
        }
        "/api/events" if get => ws_events(sh, stream, &req, dev),
        "/api/answer" if req.method == "POST" => answer(sh, stream, &req),
        "/api/delegate" if req.method == "POST" => delegate(sh, stream, &req),
        "/api/task" if req.method == "POST" => api_task(sh, stream, &req, dev.as_deref()),
        p if get && p.starts_with("/api/term/") => ws_term(sh, stream, &req, &p["/api/term/".len()..], dev),
        p if get && p.starts_with("/api/tl/") => ws_timeline(sh, stream, &req, &p["/api/tl/".len()..], dev),
        p if get && p.starts_with("/api/convo/") => ws_convo(sh, stream, &req, &p["/api/convo/".len()..], dev),
        "/api/file" if get => api_file(sh, stream, &req),
        "/api/push" if get || req.method == "POST" => api_push(sh, stream, &req, dev.as_deref()),
        "/api/image" if get => api_image(sh, stream, &req),
        // 阶段 2 不做:改动 / diff
        "/api/changes" | "/api/diff" => err(&mut stream, 501, "not_implemented"),
        "/api/hello" | "/api/agents" | "/api/events" | "/api/answer" | "/api/delegate" | "/api/task" => err(&mut stream, 405, "method_not_allowed"),
        _ => err(&mut stream, 404, "not_found"),
    }
}

mod outq;
mod session;

fn valid_tab(tab: &str) -> bool {
    !tab.is_empty() && tab.len() <= 64 && tab.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

/// 选项编号 1–9(Claude Code 按数字即选)或 esc。
fn valid_key(key: &str) -> bool {
    key == "esc" || (key.len() == 1 && matches!(key.as_bytes()[0], b'1'..=b'9'))
}

/// `{ question, detail, options }`,各是一段十六进制摘要。
fn prompt_fp(v: &Value) -> Option<crate::PromptFp> {
    let f = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 64 && s.bytes().all(|c| c.is_ascii_hexdigit())).map(String::from);
    Some(crate::PromptFp { question: f("question")?, detail: f("detail")?, options: f("options")? })
}

fn answer(sh: &Arc<Shared>, mut stream: TcpStream, req: &Request) {
    let Ok(v) = serde_json::from_slice::<Value>(&req.body) else { return err(&mut stream, 400, "bad_json") };
    let (Some(tab), Some(key)) = (v.get("tab").and_then(Value::as_str), v.get("key").and_then(Value::as_str)) else {
        return err(&mut stream, 400, "missing_field");
    };
    if !valid_tab(tab) || !valid_key(key) {
        return err(&mut stream, 400, "bad_value");
    }
    // 数字键必须带指纹:电脑当场再认一遍屏幕,和手机看到的是同一块提示才按(见 gtree-core cc_prompt)
    let fp = match v.get("fp") {
        None | Some(Value::Null) => None,
        Some(f) => match prompt_fp(f) {
            Some(f) => Some(f),
            None => return err(&mut stream, 400, "bad_value"),
        },
    };
    if key != "esc" && fp.is_none() {
        return err(&mut stream, 400, "missing_fp");
    }
    match sh.host.answer(tab, key, fp.as_ref()) {
        Ok(()) => http::respond_json(&mut stream, 200, &json!({ "ok": true })),
        Err(AnswerError::NotEmbedded) => err(&mut stream, 409, "not_embedded"),
        Err(AnswerError::Changed) => err(&mut stream, 409, "prompt_changed"),
        Err(AnswerError::Failed(m)) => http::respond_json(&mut stream, 503, &json!({ "error": "failed", "message": m })),
    }
}

/// 委派卡片的 id:界面生成的 24 位十六进制(`gtree_net::gui_rpc::new_id`)。
fn valid_card_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

/// `POST /api/delegate { id, approve }`:手机上批准 / 拒绝一张委派卡片。
/// 200 = 这一下生效了;409 `gone` = 卡片已经不在了(电脑上处理过 / 发起方不等了),什么都没做。
fn delegate(sh: &Arc<Shared>, mut stream: TcpStream, req: &Request) {
    let Ok(v) = serde_json::from_slice::<Value>(&req.body) else { return err(&mut stream, 400, "bad_json") };
    let (Some(id), Some(approve)) = (v.get("id").and_then(Value::as_str), v.get("approve").and_then(Value::as_bool)) else {
        return err(&mut stream, 400, "missing_field");
    };
    if !valid_card_id(id) {
        return err(&mut stream, 400, "bad_value");
    }
    match sh.host.decide_delegate(id, approve) {
        Ok(()) => http::respond_json(&mut stream, 200, &json!({ "ok": true })),
        Err(DelegateError::Gone) => err(&mut stream, 409, "gone"),
        Err(DelegateError::Failed(m)) => http::respond_json(&mut stream, 503, &json!({ "error": "failed", "message": m })),
    }
}

/// 手机上新开任务的一句话最多多少字(和电脑上委派的上限一致)
const MAX_TASK_PROMPT_CHARS: usize = 20_000;

/// `POST /api/task { path, agent, prompt, rid? }` → `{ tab }`:在电脑上那条线开一个 agent 标签干活(手机就是人在点,不再弹批准)。
/// 这里只挡明显不对的输入;那条线在不在、agent 装没装由界面判。`rid` 是手机生成的请求 id:同一个 rid 再来(断线重发、点了两下)
/// 回上次那个标签、不再开。错误:400 输入不对 / 403 `task_disabled`(电脑上关了这台手机的新开任务)/ 404 `no_worktree` /
/// 422 `no_agent` 或 `bad_prompt` / 501 不支持 / 503 `failed`(带 message)。
fn api_task(sh: &Arc<Shared>, mut stream: TcpStream, req: &Request, dev: Option<&str>) {
    if let Some(d) = dev {
        if !sh.devices.can_task(d) {
            return err(&mut stream, 403, "task_disabled");
        }
    }
    let Ok(v) = serde_json::from_slice::<Value>(&req.body) else { return err(&mut stream, 400, "bad_json") };
    let (Some(path), Some(agent), Some(prompt)) = (v.get("path").and_then(Value::as_str), v.get("agent").and_then(Value::as_str), v.get("prompt").and_then(Value::as_str)) else {
        return err(&mut stream, 400, "missing_field");
    };
    let path = std::path::Path::new(path);
    let agent_ok = !agent.is_empty() && agent.len() <= 32 && agent.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !path.is_absolute() || path.components().any(|c| matches!(c, std::path::Component::ParentDir)) || !agent_ok {
        return err(&mut stream, 400, "bad_value");
    }
    if prompt.trim().is_empty() || prompt.chars().count() > MAX_TASK_PROMPT_CHARS {
        return err(&mut stream, 422, "bad_prompt");
    }
    let rid = v.get("rid").and_then(Value::as_str).filter(|r| !r.is_empty() && r.len() <= 64 && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    // 查和开在同一把锁里:同一个 rid 并发来两次也只开一个(开任务很少,串起来没关系)
    let mut rids = sh.task_rids.lock().unwrap();
    if let Some((_, tab)) = rid.and_then(|r| rids.iter().find(|(x, _)| x == r)) {
        return http::respond_json(&mut stream, 200, &json!({ "tab": tab }));
    }
    match sh.host.start_task(path, agent, prompt) {
        Ok(tab) => {
            if let Some(r) = rid {
                rids.push_back((r.to_string(), tab.clone()));
                if rids.len() > 64 {
                    rids.pop_front();
                }
            }
            drop(rids);
            http::respond_json(&mut stream, 200, &json!({ "tab": tab }))
        }
        Err(TaskError::Unsupported) => err(&mut stream, 501, "not_implemented"),
        Err(TaskError::NoWorktree) => err(&mut stream, 404, "no_worktree"),
        Err(TaskError::NoAgent) => err(&mut stream, 422, "no_agent"),
        Err(TaskError::BadPrompt) => err(&mut stream, 422, "bad_prompt"),
        Err(TaskError::Failed(m)) => http::respond_json(&mut stream, 503, &json!({ "error": "failed", "message": m })),
    }
}

/// 推送登记(按设备存在设备表里,所以要知道是哪台设备 —— 只在设备配对开着时可用)。网页和 App 两种,互不影响:
///
/// - `GET /api/push` → `{ key, on, apns, apns_exp, host }`:`key` 是电脑的 VAPID 公钥(网页订阅用,没有为 null)、`on` 网页订阅开没开;
///   `apns` App 推送开没开、`apns_exp` 票的过期时间(手机据此续票)、`host` 电脑 Ed25519 公钥的 base64url(App 去转发服务注册时报它)。
///   两种都提供不了(电脑没有 VAPID 密钥也没有身份)→ 501。
/// - `POST /api/push { sub }`:网页存 Web Push 订阅,`{ sub: null }` 关掉。
/// - `POST /api/push { apns: { relay?, ticket, key, exp } }`:App 存推送登记(票 + 签它的转发服务 + 推送密钥),`{ apns: null }` 关掉。
fn api_push(sh: &Arc<Shared>, mut stream: TcpStream, req: &Request, dev: Option<&str>) {
    use base64::Engine as _;
    if sh.push_key.is_none() && sh.host_key.is_none() {
        return err(&mut stream, 501, "push_unavailable");
    }
    let Some(dev) = dev else { return err(&mut stream, 403, "device_required") };
    let state = |sh: &Arc<Shared>| {
        let host = sh.host_key.as_ref().map(|h| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(h.public()));
        json!({ "key": sh.push_key, "on": sh.devices.has_push(dev), "apns": sh.devices.has_apns(dev), "apns_exp": sh.devices.apns_exp(dev), "host": host })
    };
    if req.method == "GET" {
        return http::respond_json(&mut stream, 200, &state(sh));
    }
    let Ok(v) = serde_json::from_slice::<Value>(&req.body) else { return err(&mut stream, 400, "bad_json") };
    if let Some(a) = v.get("apns") {
        // 推送请求要电脑身份签名:没有身份就做不了
        if sh.host_key.is_none() {
            return err(&mut stream, 501, "apns_unavailable");
        }
        let reg = match a {
            Value::Null => None,
            a => match crate::apns::AppPush::parse(a) {
                // 票已过期 / 过期时间离谱(超过 31 天)的不收:转发服务不会认,存了也推不出去
                Ok(r) if !r.expired_at(crate::devices::now()) && r.exp <= crate::devices::now() + crate::apns::MAX_TICKET_TTL => Some(r),
                _ => return err(&mut stream, 400, "bad_apns"),
            },
        };
        if !sh.devices.set_apns(dev, reg) {
            return err(&mut stream, 403, "device_required");
        }
        let mut out = state(sh);
        out["ok"] = json!(true);
        return http::respond_json(&mut stream, 200, &out);
    }
    if sh.push_key.is_none() {
        return err(&mut stream, 501, "push_unavailable");
    }
    let sub = match v.get("sub") {
        None => return err(&mut stream, 400, "missing_field"),
        Some(Value::Null) => None,
        Some(s) => match crate::push::Subscription::parse(s) {
            Ok(s) => Some(s),
            Err(_) => return err(&mut stream, 400, "bad_subscription"),
        },
    };
    if !sh.devices.set_push(dev, sub) {
        return err(&mut stream, 403, "device_required");
    }
    http::respond_json(&mut stream, 200, &json!({ "ok": true, "on": sh.devices.has_push(dev) }))
}

fn respond_image(stream: &mut TcpStream, ct: &str, body: &[u8]) {
    // svg 能带脚本:给一个什么都不许的 CSP,当图片用没问题,直接打开也不会执行
    let extra = [
        ("Cache-Control", "private, max-age=300".to_string()),
        ("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; sandbox".to_string()),
    ];
    http::respond(stream, 200, ct, &extra, body, false);
}

fn img_error(stream: &mut TcpStream, e: images::ImgErr) {
    let (code, name) = e.status();
    err(stream, code, name);
}

fn width_param(req: &Request) -> Option<u32> {
    req.query_get("w").and_then(|w| w.parse().ok())
}

/// `GET /api/file?tab=&path=&w=`:终端里点到的图片路径。在这条连接自己的线程里读、缩,不占界面线程。
fn api_file(sh: &Arc<Shared>, mut stream: TcpStream, req: &Request) {
    let (Some(tab), Some(raw)) = (req.query_get("tab"), req.query_get("path")) else { return err(&mut stream, 400, "missing_field") };
    if !valid_tab(tab) || raw.is_empty() || raw.len() > 4096 || raw.contains('\0') {
        return err(&mut stream, 400, "bad_value");
    }
    let Ok(ctx) = sh.host.file_context(tab) else { return err(&mut stream, 404, "no_such_terminal") };
    let Some(real) = images::resolve(raw, ctx.cwd.as_deref()) else { return err(&mut stream, 404, "not_found") };
    let mut roots = ctx.roots;
    roots.extend(images::extra_roots());
    let r = images::read_checked(&real, &roots).and_then(|(k, b)| images::render(b, k, width_param(req)));
    match r {
        Ok((ct, body)) => respond_image(&mut stream, ct, &body),
        Err(e) => img_error(&mut stream, e),
    }
}

/// `GET /api/image?path=<worktree>&file=<相对路径>&rev=old|new&w=`:`new` 是工作区里现在的文件,
/// `old` 是 HEAD 里的那一版(没有就 404)。worktree 必须是已知的。
fn api_image(sh: &Arc<Shared>, mut stream: TcpStream, req: &Request) {
    let (Some(wt), Some(file)) = (req.query_get("path"), req.query_get("file")) else { return err(&mut stream, 400, "missing_field") };
    if !images::safe_rel(file) {
        return err(&mut stream, 400, "bad_value");
    }
    let Some(wt) = images::resolve(wt, None) else { return err(&mut stream, 404, "not_found") };
    if !images::inside(&wt, &sh.host.roots()) {
        return err(&mut stream, 403, "forbidden");
    }
    let Some(kind) = images::kind_of(std::path::Path::new(file)) else { return err(&mut stream, 415, "unsupported_type") };
    let bytes = if req.query_get("rev") == Some("old") {
        let out = std::process::Command::new("git").arg("-C").arg(&wt).arg("show").arg(format!("HEAD:{file}")).output();
        match out {
            Ok(o) if o.status.success() && o.stdout.len() as u64 <= images::MAX_BYTES => o.stdout,
            Ok(o) if o.status.success() => return err(&mut stream, 413, "too_large"),
            _ => return err(&mut stream, 404, "not_found"),
        }
    } else {
        let Some(real) = images::resolve(file, Some(&wt)) else { return err(&mut stream, 404, "not_found") };
        match images::read_checked(&real, std::slice::from_ref(&wt)) {
            Ok((_, b)) => b,
            Err(e) => return img_error(&mut stream, e),
        }
    };
    match images::render(bytes, kind, width_param(req)) {
        Ok((ct, body)) => respond_image(&mut stream, ct, &body),
        Err(e) => img_error(&mut stream, e),
    }
}

/// 电脑自己下发手机网页时页面带的 CSP。和 `scripts/build-mobile-web.sh` 给 m.dobbylab.com 的同一份(那边用 Chrome 实测过,
/// 放宽的三处原因见脚本注释),只有 `connect-src` 不同:这里的页面可能从局域网 / Tailscale / 中继任一地址打开,
/// 还会去探别的地址(连不上时的自检、以后二维码带多个地址),所以连接不限来源 —— 要挡的是别处的脚本、被嵌进别人的页面(点击劫持
/// 「允许」/ 授权按钮)、插件对象和 `<base>` 劫持。
const PAGE_CSP: &str = "default-src 'none'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval' blob:; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; font-src 'self' data:; media-src 'self' data: blob:; worker-src 'self' blob:; manifest-src 'self'; \
connect-src 'self' https: wss: http: ws:; base-uri 'self'; form-action 'none'; frame-ancestors 'none'; object-src 'none'";

/// 静态文件都带的安全头:不许被别的页面嵌进 iframe;页面(html)再加 CSP、和别的窗口断开 opener 关系
/// (别的网页 `window.open` 打开它后拿不到句柄、没法往里 postMessage)。
fn page_headers(content_type: &str) -> Vec<(&'static str, String)> {
    let mut h = vec![("X-Frame-Options", "DENY".to_string())];
    if content_type.starts_with("text/html") {
        h.push(("Content-Security-Policy", PAGE_CSP.to_string()));
        h.push(("Cross-Origin-Opener-Policy", "same-origin".to_string()));
    }
    h
}

/// 手机网页的 service worker(源文件在 mobile/prototype/sw.js;m.dobbylab.com 的构建脚本也拷同一份)。
const SERVICE_WORKER: &str = include_str!("../../../mobile/prototype/sw.js");

fn static_file(sh: &Arc<Shared>, mut stream: TcpStream, req: Request) {
    let head_only = req.method == "HEAD";
    if req.method != "GET" && !head_only {
        return err(&mut stream, 405, "method_not_allowed");
    }
    if req.path == "/sw.js" {
        // 推送的 service worker:nsh 打的包里没有它,电脑自己给(同源、作用域 = 页面所在目录)
        let extra = [("Cache-Control", "no-cache".to_string())];
        return http::respond(&mut stream, 200, "text/javascript; charset=utf-8", &extra, SERVICE_WORKER.as_bytes(), head_only);
    }
    let Some(root) = &sh.web_root else {
        let page = "gtree: the phone web page is not installed on this computer (set GTREE_MOBILE_WEB to its folder).\n手机网页还没装到这台电脑上(用 GTREE_MOBILE_WEB 指向它所在的目录)。\n";
        return http::respond(&mut stream, 404, "text/plain; charset=utf-8", &page_headers("text/plain"), page.as_bytes(), head_only);
    };
    let accept = req.header("accept-encoding").unwrap_or("");
    match files::serve(root, &req.path, accept) {
        Some(f) => {
            let mut extra: Vec<(&str, String)> = vec![("Vary", "Accept-Encoding".into())];
            extra.extend(page_headers(f.content_type));
            if let Some(e) = f.encoding {
                extra.push(("Content-Encoding", e.into()));
            }
            extra.push(("Cache-Control", if f.cacheable { "public, max-age=31536000, immutable" } else { "no-cache" }.into()));
            http::respond(&mut stream, 200, f.content_type, &extra, &f.body, head_only);
        }
        None => http::respond(&mut stream, 404, "text/plain; charset=utf-8", &page_headers("text/plain"), b"not found\n", head_only),
    }
}

// ---------------------------------------------------------------- WebSocket

fn upgrade(mut stream: TcpStream, req: &Request) -> Option<WebSocket<TcpStream>> {
    let has = |h: &str, w: &str| req.header(h).is_some_and(|v| v.to_ascii_lowercase().contains(w));
    let key = req.header("sec-websocket-key").map(str::to_string);
    let Some(key) = key.filter(|_| has("upgrade", "websocket") && has("connection", "upgrade")) else {
        err(&mut stream, 426, "upgrade_required");
        return None;
    };
    // 不检查 Origin / Host:经中继转来时这两个都是中继的;别的网页拿不到连接码,连不上
    let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
    let head = [("Upgrade", "websocket".to_string()), ("Connection", "Upgrade".to_string()), ("Sec-WebSocket-Accept", accept)];
    http::write_head(&mut stream, 101, &head).ok()?;
    stream.set_read_timeout(Some(WS_POLL)).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
    let cfg = WebSocketConfig::default().max_message_size(Some(MAX_WS_MSG)).max_frame_size(Some(MAX_WS_MSG));
    Some(WebSocket::from_raw_socket(stream, Role::Server, Some(cfg)))
}

struct WsGuard<'a>(&'a Shared);
impl<'a> WsGuard<'a> {
    fn new(sh: &'a Shared) -> Self {
        sh.ws_count.fetch_add(1, Ordering::SeqCst);
        WsGuard(sh)
    }
}
impl Drop for WsGuard<'_> {
    fn drop(&mut self) {
        self.0.ws_count.fetch_sub(1, Ordering::SeqCst);
    }
}

fn is_timeout(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
}

/// WS 主循环:读(最多等 30ms)→ 处理输入 → `tick` 往外推 → 心跳。任何一步出错、连接码换了、服务停了就结束。
fn ws_loop(
    sh: &Shared,
    ws: &mut WebSocket<TcpStream>,
    dev: Option<&str>,
    mut tick: impl FnMut(&mut WebSocket<TcpStream>) -> bool,
    mut on_text: impl FnMut(&str) -> bool,
) {
    let ver = sh.token_ver.load(Ordering::SeqCst);
    let mut dev_ver = sh.devices.version();
    let (mut last_rx, mut last_ping) = (Instant::now(), Instant::now());
    let mut fast_from: Option<Instant> = None;
    loop {
        // 读超时跟着节奏变:刚收到手机的消息就快拍一会儿
        let _ = ws.get_ref().set_read_timeout(Some(poll_for(fast_from, WS_POLL)));
        if sh.stop.load(Ordering::SeqCst) || sh.token_ver.load(Ordering::SeqCst) != ver {
            break;
        }
        // 设备被移除 / 清空:立刻断开它已有的连接
        if let (Some(id), true) = (dev, sh.devices.version() != dev_ver) {
            dev_ver = sh.devices.version();
            if !sh.devices.is_allowed(id) {
                break;
            }
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                last_rx = Instant::now();
                fast_from = Some(last_rx);
                if !on_text(t.as_str()) {
                    break;
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => last_rx = Instant::now(),
            Err(e) if is_timeout(&e) => {}
            Err(_) => break,
        }
        if !tick(ws) || last_rx.elapsed() > DEAD_AFTER {
            break;
        }
        if last_ping.elapsed() > PING_EVERY {
            if ws.send(Message::Ping(Vec::new().into())).is_err() {
                break;
            }
            last_ping = Instant::now();
        }
    }
    let _ = ws.close(None);
    let _ = ws.flush();
    let _ = ws.get_ref().shutdown(Shutdown::Both);
}

fn send_text(ws: &mut WebSocket<TcpStream>, s: String) -> bool {
    ws.send(Message::text(s)).is_ok()
}

fn ws_events(sh: &Arc<Shared>, stream: TcpStream, req: &Request, dev: Option<String>) {
    let Some(mut ws) = upgrade(stream, req) else { return };
    let _g = WsGuard::new(sh);
    let (tx, rx): (Sender<String>, Receiver<String>) = channel();
    // 先订阅再取当前值:取到之后的变化一定在 rx 里,不会漏
    sh.subs.lock().unwrap().push(tx);
    let first = sh.agents.lock().unwrap().1.clone();
    // 手机刚在加密通道的 state 里拿到过同一份(合并握手,PROTO 4):不再整份推一遍
    let have = req.query_get("have").is_some_and(|h| h == agents_sig(&first));
    if !have && !send_text(&mut ws, first) {
        return;
    }
    // 前台登记:手机开着事件连接 = 在看「等你」页,默认可见;切到后台时它发 {t:"vis",v:false}
    struct Fg<'a>(&'a Shared, u64);
    impl Drop for Fg<'_> {
        fn drop(&mut self) {
            self.0.fg.lock().unwrap().remove(&self.1);
        }
    }
    let fg_id = sh.fg_seq.fetch_add(1, Ordering::SeqCst);
    let _fg = dev.as_ref().map(|d| {
        sh.fg.lock().unwrap().insert(fg_id, (d.clone(), true));
        Fg(sh, fg_id)
    });
    ws_loop(
        sh,
        &mut ws,
        dev.as_deref(),
        |ws| {
            // 积压了几条只发最新一条(整份推送,旧的没意义)
            let mut last = None;
            while let Ok(m) = rx.try_recv() {
                last = Some(m);
            }
            last.is_none_or(|m| send_text(ws, m))
        },
        |text| {
            if let Ok(m) = serde_json::from_str::<Value>(text) {
                if m["t"] == "vis" {
                    if let (Some(v), Some(e)) = (m["v"].as_bool(), sh.fg.lock().unwrap().get_mut(&fg_id)) {
                        e.1 = v;
                    }
                }
            }
            true
        },
    );
}

fn term_out_json(o: TermOut) -> (String, bool) {
    match o {
        TermOut::Frame { d, cols, rows } => (json!({ "t": "frame", "d": d, "cols": cols, "rows": rows }).to_string(), false),
        TermOut::Title(s) => (json!({ "t": "title", "s": s }).to_string(), false),
        TermOut::Exit => (json!({ "t": "exit" }).to_string(), true),
    }
}

fn ws_term(sh: &Arc<Shared>, mut stream: TcpStream, req: &Request, tab: &str, dev: Option<String>) {
    if !valid_tab(tab) {
        return err(&mut stream, 400, "bad_tab");
    }
    let (tx, rx) = channel::<TermOut>();
    let conn: Box<dyn TermConn> = match sh.host.term_attach(tab, tx) {
        Ok(c) => c,
        Err(TermError::NotFound) => return err(&mut stream, 404, "no_such_terminal"),
    };
    let Some(mut ws) = upgrade(stream, req) else { return };
    let _g = WsGuard::new(sh);
    ws_loop(
        sh,
        &mut ws,
        dev.as_deref(),
        |ws| {
            while let Ok(o) = rx.try_recv() {
                let (s, last) = term_out_json(o);
                if !send_text(ws, s) || last {
                    return false;
                }
            }
            true
        },
        |text| {
            let Ok(v) = serde_json::from_str::<Value>(text) else { return true };
            match v.get("t").and_then(Value::as_str) {
                Some("in") => {
                    if let Some(d) = v.get("d").and_then(Value::as_str) {
                        conn.input(d.to_string());
                    }
                }
                Some("resize") => {
                    let n = |k: &str| v.get(k).and_then(Value::as_u64);
                    if let (Some(c), Some(r)) = (n("cols"), n("rows")) {
                        conn.resize(c.clamp(10, 500) as u16, r.clamp(4, 200) as u16);
                    }
                }
                Some("release") => conn.release(),
                _ => {}
            }
            true
        },
    );
    // conn 在这里 Drop:界面那边放手尺寸、停止推帧
}

fn ws_timeline(sh: &Arc<Shared>, mut stream: TcpStream, req: &Request, tab: &str, dev: Option<String>) {
    if !valid_tab(tab) {
        return err(&mut stream, 400, "bad_tab");
    }
    let (tx, rx) = channel::<Value>();
    let conn = match sh.host.timeline_attach(tab, tx) {
        Ok(c) => c,
        Err(TermError::NotFound) => return err(&mut stream, 404, "no_such_terminal"),
    };
    let Some(mut ws) = upgrade(stream, req) else { return };
    let _g = WsGuard::new(sh);
    ws_loop(
        sh,
        &mut ws,
        dev.as_deref(),
        |ws| {
            while let Ok(v) = rx.try_recv() {
                let last = v.get("t").and_then(Value::as_str) == Some("exit");
                if !send_text(ws, v.to_string()) || last {
                    return false;
                }
            }
            true
        },
        |text| {
            if let Some(m) = crate::timeline::parse(text) {
                conn.recv(m);
            }
            true
        },
    );
    // conn 在这里 Drop:界面那边放手尺寸、停止推送
}

fn ws_convo(sh: &Arc<Shared>, mut stream: TcpStream, req: &Request, tab: &str, dev: Option<String>) {
    if !valid_tab(tab) {
        return err(&mut stream, 400, "bad_tab");
    }
    let (tx, rx) = channel::<Value>();
    let conn = match sh.host.convo_attach(tab, crate::convo::cursor(&req.query), tx) {
        Ok(c) => c,
        Err(TermError::NotFound) => return err(&mut stream, 404, "no_such_terminal"),
    };
    let Some(mut ws) = upgrade(stream, req) else { return };
    let _g = WsGuard::new(sh);
    ws_loop(
        sh,
        &mut ws,
        dev.as_deref(),
        |ws| {
            while let Ok(v) = rx.try_recv() {
                let last = v.get("t").and_then(Value::as_str) == Some("exit");
                if !send_text(ws, v.to_string()) || last {
                    return false;
                }
            }
            true
        },
        |text| {
            if let Some(m) = crate::convo::parse(text) {
                conn.recv(m);
            }
            true
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::mpsc;

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<String>>>);
    impl Log {
        fn push(&self, s: impl Into<String>) {
            self.0.lock().unwrap().push(s.into());
        }
        fn all(&self) -> Vec<String> {
            self.0.lock().unwrap().clone()
        }
    }

    struct FakeConn(Log, Sender<TermOut>);
    impl TermConn for FakeConn {
        fn input(&self, data: String) {
            self.0.push(format!("in:{data}"));
            let _ = self.1.send(TermOut::Frame { d: format!("echo:{data}"), cols: 80, rows: 24 });
        }
        fn resize(&self, cols: u16, rows: u16) {
            self.0.push(format!("resize:{cols}x{rows}"));
        }
        fn release(&self) {
            self.0.push("release");
        }
    }
    impl Drop for FakeConn {
        fn drop(&mut self) {
            self.0.push("detach");
        }
    }

    struct FakeHost(Log, Arc<Mutex<Option<PathBuf>>>, Arc<Mutex<Vec<PathBuf>>>);
    impl Host for FakeHost {
        fn hello(&self) -> crate::Hello {
            crate::Hello { name: "mac".into(), version: "9.9".into(), lang: "zh".into() }
        }
        fn answer(&self, tab: &str, key: &str, fp: Option<&crate::PromptFp>) -> Result<(), AnswerError> {
            self.0.push(format!("answer:{tab}:{key}:{}", fp.map(|f| f.question.as_str()).unwrap_or("-")));
            if tab == "ext" {
                Err(AnswerError::NotEmbedded)
            } else if fp.is_some_and(|f| f.question == "dead") {
                Err(AnswerError::Changed)
            } else {
                Ok(())
            }
        }
        /// 和界面一样:同一张卡只生效一次(查和记在同一把锁里);`000…` 开头的当作「已经不在了」
        fn decide_delegate(&self, id: &str, approve: bool) -> Result<(), DelegateError> {
            let mut g = self.0 .0.lock().unwrap();
            if id.starts_with("000") || g.iter().any(|l| l.starts_with(&format!("delegate:{id}:"))) {
                return Err(DelegateError::Gone);
            }
            g.push(format!("delegate:{id}:{approve}"));
            Ok(())
        }
        /// `/w` 下的线才有;agent 只认 claude / codex
        fn start_task(&self, path: &std::path::Path, agent: &str, prompt: &str) -> Result<String, TaskError> {
            if !path.starts_with("/w") {
                return Err(TaskError::NoWorktree);
            }
            if agent != "claude" && agent != "codex" {
                return Err(TaskError::NoAgent);
            }
            self.0.push(format!("task:{}:{agent}:{prompt}", path.display()));
            Ok("t9".into())
        }
        fn file_context(&self, tab: &str) -> Result<crate::FileContext, TermError> {
            if tab != "t1" {
                return Err(TermError::NotFound);
            }
            Ok(crate::FileContext { cwd: self.1.lock().unwrap().clone(), roots: self.2.lock().unwrap().clone() })
        }
        fn roots(&self) -> Vec<PathBuf> {
            self.2.lock().unwrap().clone()
        }
        fn convo_attach(&self, tab: &str, cursor: Option<crate::convo::Cursor>, out: Sender<Value>) -> Result<Box<dyn crate::convo::ConvoConn>, TermError> {
            if tab != "t1" {
                return Err(TermError::NotFound);
            }
            let _ = out.send(json!({ "t": "init", "cursor": cursor.map(|c| format!("{}:{}:{}", c.sid, c.epoch, c.off)) }));
            struct C(Log, Sender<Value>);
            impl crate::convo::ConvoConn for C {
                fn recv(&self, m: crate::convo::ConvoIn) {
                    self.0.push(format!("convo:{m:?}"));
                    if let crate::convo::ConvoIn::Say { cid, .. } = m {
                        let _ = self.1.send(json!({ "t": "said", "cid": cid, "ok": true }));
                    }
                }
            }
            Ok(Box::new(C(self.0.clone(), out)))
        }
        fn term_attach(&self, tab: &str, out: Sender<TermOut>) -> Result<Box<dyn TermConn>, TermError> {
            if tab != "t1" {
                return Err(TermError::NotFound);
            }
            let _ = out.send(TermOut::Frame { d: "FULL".into(), cols: 80, rows: 24 });
            let _ = out.send(TermOut::Title("hello".into()));
            Ok(Box::new(FakeConn(self.0.clone(), out)))
        }
    }

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn start(web: Option<PathBuf>) -> (Server, Log) {
        let log = Log::default();
        let mut cfg = Config::new("127.0.0.1:0".parse().unwrap(), TOKEN.into());
        cfg.web_root = web;
        (Server::start(cfg, Arc::new(FakeHost(log.clone(), Default::default(), Default::default()))).unwrap(), log)
    }

    /// (状态码, 头(小写名), 正文)
    fn http(addr: SocketAddr, raw: &str) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let mut s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut buf = Vec::new();
        let _ = s.read_to_end(&mut buf);
        let split = buf.windows(4).position(|w| w == b"\r\n\r\n").expect("响应没有头");
        let head = String::from_utf8_lossy(&buf[..split]).to_string();
        let mut lines = head.lines();
        let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        let headers = lines.filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.to_ascii_lowercase(), v.to_string())).collect();
        (status, headers, buf[split + 4..].to_vec())
    }

    fn get(addr: SocketAddr, path: &str, extra: &str) -> (u16, Vec<(String, String)>, Vec<u8>) {
        http(addr, &format!("GET {path} HTTP/1.1\r\nHost: x\r\n{extra}\r\n"))
    }

    fn bearer() -> String {
        format!("Authorization: Bearer {TOKEN}\r\n")
    }

    fn json_of(b: &[u8]) -> Value {
        serde_json::from_slice(b).unwrap()
    }

    #[test]
    fn 连接位_同一个IP有上限_本机回环不按IP限() {
        let (srv, _) = start(None);
        let sh = &srv.shared;
        let a: std::net::IpAddr = "10.0.0.7".parse().unwrap();
        let b: std::net::IpAddr = "10.0.0.8".parse().unwrap();
        for _ in 0..MAX_CONNS_PER_IP {
            assert!(take_slot(sh, Some(a)));
        }
        assert!(!take_slot(sh, Some(a)), "同一个 IP 超上限要拒");
        assert!(take_slot(sh, Some(b)), "别的 IP 不受影响");
        assert!(take_slot(sh, None), "本机回环只受总数限制");
        give_slot(sh, Some(a));
        assert!(take_slot(sh, Some(a)), "还回一个就又能连");
        for _ in 0..MAX_CONNS_PER_IP {
            give_slot(sh, Some(a));
        }
        give_slot(sh, Some(b));
        give_slot(sh, None);
        assert_eq!(sh.conns.load(Ordering::SeqCst), 0);
        assert!(sh.per_ip.lock().unwrap().is_empty(), "计数归零后不留条目");
        // 总数上限照旧
        let mut n = 0;
        while take_slot(sh, None) {
            n += 1;
        }
        assert_eq!(n, MAX_CONNS);
    }

    #[test]
    fn 鉴权_没有或不对都是401() {
        let (srv, _) = start(None);
        let a = srv.addr();
        assert_eq!(get(a, "/api/hello", "").0, 401);
        assert_eq!(get(a, "/api/hello", "Authorization: Bearer nope\r\n").0, 401);
        assert_eq!(get(a, "/api/hello", &format!("Authorization: Bearer {}\r\n", &TOKEN[..63])).0, 401);
        assert_eq!(get(a, "/api/hello?k=bad", "").0, 401);
        assert_eq!(get(a, "/api/hello", &bearer()).0, 200);
        assert_eq!(get(a, "/api/hello", &format!("authorization: bearer {TOKEN}\r\n")).0, 200);
        assert_eq!(get(a, &format!("/api/hello?k={TOKEN}"), "").0, 200);
        let (_, h, b) = get(a, "/api/agents", "");
        assert!(h.iter().any(|(k, v)| k == "www-authenticate" && v == "Bearer"));
        assert_eq!(json_of(&b)["error"], "unauthorized");
    }

    #[test]
    fn hello_agents_与未实现的路由() {
        let (srv, _) = start(None);
        let a = srv.addr();
        let h = json_of(&get(a, "/api/hello", &bearer()).2);
        assert_eq!((h["name"].as_str(), h["version"].as_str(), h["lang"].as_str()), (Some("mac"), Some("9.9"), Some("zh")));
        assert_eq!(json_of(&get(a, "/api/agents", &bearer()).2), json!({ "projects": [] }));
        srv.set_agents(json!({ "projects": [{ "name": "p" }] }));
        assert_eq!(json_of(&get(a, "/api/agents", &bearer()).2)["projects"][0]["name"], "p");
        for p in ["/api/changes?path=/x", "/api/diff?path=/x&file=a"] {
            assert_eq!(get(a, p, &bearer()).0, 501, "{p}");
        }
        assert_eq!(get(a, "/api/nope", &bearer()).0, 404);
        assert_eq!(http(a, &format!("POST /api/hello HTTP/1.1\r\nHost: x\r\n{}Content-Length: 0\r\n\r\n", bearer())).0, 405);
    }

    fn post_answer(a: SocketAddr, body: &str, auth: bool) -> (u16, Value) {
        let raw = format!(
            "POST /api/answer HTTP/1.1\r\nHost: x\r\n{}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            if auth { bearer() } else { String::new() },
            body.len()
        );
        let (s, _, b) = http(a, &raw);
        (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    #[test]
    fn answer_校验与分流() {
        let (srv, log) = start(None);
        let a = srv.addr();
        let fp = |q: &str| format!(r#""fp":{{"question":"{q}","detail":"ab","options":"cd"}}"#);
        assert_eq!(post_answer(a, &format!(r#"{{"tab":"t1","key":"1",{}}}"#, fp("aa")), false).0, 401);
        assert_eq!(post_answer(a, &format!(r#"{{"tab":"t1","key":"1",{}}}"#, fp("aa")), true), (200, json!({ "ok": true })));
        // 第 4 项(Claude Code 2.x 的「No」常是 4)也能按
        assert_eq!(post_answer(a, &format!(r#"{{"tab":"t1","key":"4",{}}}"#, fp("aa")), true).0, 200);
        // esc 可以不带指纹
        assert_eq!(post_answer(a, r#"{"tab":"t1","key":"esc"}"#, true).0, 200);
        // 数字键不带指纹:不按
        let (s, v) = post_answer(a, r#"{"tab":"t1","key":"1"}"#, true);
        assert_eq!((s, v["error"].as_str()), (400, Some("missing_fp")));
        // 指纹不是十六进制 / 缺字段
        assert_eq!(post_answer(a, r#"{"tab":"t1","key":"1","fp":{"question":"zz","detail":"ab","options":"cd"}}"#, true).0, 400);
        assert_eq!(post_answer(a, r#"{"tab":"t1","key":"1","fp":{"question":"aa"}}"#, true).0, 400);
        for k in ["y", "0", "10", "enter"] {
            assert_eq!(post_answer(a, &format!(r#"{{"tab":"t1","key":"{k}",{}}}"#, fp("aa")), true).0, 400, "{k}");
        }
        assert_eq!(post_answer(a, r#"{"tab":"../x","key":"esc"}"#, true).0, 400);
        assert_eq!(post_answer(a, r#"{"tab":"t1"}"#, true).0, 400);
        assert_eq!(post_answer(a, "not json", true).0, 400);
        let (s, v) = post_answer(a, &format!(r#"{{"tab":"ext","key":"2",{}}}"#, fp("aa")), true);
        assert_eq!((s, v["error"].as_str()), (409, Some("not_embedded")));
        // 屏幕上的提示已经换了
        let (s, v) = post_answer(a, &format!(r#"{{"tab":"t1","key":"1",{}}}"#, fp("dead")), true);
        assert_eq!((s, v["error"].as_str()), (409, Some("prompt_changed")));
        assert_eq!(log.all(), vec!["answer:t1:1:aa", "answer:t1:4:aa", "answer:t1:esc:-", "answer:ext:2:aa", "answer:t1:1:dead"]);
    }

    fn post_delegate(a: SocketAddr, body: &str) -> (u16, Value) {
        let raw = format!(
            "POST /api/delegate HTTP/1.1\r\nHost: x\r\n{}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            bearer(),
            body.len()
        );
        let (s, _, b) = http(a, &raw);
        (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    #[test]
    fn delegate_校验与只生效一次() {
        let (srv, log) = start(None);
        let a = srv.addr();
        assert_eq!(post_delegate(a, r#"{"id":"abc123","approve":true}"#), (200, json!({ "ok": true })));
        // 同一张卡再点一次(电脑上已经点过 / 另一台手机抢先):409 gone,什么都没做
        let (s, v) = post_delegate(a, r#"{"id":"abc123","approve":false}"#);
        assert_eq!((s, v["error"].as_str()), (409, Some("gone")));
        let (s, v) = post_delegate(a, r#"{"id":"000fff","approve":true}"#);
        assert_eq!((s, v["error"].as_str()), (409, Some("gone")));
        // 校验:id 只能是十六进制、approve 必须是布尔
        for bad in [r#"{"id":"../x","approve":true}"#, r#"{"id":"","approve":true}"#, r#"{"id":"abc","approve":"yes"}"#, r#"{"id":"abc"}"#, "nope"] {
            assert_eq!(post_delegate(a, bad).0, 400, "{bad}");
        }
        assert_eq!(get(a, "/api/delegate", &bearer()).0, 405);
        assert_eq!(log.all(), vec!["delegate:abc123:true"]);
        // 并发:8 个请求同时批准同一张卡,只有一个生效
        let hs: Vec<_> = (0..8).map(|_| std::thread::spawn(move || post_delegate(a, r#"{"id":"beef","approve":true}"#).0)).collect();
        let codes: Vec<u16> = hs.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(codes.iter().filter(|&&c| c == 200).count(), 1, "{codes:?}");
        assert_eq!(codes.iter().filter(|&&c| c == 409).count(), 7, "{codes:?}");
        assert_eq!(log.all().iter().filter(|l| l.starts_with("delegate:beef:")).count(), 1);
    }

    fn post(a: SocketAddr, path: &str, body: &str) -> (u16, Value) {
        let raw = format!("POST {path} HTTP/1.1\r\nHost: x\r\n{}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", bearer(), body.len());
        let (s, _, b) = http(a, &raw);
        (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    #[test]
    fn task_开标签_校验() {
        let (srv, log) = start(None);
        let a = srv.addr();
        assert_eq!(post(a, "/api/task", r#"{"path":"/w/app","agent":"claude","prompt":"修一下登录"}"#), (200, json!({ "tab": "t9" })));
        assert_eq!(log.all(), vec!["task:/w/app:claude:修一下登录"]);
        let code = |body: &str| {
            let (s, v) = post(a, "/api/task", body);
            (s, v["error"].as_str().unwrap_or("").to_string())
        };
        assert_eq!(code(r#"{"path":"/x/app","agent":"claude","prompt":"a"}"#), (404, "no_worktree".into()));
        assert_eq!(code(r#"{"path":"/w/app","agent":"vim","prompt":"a"}"#), (422, "no_agent".into()));
        assert_eq!(code(r#"{"path":"/w/app","agent":"claude","prompt":"  \n "}"#), (422, "bad_prompt".into()));
        let long = "字".repeat(20_001);
        assert_eq!(code(&format!(r#"{{"path":"/w/app","agent":"claude","prompt":"{long}"}}"#)), (422, "bad_prompt".into()));
        for bad in [r#"{"path":"w/app","agent":"claude","prompt":"a"}"#, r#"{"path":"/w/../etc","agent":"claude","prompt":"a"}"#, r#"{"path":"/w/app","agent":"Claude;rm","prompt":"a"}"#] {
            assert_eq!(code(bad), (400, "bad_value".into()), "{bad}");
        }
        assert_eq!(code(r#"{"path":"/w/app","agent":"claude"}"#), (400, "missing_field".into()));
        assert_eq!(code("nope"), (400, "bad_json".into()));
        assert_eq!(get(a, "/api/task", &bearer()).0, 405);
        // 只有第一条真的开了
        assert_eq!(log.all().len(), 1);
        // 同一个请求 id 再来(断线重发):回同一个标签,不再开
        let body = r#"{"path":"/w/app","agent":"codex","prompt":"b","rid":"r-1"}"#;
        assert_eq!(post(a, "/api/task", body), (200, json!({ "tab": "t9" })));
        assert_eq!(post(a, "/api/task", body), (200, json!({ "tab": "t9" })));
        assert_eq!(log.all().len(), 2);
    }

    #[test]
    fn 请求体超限_413() {
        let (srv, _) = start(None);
        let raw = format!("POST /api/answer HTTP/1.1\r\nHost: x\r\n{}Content-Length: 999999\r\n\r\n", bearer());
        assert_eq!(http(srv.addr(), &raw).0, 413);
        // 分块上传不支持
        let raw = format!("POST /api/answer HTTP/1.1\r\nHost: x\r\n{}Transfer-Encoding: chunked\r\n\r\n", bearer());
        assert_eq!(http(srv.addr(), &raw).0, 411);
    }

    #[test]
    fn 静态文件_类型_压缩_不能逃出目录() {
        let dir = std::env::temp_dir().join(format!("gtree-remote-web-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("index.html"), "<html>hi</html>").unwrap();
        std::fs::write(dir.join("m.abc1234567.wasm"), b"\0asm").unwrap();
        std::fs::write(dir.join("app.1.js"), "plain").unwrap();
        std::fs::write(dir.join("app.1.js.br"), "BR").unwrap();
        std::fs::write(dir.join("app.1.js.gz"), "GZ").unwrap();
        std::fs::write(dir.join("secret.txt"), "top").unwrap();
        std::fs::write(dir.parent().unwrap().join("gtree-remote-outside.txt"), "x").unwrap();
        let (srv, _) = start(Some(dir.clone()));
        let a = srv.addr();
        let h = |hs: &[(String, String)], k: &str| hs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());

        // 页面不要连接码,不缓存
        let (s, hs, b) = get(a, "/", "");
        assert_eq!((s, b.as_slice()), (200, &b"<html>hi</html>"[..]));
        assert_eq!(h(&hs, "content-type").unwrap(), "text/html; charset=utf-8");
        assert_eq!(h(&hs, "cache-control").unwrap(), "no-cache");
        // 安全头:页面有 CSP(不许被嵌、不许外站脚本)、断开 opener;别的静态文件至少不许被嵌
        let csp = h(&hs, "content-security-policy").expect("页面要带 CSP");
        assert!(csp.contains("frame-ancestors 'none'") && csp.contains("object-src 'none'") && csp.contains("script-src 'self' "), "{csp}");
        assert_eq!(h(&hs, "x-frame-options").as_deref(), Some("DENY"));
        assert_eq!(h(&hs, "cross-origin-opener-policy").as_deref(), Some("same-origin"));
        let (_, hs, _) = get(a, "/app.1.js", "");
        assert_eq!(h(&hs, "x-frame-options").as_deref(), Some("DENY"));
        assert!(h(&hs, "content-security-policy").is_none(), "脚本文件本身不用 CSP");
        assert_eq!(get(a, "/index.html", "").0, 200);

        let (_, hs, b) = get(a, "/m.abc1234567.wasm", "");
        assert_eq!((h(&hs, "content-type").unwrap().as_str(), b.as_slice()), ("application/wasm", &b"\0asm"[..]));
        assert!(h(&hs, "cache-control").unwrap().contains("immutable"));

        let (_, hs, b) = get(a, "/app.1.js", "Accept-Encoding: gzip, deflate, br\r\n");
        assert_eq!((h(&hs, "content-encoding").as_deref(), b.as_slice()), (Some("br"), &b"BR"[..]));
        assert!(h(&hs, "content-type").unwrap().starts_with("text/javascript"));
        let (_, hs, b) = get(a, "/app.1.js", "Accept-Encoding: gzip\r\n");
        assert_eq!((h(&hs, "content-encoding").as_deref(), b.as_slice()), (Some("gzip"), &b"GZ"[..]));
        let (_, hs, b) = get(a, "/app.1.js", "");
        assert_eq!((h(&hs, "content-encoding"), b.as_slice()), (None, &b"plain"[..]));

        assert_eq!(get(a, "/nope.js", "").0, 404);
        assert_eq!(get(a, "/sub", "").0, 404);
        assert_eq!(get(a, "/../gtree-remote-outside.txt", "").0, 404);
        assert_eq!(get(a, "/%2e%2e/gtree-remote-outside.txt", "").0, 404);
        assert_eq!(get(a, "/sub/..%2f..%2fgtree-remote-outside.txt", "").0, 404);
        // HEAD 只有头
        let (s, hs, b) = http(a, "HEAD /index.html HTTP/1.1\r\nHost: x\r\n\r\n");
        assert_eq!((s, b.len(), h(&hs, "content-length").unwrap().as_str()), (200, 0, "15"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(dir.parent().unwrap().join("gtree-remote-outside.txt"));
    }

    /// 手动验 CSP:`GTREE_TEST_WEB=<打好的手机网页目录> GTREE_TEST_PORT=8799 cargo test -p gtree-remote serve_page_for_browser -- --ignored`,
    /// 然后 Chrome 打开 `http://127.0.0.1:8799/?demo=1` 看控制台有没有 CSP 报错(开着 2 分钟)。
    #[test]
    #[ignore]
    fn serve_page_for_browser() {
        let dir = PathBuf::from(std::env::var("GTREE_TEST_WEB").expect("GTREE_TEST_WEB"));
        let port: u16 = std::env::var("GTREE_TEST_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8799);
        let mut cfg = Config::new(SocketAddr::from(([127, 0, 0, 1], port)), TOKEN.into());
        cfg.web_root = Some(dir);
        let _srv = Server::start(cfg, Arc::new(FakeHost(Log::default(), Default::default(), Default::default()))).unwrap();
        std::thread::sleep(Duration::from_secs(120));
    }

    #[test]
    fn 没装网页时给说明() {
        let (srv, _) = start(None);
        let (s, _, b) = get(srv.addr(), "/", "");
        assert_eq!(s, 404);
        assert!(String::from_utf8_lossy(&b).contains("GTREE_MOBILE_WEB"));
    }

    fn ws_connect(addr: SocketAddr, path: &str) -> Result<WebSocket<TcpStream>, tungstenite::Error> {
        let s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (ws, _) = tungstenite::client(format!("ws://{addr}{path}"), s).map_err(|e| match e {
            tungstenite::HandshakeError::Failure(e) => e,
            tungstenite::HandshakeError::Interrupted(_) => tungstenite::Error::ConnectionClosed,
        })?;
        Ok(ws)
    }

    fn next_json(ws: &mut WebSocket<TcpStream>) -> Value {
        loop {
            match ws.read().expect("ws 读失败") {
                Message::Text(t) => return serde_json::from_str(t.as_str()).unwrap(),
                _ => continue,
            }
        }
    }

    #[test]
    fn ws_convo_带游标接上_收发消息() {
        let (srv, log) = start(None);
        assert!(ws_connect(srv.addr(), &format!("/api/convo/nope?k={TOKEN}")).is_err());
        let mut ws = ws_connect(srv.addr(), &format!("/api/convo/t1?k={TOKEN}&sid=abc&epoch=1&off=42")).unwrap();
        assert_eq!(next_json(&mut ws)["cursor"], "abc:1:42");
        ws.send(Message::text(r#"{"t":"say","text":"hi","cid":"c7"}"#)).unwrap();
        ws.send(Message::text(r#"{"t":"bogus"}"#)).unwrap();
        let m = next_json(&mut ws);
        assert_eq!((m["t"].as_str(), m["cid"].as_str()), (Some("said"), Some("c7")));
        assert!(log.all().iter().any(|l| l.contains("Say") && l.contains("c7")));
        assert!(!log.all().iter().any(|l| l.contains("bogus")));
        // 不带游标
        let mut ws = ws_connect(srv.addr(), &format!("/api/convo/t1?k={TOKEN}")).unwrap();
        assert!(next_json(&mut ws)["cursor"].is_null());
    }

    #[test]
    fn ws_需要连接码() {
        let (srv, _) = start(None);
        assert!(ws_connect(srv.addr(), "/api/events").is_err());
        assert!(ws_connect(srv.addr(), "/api/events?k=bad").is_err());
        assert!(ws_connect(srv.addr(), &format!("/api/events?k={TOKEN}")).is_ok());
    }

    #[test]
    fn ws_events_先整份_再推变化() {
        let (srv, _) = start(None);
        srv.set_agents(json!({ "projects": [{ "name": "a" }] }));
        let mut ws = ws_connect(srv.addr(), &format!("/api/events?k={TOKEN}")).unwrap();
        let m = next_json(&mut ws);
        assert_eq!((m["t"].as_str(), m["projects"][0]["name"].as_str()), (Some("agents"), Some("a")));
        // 同样的内容不重复推;变了才推
        srv.set_agents(json!({ "projects": [{ "name": "a" }] }));
        srv.set_agents(json!({ "projects": [{ "name": "b" }] }));
        assert_eq!(next_json(&mut ws)["projects"][0]["name"], "b");
        assert_eq!(srv.activity().ws, 1);
        drop(ws);
        for _ in 0..100 {
            if srv.activity().ws == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(srv.activity().ws, 0);
        assert!(srv.activity().last_auth.is_some());
    }

    #[test]
    fn ws_term_全流程() {
        let (srv, log) = start(None);
        let a = srv.addr();
        // 不是内嵌终端:握手前就拒绝
        assert!(ws_connect(a, &format!("/api/term/other?k={TOKEN}")).is_err());
        let mut ws = ws_connect(a, &format!("/api/term/t1?k={TOKEN}")).unwrap();
        assert_eq!(next_json(&mut ws), json!({ "t": "frame", "d": "FULL", "cols": 80, "rows": 24 }));
        assert_eq!(next_json(&mut ws), json!({ "t": "title", "s": "hello" }));
        ws.send(Message::text(r#"{"t":"in","d":"echo hi\r"}"#)).unwrap();
        assert_eq!(next_json(&mut ws)["d"], "echo:echo hi\r");
        ws.send(Message::text(r#"{"t":"resize","cols":50,"rows":20}"#)).unwrap();
        ws.send(Message::text(r#"{"t":"resize","cols":1,"rows":9999}"#)).unwrap();
        ws.send(Message::text(r#"{"t":"release"}"#)).unwrap();
        ws.send(Message::text("garbage")).unwrap();
        drop(ws);
        for _ in 0..100 {
            if log.all().contains(&"detach".to_string()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(log.all(), vec!["in:echo hi\r", "resize:50x20", "resize:10x200", "release", "detach"]);
    }

    #[test]
    fn 重新生成连接码_踢掉开着的ws_旧码失效() {
        let (srv, _) = start(None);
        let mut ws = ws_connect(srv.addr(), &format!("/api/events?k={TOKEN}")).unwrap();
        let _ = next_json(&mut ws);
        let new = token::generate();
        srv.set_token(new.clone());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            // 对端收到 Close / 断开,read 报错
            while let Ok(m) = ws.read() {
                if matches!(m, Message::Close(_)) {
                    break;
                }
            }
            let _ = tx.send(());
        });
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok(), "旧连接没被踢");
        assert_eq!(get(srv.addr(), &format!("/api/hello?k={TOKEN}"), "").0, 401);
        assert_eq!(get(srv.addr(), &format!("/api/hello?k={new}"), "").0, 200);
    }

    #[test]
    fn 隧道前缀与任意_host_origin_只认连接码() {
        let dir = std::env::temp_dir().join(format!("gtree-remote-pfx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.html"), "ok").unwrap();
        let (srv, _) = start(Some(dir.clone()));
        let a = srv.addr();
        assert_eq!(strip_prefix("/c/abc/api/hello"), "/api/hello");
        assert_eq!(strip_prefix("/c/abc"), "/");
        assert_eq!(strip_prefix("/api/hello"), "/api/hello");
        assert_eq!(get(a, "/c/route123/api/hello", &bearer()).0, 200);
        assert_eq!(get(a, "/c/route123/api/hello", "").0, 401);
        assert_eq!(get(a, "/c/route123/", "").2, b"ok");
        // 经隧道的 WS:任意 Host / Origin 都行
        let raw = format!(
            "GET /c/r/api/events?k={TOKEN} HTTP/1.1\r\nHost: relay.example\r\nOrigin: https://relay.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n" // RFC 6455 示例值 gitleaks:allow
 // RFC 6455 示例值 gitleaks:allow
        );
        let mut s = TcpStream::connect(a).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut buf = [0u8; 64];
        let n = s.read(&mut buf).unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 101"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 同时监听多个地址() {
        let mut cfg = Config::new("127.0.0.1:0".parse().unwrap(), TOKEN.into());
        cfg.binds.push("127.0.0.1:0".parse().unwrap());
        let srv = Server::start(cfg, Arc::new(FakeHost(Log::default(), Default::default(), Default::default()))).unwrap();
        assert_eq!(srv.addrs().len(), 2);
        assert_ne!(srv.addrs()[0], srv.addrs()[1]);
        for a in srv.addrs() {
            assert_eq!(get(*a, "/api/hello", &bearer()).0, 200);
        }
    }

    #[test]
    fn 停服务后端口释放() {
        let (srv, _) = start(None);
        let a = srv.addr();
        drop(srv);
        assert!(TcpStream::connect_timeout(&a, Duration::from_millis(300)).is_err());
    }

    /// 在别的线程里 drop,最多等 `limit`;返回实际用时(超时 = 卡住了)。
    fn drop_within(srv: Server, limit: Duration) -> Duration {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let t = Instant::now();
            drop(srv);
            let _ = tx.send(t.elapsed());
        });
        rx.recv_timeout(limit).expect("Server drop 卡住了(界面线程会跟着卡死)")
    }

    #[test]
    fn 唤醒连接到不了_停服务也不卡() {
        // 用户实测:.app 里「连自己一下」唤醒 accept 的那次连接没到(本地网络权限 / VPN 截走),
        // 主线程永远卡在 join 上。这里把记下的地址换成没人听的端口来模拟「唤醒到不了」。
        let (mut srv, _) = start(None);
        let real = srv.addr();
        let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        srv.addrs = vec![dead];
        let took = drop_within(srv, Duration::from_secs(5));
        assert!(took < Duration::from_secs(2), "停服务用了 {took:?}");
        // accept 线程退出、监听关掉
        std::thread::sleep(Duration::from_millis(200));
        assert!(TcpStream::connect_timeout(&real, Duration::from_millis(300)).is_err());
    }

    #[test]
    fn 某个线程不退_停服务有上限() {
        let (mut srv, _) = start(None);
        srv.accepts.push(std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_secs(60));
        }));
        let took = drop_within(srv, Duration::from_secs(5));
        assert!(took < Duration::from_secs(2), "停服务用了 {took:?}");
    }

    #[test]
    fn 有一个地址绑不上_整个失败_已绑的端口放掉() {
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let mut cfg = Config::new(free, TOKEN.into());
        // 192.0.2.1(TEST-NET-1)不在本机网卡上:和 Tailscale 掉线后的地址一样,bind 报 Can't assign requested address
        cfg.binds.push("192.0.2.1:0".parse().unwrap());
        assert!(Server::start(cfg, Arc::new(FakeHost(Log::default(), Default::default(), Default::default()))).is_err());
        assert!(TcpListener::bind(free).is_ok(), "绑不上时先绑好的那个端口没放掉");
    }

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([1, 2, 3, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    fn start_files(cwd: Option<PathBuf>, roots: Vec<PathBuf>) -> Server {
        let cfg = Config::new("127.0.0.1:0".parse().unwrap(), TOKEN.into());
        let host = FakeHost(Log::default(), Arc::new(Mutex::new(cwd)), Arc::new(Mutex::new(roots)));
        Server::start(cfg, Arc::new(host)).unwrap()
    }

    fn enc(s: &str) -> String {
        s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
    }

    #[test]
    fn api_file_相对绝对缩放与各种拒绝() {
        // 不用系统临时目录:那里本来就是允许的,测不出「worktree 之外 403」
        let base = std::env::current_dir().unwrap().join("target").join(format!("remote-file-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let wt = base.join("wt");
        std::fs::create_dir_all(wt.join("shots")).unwrap();
        std::fs::create_dir_all(base.join("elsewhere")).unwrap();
        let wt = wt.canonicalize().unwrap();
        std::fs::write(wt.join("shots/a.png"), png_bytes(300, 100)).unwrap();
        std::fs::write(wt.join("notes.txt"), "x").unwrap();
        std::fs::write(wt.join("v.svg"), "<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
        std::fs::write(base.join("elsewhere/secret.png"), png_bytes(10, 10)).unwrap();
        let srv = start_files(Some(wt.clone()), vec![wt.clone()]);
        let a = srv.addr();
        let url = |path: &str, extra: &str| format!("/api/file?tab=t1&path={}{extra}&k={TOKEN}", enc(path));
        let ctype = |hs: &[(String, String)]| hs.iter().find(|(k, _)| k == "content-type").map(|(_, v)| v.clone()).unwrap_or_default();

        // 相对路径按终端目录
        let (s, hs, b) = get(a, &url("shots/a.png", ""), "");
        assert_eq!((s, ctype(&hs).as_str()), (200, "image/png"));
        assert_eq!(image::load_from_memory(&b).unwrap().width(), 300);
        // 绝对路径原样
        assert_eq!(get(a, &url(wt.join("shots/a.png").to_str().unwrap(), ""), "").0, 200);
        // 缩放
        let (_, _, b) = get(a, &url("shots/a.png", "&w=60"), "");
        assert_eq!(image::load_from_memory(&b).unwrap().width(), 60);
        // svg 原样 + CSP
        let (s, hs, _) = get(a, &url("v.svg", "&w=60"), "");
        assert_eq!((s, ctype(&hs).as_str()), (200, "image/svg+xml"));
        assert!(hs.iter().any(|(k, v)| k == "content-security-policy" && v.contains("sandbox")));
        // 非图片 415、不存在 404
        assert_eq!(get(a, &url("notes.txt", ""), "").0, 415);
        assert_eq!(get(a, &url("nope.png", ""), "").0, 404);
        // worktree 之外 403(绝对路径、点点)
        assert_eq!(get(a, &url(base.join("elsewhere/secret.png").to_str().unwrap(), ""), "").0, 403);
        assert_eq!(get(a, &url("../elsewhere/secret.png", ""), "").0, 403);
        assert_eq!(get(a, &url("/etc/hosts", ""), "").0, 403);
        // 不认识的标签 404;缺参数 400;不带连接码 401
        assert_eq!(get(a, &format!("/api/file?tab=zzz&path=a.png&k={TOKEN}"), "").0, 404);
        assert_eq!(get(a, &format!("/api/file?tab=t1&k={TOKEN}"), "").0, 400);
        assert_eq!(get(a, "/api/file?tab=t1&path=shots/a.png", "").0, 401);
        // 系统临时目录里的(Claude 截图常放这里)也行
        let t = std::env::temp_dir().join(format!("gtree-remote-shot-{}.png", std::process::id()));
        std::fs::write(&t, png_bytes(8, 8)).unwrap();
        assert_eq!(get(a, &url(t.to_str().unwrap(), ""), "").0, 200);
        let _ = std::fs::remove_file(&t);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn api_image_new与old() {
        let base = std::env::current_dir().unwrap().join("target").join(format!("remote-image-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let wt = base.join("repo");
        std::fs::create_dir_all(&wt).unwrap();
        let wt = wt.canonicalize().unwrap();
        let git = |args: &[&str]| {
            let st = std::process::Command::new("git").arg("-C").arg(&wt).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).output().unwrap();
            assert!(st.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&st.stderr));
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(wt.join("a.png"), png_bytes(200, 100)).unwrap();
        git(&["add", "a.png"]);
        git(&["commit", "-q", "-m", "one"]);
        std::fs::write(wt.join("a.png"), png_bytes(400, 100)).unwrap();
        let srv = start_files(None, vec![wt.clone()]);
        let a = srv.addr();
        let q = |extra: &str| format!("/api/image?path={}&file=a.png{extra}&k={TOKEN}", enc(wt.to_str().unwrap()));
        let width = |b: &[u8]| image::load_from_memory(b).unwrap().width();
        assert_eq!(width(&get(a, &q("&rev=new"), "").2), 400);
        assert_eq!(width(&get(a, &q("&rev=old"), "").2), 200);
        assert_eq!(width(&get(a, &q("&rev=new&w=100"), "").2), 100);
        // 没有这一版 / 不是已知 worktree / 路径逃逸
        assert_eq!(get(a, &format!("/api/image?path={}&file=nope.png&rev=old&k={TOKEN}", enc(wt.to_str().unwrap())), "").0, 404);
        assert_eq!(get(a, &format!("/api/image?path={}&file=a.png&k={TOKEN}", enc(base.to_str().unwrap())), "").0, 403);
        assert_eq!(get(a, &format!("/api/image?path={}&file=..%2Fx.png&k={TOKEN}", enc(wt.to_str().unwrap())), "").0, 400);
        assert_eq!(get(a, &format!("/api/image?path={}&file=a.txt&k={TOKEN}", enc(wt.to_str().unwrap())), "").0, 415);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 照界面的配置起:只认加密通道 + 设备要配对过。
    fn start_locked() -> (Server, Arc<Devices>) {
        let devices = Arc::new(Devices::in_memory());
        let mut cfg = Config::new("127.0.0.1:0".parse().unwrap(), TOKEN.into());
        cfg.devices = Some(devices.clone());
        cfg.require_device = true;
        cfg.require_e2e = true;
        (Server::start(cfg, Arc::new(FakeHost(Log::default(), Default::default(), Default::default()))).unwrap(), devices)
    }

    #[test]
    fn 只认加密通道_明文接口带对的连接码和设备也被拒() {
        let (srv, devices) = start_locked();
        let a = srv.addr();
        let dev = "dddddddddddddddddddddddd";
        devices.allow(dev, "mine", "lan");
        let hdr = format!("{}X-Gtree-Device: {dev}\r\n", bearer());
        for p in ["/api/hello", "/api/agents", "/c/route/api/hello"] {
            let (s, _, b) = get(a, p, &hdr);
            assert_eq!((s, json_of(&b)["error"].as_str()), (403, Some("e2e_required")), "{p}");
        }
        assert_eq!(get(a, &format!("/api/hello?k={TOKEN}&d={dev}"), "").0, 403);
        // 伪造内部暗号没用
        assert_eq!(get(a, "/api/hello", &format!("{hdr}X-Gtree-Internal: guess\r\n")).0, 403);
        assert_eq!(post_answer(a, r#"{"tab":"t1","key":"1"}"#, true).0, 403);
        assert!(ws_connect(a, &format!("/api/events?k={TOKEN}")).is_err());
        // 健康检查照常,且允许跨源读(中继模式下手机靠它判断电脑在不在线)
        let (s, hs, _) = get(a, "/healthz", "");
        assert_eq!(s, 200);
        assert!(hs.iter().any(|(k, v)| k == "access-control-allow-origin" && v == "*"));
    }

    #[test]
    fn state带电脑签名_允许后才带路线() {
        let devices = Arc::new(Devices::in_memory());
        let mut cfg = Config::new("127.0.0.1:0".parse().unwrap(), TOKEN.into());
        cfg.devices = Some(devices.clone());
        cfg.require_device = true;
        cfg.require_e2e = true;
        let host = Arc::new(crate::ident::HostKey::from_seed([5; 32]));
        let fp = host.fingerprint();
        cfg.host_key = Some(host);
        cfg.routes = vec![json!({ "kind": "lan", "base": "http://192.168.1.5:17353" }), json!({ "kind": "relay", "base": "https://relay.example/c/abc" })];
        let srv = Server::start(cfg, Arc::new(FakeHost(Log::default(), Default::default(), Default::default()))).unwrap();
        let dev = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
        // 还没被允许:有签名、没有路线(局域网地址不给没被允许的人)
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": dev, "name": "iPhone", "proto": crate::e2e::PROTO }));
        let st = e2e_recv(&mut ws, &mut ch);
        assert_eq!(st["state"], "pending");
        assert_eq!(crate::ident::verify_host(ch.binding(), &st["host"], Some(&fp)).unwrap(), fp);
        assert!(st.get("routes").is_none());
        drop(ws);
        // 允许后:签名照带(每次连接不同),路线也给
        devices.allow(dev, "iPhone", "lan");
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": dev, "name": "iPhone", "proto": crate::e2e::PROTO }));
        let st2 = e2e_recv(&mut ws, &mut ch);
        assert_eq!((st2["state"].as_str(), st2["proto"].as_u64()), (Some("allowed"), Some(4)));
        assert!(crate::ident::verify_host(ch.binding(), &st2["host"], Some(&fp)).is_ok());
        assert_ne!(st2["host"]["sig"], st["host"]["sig"]);
        assert_eq!(st2["routes"].as_array().map(Vec::len), Some(2));
        // 合并握手:电脑名和 agent 快照直接在 state 里(没被允许时不给,见上面 pending 那条没有 routes)
        assert!(st2["hello"]["name"].is_string() && st2["agents"]["projects"].is_array());
        assert!(st.get("agents").is_none());
        // 带着 state 里的指纹开事件连接:不重推那一份
        e2e_send(&mut ws, &mut ch, json!({ "t": "wsopen", "id": "w1", "path": format!("/api/events?have={}", st2["asig"].as_str().unwrap()) }));
        let deadline = Instant::now() + Duration::from_millis(800);
        let mut got_agents = false;
        let _ = ws.get_mut().set_read_timeout(Some(Duration::from_millis(100)));
        while Instant::now() < deadline {
            if let Ok(Message::Binary(b)) = ws.read() {
                let m: Value = serde_json::from_slice(&ch.open(&b).unwrap()).unwrap();
                if m["t"] == "ws" && m["d"].as_str().is_some_and(|d| d.contains("\"agents\"")) {
                    got_agents = true;
                }
            }
        }
        assert!(!got_agents, "指纹一样还重推了");
        // 上一次连接的签名拿到这次:验不过(手机据此断开这条路)
        assert!(crate::ident::verify_host(ch.binding(), &st["host"], Some(&fp)).is_err());
    }

    /// 走一遍手机的加密握手,返回 (ws, 通道)。
    fn e2e_connect(addr: SocketAddr, code: &str) -> (WebSocket<TcpStream>, crate::e2e::Channel) {
        let mut ws = ws_connect(addr, "/__e2e__").unwrap();
        let start = crate::e2e::client_start();
        ws.send(Message::binary(start.msg1.clone())).unwrap();
        let msg2 = loop {
            if let Message::Binary(b) = ws.read().unwrap() {
                break b.to_vec();
            }
        };
        let (msg3, wait) = start.on_msg2(code, &msg2).unwrap();
        ws.send(Message::binary(msg3)).unwrap();
        let msg4 = loop {
            if let Message::Binary(b) = ws.read().unwrap() {
                break b.to_vec();
            }
        };
        (ws, wait.on_msg4(&msg4).unwrap())
    }

    fn e2e_send(ws: &mut WebSocket<TcpStream>, ch: &mut crate::e2e::Channel, v: Value) {
        ws.send(Message::binary(ch.seal(v.to_string().as_bytes()).unwrap())).unwrap();
    }

    fn e2e_recv(ws: &mut WebSocket<TcpStream>, ch: &mut crate::e2e::Channel) -> Value {
        loop {
            if let Message::Binary(b) = ws.read().expect("加密通道读失败") {
                return serde_json::from_slice(&ch.open(&b).unwrap()).unwrap();
            }
        }
    }

    /// 发一个 req,收齐 res + chunk* + end,返回 (状态, 正文 JSON)。
    fn e2e_get(ws: &mut WebSocket<TcpStream>, ch: &mut crate::e2e::Channel, id: &str, path: &str) -> (u64, Value) {
        use base64::Engine;
        e2e_send(ws, ch, json!({ "t": "req", "id": id, "method": "GET", "path": path }));
        let (mut status, mut body) = (0, Vec::new());
        loop {
            let m = e2e_recv(ws, ch);
            if m["id"] != id {
                continue;
            }
            match m["t"].as_str().unwrap() {
                "res" => status = m["status"].as_u64().unwrap(),
                "chunk" => body.extend(base64::engine::general_purpose::STANDARD.decode(m["b"].as_str().unwrap()).unwrap()),
                "end" => return (status, serde_json::from_slice(&body).unwrap_or(Value::Null)),
                _ => {}
            }
        }
    }

    /// 发一个带 JSON 正文的 POST(经加密通道)。
    fn e2e_post(ws: &mut WebSocket<TcpStream>, ch: &mut crate::e2e::Channel, id: &str, path: &str, body: Value) -> (u64, Value) {
        use base64::Engine;
        let b = base64::engine::general_purpose::STANDARD.encode(body.to_string());
        e2e_send(ws, ch, json!({ "t": "req", "id": id, "method": "POST", "path": path, "headers": { "content-type": "application/json" }, "body": b }));
        let (mut status, mut out) = (0, Vec::new());
        loop {
            let m = e2e_recv(ws, ch);
            if m["id"] != id {
                continue;
            }
            match m["t"].as_str().unwrap() {
                "res" => status = m["status"].as_u64().unwrap(),
                "chunk" => out.extend(base64::engine::general_purpose::STANDARD.decode(m["b"].as_str().unwrap()).unwrap()),
                "end" => return (status, serde_json::from_slice(&out).unwrap_or(Value::Null)),
                _ => {}
            }
        }
    }

    fn wait_until(mut f: impl FnMut() -> bool) -> bool {
        for _ in 0..100 {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn 推送_订阅按设备存_前台登记_移除设备即删() {
        use base64::Engine;
        let devices = Arc::new(Devices::in_memory());
        let mut cfg = Config::new("127.0.0.1:0".parse().unwrap(), TOKEN.into());
        cfg.devices = Some(devices.clone());
        cfg.require_device = true;
        cfg.require_e2e = true;
        cfg.push_key = Some("BPUBKEY".into());
        let srv = Server::start(cfg, Arc::new(FakeHost(Log::default(), Default::default(), Default::default()))).unwrap();
        let dev = "ffffffffffffffffffffffff";
        devices.allow(dev, "iPhone", "relay");
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": dev, "name": "iPhone" }));
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "allowed");
        let (s, b) = e2e_get(&mut ws, &mut ch, "r1", "/api/push");
        assert_eq!((s, b["key"].as_str(), b["on"].as_bool()), (200, Some("BPUBKEY"), Some(false)));
        // 不是已知推送服务的 endpoint:拒(免得电脑被拿来请求内网)
        let ua = p256::SecretKey::random(&mut rand_core::OsRng).public_key();
        let ua = p256::elliptic_curve::sec1::ToEncodedPoint::to_encoded_point(&ua, false);
        let b64 = |x: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(x);
        let sub = |ep: &str| json!({ "endpoint": ep, "keys": { "p256dh": b64(ua.as_bytes()), "auth": b64(&[3u8; 16]) } });
        assert_eq!(e2e_post(&mut ws, &mut ch, "r2", "/api/push", json!({ "sub": sub("https://192.168.1.2/x") })).0, 400);
        assert_eq!(e2e_post(&mut ws, &mut ch, "r3", "/api/push", json!({})).0, 400);
        let (s, b) = e2e_post(&mut ws, &mut ch, "r4", "/api/push", json!({ "sub": sub("https://web.push.apple.com/abc") }));
        assert_eq!((s, b["on"].as_bool()), (200, Some(true)));
        assert!(devices.list()[0].push.as_ref().is_some_and(|p| p.endpoint == "https://web.push.apple.com/abc"));
        assert_eq!(e2e_get(&mut ws, &mut ch, "r5", "/api/push").1["on"], true);
        // 事件连接开着 = 前台;手机说看不见了 = 不在前台
        assert!(srv.foreground().is_empty());
        e2e_send(&mut ws, &mut ch, json!({ "t": "wsopen", "id": "w1", "path": "/api/events" }));
        assert!(wait_until(|| srv.foreground() == [dev.to_string()]));
        e2e_send(&mut ws, &mut ch, json!({ "t": "ws", "id": "w1", "d": r#"{"t":"vis","v":false}"# }));
        assert!(wait_until(|| srv.foreground().is_empty()));
        e2e_send(&mut ws, &mut ch, json!({ "t": "ws", "id": "w1", "d": r#"{"t":"vis","v":true}"# }));
        assert!(wait_until(|| srv.foreground() == [dev.to_string()]));
        e2e_send(&mut ws, &mut ch, json!({ "t": "wsclose", "id": "w1" }));
        assert!(wait_until(|| srv.foreground().is_empty()));
        // 关掉
        assert_eq!(e2e_post(&mut ws, &mut ch, "r6", "/api/push", json!({ "sub": null })).1["on"], false);
        assert!(devices.list()[0].push.is_none());
        // 再开,然后在电脑上移除设备:订阅跟着没了
        e2e_post(&mut ws, &mut ch, "r7", "/api/push", json!({ "sub": sub("https://web.push.apple.com/abc") }));
        assert!(devices.has_push(dev));
        devices.remove(dev);
        assert!(!devices.has_push(dev));
        // service worker 由电脑给(静态页没装也有)
        let (s, hs, body) = get(srv.addr(), "/c/route/sw.js", "");
        assert_eq!(s, 200);
        assert!(hs.iter().any(|(k, v)| k == "content-type" && v.starts_with("text/javascript")));
        assert!(String::from_utf8_lossy(&body).contains("notificationclick"));
    }

    #[test]
    fn 加密通道_批准委派卡片() {
        let devices = Arc::new(Devices::in_memory());
        let mut cfg = Config::new("127.0.0.1:0".parse().unwrap(), TOKEN.into());
        cfg.devices = Some(devices.clone());
        cfg.require_device = true;
        cfg.require_e2e = true;
        let log = Log::default();
        let srv = Server::start(cfg, Arc::new(FakeHost(log.clone(), Default::default(), Default::default()))).unwrap();
        // 明文一律拒(只接受加密通道)
        assert_eq!(post_delegate(srv.addr(), r#"{"id":"abc","approve":true}"#).0, 403);
        let dev = "eeeeeeeeeeeeeeeeeeeeeeee";
        devices.allow(dev, "iPhone", "relay");
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": dev, "name": "iPhone" }));
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "allowed");
        let (s, b) = e2e_post(&mut ws, &mut ch, "d1", "/api/delegate", json!({ "id": "c0ffee", "approve": true }));
        assert_eq!((s, b["ok"].as_bool()), (200, Some(true)));
        let (s, b) = e2e_post(&mut ws, &mut ch, "d2", "/api/delegate", json!({ "id": "c0ffee", "approve": true }));
        assert_eq!((s, b["error"].as_str()), (409, Some("gone")));
        assert_eq!(log.all(), vec!["delegate:c0ffee:true"]);
    }

    #[test]
    fn 加密通道_交换协议版本_手机太旧就断开() {
        let (srv, devices) = start_locked();
        let dev = "hhhhhhhhhhhhhhhhhhhhhhhh";
        devices.allow(dev, "iPhone", "relay");
        // 老手机不带 proto:按 1 算,照常用;state 里告诉它电脑的版本和要求
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": dev, "name": "iPhone" }));
        let st = e2e_recv(&mut ws, &mut ch);
        assert_eq!((st["state"].as_str(), st["proto"].as_u64(), st["min"].as_u64()), (Some("allowed"), Some(crate::e2e::PROTO as u64), Some(crate::e2e::MIN_PEER_PROTO as u64)));
        // 比电脑要求的还旧:回 phone_too_old 并断开,不进设备配对
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": dev, "name": "iPhone", "proto": crate::e2e::MIN_PEER_PROTO - 1 }));
        let m = e2e_recv(&mut ws, &mut ch);
        assert_eq!((m["t"].as_str(), m["error"].as_str()), (Some("error"), Some("phone_too_old")));
        let closed = loop {
            match ws.read() {
                Ok(Message::Close(_)) | Err(_) => break true,
                Ok(Message::Binary(_)) => break false,
                Ok(_) => {}
            }
        };
        assert!(closed);
    }

    #[test]
    fn 推送_电脑没给公钥时说不支持() {
        let (srv, devices) = start_locked();
        let dev = "gggggggggggggggggggggggg";
        devices.allow(dev, "iPhone", "relay");
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": dev, "name": "iPhone" }));
        e2e_recv(&mut ws, &mut ch);
        assert_eq!(e2e_get(&mut ws, &mut ch, "r1", "/api/push").0, 501);
    }

    #[test]
    fn 推送_app交票_校验_按设备存_和网页订阅互不影响_移除设备即删() {
        use base64::Engine;
        let b64 = |x: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(x);
        let devices = Arc::new(Devices::in_memory());
        let mut cfg = Config::new("127.0.0.1:0".parse().unwrap(), TOKEN.into());
        cfg.devices = Some(devices.clone());
        cfg.require_device = true;
        cfg.require_e2e = true;
        // 没有 VAPID 公钥(网页推送不可用),只有电脑身份:App 推送照样能开
        let host = Arc::new(crate::ident::HostKey::from_seed([5; 32]));
        cfg.host_key = Some(host.clone());
        let srv = Server::start(cfg, Arc::new(FakeHost(Log::default(), Default::default(), Default::default()))).unwrap();
        let dev = "kkkkkkkkkkkkkkkkkkkkkkkk";
        devices.allow(dev, "iPhone", "relay");
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": dev, "name": "iPhone" }));
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "allowed");
        let (s, b) = e2e_get(&mut ws, &mut ch, "r1", "/api/push");
        assert_eq!(s, 200);
        assert_eq!((b["key"].clone(), b["apns"].as_bool(), b["apns_exp"].clone()), (Value::Null, Some(false), Value::Null));
        assert_eq!(b["host"].as_str(), Some(b64(&host.public()).as_str()), "App 去转发服务注册时报的电脑公钥");
        let exp = crate::devices::now() + 30 * 24 * 3600;
        let reg = |relay: &str, exp: u64| json!({ "relay": relay, "ticket": "T".repeat(300), "key": b64(&[9u8; 32]), "exp": exp });
        // 不合规的都拒:转发服务地址是内网 / http、票已过期、过期时间离谱、缺字段
        for (i, bad) in [reg("https://10.0.0.2", exp), reg("http://push.example.com", exp), reg("https://push.example.com", 5), reg("https://push.example.com", exp + 365 * 24 * 3600), json!({ "ticket": "x" })].into_iter().enumerate() {
            let (s, b) = e2e_post(&mut ws, &mut ch, &format!("b{i}"), "/api/push", json!({ "apns": bad }));
            assert_eq!((s, b["error"].as_str()), (400, Some("bad_apns")));
        }
        assert!(!devices.has_apns(dev));
        // 网页订阅那条路:没有 VAPID 公钥时照旧说不支持
        assert_eq!(e2e_post(&mut ws, &mut ch, "w1", "/api/push", json!({ "sub": null })).0, 501);
        // 存上
        let (s, b) = e2e_post(&mut ws, &mut ch, "r2", "/api/push", json!({ "apns": reg("https://push.example.com/", exp) }));
        assert_eq!((s, b["ok"].as_bool(), b["apns"].as_bool(), b["apns_exp"].as_u64()), (200, Some(true), Some(true), Some(exp)));
        let d = devices.list().into_iter().find(|d| d.id == dev).unwrap();
        let a = d.apns.as_ref().unwrap();
        assert_eq!((a.relay.as_str(), a.exp), ("https://push.example.com", exp));
        assert!(d.push.is_none() && d.push_on());
        assert_eq!(e2e_get(&mut ws, &mut ch, "r3", "/api/push").1["apns"], true);
        // 关掉
        assert_eq!(e2e_post(&mut ws, &mut ch, "r4", "/api/push", json!({ "apns": null })).1["apns"], false);
        assert!(!devices.has_apns(dev));
        // 再开,然后在电脑上移除设备:票跟着没了
        e2e_post(&mut ws, &mut ch, "r5", "/api/push", json!({ "apns": reg("https://push.example.com", exp) }));
        assert!(devices.has_apns(dev));
        devices.remove(dev);
        assert!(!devices.has_apns(dev));
    }

    #[test]
    fn 推送_没有电脑身份时app推送说不支持() {
        let devices = Arc::new(Devices::in_memory());
        let mut cfg = Config::new("127.0.0.1:0".parse().unwrap(), TOKEN.into());
        cfg.devices = Some(devices.clone());
        cfg.require_device = true;
        cfg.require_e2e = true;
        cfg.push_key = Some("BPUBKEY".into());
        let srv = Server::start(cfg, Arc::new(FakeHost(Log::default(), Default::default(), Default::default()))).unwrap();
        let dev = "llllllllllllllllllllllll";
        devices.allow(dev, "iPhone", "relay");
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": dev, "name": "iPhone" }));
        e2e_recv(&mut ws, &mut ch);
        let (s, b) = e2e_get(&mut ws, &mut ch, "r1", "/api/push");
        assert_eq!((s, b["host"].clone(), b["key"].as_str()), (200, Value::Null, Some("BPUBKEY")));
        let (s, b) = e2e_post(&mut ws, &mut ch, "r2", "/api/push", json!({ "apns": null }));
        assert_eq!((s, b["error"].as_str()), (501, Some("apns_unavailable")));
    }

    /// 新手机的握手:msg1 里放对 ns 的承诺,返回 (ws, 通道, ns)。
    fn e2e_connect_signed(addr: SocketAddr, code: &str) -> (WebSocket<TcpStream>, crate::e2e::Channel, [u8; 32]) {
        use rand_core::RngCore;
        let mut ns = [0u8; 32];
        rand_core::OsRng.fill_bytes(&mut ns);
        let mut ws = ws_connect(addr, "/__e2e__").unwrap();
        let start = crate::e2e::client_start_committed(&ns);
        ws.send(Message::binary(start.msg1.clone())).unwrap();
        let read_bin = |ws: &mut WebSocket<TcpStream>| loop {
            if let Message::Binary(b) = ws.read().unwrap() {
                break b.to_vec();
            }
        };
        let msg2 = read_bin(&mut ws);
        let (msg3, wait) = start.on_msg2(code, &msg2).unwrap();
        ws.send(Message::binary(msg3)).unwrap();
        let msg4 = read_bin(&mut ws);
        (ws, wait.on_msg4(&msg4).unwrap(), ns)
    }

    fn signed_hello(ch: &crate::e2e::Channel, ns: &[u8; 32], sk: &ed25519_dalek::SigningKey, device: &str) -> Value {
        let (key, sig) = crate::ident::sign_hello(sk, ch.binding(), device);
        json!({ "t": "hello", "device": device, "name": "iPhone", "proto": crate::e2e::PROTO, "min": 1, "key": key, "sig": sig, "ns": hex::encode(ns) })
    }

    fn closed(ws: &mut WebSocket<TcpStream>) -> bool {
        loop {
            match ws.read() {
                Ok(Message::Close(_)) | Err(_) => break true,
                Ok(Message::Binary(_)) => break false,
                Ok(_) => {}
            }
        }
    }

    #[test]
    fn 加密通道_签名设备_校验码每次不同_允许后只认这把钥匙() {
        let (srv, devices) = start_locked();
        let sk = ed25519_dalek::SigningKey::from_bytes(&[42u8; 32]);
        let kid = crate::ident::key_id(sk.verifying_key().as_bytes());
        let mut checks = Vec::new();
        for _ in 0..2 {
            let (mut ws, mut ch, ns) = e2e_connect_signed(srv.addr(), TOKEN);
            let h = signed_hello(&ch, &ns, &sk, &kid);
        e2e_send(&mut ws, &mut ch, h);
            let st = e2e_recv(&mut ws, &mut ch);
            // 电脑给的和手机自己由这次握手算的一致
            let mine = ch.binding().pair_check(&ns).unwrap();
            assert_eq!((st["state"].as_str(), st["check"].as_str()), (Some("pending"), Some(mine.as_str())));
            // 电脑上的提示跟着换成这次的
            assert_eq!(devices.pending_one(&kid).unwrap().check, mine);
            checks.push(mine);
        }
        // 两次连接校验码不同(撞上的概率 1/10000)
        assert_ne!(checks[0], checks[1]);
        devices.allow(&kid, "iPhone", "relay");
        let (mut ws, mut ch, ns) = e2e_connect_signed(srv.addr(), TOKEN);
        let h = signed_hello(&ch, &ns, &sk, &kid);
        e2e_send(&mut ws, &mut ch, h);
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "allowed");
        assert_eq!(e2e_get(&mut ws, &mut ch, "r1", "/api/hello").0, 200);
        // 不带签名、只报这个 id:不认
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": kid, "name": "x" }));
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "denied");
        assert!(closed(&mut ws));
        // 拿另一次握手的签名来:验不过,断开
        let (_, ch_other, _) = e2e_connect_signed(srv.addr(), TOKEN);
        let (mut ws, mut ch, ns) = e2e_connect_signed(srv.addr(), TOKEN);
        let mut h = signed_hello(&ch, &ns, &sk, &kid);
        h["sig"] = signed_hello(&ch_other, &ns, &sk, &kid)["sig"].clone();
        e2e_send(&mut ws, &mut ch, h);
        let m = e2e_recv(&mut ws, &mut ch);
        assert_eq!((m["t"].as_str(), m["error"].as_str()), (Some("error"), Some("bad_signature")));
        assert!(closed(&mut ws));
        // ns 和 msg1 里的承诺对不上(想挑校验码):同样拒
        let (mut ws, mut ch, ns) = e2e_connect_signed(srv.addr(), TOKEN);
        let mut h = signed_hello(&ch, &ns, &sk, &kid);
        h["ns"] = json!(hex::encode([1u8; 32]));
        e2e_send(&mut ws, &mut ch, h);
        assert_eq!(e2e_recv(&mut ws, &mut ch)["error"], "bad_signature");
    }

    #[test]
    fn 加密通道_旧手机过渡期过了_没签名的回手机太旧_签名的照常() {
        let (srv, devices) = start_locked();
        let old = "fedcba9876543210fedcba9876543210";
        devices.allow(old, "iPhone", "relay");
        // 过渡期 30 天前就开始了:已到期
        devices.start_grace_at(devices::now() - devices::LEGACY_GRACE - 60);
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": old, "name": "iPhone", "proto": 2 }));
        let m = e2e_recv(&mut ws, &mut ch);
        // 老页面认得 phone_too_old(提示重新扫码打开最新的页面)
        assert_eq!((m["t"].as_str(), m["error"].as_str(), m["reason"].as_str()), (Some("error"), Some("phone_too_old"), Some("unsigned")));
        assert!(closed(&mut ws));
        // 没配过的旧页面也一样,不弹配对提示
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": "zzzzzzzzzzzzzzzzzzzzzzzz", "name": "iPhone" }));
        assert_eq!(e2e_recv(&mut ws, &mut ch)["error"], "phone_too_old");
        assert!(devices.pending().is_empty());
        // 签名的新手机照常走配对
        let sk = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]);
        let kid = crate::ident::key_id(sk.verifying_key().as_bytes());
        let (mut ws, mut ch, ns) = e2e_connect_signed(srv.addr(), TOKEN);
        let h = signed_hello(&ch, &ns, &sk, &kid);
        e2e_send(&mut ws, &mut ch, h);
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "pending");
        devices.allow(&kid, "iPhone", "relay");
        let (mut ws, mut ch, ns) = e2e_connect_signed(srv.addr(), TOKEN);
        let h = signed_hello(&ch, &ns, &sk, &kid);
        e2e_send(&mut ws, &mut ch, h);
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "allowed");
        assert_eq!(e2e_get(&mut ws, &mut ch, "r1", "/api/hello").0, 200);
    }

    #[test]
    fn 加密通道_旧手机照常_第一次带签名时迁移_只绑一次() {
        let (srv, devices) = start_locked();
        let old = "0123456789abcdef0123456789abcdef";
        devices.allow(old, "iPhone", "relay");
        // 旧手机(没签名):照常放行,设置里是「旧版」
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": old, "name": "iPhone", "proto": 2 }));
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "allowed");
        assert!(devices.list()[0].legacy());
        // 升级后的手机:device 还报老 id,带上签名 → 不用重新配对,老记录绑到这把钥匙
        let sk = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let (mut ws, mut ch, ns) = e2e_connect_signed(srv.addr(), TOKEN);
        let h = signed_hello(&ch, &ns, &sk, old);
        e2e_send(&mut ws, &mut ch, h);
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "allowed");
        assert_eq!(e2e_get(&mut ws, &mut ch, "r1", "/api/hello").0, 200);
        let l = devices.list();
        assert_eq!((l.len(), l[0].id.as_str(), l[0].key), (1, old, Some(*sk.verifying_key().as_bytes())));
        // 之后:没签名的老 id 不认;另一把钥匙拿老 id 来 → 当新设备待确认
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": old, "name": "iPhone" }));
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "denied");
        let other = ed25519_dalek::SigningKey::from_bytes(&[8u8; 32]);
        let (mut ws, mut ch, ns) = e2e_connect_signed(srv.addr(), TOKEN);
        let h = signed_hello(&ch, &ns, &other, old);
        e2e_send(&mut ws, &mut ch, h);
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "pending");
        assert_eq!(e2e_get(&mut ws, &mut ch, "r2", "/api/hello").0, 403);
    }

    #[test]
    fn 加密通道_待确认带校验码_允许后能调接口() {
        let (srv, devices) = start_locked();
        let dev = "eeeeeeeeeeeeeeeeeeeeeeee";
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": dev, "name": "iPhone" }));
        let st = e2e_recv(&mut ws, &mut ch);
        assert_eq!((st["state"].as_str(), st["check"].as_str()), (Some("pending"), Some(devices::check_code(dev).as_str())));
        let (s, b) = e2e_get(&mut ws, &mut ch, "r1", "/api/hello");
        assert_eq!((s, b["error"].as_str(), b["check"].as_str()), (403, Some("device_pending"), Some(devices::check_code(dev).as_str())));
        devices.allow(dev, "iPhone", "lan");
        // 等确认时电脑每 0.5 秒问一次,允许后推 allowed
        loop {
            let m = e2e_recv(&mut ws, &mut ch);
            if m["t"] == "state" {
                assert_eq!(m["state"], "allowed");
                break;
            }
        }
        let (s, b) = e2e_get(&mut ws, &mut ch, "r2", "/api/hello");
        assert_eq!((s, b["name"].as_str()), (200, Some("mac")));
    }

    #[test]
    fn 加密通道_新提示太多时回limited() {
        let (srv, devices) = start_locked();
        for c in ["f", "g", "h"] {
            let id = c.repeat(20);
            assert_eq!(devices.check(&id, "x", "relay", None), Verdict::NewPending);
            devices.deny(&id);
        }
        let (mut ws, mut ch) = e2e_connect(srv.addr(), TOKEN);
        e2e_send(&mut ws, &mut ch, json!({ "t": "hello", "device": "kkkkkkkkkkkkkkkkkkkk", "name": "x" }));
        assert_eq!(e2e_recv(&mut ws, &mut ch)["state"], "limited");
        let (s, b) = e2e_get(&mut ws, &mut ch, "r1", "/api/agents");
        assert_eq!((s, b["error"].as_str()), (403, Some("device_limited")));
    }
}
