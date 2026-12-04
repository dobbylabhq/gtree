//! 中继隧道客户端:桌面主动用 WSS 连到中继(Cloudflare Workers),把中继转来的手机请求原样转给本机的
//! gtree-remote(127.0.0.1)。协议沿用 alma-relay 的协议 1(JSON 文本帧,body 用 base64),见 relay/PROTOCOL.md。
//!
//! 同步线程,不引入 tokio:一个主线程管 WSS(读超时轮询 + 排空外发队列),每个 `hreq` / `wopen` 各起一个工人线程
//! 去连本机服务,结果经 mpsc 回主线程写出。断线指数退避重连;收到 close 4000(同一个 hash 被别人注册)等不再重连。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// 路由令牌:连接码单向推导,中继只见它的 sha256,连接码本身不出现在任何 URL 路径里。
/// `base64url(sha256("gtree-route:" + 连接码))` 取前 32 个字符。
pub fn route_token(code: &str) -> String {
    let d = Sha256::digest(format!("gtree-route:{code}").as_bytes());
    URL_SAFE_NO_PAD.encode(d)[..32].to_string()
}

/// 注册用的 hash:`sha256_hex(路由令牌)`。
pub fn token_hash(route: &str) -> String {
    hex::encode(Sha256::digest(route.as_bytes()))
}

/// 用户填的中继地址 → 规范的 http(s) 基地址(去掉结尾斜杠;没写协议当 https)。空 / 不像地址返回 None。
pub fn base_url(input: &str) -> Option<String> {
    let t = input.trim().trim_end_matches('/');
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    let (scheme, rest) = match t.split_once("://") {
        Some(("wss", r)) | Some(("https", r)) => ("https", r),
        Some(("ws", r)) | Some(("http", r)) => ("http", r),
        Some(_) => return None,
        None => ("https", t),
    };
    // 只要主机(+端口),路径丢掉
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// 桌面连中继的地址:`wss://<中继>/agent?th=<hash>`。
pub fn agent_url(base: &str, hash: &str) -> String {
    let ws = base.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    format!("{ws}/agent?th={hash}")
}

/// 手机扫码用的地址:`https://<中继>/c/<路由令牌>/#k=<连接码>`。
pub fn phone_url(base: &str, route: &str, code: &str) -> String {
    format!("{base}/c/{route}/#k={code}")
}

/// 中继自己托管手机网页时(`/healthz` 的 `pages` ≥ 1,见 [`relay_pages`])的扫码地址:`https://<中继>/?r=<路由令牌>#k=<连接码>`。
/// 页面是中继根路径上的一份固定构建(安全审查 H1:多人共用的中继上,各台电脑经隧道在同一个源下各自下发页面,
/// 谁都能发个恶意页面读走别人手机存的连接码 / 设备 id)。接口仍是 `<中继>/c/<路由令牌>`(隧道只转 `/__e2e__` 和 `/healthz`)。
/// 旧格式 [`phone_url`] 在新中继上被 302 到这里,所以两种二维码在新中继上都能用。
pub fn hosted_page_url(base: &str, route: &str, code: &str) -> String {
    format!("{}/?r={route}#k={code}", base.trim_end_matches('/'))
}

/// 手机网页的静态站(`scripts/build-mobile-web.sh` 构建,部署步骤见 docs/mobile.md「m.dobbylab.com 部署」)。
pub const STATIC_SITE: &str = "https://m.dobbylab.com";

/// 网页由静态站提供、接口走中继时的二维码地址:`<站>/#r=<中继>&t=<路由令牌>&k=<连接码>`(手机端 `remote/boot.ts` 认这个格式)。
/// `#` 后面不发给任何服务器,连接码只在手机本地。**还没接进二维码**:静态站部署(要用户点头)之后,
/// `gtree-ui/src/remote.rs` 里中继那一项把 [`phone_url`] 换成它。
pub fn static_site_url(site: &str, relay_base: &str, route: &str, code: &str) -> String {
    let relay = relay_base.trim_end_matches('/');
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    format!("{}/#r={}&t={}&k={}", site.trim_end_matches('/'), enc(relay), enc(route), enc(code))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    /// 已注册,手机可以经中继进来
    Connected,
    /// 同一个 hash 被别的桌面注册了(close 4000):不再重连
    Replaced,
    /// 中继拒绝(hash 不合法 / 注册密钥不对):不再重连
    Rejected(String),
    /// 连不上 / 断了,正在退避重连
    Retrying(String),
}

pub struct TunnelConfig {
    /// 中继的 http(s) 基地址(见 [`base_url`])
    pub base: String,
    /// 注册密钥(中继要的话)
    pub key: Option<String>,
    pub name: String,
    pub token_hash: String,
    /// 本机 gtree-remote 的监听地址(127.0.0.1)
    pub local: SocketAddr,
}

pub struct Tunnel {
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<Status>>,
    /// 中继 `/healthz` 的 `pages`(每次连之前读一次):-1 = 还不知道
    pages: Arc<AtomicI64>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Tunnel {
    pub fn start(cfg: TunnelConfig) -> Tunnel {
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(Status::Connecting));
        let pages = Arc::new(AtomicI64::new(-1));
        let (s2, st2, p2) = (stop.clone(), status.clone(), pages.clone());
        let thread = std::thread::Builder::new().name("gtree-relay".into()).spawn(move || supervise(cfg, s2, st2, p2)).ok();
        Tunnel { stop, status, pages, thread }
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or(Status::Connecting)
    }

    /// 中继托管手机网页的能力版本(`/healthz` 的 `pages`;0 = 不托管,是还没更新的旧中继)。还没读到是 None。
    pub fn pages(&self) -> Option<u32> {
        u32::try_from(self.pages.load(Ordering::SeqCst)).ok()
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        // 在界面线程上跑:线程可能正卡在连中继(DNS / TLS 握手,几秒),不在这里干等 —— 最多 300ms,
        // 没退的分离掉,它看到 stop 自己会收尾
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.thread.take() {
            let deadline = Instant::now() + Duration::from_millis(300);
            while !h.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if h.is_finished() {
                let _ = h.join();
            }
        }
    }
}

fn set_status(st: &Mutex<Status>, s: Status) {
    if let Ok(mut g) = st.lock() {
        *g = s;
    }
}

/// 睡 `d`,每 100ms 看一眼要不要停。返回 true = 该停了。
fn sleep_or_stop(d: Duration, stop: &AtomicBool) -> bool {
    let end = Instant::now() + d;
    while Instant::now() < end {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    stop.load(Ordering::SeqCst)
}

enum Ended {
    /// 断了,可以重连;参数 = 这次连上过多久(连上过才有)
    Retry(String, Option<Duration>),
    Fatal(Status),
}

fn supervise(cfg: TunnelConfig, stop: Arc<AtomicBool>, status: Arc<Mutex<Status>>, pages: Arc<AtomicI64>) {
    let mut backoff = 1u64;
    while !stop.load(Ordering::SeqCst) {
        set_status(&status, Status::Connecting);
        // 每次(重)连前看一眼中继托不托管页面:中继中途更新过也跟得上。读不到就沿用上次的
        if let Some(p) = relay_pages(&cfg.base) {
            pages.store(i64::from(p), Ordering::SeqCst);
        }
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let hosted = pages.load(Ordering::SeqCst) >= 1;
        match run_once(&cfg, &stop, &status, hosted) {
            Ended::Fatal(s) => {
                set_status(&status, s);
                return;
            }
            Ended::Retry(why, up) => {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                // 连上超过半分钟再断,算「刚才是好的」:从头退避
                if up.is_some_and(|d| d > Duration::from_secs(30)) {
                    backoff = 1;
                }
                set_status(&status, Status::Retrying(why));
                // 抖动:同时掉线的一批桌面不要同一秒涌回去
                let jitter = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_millis()).unwrap_or(0) % 700) as u64;
                if sleep_or_stop(Duration::from_millis(backoff * 1000 + jitter), &stop) {
                    return;
                }
                backoff = (backoff * 2).min(60);
            }
        }
    }
}

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

fn set_timeouts(ws: &mut Ws, read: Duration) {
    let tcp = match ws.get_mut() {
        MaybeTlsStream::Plain(s) => Some(s),
        MaybeTlsStream::NativeTls(s) => Some(s.get_mut()),
        _ => None,
    };
    if let Some(s) = tcp {
        let _ = s.set_read_timeout(Some(read));
        let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
        let _ = s.set_nodelay(true);
    }
}

fn is_timeout(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
}

/// 一个正在转发的请求 / 套接字,主线程按 id 记着,好响应 hcancel / wmsg / wclose。
#[derive(Default)]
struct Live {
    reqs: HashMap<String, Arc<AtomicBool>>,
    wss: HashMap<String, Sender<WsIn>>,
}

enum WsIn {
    Text(String),
    Bin(Vec<u8>),
    Close,
}

const MAX_WORKERS: usize = 128;

/// `hosted`:中继自己托管手机网页 —— 它只会转 `/c/<令牌>/healthz` 和 `/c/<令牌>/__e2e__`,别的请求不该来(来了 = 中继不对劲),一律不转给本机服务。
fn run_once(cfg: &TunnelConfig, stop: &Arc<AtomicBool>, status: &Arc<Mutex<Status>>, hosted: bool) -> Ended {
    let url = agent_url(&cfg.base, &cfg.token_hash);
    let (mut ws, _) = match tungstenite::connect(url.as_str()) {
        Ok(x) => x,
        Err(e) => return Ended::Retry(e.to_string(), None),
    };
    // 连的这几秒里服务已停(Drop 不等它了):别再注册,免得把接替它的新隧道顶掉
    if stop.load(Ordering::SeqCst) {
        return Ended::Retry("stopped".into(), None);
    }
    set_timeouts(&mut ws, Duration::from_millis(15));
    let mut reg = json!({ "t": "register", "tokenHash": cfg.token_hash, "name": cfg.name, "ver": env!("CARGO_PKG_VERSION") });
    if let Some(k) = &cfg.key {
        reg["key"] = json!(k);
    }
    if ws.send(Message::text(reg.to_string())).is_err() {
        return Ended::Retry("register failed".into(), None);
    }

    let (out_tx, out_rx): (Sender<String>, Receiver<String>) = channel();
    let live = Arc::new(Mutex::new(Live::default()));
    let workers = Arc::new(AtomicUsize::new(0));
    let (started, mut registered_at) = (Instant::now(), None::<Instant>);
    let (mut last_rx, mut last_ping) = (Instant::now(), Instant::now());

    let ended = loop {
        if stop.load(Ordering::SeqCst) {
            break Ended::Retry("stopped".into(), registered_at.map(|t| t.elapsed()));
        }
        let up = registered_at.map(|t| t.elapsed());
        match ws.read() {
            Ok(Message::Text(t)) => {
                last_rx = Instant::now();
                let Ok(f) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                match f["t"].as_str().unwrap_or("") {
                    "registered" => {
                        registered_at = Some(Instant::now());
                        set_status(status, Status::Connected);
                    }
                    "error" => {
                        let msg = f["message"].as_str().unwrap_or("error").to_string();
                        break Ended::Fatal(Status::Rejected(msg));
                    }
                    "hreq" => on_hreq(&f, cfg, &live, &out_tx, &workers, hosted),
                    "hcancel" => {
                        if let Some(c) = f["id"].as_str().and_then(|id| live.lock().unwrap().reqs.get(id).cloned()) {
                            c.store(true, Ordering::SeqCst);
                        }
                    }
                    "wopen" => on_wopen(&f, cfg, &live, &out_tx, &workers, stop, hosted),
                    "wmsg" => {
                        let tx = f["id"].as_str().and_then(|id| live.lock().unwrap().wss.get(id).cloned());
                        if let Some(tx) = tx {
                            if let Some(s) = f["s"].as_str() {
                                let _ = tx.send(WsIn::Text(s.to_string()));
                            } else if let Some(b) = f["b"].as_str().and_then(|b| STANDARD.decode(b).ok()) {
                                let _ = tx.send(WsIn::Bin(b));
                            }
                        }
                    }
                    "wclose" => {
                        let tx = f["id"].as_str().and_then(|id| live.lock().unwrap().wss.remove(id));
                        if let Some(tx) = tx {
                            let _ = tx.send(WsIn::Close);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Message::Close(frame)) => {
                let code = frame.as_ref().map(|f| u16::from(f.code)).unwrap_or(1005);
                break match code {
                    4000 => Ended::Fatal(Status::Replaced),
                    4002 | 4003 | 4401 => Ended::Fatal(Status::Rejected(format!("close {code}"))),
                    _ => Ended::Retry(format!("closed {code}"), up),
                };
            }
            Ok(Message::Ping(_)) => {
                last_rx = Instant::now();
                let _ = ws.flush();
            }
            Ok(_) => last_rx = Instant::now(),
            Err(e) if is_timeout(&e) => {}
            Err(e) => break Ended::Retry(e.to_string(), up),
        }
        // 外发:工人线程交过来的帧
        let mut sent = false;
        while let Ok(frame) = out_rx.try_recv() {
            if ws.send(Message::text(frame)).is_err() {
                break;
            }
            sent = true;
        }
        let _ = sent;
        if registered_at.is_none() && started.elapsed() > Duration::from_secs(20) {
            break Ended::Retry("register timeout".into(), None);
        }
        if last_ping.elapsed() > Duration::from_secs(25) {
            last_ping = Instant::now();
            if ws.send(Message::Ping(Vec::new().into())).is_err() {
                break Ended::Retry("ping failed".into(), registered_at.map(|t| t.elapsed()));
            }
        }
        if last_rx.elapsed() > Duration::from_secs(90) {
            break Ended::Retry("relay silent".into(), registered_at.map(|t| t.elapsed()));
        }
    };
    // 收尾:取消所有在飞的请求、关掉所有桥接的套接字
    {
        let mut l = live.lock().unwrap();
        for c in l.reqs.values() {
            c.store(true, Ordering::SeqCst);
        }
        for tx in l.wss.values() {
            let _ = tx.send(WsIn::Close);
        }
        l.reqs.clear();
        l.wss.clear();
    }
    let _ = ws.close(None);
    ended
}

struct WorkerGuard(Arc<AtomicUsize>);
impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn spawn_worker(workers: &Arc<AtomicUsize>, f: impl FnOnce() + Send + 'static) -> bool {
    if workers.fetch_add(1, Ordering::SeqCst) >= MAX_WORKERS {
        workers.fetch_sub(1, Ordering::SeqCst);
        return false;
    }
    let g = WorkerGuard(workers.clone());
    let ok = std::thread::Builder::new()
        .name("gtree-relay-w".into())
        .spawn(move || {
            let _g = g;
            f()
        })
        .is_ok();
    if !ok {
        // 线程没起来:guard 已随闭包丢弃(计数已减)
    }
    ok
}

/// 请求路径最长多少字节(本机服务的接口路径都很短;再长多半是在试探)。
const MAX_PATH: usize = 8 * 1024;

/// 中继转来的 method 合不合规:1–16 个大写字母(GET / POST / HEAD …)。
fn valid_method(m: &str) -> bool {
    (1..=16).contains(&m.len()) && m.bytes().all(|c| c.is_ascii_uppercase())
}

/// 中继转来的 path 合不合规:`/` 开头、不超过 [`MAX_PATH`]、只有可见 ASCII(没有空白、控制字符;非 ASCII 应已百分号编码)。
/// 它要原样拼进发给本机服务的请求行,一个空格或 `\r\n` 就能改写请求行 / 塞进别的请求头。
fn valid_path(p: &str) -> bool {
    p.starts_with('/') && p.len() <= MAX_PATH && p.bytes().all(|c| c.is_ascii_graphic())
}

/// 请求头的值:不许有控制字符(制表符除外),免得拼出第二行。
fn valid_header_value(v: &str) -> bool {
    v.chars().all(|c| c == '\t' || !c.is_control())
}

/// 隧道转来的路径去掉 `/c/<令牌>` 前缀和查询串:`/c/abc/healthz?x=1` → `/healthz`。
fn tunneled_rest(path: &str) -> &str {
    let p = path.split(['?', '#']).next().unwrap_or("");
    match p.strip_prefix("/c/") {
        Some(rest) => rest.find('/').map_or("/", |i| &rest[i..]),
        None => p,
    }
}

/// 中继托管页面时隧道里只该有这两样:HTTP 的 `/healthz`(手机连不上时探电脑在不在线)、WS 的 `/__e2e__`(加密通道)。
fn hosted_allows(path: &str, ws: bool) -> bool {
    tunneled_rest(path) == if ws { "/__e2e__" } else { "/healthz" }
}

fn on_hreq(f: &Value, cfg: &TunnelConfig, live: &Arc<Mutex<Live>>, out: &Sender<String>, workers: &Arc<AtomicUsize>, hosted: bool) {
    let Some(id) = f["id"].as_str().map(str::to_string) else { return };
    let method = f["method"].as_str().unwrap_or("GET").to_string();
    let path = f["path"].as_str().unwrap_or("/").to_string();
    // 中继是外人:请求行不合规直接拒,不转给本机服务
    if !valid_method(&method) || !valid_path(&path) {
        let _ = out.send(json!({ "t": "herr", "id": id, "message": "bad request line" }).to_string());
        return;
    }
    // 中继托管页面:页面、明文接口都不从这里出去(H1)
    if hosted && !(matches!(method.as_str(), "GET" | "HEAD") && hosted_allows(&path, false)) {
        let _ = out.send(json!({ "t": "hres", "id": id, "status": 404, "headers": { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" } }).to_string());
        let _ = out.send(json!({ "t": "hend", "id": id }).to_string());
        return;
    }
    let headers: Vec<(String, String)> =
        f["headers"].as_object().map(|o| o.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect()).unwrap_or_default();
    let body = f["b"].as_str().and_then(|b| STANDARD.decode(b).ok()).unwrap_or_default();
    let cancel = Arc::new(AtomicBool::new(false));
    live.lock().unwrap().reqs.insert(id.clone(), cancel.clone());
    let (local, out2, live2, id2) = (cfg.local, out.clone(), live.clone(), id.clone());
    let started = spawn_worker(workers, move || {
        if let Err(msg) = http_worker(&id2, &method, &path, &headers, &body, local, &cancel, &out2) {
            if !cancel.load(Ordering::SeqCst) {
                let _ = out2.send(json!({ "t": "herr", "id": id2, "message": msg }).to_string());
            }
        }
        live2.lock().unwrap().reqs.remove(&id2);
    });
    if !started {
        live.lock().unwrap().reqs.remove(&id);
        let _ = out.send(json!({ "t": "herr", "id": id, "message": "busy" }).to_string());
    }
}

/// 逐字转发一个 HTTP 请求给本机服务。本机服务每个响应都带 Content-Length 并关连接,读到 EOF 就是结束。
#[allow(clippy::too_many_arguments)]
fn http_worker(
    id: &str,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: &[u8],
    local: SocketAddr,
    cancel: &AtomicBool,
    out: &Sender<String>,
) -> Result<(), String> {
    let mut s = TcpStream::connect_timeout(&local, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_millis(500))).ok();
    s.set_write_timeout(Some(Duration::from_secs(10))).ok();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {local}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        let k = k.to_ascii_lowercase();
        if matches!(k.as_str(), "host" | "connection" | "content-length" | "transfer-encoding" | "upgrade" | "expect")
            || !valid_header_value(v)
            || k.contains(|c: char| c.is_whitespace() || c == ':')
        {
            continue;
        }
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    s.write_all(body).map_err(|e| e.to_string())?;

    // 响应头
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    let (head_len, status, hdrs) = loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut raw = [httparse::EMPTY_HEADER; 64];
        let mut resp = httparse::Response::new(&mut raw);
        match resp.parse(&buf) {
            Ok(httparse::Status::Complete(n)) => {
                let h: serde_json::Map<String, Value> = resp
                    .headers
                    .iter()
                    .map(|h| (h.name.to_ascii_lowercase(), String::from_utf8_lossy(h.value).to_string()))
                    // 这些由中继 / 传输层自己管
                    .filter(|(k, _)| !matches!(k.as_str(), "connection" | "transfer-encoding" | "content-length" | "keep-alive"))
                    .map(|(k, v)| (k, Value::String(v)))
                    .collect();
                break (n, resp.code.unwrap_or(502), h);
            }
            Ok(httparse::Status::Partial) if buf.len() < 64 * 1024 => {}
            _ => return Err("bad response from local server".into()),
        }
        match s.read(&mut chunk) {
            Ok(0) => return Err("local server closed".into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.to_string()),
        }
    };
    out.send(json!({ "t": "hres", "id": id, "status": status, "headers": hdrs }).to_string()).map_err(|e| e.to_string())?;
    let send_chunk = |data: &[u8]| out.send(json!({ "t": "hchunk", "id": id, "b": STANDARD.encode(data) }).to_string()).map_err(|e| e.to_string());
    if buf.len() > head_len && method != "HEAD" {
        send_chunk(&buf[head_len..])?;
    }
    if method != "HEAD" {
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Ok(());
            }
            match s.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => send_chunk(&chunk[..n])?,
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
    }
    out.send(json!({ "t": "hend", "id": id }).to_string()).map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
fn on_wopen(f: &Value, cfg: &TunnelConfig, live: &Arc<Mutex<Live>>, out: &Sender<String>, workers: &Arc<AtomicUsize>, stop: &Arc<AtomicBool>, hosted: bool) {
    let Some(id) = f["id"].as_str().map(str::to_string) else { return };
    let path = f["path"].as_str().unwrap_or("/").to_string();
    if !valid_path(&path) {
        let _ = out.send(json!({ "t": "werr", "id": id, "message": "bad request line" }).to_string());
        return;
    }
    if hosted && !hosted_allows(&path, true) {
        let _ = out.send(json!({ "t": "werr", "id": id, "message": "not served" }).to_string());
        return;
    }
    let (tx, rx) = channel::<WsIn>();
    live.lock().unwrap().wss.insert(id.clone(), tx);
    let (local, out2, live2, id2, stop2) = (cfg.local, out.clone(), live.clone(), id.clone(), stop.clone());
    let started = spawn_worker(workers, move || {
        ws_worker(&id2, &path, local, rx, &out2, &stop2);
        live2.lock().unwrap().wss.remove(&id2);
    });
    if !started {
        live.lock().unwrap().wss.remove(&id);
        let _ = out.send(json!({ "t": "werr", "id": id, "message": "busy" }).to_string());
    }
}

/// 对本机服务开一个 WS,和手机那头双向转发。
fn ws_worker(id: &str, path: &str, local: SocketAddr, rx: Receiver<WsIn>, out: &Sender<String>, stop: &AtomicBool) {
    let fail = |m: &str| {
        let _ = out.send(json!({ "t": "werr", "id": id, "message": m }).to_string());
    };
    let Ok(stream) = TcpStream::connect_timeout(&local, Duration::from_secs(3)) else { return fail("connect failed") };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_nodelay(true);
    let url = format!("ws://{local}{path}");
    let Ok((mut ws, _)) = tungstenite::client(url.as_str(), stream) else { return fail("handshake failed") };
    let _ = ws.get_mut().set_read_timeout(Some(Duration::from_millis(15)));
    let _ = out.send(json!({ "t": "wopened", "id": id }).to_string());
    let closed = |code: u16| {
        let _ = out.send(json!({ "t": "wclose", "id": id, "code": code }).to_string());
    };
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                let _ = out.send(json!({ "t": "wmsg", "id": id, "s": t.as_str() }).to_string());
            }
            Ok(Message::Binary(b)) => {
                let _ = out.send(json!({ "t": "wmsg", "id": id, "b": STANDARD.encode(&b[..]) }).to_string());
            }
            Ok(Message::Close(_)) => return closed(1000),
            Ok(_) => {}
            Err(e) if is_timeout(&e) => {}
            Err(_) => return closed(1011),
        }
        while let Ok(m) = rx.try_recv() {
            let r = match m {
                WsIn::Text(s) => ws.send(Message::text(s)),
                WsIn::Bin(b) => ws.send(Message::binary(b)),
                WsIn::Close => {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    return;
                }
            };
            if r.is_err() {
                return closed(1011);
            }
        }
    }
    let _ = ws.close(None);
}

/// 填好中继地址 + 密钥后的自检结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// 能注册:中继可用,密钥也对
    Ok,
    /// 中继认出了但拒绝:密钥不对(或要密钥没填)
    BadKey,
    /// 地址打不开(连不上 / 证书不对 / 超时)
    Unreachable,
    /// 打得开,但不是兼容的中继(/healthz 不对)
    NotRelay,
}

/// 极简的 GET(HTTP/1.0,读到 EOF),返回 (状态码, 响应正文)。只给 /healthz 用。
fn http_get(base: &str, path: &str, timeout: Duration) -> std::io::Result<(u16, String)> {
    use std::io::{Error, ErrorKind};
    let (tls, rest) = match base.split_once("://") {
        Some(("https", r)) => (true, r),
        Some(("http", r)) => (false, r),
        _ => return Err(Error::new(ErrorKind::InvalidInput, "scheme")),
    };
    let host = rest.split('/').next().unwrap_or("");
    let (hostname, port) = match host.rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (h, p.parse::<u16>().unwrap()),
        _ => (host, if tls { 443 } else { 80 }),
    };
    let addr = std::net::ToSocketAddrs::to_socket_addrs(&(hostname, port))?.next().ok_or_else(|| Error::new(ErrorKind::NotFound, "dns"))?;
    let tcp = TcpStream::connect_timeout(&addr, timeout)?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    let req = format!("GET {path} HTTP/1.0\r\nHost: {host}\r\nAccept: application/json\r\nConnection: close\r\n\r\n");
    let mut raw = Vec::new();
    if tls {
        let conn = native_tls::TlsConnector::new().map_err(|e| Error::other(e.to_string()))?;
        let mut s = conn.connect(hostname, tcp).map_err(|e| Error::other(e.to_string()))?;
        s.write_all(req.as_bytes())?;
        let _ = s.take(256 * 1024).read_to_end(&mut raw);
    } else {
        let mut s = tcp;
        s.write_all(req.as_bytes())?;
        let _ = s.take(256 * 1024).read_to_end(&mut raw);
    }
    let mut hdrs = [httparse::EMPTY_HEADER; 32];
    let mut resp = httparse::Response::new(&mut hdrs);
    match resp.parse(&raw) {
        Ok(httparse::Status::Complete(n)) => Ok((resp.code.unwrap_or(0), String::from_utf8_lossy(&raw[n..]).to_string())),
        _ => Err(Error::new(ErrorKind::InvalidData, "not http")),
    }
}

/// 中继 `/healthz` 里的 `pages`(它托管手机网页的能力版本;旧中继没有这个字段 = 0)。读不到 / 不是中继返回 None。会阻塞几秒。
pub fn relay_pages(base: &str) -> Option<u32> {
    let (code, body) = http_get(base, "/healthz", Duration::from_secs(5)).ok()?;
    pages_of(code, &body)
}

fn pages_of(code: u16, body: &str) -> Option<u32> {
    let v: Value = serde_json::from_str(body).ok().filter(|_| code == 200)?;
    if v["ok"] != json!(true) {
        return None;
    }
    Some(v["pages"].as_u64().and_then(|p| u32::try_from(p).ok()).unwrap_or(0))
}

/// 自检:先访问 `/healthz`(是不是兼容的中继),再用一个一次性的随机 hash 试着注册(密钥对不对)。会阻塞几秒,别在界面线程里调。
pub fn check(base: &str, key: Option<&str>) -> Check {
    match http_get(base, "/healthz", Duration::from_secs(8)) {
        Err(_) => return Check::Unreachable,
        Ok((200, body)) if body.contains("\"ok\":true") || body.contains("\"ok\": true") => {}
        Ok(_) => return Check::NotRelay,
    }
    let probe = token_hash(&format!("probe-{:?}-{}", std::time::SystemTime::now(), std::process::id()));
    let Ok((mut ws, _)) = tungstenite::connect(agent_url(base, &probe).as_str()) else { return Check::Unreachable };
    set_timeouts(&mut ws, Duration::from_millis(200));
    let mut reg = json!({ "t": "register", "tokenHash": probe, "name": "gtree-check", "ver": env!("CARGO_PKG_VERSION") });
    if let Some(k) = key {
        reg["key"] = json!(k);
    }
    if ws.send(Message::text(reg.to_string())).is_err() {
        return Check::Unreachable;
    }
    let end = Instant::now() + Duration::from_secs(8);
    let result = loop {
        if Instant::now() > end {
            break Check::Unreachable;
        }
        match ws.read() {
            Ok(Message::Text(t)) => match serde_json::from_str::<Value>(t.as_str()).ok().and_then(|v| v["t"].as_str().map(str::to_string)).as_deref() {
                Some("registered") => break Check::Ok,
                Some("error") => break Check::BadKey,
                _ => {}
            },
            Ok(Message::Close(f)) => {
                break match f.map(|f| u16::from(f.code)) {
                    Some(4003) | Some(4401) => Check::BadKey,
                    _ => Check::Unreachable,
                }
            }
            Ok(_) => {}
            Err(e) if is_timeout(&e) => {}
            Err(_) => break Check::Unreachable,
        }
    };
    let _ = ws.close(None);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn 路由令牌推导_固定向量() {
        // 和独立实现(python hashlib)算出的一致;改推导规则要同步改手机端 / 中继的文档
        let r = route_token(CODE);
        assert_eq!(r, "F5l4Cma3HT1knnN3mkXLnrn-ag63PNip");
        assert_eq!(token_hash(&r), "e5fdbe13d85054b6cc5b73b87cda2547beabe7eb2cbeb93b102e6cd5608fd03f");
    }

    /// 手动:`GTREE_TEST_RELAY=https://… GTREE_TEST_KEY=… cargo test -p gtree-remote -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn 真实中继自检() {
        let Ok(base) = std::env::var("GTREE_TEST_RELAY") else { return };
        let key = std::env::var("GTREE_TEST_KEY").ok();
        println!("healthz: {:?}", http_get(&base, "/healthz", Duration::from_secs(8)));
        println!("check(key): {:?}", check(&base, key.as_deref()));
        println!("check(wrong): {:?}", check(&base, Some("definitely-wrong")));
        println!("check(none): {:?}", check(&base, None));
    }

    #[test]
    fn 路由令牌_合法字符_长度_和连接码无关联() {
        let r = route_token(CODE);
        assert_eq!(r.len(), 32);
        assert!(r.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
        assert!(!r.contains(&CODE[..8]));
        assert_ne!(route_token(CODE), route_token(&CODE.replace('0', "1")));
        // 中继要求 [A-Za-z0-9_-]{16,128}
        assert!((16..=128).contains(&r.len()));
    }

    #[test]
    fn 请求行校验() {
        for m in ["GET", "POST", "HEAD", "OPTIONS"] {
            assert!(valid_method(m), "{m}");
        }
        for m in ["", "get", "GET ", "G ET", "GET\r\nX", "POST\t", "ÄGET", &"A".repeat(17)] {
            assert!(!valid_method(m), "{m:?}");
        }
        for p in ["/", "/api/tabs?x=1&y=%20", "/m/index.html#a", "/a~b_c-d.e"] {
            assert!(valid_path(p), "{p}");
        }
        let long = format!("/{}", "a".repeat(MAX_PATH));
        for p in [
            "",
            "api",
            "/a b",
            "/a HTTP/1.1\r\nX-Evil: 1",
            "/a\nb",
            "/a\tb",
            "/a\u{0}b",
            "/a\u{7f}",
            "/中文",
            "/a\u{3000}b",
            long.as_str(),
        ] {
            assert!(!valid_path(p), "{p:?}");
        }
        assert!(valid_header_value("text/html; charset=utf-8\tx"));
        assert!(!valid_header_value("a\r\nb"));
        assert!(!valid_header_value("a\u{0}"));
    }

    #[test]
    fn 中继托不托管页面() {
        assert_eq!(pages_of(200, r#"{"ok":true,"edition":"gtree","version":"1.1.0","protocol":2,"pages":1,"page":"abc"}"#), Some(1));
        // 旧中继没有 pages 字段
        assert_eq!(pages_of(200, r#"{"ok":true,"edition":"gtree","version":"1.0.0","protocol":2}"#), Some(0));
        assert_eq!(pages_of(200, r#"{"ok":true,"pages":0}"#), Some(0));
        assert_eq!(pages_of(200, r#"{"ok":true,"pages":"x"}"#), Some(0));
        assert_eq!(pages_of(200, r#"{"ok":false,"pages":1}"#), None);
        assert_eq!(pages_of(502, r#"{"ok":true,"pages":1}"#), None);
        assert_eq!(pages_of(200, "gtree relay is running"), None);
    }

    #[test]
    fn 托管页面时隧道只转_healthz_和_e2e() {
        assert_eq!(tunneled_rest("/c/abc/healthz?x=1"), "/healthz");
        assert_eq!(tunneled_rest("/c/abc"), "/");
        assert_eq!(tunneled_rest("/healthz"), "/healthz");
        assert!(hosted_allows("/c/abc/healthz", false));
        assert!(hosted_allows("/c/abc/__e2e__", true));
        for p in ["/c/abc/", "/c/abc/index.html", "/c/abc/sw.js", "/c/abc/api/hello", "/c/abc/__e2e__", "/c/abc/healthz/x", "/c/abc/x/healthz"] {
            assert!(!hosted_allows(p, false), "{p}");
        }
        for p in ["/c/abc/healthz", "/c/abc/api/events", "/c/abc/__e2e__/x", "/c/abc/"] {
            assert!(!hosted_allows(p, true), "{p}");
        }
    }

    #[test]
    fn 地址整理() {
        assert_eq!(base_url("relay.example.com").as_deref(), Some("https://relay.example.com"));
        assert_eq!(base_url(" wss://r.example.com/agent?x=1 ").as_deref(), Some("https://r.example.com"));
        assert_eq!(base_url("http://127.0.0.1:8787/").as_deref(), Some("http://127.0.0.1:8787"));
        assert_eq!(base_url("ws://localhost:8787").as_deref(), Some("http://localhost:8787"));
        assert_eq!(base_url(""), None);
        assert_eq!(base_url("ftp://x"), None);
        assert_eq!(base_url("a b"), None);
        assert_eq!(agent_url("https://r.example.com", "abc"), "wss://r.example.com/agent?th=abc");
        assert_eq!(agent_url("http://127.0.0.1:8787", "abc"), "ws://127.0.0.1:8787/agent?th=abc");
        assert_eq!(phone_url("https://r.example.com", "TOK", "CODE"), "https://r.example.com/c/TOK/#k=CODE");
        assert_eq!(hosted_page_url("https://r.example.com/", "TOK_-1", "CODE"), "https://r.example.com/?r=TOK_-1#k=CODE");
        assert_eq!(
            static_site_url(STATIC_SITE, "https://relay.dobbylab.com/", "TOK_1", "AB-cd"),
            "https://m.dobbylab.com/#r=https%3A%2F%2Frelay.dobbylab.com&t=TOK_1&k=AB-cd"
        );
    }
}
