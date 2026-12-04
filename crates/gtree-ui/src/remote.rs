//! 手机远程控制:把 `gtree-remote`(HTTP / WS 服务)接到界面。接口与协议见 docs/mobile.md 第六节。
//!
//! 线程:服务在自己的线程里跑,碰不了 GPUI 的 Entity。服务线程 → 界面线程走一条 `async_channel`([`Req`]),
//! 界面线程上 `RootView::start_remote_service` 起的循环收请求、替各终端算「网格 → ANSI」的增量并推回去
//! (有手机连着时 33ms 一拍,没有时 100ms,没开服务 1 秒看一眼开关)。
//! 终端只持**弱引用**:手机连着时用户关掉标签,终端必须照常被销毁、子进程被结束(见 gpui-term `Terminal` 的 Drop)。

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::*;
use gpui_term::ansi::Snapshot;
use gpui_term::Terminal;
use gtree_core::AgentPhase;
use gtree_net::look::same_path;
use gtree_remote::tunnel::{self, Status as TunnelStatus, Tunnel};
use gtree_remote::{AnswerError, DelegateError, FileContext, Hello, Host, PromptFp, Server, TaskError, TermConn, TermError, TermOut};
use serde_json::{json, Value};

use crate::views::root::RootView;

mod convo;
mod prompt;
mod tl;

/// 接上时带多少行回滚
const HISTORY: usize = 1000;
const DEFAULT_PORT: u16 = 17353;

/// 手机连到这台电脑的三种方式。2026-12 起**可以同时开**(iOS App 阶段 1,docs/mobile.md 第〇节):
/// 手机配对时记下所有路线,打开时直连并行试、中继晚一点再试,谁先通用谁(2026-11-07 到 2026-12 曾是三选一)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    Lan,
    Tailscale,
    Relay,
}

impl Method {
    pub(crate) const ALL: [Method; 3] = [Method::Lan, Method::Tailscale, Method::Relay];
    fn key(self) -> &'static str {
        match self {
            Method::Lan => "lan",
            Method::Tailscale => "tailscale",
            Method::Relay => "relay",
        }
    }
    fn from_key(k: &str) -> Option<Method> {
        Method::ALL.into_iter().find(|m| m.key() == k)
    }
    pub(crate) fn label(self) -> &'static str {
        let s = &crate::i18n::t().settings;
        match self {
            Method::Lan => s.remote_lan,
            Method::Tailscale => s.remote_ts,
            Method::Relay => s.remote_relay,
        }
    }
}

/// 一个能让手机连上来的地址。
pub(crate) struct Entry {
    pub method: Method,
    /// 给人看的(不带连接码)
    pub shown: String,
    /// 复制 / 二维码用的完整地址(带 `#k=<连接码>`)
    pub url: String,
    /// 只有中继有:(旧格式 `/c/<令牌>/#k=`, 中继托管页面的 `/?r=<令牌>#k=`)。
    /// `url` 是其中一个:中继 `/healthz` 说它托管页面(`RemoteState::relay_pages` ≥ 1)才用后者(安全审查 H1)
    pub relay_urls: Option<(String, String)>,
    /// 局域网 / Tailscale 监听的地址(中继没有)
    pub addr: Option<SocketAddr>,
}

pub(crate) struct Info {
    /// 开着、而且服务起来了的每一条路(按 局域网 / Tailscale / 中继 排)
    pub entries: Vec<Entry>,
    /// 给 App 的配对链接 `gtree://pair?k=…&v=2&h=<电脑指纹>&lan=…&ts=…&relay=…`(系统相机扫了直接打开 App)
    pub app_url: String,
    /// 给浏览器的链接:主页面(中继 > 局域网 > Tailscale)+ `#k=…&v=2&h=…&lan=…` —— 没装 App 的手机用它,
    /// 老版本网页只认 `#k=`,其余参数不理
    pub web_url: String,
    /// 二维码(边长, 模块),App 链接 / 网页链接各一份
    pub qr_app: (usize, Vec<bool>),
    pub qr_web: (usize, Vec<bool>),
    /// 局域网那条路绑的地址(换了网络要重新绑,见服务循环里的「局域网地址变了」)
    pub lan_ip: Option<Ipv4Addr>,
    /// 拼链接用的:连接码、电脑指纹
    code: String,
    fp: String,
}

impl Info {
    /// 二维码现在显示哪一份(设置里「App / 网页」切换)。
    pub(crate) fn qr(&self, web: bool) -> &(usize, Vec<bool>) {
        if web {
            &self.qr_web
        } else {
            &self.qr_app
        }
    }

    /// 按现在的几条路重拼两条链接和二维码(中继托不托管页面变了时也调)。
    fn rebuild(&mut self) {
        let lan = self.entries.iter().find(|e| e.method == Method::Lan).and_then(|e| e.addr);
        let ts = self.entries.iter().find(|e| e.method == Method::Tailscale).and_then(|e| e.addr);
        let relay = self.entries.iter().find(|e| e.method == Method::Relay).map(|e| e.shown.clone());
        let parts = links::Parts { code: &self.code, fp: &self.fp, lan, ts, relay: relay.as_deref() };
        let primary = [Method::Relay, Method::Lan, Method::Tailscale]
            .into_iter()
            .find_map(|m| self.entries.iter().find(|e| e.method == m))
            .map(|e| e.url.clone())
            .unwrap_or_default();
        self.app_url = links::app_link(&parts);
        self.web_url = links::web_link(&primary, &parts);
        self.qr_app = qr_modules(&self.app_url);
        self.qr_web = qr_modules(&self.web_url);
    }
}

/// 配对链接 v2(纯函数,有测试)。约定见 docs/mobile.md 第六节「几条路同时开」。
pub(crate) mod links {
    use std::net::SocketAddr;

    pub(crate) struct Parts<'a> {
        pub code: &'a str,
        /// 电脑指纹(`gtree_remote::ident::host_fingerprint`)
        pub fp: &'a str,
        pub lan: Option<SocketAddr>,
        pub ts: Option<SocketAddr>,
        /// 中继的基地址(`https://relay.example`)
        pub relay: Option<&'a str>,
    }

    fn enc(s: &str) -> String {
        s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~:".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
    }

    /// 路线参数:`v=2&h=<指纹>&lan=<ip:端口>&ts=<ip:端口>&relay=<中继主机>`。局域网 / Tailscale 都是 http;
    /// 中继是 https 时只写主机(手机由连接码算出路由令牌,拼成 `https://<主机>/c/<令牌>`),不是 https 时写完整地址。
    /// 连接码不在这里(App 链接放 query,网页链接放 `#` 后面)。
    pub(crate) fn route_params(p: &Parts) -> String {
        let mut out = format!("v=2&h={}", p.fp);
        if let Some(a) = p.lan {
            out.push_str(&format!("&lan={a}"));
        }
        if let Some(a) = p.ts {
            out.push_str(&format!("&ts={a}"));
        }
        if let Some(r) = p.relay {
            let r = r.trim_end_matches('/');
            out.push_str(&format!("&relay={}", enc(r.strip_prefix("https://").unwrap_or(r))));
        }
        out
    }

    /// App 链接:`gtree://pair?k=<连接码>&v=2&…`(自定义 scheme 不经任何服务器,连接码放 query 也不进日志)。
    pub(crate) fn app_link(p: &Parts) -> String {
        format!("gtree://pair?k={}&{}", p.code, route_params(p))
    }

    /// 网页链接:主页面的地址(带 `#k=<连接码>`)后面接上路线参数,都在 `#` 后面、不发给服务器。
    pub(crate) fn web_link(primary: &str, p: &Parts) -> String {
        if primary.is_empty() {
            return String::new();
        }
        let sep = if primary.contains('#') { "&" } else { "#" };
        format!("{primary}{sep}{}", route_params(p))
    }

    /// 手机在 state 里拿到的路线(`[{kind, base}]`):局域网 / Tailscale `http://ip:端口`,中继 `<基地址>/c/<路由令牌>`。
    pub(crate) fn routes(p: &Parts, route_token: &str) -> Vec<serde_json::Value> {
        let mut v = Vec::new();
        if let Some(a) = p.lan {
            v.push(serde_json::json!({ "kind": "lan", "base": format!("http://{a}") }));
        }
        if let Some(a) = p.ts {
            v.push(serde_json::json!({ "kind": "tailscale", "base": format!("http://{a}") }));
        }
        if let Some(r) = p.relay {
            v.push(serde_json::json!({ "kind": "relay", "base": format!("{}/c/{route_token}", r.trim_end_matches('/')) }));
        }
        v
    }
}

/// 中继地址 + 密钥填好之后的自检。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RelayCheck {
    Idle,
    Checking,
    Done(tunnel::Check),
}

pub(crate) struct RemoteState {
    server: Option<Server>,
    pub info: Option<Info>,
    pub error: Option<String>,
    /// 开着的手机连接数(0 = 没有手机)
    pub phones: usize,
    tx: async_channel::Sender<Req>,
    rx: Option<async_channel::Receiver<Req>>,
    /// 已知的项目根 / worktree 目录(随 agent 状态扫描更新):手机看图只许看这些目录里的
    roots: Arc<Mutex<Vec<PathBuf>>>,
    /// 中继隧道(开了中继才有)
    tunnel: Option<Tunnel>,
    /// 局域网自动发现(开着局域网这条路时在 Bonjour 上注册 `_gtree._tcp`,只广播由连接码算出的短标记;丢掉即注销)
    mdns: Option<gtree_remote::mdns::Advert>,
    /// 设置里「中继地址」「注册密钥」输入框(RootView 起服务时建,有窗口才能建)
    pub relay_input: Option<Entity<gpui_component::input::InputState>>,
    pub key_input: Option<Entity<gpui_component::input::InputState>>,
    /// Tailscale 检测结果(None = 还没测出来)
    pub ts: Option<TsState>,
    ts_detecting: bool,
    pub relay_check: RelayCheck,
    /// 中继托管手机网页的能力版本(隧道每次连前读 `/healthz`;0 = 旧中继,页面还由这台电脑经隧道下发)。没读到是 None
    pub relay_pages: Option<u32>,
    /// 局域网开着但找不到局域网地址
    pub lan_missing: bool,
    /// 检测到了 Tailscale 地址,但本机网卡上已经没有它、监听不上(Tailscale 断开 / 刚切网络);服务不带它起来
    pub ts_unbound: bool,
    /// 开关开着,但这个实例不是主实例(没在听单实例通道),所以没起服务:设置里说清楚,别让用户以为坏了
    pub not_primary: bool,
    /// 刚点了「复制」的时间(2 秒内显示「已复制」)
    pub copied: Option<Instant>,
    /// 设置里二维码显示网页链接(默认显示 App 链接;没装 App 的手机切到网页)
    pub qr_web: bool,
    /// 电脑的固定身份(`~/.gtree/remote-host-key`,第一次起服务时读 / 建;换连接码不换)
    host_key: Option<Arc<gtree_remote::ident::HostKey>>,
    /// 设备配对(`~/.gtree/remote-devices.json`):服务重启也不丢,设置里列出 / 移除用同一份
    pub devices: Arc<gtree_remote::devices::Devices>,
    /// 等电脑上点「允许」的手机(弹过提示的;2 分钟没处理作废)
    pub pending: Vec<(gtree_remote::devices::PendingDevice, Instant)>,
    /// Web Push 的 VAPID 密钥(`~/.gtree/push-vapid`,第一次起服务时读 / 建):手机订阅用它的公钥,电脑用它签名直接发推送
    vapid: Option<Arc<gtree_remote::push::Vapid>>,
}
impl Global for RemoteState {}

fn vapid_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".gtree").join("push-vapid"))
}

fn devices_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".gtree").join("remote-devices.json"))
}

pub(crate) use gtree_remote::tailscale::State as TsState;

/// 中继地址:环境变量 `GTREE_RELAY_URL` 优先,其次设置里填的(偏好 `relay_url`)。空 = 没填。
pub(crate) fn relay_url() -> String {
    std::env::var("GTREE_RELAY_URL").ok().filter(|s| !s.trim().is_empty()).or_else(|| crate::prefs::get_str("relay_url")).unwrap_or_default()
}

fn relay_key_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".gtree").join("relay-key"))
}

/// 注册密钥:环境变量 `GTREE_RELAY_KEY` 优先,其次 `~/.gtree/relay-key`(权限 600 的一行文本)。空 = 没有。
pub(crate) fn relay_key() -> String {
    std::env::var("GTREE_RELAY_KEY")
        .ok()
        .or_else(|| std::fs::read_to_string(relay_key_path()?).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// 开着哪几种方式(按 局域网 / Tailscale / 中继 排;空 = 关闭)。偏好 `remote_routes`(逗号分隔,如 `lan,relay`;空串 = 关闭)。
/// 迁移(2026-12):没有它时按三选一时代的 `remote_method`(选了哪种就开哪种,`off` = 关);再老的三个开关开了几个就开几个。
/// 调试:`GTREE_REMOTE_ROUTES=lan,relay` 盖过偏好;`GTREE_RELAY_URL` 给了中继地址就加上中继;`GTREE_REMOTE=1` 在全关时开局域网。
pub(crate) fn enabled() -> Vec<Method> {
    let pref = |k: &str| crate::prefs::get_i64(k) == Some(1);
    let env_routes = cfg!(debug_assertions).then(|| std::env::var("GTREE_REMOTE_ROUTES").ok()).flatten();
    resolve_methods(
        crate::prefs::get_str("remote_routes").or(env_routes).as_deref(),
        crate::prefs::get_str("remote_method").as_deref(),
        [pref("remote_lan") || (crate::prefs::get_i64("remote_lan").is_none() && pref("remote_enabled")), pref("remote_tailscale"), pref("remote_relay_on")],
        std::env::var("GTREE_RELAY_URL").is_ok_and(|s| !s.trim().is_empty()),
        std::env::var_os("GTREE_REMOTE").is_some_and(|v| v == "1"),
    )
}

/// [`enabled`] 的纯逻辑:`routes` = 新偏好,`method` = 三选一时代的偏好,`old` = 更早的三个开关(局域网, Tailscale, 中继)。
fn resolve_methods(routes: Option<&str>, method: Option<&str>, old: [bool; 3], env_relay: bool, env_lan: bool) -> Vec<Method> {
    let mut on: Vec<Method> = match (routes, method) {
        (Some(r), _) => r.split(',').filter_map(|k| Method::from_key(k.trim())).collect(),
        (None, Some(k)) => Method::from_key(k).into_iter().collect(),
        (None, None) => [(old[0], Method::Lan), (old[1], Method::Tailscale), (old[2], Method::Relay)].into_iter().filter(|(b, _)| *b).map(|(_, m)| m).collect(),
    };
    if env_relay {
        on.push(Method::Relay);
    }
    if on.is_empty() && env_lan {
        on.push(Method::Lan);
    }
    Method::ALL.into_iter().filter(|m| on.contains(m)).collect()
}

pub(crate) fn method_on(m: Method) -> bool {
    enabled().contains(&m)
}

pub(crate) fn any_on() -> bool {
    !enabled().is_empty()
}

/// 中继隧道现在的状态;没开中继(或服务没起)是 None。
pub(crate) fn relay_status(cx: &App) -> Option<TunnelStatus> {
    cx.try_global::<RemoteState>()?.tunnel.as_ref().map(|t| t.status())
}

pub(crate) fn running(cx: &App) -> bool {
    cx.try_global::<RemoteState>().is_some_and(|s| s.server.is_some())
}

pub(crate) fn phones(cx: &App) -> usize {
    cx.try_global::<RemoteState>().map_or(0, |s| s.phones)
}

fn host_key_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".gtree").join("remote-host-key"))
}

fn token_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".gtree").join("remote-token"))
}

fn web_root() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GTREE_MOBILE_WEB") {
        return Some(PathBuf::from(p));
    }
    // 打进 .app 的手机网页(以后):<App>/Contents/Resources/mobile-web
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.parent()?.join("Resources").join("mobile-web");
    p.join("index.html").is_file().then_some(p)
}

fn computer_name() -> String {
    let out = |prog: &str, args: &[&str]| {
        std::process::Command::new(prog)
            .args(args)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    out("scutil", &["--get", "ComputerName"]).or_else(|| out("hostname", &[])).unwrap_or_else(|| "gtree".into())
}

/// 窗口里第一次用到时建全局状态;有开着的方式就起服务(Tailscale 开着的话再在后台检测一次地址)。
pub(crate) fn init(cx: &mut App) {
    if cx.has_global::<RemoteState>() {
        return;
    }
    let (tx, rx) = async_channel::unbounded();
    cx.set_global(RemoteState {
        server: None,
        info: None,
        error: None,
        phones: 0,
        tx,
        rx: Some(rx),
        roots: Default::default(),
        tunnel: None,
        mdns: None,
        relay_input: None,
        key_input: None,
        ts: None,
        ts_detecting: false,
        relay_check: RelayCheck::Idle,
            relay_pages: None,
        lan_missing: false,
        ts_unbound: false,
        not_primary: false,
        copied: None,
        qr_web: false,
        host_key: None,
        devices: Arc::new(devices_path().map(gtree_remote::devices::Devices::open).unwrap_or_else(gtree_remote::devices::Devices::in_memory)),
        pending: Vec::new(),
        vapid: None,
    });
    // Tailscale 开着:等检测出地址再起服务(免得起一次、地址来了又重启一次);检测回来后会自己起
    if method_on(Method::Tailscale) {
        detect_tailscale(cx);
    } else if any_on() {
        start(cx);
    }
    // 中继开着:自检一下(设置里直接显示「已连上 / 密钥不对 / 地址打不开」)
    if method_on(Method::Relay) {
        check_relay(cx);
    }
}

/// 后台检测 Tailscale(读网卡;已连上时可能起独立命令行拿名字,绝不执行 Tailscale.app 里的程序),结果回来后地址变了就重启服务。
/// 只在用户选了 Tailscale(`init` / `set_method`)或点「重新检测」时调,设置页渲染不调。
pub(crate) fn detect_tailscale(cx: &mut App) {
    init(cx);
    let st = cx.global_mut::<RemoteState>();
    if st.ts_detecting {
        return;
    }
    st.ts_detecting = true;
    cx.spawn(async move |cx| {
        let found = cx.background_executor().spawn(async { gtree_remote::tailscale::detect() }).await;
        cx.update(|cx| {
            let st = cx.global_mut::<RemoteState>();
            st.ts_detecting = false;
            let changed = st.ts.as_ref() != Some(&found);
            st.ts = Some(found);
            if changed && method_on(Method::Tailscale) && any_on() {
                stop(cx);
                start(cx);
            }
            cx.refresh_windows();
        });
    })
    .detach();
    cx.refresh_windows();
}

/// 打开 / 关掉一种方式(几种可以同时开)。写进 `remote_routes`,以前的偏好不再读。
pub(crate) fn set_method_on(m: Method, on: bool, cx: &mut App) {
    let mut now = enabled();
    now.retain(|x| *x != m);
    if on {
        now.push(m);
    }
    set_methods(&now, cx);
}

/// 设成正好这几种(调试 `remote:<lan,relay>` 也走这里)。
pub(crate) fn set_methods(ms: &[Method], cx: &mut App) {
    init(cx);
    let ms: Vec<Method> = Method::ALL.into_iter().filter(|m| ms.contains(m)).collect();
    if enabled() == ms {
        return;
    }
    let was = enabled();
    crate::prefs::set_str("remote_routes", &ms.iter().map(|m| m.key()).collect::<Vec<_>>().join(","));
    // 新打开 Tailscale:检测出地址后会自己重启服务;这之前先按别的几种起着
    if ms.contains(&Method::Tailscale) && !was.contains(&Method::Tailscale) {
        detect_tailscale(cx);
    }
    if ms.contains(&Method::Relay) && !was.contains(&Method::Relay) {
        check_relay(cx);
    }
    apply(cx);
}

/// 调试 `GTREE_DEBUG_PANES` 的 `remote:<lan,relay>`(空 = 全关):端到端测「直连断了切中继、恢复后切回来」用。
pub(crate) fn debug_set(spec: &str, cx: &mut App) {
    let ms: Vec<Method> = spec.split(',').filter_map(|k| Method::from_key(k.trim())).collect();
    tracing::info!(?ms, "remote-debug set routes");
    set_methods(&ms, cx);
}

/// 设置变了:服务整个重启(监听的地址、隧道都跟着变);一个方式都没开就停掉。
fn apply(cx: &mut App) {
    stop(cx);
    if any_on() {
        start(cx);
    }
    cx.refresh_windows();
}

/// 中继地址 / 密钥改了(输入框回车 / 失焦):存下来、重启、自检。
pub(crate) fn set_relay(url: String, key: String, cx: &mut App) {
    init(cx);
    let (url, key) = (url.trim().to_string(), key.trim().to_string());
    let (url_changed, key_changed) = (url != relay_url(), key != relay_key());
    if !url_changed && !key_changed {
        return;
    }
    if url_changed {
        crate::prefs::set_str("relay_url", &url);
        // 换了中继:它托不托管页面要重新看
        cx.global_mut::<RemoteState>().relay_pages = None;
    }
    if key_changed {
        if let Some(p) = relay_key_path() {
            if key.is_empty() {
                let _ = std::fs::remove_file(&p);
            } else {
                let _ = gtree_remote::token::write_secret(&p, &key);
            }
        }
    }
    check_relay(cx);
    if method_on(Method::Relay) {
        apply(cx);
    }
}

/// 后台自检中继:先 /healthz,再试着注册。
pub(crate) fn check_relay(cx: &mut App) {
    init(cx);
    let Some(base) = tunnel::base_url(&relay_url()) else {
        cx.global_mut::<RemoteState>().relay_check = RelayCheck::Idle;
        cx.refresh_windows();
        return;
    };
    let key = Some(relay_key()).filter(|k| !k.is_empty());
    cx.global_mut::<RemoteState>().relay_check = RelayCheck::Checking;
    cx.spawn(async move |cx| {
        let (b2, k2) = (base.clone(), key.clone());
        let r = cx.background_executor().spawn(async move { tunnel::check(&b2, k2.as_deref()) }).await;
        cx.update(|cx| {
            // 地址 / 密钥又改了:这份结果作废
            if tunnel::base_url(&relay_url()).as_deref() == Some(base.as_str()) && Some(relay_key()).filter(|k| !k.is_empty()) == key {
                cx.global_mut::<RemoteState>().relay_check = RelayCheck::Done(r);
                cx.refresh_windows();
            }
        });
    })
    .detach();
    cx.refresh_windows();
}

fn qr_modules(url: &str) -> (usize, Vec<bool>) {
    match qrcode::QrCode::new(url.as_bytes()) {
        Ok(c) => (c.width(), c.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect()),
        Err(_) => (0, Vec::new()),
    }
}

/// 设置里二维码在「App / 网页」之间切换。
pub(crate) fn set_qr_web(web: bool, cx: &mut App) {
    init(cx);
    cx.global_mut::<RemoteState>().qr_web = web;
    cx.refresh_windows();
}

pub(crate) fn copy_url(cx: &mut App) {
    // 复制的是网页链接:App 里「粘贴连接地址」和浏览器都认它
    let Some(url) = cx.try_global::<RemoteState>().and_then(|s| s.info.as_ref().map(|i| i.web_url.clone())) else {
        return;
    };
    cx.write_to_clipboard(ClipboardItem::new_string(url));
    cx.global_mut::<RemoteState>().copied = Some(Instant::now());
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(2100)).await;
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// 这次要绑的 Tailscale 地址(Tailscale 开着且已就绪)。`start` 和 `lan_changed` 共用:
/// 默认路由走 Tailscale 时「局域网地址」拿到的就是它,两边都要把它滤掉,不然每 10 秒都当成「地址变了」重启服务。
fn active_ts_ip(st: &RemoteState, on: &[Method]) -> Option<Ipv4Addr> {
    match &st.ts {
        // 调试:GTREE_TAILSCALE_BIND=<ip> 在别的地址上监听(配合 GTREE_TAILSCALE 模拟,没有真 Tailscale 时看界面)
        Some(TsState::Ready { ip, .. }) if on.contains(&Method::Tailscale) => Some(std::env::var("GTREE_TAILSCALE_BIND").ok().and_then(|s| s.parse::<Ipv4Addr>().ok()).unwrap_or(*ip)),
        _ => None,
    }
}

/// 局域网地址要不要重绑:`now` 先滤掉 Tailscale 地址(同 `start`),再和绑着的比。
fn lan_rebind_needed(bound: Option<Ipv4Addr>, now: Option<Ipv4Addr>, ts_ip: Option<Ipv4Addr>, lan_missing: bool) -> bool {
    let now = now.filter(|ip| Some(*ip) != ts_ip);
    match (bound, now) {
        (Some(a), Some(b)) => a != b,
        (None, Some(_)) => lan_missing,
        _ => false,
    }
}

fn start(cx: &mut App) {
    init(cx);
    // 只让主实例开服务(B13「两个 gtree 不再互相顶掉」):在听单实例通道的那个才是主实例 ——
    // 调试 / 截图 / 第二个实例不听通道,也不抢端口、不连中继(否则一起一退就把正开着的那个的手机连接顶掉)。
    // 调试时要开:GTREE_REMOTE=1(或 GTREE_LISTEN=1 让它当主实例)
    // 还得是正式版:Dev 版 / `cargo run` 有自己的通道(gui-dev.sock),前台起的调试窗口也在听,但它和正式版共用同一个 HOME、
    // 同一份中继身份 —— 中继一个通道只留一台电脑,两边互相顶,手机时连时断、还可能连到调试窗口上(2026-11-09 实测)。
    let forced = std::env::var("GTREE_REMOTE").is_ok_and(|v| v.trim() == "1");
    let release = crate::updater::release_bundle().is_some();
    if (crate::open_request::listening().is_none() || !release) && !forced {
        tracing::info!(listening = crate::open_request::listening().is_some(), release, "remote: not the primary release instance, service not started (GTREE_REMOTE=1 to force)");
        cx.global_mut::<RemoteState>().not_primary = true;
        return;
    }
    let st = cx.global_mut::<RemoteState>();
    st.not_primary = false;
    if st.server.is_some() {
        return;
    }
    st.error = None;
    st.lan_missing = false;
    st.ts_unbound = false;
    let t = &crate::i18n::t().settings;
    let token = match token_path().ok_or_else(|| std::io::Error::other("no HOME")).and_then(|p| gtree_remote::token::load_or_create(&p)) {
        Ok(t) => t,
        Err(e) => {
            st.error = Some((t.remote_failed)(&e.to_string()));
            return;
        }
    };
    // 电脑的固定身份:读不出 / 建不了就不签(手机按老电脑对待,不影响连接本身)
    if st.host_key.is_none() {
        st.host_key = match host_key_path().ok_or_else(|| std::io::Error::other("no HOME")).and_then(|p| gtree_remote::ident::HostKey::load_or_create(&p)) {
            Ok(k) => Some(Arc::new(k)),
            Err(e) => {
                tracing::warn!("remote: host key unavailable: {e}");
                None
            }
        };
    }
    // 要监听的地址:开着的每一种一个 —— 局域网 IP、Tailscale 地址、给隧道用的 127.0.0.1。局域网和 Tailscale 用同一个首选端口,
    // 让二维码长期有效;中继那条用随机端口(只有隧道连它)
    let on = enabled();
    if on.is_empty() {
        return;
    }
    let relay = tunnel::base_url(&relay_url()).filter(|_| on.contains(&Method::Relay));
    let ts_ip = active_ts_ip(st, &on);
    let lan_ip = if on.contains(&Method::Lan) {
        // 调试:GTREE_REMOTE_BIND=127.0.0.1 之类覆盖局域网地址(测试 / 没联网时)
        let ip = std::env::var("GTREE_REMOTE_BIND").ok().and_then(|s| s.parse::<Ipv4Addr>().ok()).or_else(gtree_remote::net::lan_ip);
        // 默认路由走 Tailscale 时「局域网地址」拿到的就是 Tailscale 地址:同一个地址不绑两次
        let ip = ip.filter(|ip| Some(*ip) != ts_ip);
        st.lan_missing = ip.is_none();
        ip
    } else {
        None
    };
    let mut binds: Vec<(Method, Ipv4Addr)> = Vec::new();
    if let Some(ip) = lan_ip {
        binds.push((Method::Lan, ip));
    }
    if let Some(ip) = ts_ip {
        binds.push((Method::Tailscale, ip));
    }
    if relay.is_some() {
        binds.push((Method::Relay, Ipv4Addr::LOCALHOST));
    }
    if binds.is_empty() {
        return;
    }
    let port = std::env::var("GTREE_REMOTE_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .or_else(|| crate::prefs::get_i64("remote_port").and_then(|p| u16::try_from(p).ok()))
        .unwrap_or(DEFAULT_PORT);
    let devices = st.devices.clone();
    // 推送密钥:读不出 / 建不了就不提供推送(手机上显示「电脑不能推送」),不影响远程访问本身
    if st.vapid.is_none() {
        st.vapid = match vapid_path().ok_or_else(|| std::io::Error::other("no HOME")).and_then(|p| gtree_remote::push::Vapid::load_or_create(&p)) {
            Ok(v) => Some(Arc::new(v)),
            Err(e) => {
                tracing::warn!("remote: push key unavailable: {e}");
                None
            }
        };
    }
    let push_key = st.vapid.as_ref().map(|v| v.public_key());
    let host_key = st.host_key.clone();
    let host = Arc::new(Adapter { tx: st.tx.clone(), name: computer_name(), next_id: AtomicU64::new(1), roots: st.roots.clone() });
    let mk = |binds: &[(Method, Ipv4Addr)], port: u16| {
        let addrs: Vec<SocketAddr> = binds.iter().map(|(m, ip)| SocketAddr::new(IpAddr::V4(*ip), if *m == Method::Relay { 0 } else { port })).collect();
        let mut cfg = gtree_remote::Config::new(addrs[0], token.clone());
        cfg.binds = addrs;
        cfg.labels = binds.iter().map(|(m, _)| m.key().to_string()).collect();
        cfg.web_root = web_root();
        // 设备配对:连接码对了,还要这台手机在电脑上被允许过(新手机弹「允许 / 拒绝」)
        cfg.devices = Some(devices.clone());
        cfg.require_device = true;
        // 手机只走加密通道:明文 /api/* 一律拒(否则连接码 + 随便一个设备头就绕过配对和加密)
        cfg.require_e2e = true;
        cfg.push_key = push_key.clone();
        cfg.host_key = host_key.clone();
        Server::start(cfg, host.clone())
    };
    // 首选端口占着时临时换一个,但不改记下的首选(否则一次重启抢端口就让二维码永远换了)。
    // Tailscale 的地址绑不上(接口刚掉了):不带它再起一次,设置里那一条说明白(「重新检测」),别的路照常
    let mut fell_back = false;
    let mut result = mk(&binds, port).or_else(|_| {
        fell_back = true;
        mk(&binds, 0)
    });
    if result.is_err() && ts_ip.is_some() {
        st.ts_unbound = true;
        tracing::warn!("remote: tailscale address not bindable");
        binds.retain(|(m, _)| *m != Method::Tailscale);
        if binds.is_empty() {
            return;
        }
        fell_back = false;
        result = mk(&binds, port).or_else(|_| {
            fell_back = true;
            mk(&binds, 0)
        });
    }
    let server = match result {
        Ok(s) => s,
        Err(e) => {
            st.error = Some((t.remote_failed)(&e.to_string()));
            return;
        }
    };
    let addrs = server.addrs().to_vec();
    let mut entries = Vec::new();
    for ((method, ip), addr) in binds.iter().zip(addrs.iter()) {
        let entry = match method {
            Method::Lan | Method::Tailscale => {
                // Tailscale 的地址用 IP(手机上没开 MagicDNS 也能连)
                let shown = format!("http://{ip}:{}", addr.port());
                if *method == Method::Lan && !fell_back && port != 0 {
                    crate::prefs::set_i64("remote_port", addr.port() as i64);
                }
                Entry { method: *method, url: format!("{shown}/#k={token}"), shown, relay_urls: None, addr: Some(SocketAddr::new(IpAddr::V4(*ip), addr.port())) }
            }
            Method::Relay => {
                let base = relay.clone().unwrap_or_default();
                // 中继隧道常开(开着中继就连着):手机在外面时只有它通,电脑没法知道手机什么时候要用;
                // 空闲时只有 WS 心跳(Cloudflare 自动应答,不唤醒中继、不计费)。省中继靠手机:直连优先、走中继时一探到直连就切走
                st.tunnel = Some(Tunnel::start(tunnel::TunnelConfig {
                    base: base.clone(),
                    key: Some(relay_key()).filter(|k| !k.is_empty()),
                    name: computer_name(),
                    token_hash: tunnel::token_hash(&tunnel::route_token(&token)),
                    local: *addr,
                }));
                tracing::info!("remote: relay tunnel to {base}");
                // 路径里只有路由令牌,连接码只在 # 后面(浏览器不会把它发给中继)。中继托管页面(H1)就用 `/?r=`,还不知道时用旧格式
                let route = tunnel::route_token(&token);
                let (legacy, hosted) = (tunnel::phone_url(&base, &route, &token), tunnel::hosted_page_url(&base, &route, &token));
                let url = relay_entry_url(&legacy, &hosted, st.relay_pages).to_string();
                Entry { method: *method, url, shown: base, relay_urls: Some((legacy, hosted)), addr: None }
            }
        };
        entries.push(entry);
    }
    let fp = st.host_key.as_ref().map(|k| k.fingerprint()).unwrap_or_default();
    let mut info = Info {
        entries,
        app_url: String::new(),
        web_url: String::new(),
        qr_app: (0, Vec::new()),
        qr_web: (0, Vec::new()),
        lan_ip: binds.iter().find(|(m, _)| *m == Method::Lan).map(|(_, ip)| *ip),
        code: token.clone(),
        fp,
    };
    info.rebuild();
    // 告诉手机这台电脑开着哪几条路(state 里给,设备被允许后才带)
    {
        let lan = info.entries.iter().find(|e| e.method == Method::Lan).and_then(|e| e.addr);
        let ts = info.entries.iter().find(|e| e.method == Method::Tailscale).and_then(|e| e.addr);
        let relay_base = info.entries.iter().find(|e| e.method == Method::Relay).map(|e| e.shown.clone());
        let parts = links::Parts { code: &token, fp: &info.fp, lan, ts, relay: relay_base.as_deref() };
        server.set_routes(links::routes(&parts, &tunnel::route_token(&token)));
    }
    // 调试版端到端验证(浏览器 / 模拟器当手机):把连接地址写进日志,脚本直接打开(只在调试版、显式开了才写,地址里有连接码)
    if cfg!(debug_assertions) && std::env::var("GTREE_DEBUG_ALLOW_DEVICES").is_ok_and(|v| v == "1") {
        tracing::info!(url = %info.web_url, app = %info.app_url, "remote-debug entry");
    }
    // 局域网自动发现:手机局域网地址连不上(电脑换了 IP)时浏览几秒就能找到新地址。换连接码 / 换地址都会重起服务,标记跟着换
    st.mdns = info.entries.iter().find(|e| e.method == Method::Lan).and_then(|e| e.addr).and_then(|a| match a.ip() {
        IpAddr::V4(ip) => gtree_remote::mdns::Advert::start(&token, ip, a.port()),
        IpAddr::V6(_) => None,
    });
    st.info = Some(info);
    tracing::info!("remote: listening on {addrs:?}");
    st.server = Some(server);
}

/// 中继那一项的二维码用哪种格式:中继托管页面(新中继)用 `/?r=`;旧中继、还不知道时用旧格式 `/c/<令牌>/`
/// (旧格式在新中继上会被 302 到新地址,所以「还不知道」时先给它不会错)。
fn relay_entry_url<'a>(legacy: &'a str, hosted: &'a str, pages: Option<u32>) -> &'a str {
    if pages.is_some_and(|p| p >= 1) {
        hosted
    } else {
        legacy
    }
}

/// 服务循环每拍调:隧道读到的中继能力变了就换中继的地址、重画二维码。返回是否变了。
fn sync_relay_pages(cx: &mut App) -> bool {
    let Some(st) = cx.try_global::<RemoteState>() else { return false };
    let Some(now) = st.tunnel.as_ref().and_then(|t| t.pages()) else { return false };
    if st.relay_pages == Some(now) {
        return false;
    }
    let st = cx.global_mut::<RemoteState>();
    tracing::info!("remote: relay hosts the phone page: {now}");
    st.relay_pages = Some(now);
    if let Some(info) = &mut st.info {
        for e in &mut info.entries {
            if let Some((legacy, hosted)) = &e.relay_urls {
                e.url = relay_entry_url(legacy, hosted, Some(now)).to_string();
            }
        }
        info.rebuild();
    }
    true
}

/// 服务循环每 10 秒看一次:局域网开着、局域网地址变了(换了 Wi-Fi / DHCP 换了 IP / 刚连上网)就重新绑。
/// 手机那边:老地址连不上,先走别的路(中继 / Tailscale),连上后从 state 拿到新地址,后台探到直连再切回来。
fn lan_changed(cx: &App, now: Option<Ipv4Addr>) -> bool {
    let Some(st) = cx.try_global::<RemoteState>() else { return false };
    if st.server.is_none() && !st.lan_missing {
        return false;
    }
    if !method_on(Method::Lan) || std::env::var_os("GTREE_REMOTE_BIND").is_some() {
        return false;
    }
    let bound = st.info.as_ref().and_then(|i| i.lan_ip);
    lan_rebind_needed(bound, now, active_ts_ip(st, &enabled()), st.lan_missing)
}

fn stop(cx: &mut App) {
    if cx.has_global::<RemoteState>() {
        let st = cx.global_mut::<RemoteState>();
        // 先注销局域网广播、停隧道,再停服务(隧道还在转发时本机服务不能先没了)
        st.mdns = None;
        st.tunnel = None;
        st.server = None;
        st.info = None;
        st.error = None;
        st.phones = 0;
    }
}

/// 换连接码:旧的立刻作废,开着的手机全部断开(路由令牌也跟着变,隧道用新的重新注册)。
pub(crate) fn regenerate(cx: &mut App) {
    let Some(path) = token_path() else { return };
    if gtree_remote::token::regenerate(&path).is_err() {
        return;
    }
    // 换连接码 = 所有手机都要重新配对
    init(cx);
    cx.global::<RemoteState>().devices.clear();
    cx.global_mut::<RemoteState>().pending.clear();
    apply(cx);
}

// ───────────────────────── 服务线程 → 界面线程 ─────────────────────────

enum Req {
    Answer { tab: String, key: String, fp: Option<PromptFp>, reply: mpsc::Sender<Result<(), AnswerError>> },
    Attach { tab: String, id: u64, out: mpsc::Sender<TermOut>, reply: mpsc::Sender<bool> },
    Input { tab: String, data: String },
    Resize { tab: String, id: u64, cols: u16, rows: u16 },
    Release { tab: String, id: u64 },
    Detach { tab: String, id: u64 },
    /// 标签终端当前所在目录:外层 None = 没有这个标签
    Cwd { tab: String, reply: mpsc::Sender<Option<Option<PathBuf>>> },
    /// 终端时间线(`WS /api/tl/<tab>`,见 `remote/tl.rs`)
    Tl(tl::TlReq),
    /// 对话视图(`WS /api/convo/<tab>`,见 `remote/convo.rs`)
    Convo(convo::ConvoReq),
    /// 有一台没见过的手机想连:电脑上弹「允许 / 拒绝」
    DevicePending(gtree_remote::devices::PendingDevice),
    /// 手机上批准 / 拒绝委派卡片(要窗口,在服务循环里单独处理)
    Delegate { id: String, approve: bool, reply: mpsc::Sender<Result<(), DelegateError>> },
    /// 手机上新开任务(要窗口,同上)
    Task { path: PathBuf, agent: String, prompt: String, reply: mpsc::Sender<Result<String, TaskError>> },
}

struct Adapter {
    tx: async_channel::Sender<Req>,
    name: String,
    next_id: AtomicU64,
    roots: Arc<Mutex<Vec<PathBuf>>>,
}

impl Host for Adapter {
    fn hello(&self) -> Hello {
        Hello { name: self.name.clone(), version: crate::updater::CURRENT_VERSION.to_string(), lang: crate::i18n::lang().code().to_string() }
    }

    fn answer(&self, tab: &str, key: &str, fp: Option<&PromptFp>) -> Result<(), AnswerError> {
        let (reply, rx) = mpsc::channel();
        self.tx.try_send(Req::Answer { tab: tab.into(), key: key.into(), fp: fp.cloned(), reply }).map_err(|_| AnswerError::Failed("closed".into()))?;
        rx.recv_timeout(Duration::from_secs(3)).unwrap_or(Err(AnswerError::Failed("timeout".into())))
    }

    fn file_context(&self, tab: &str) -> Result<FileContext, TermError> {
        let (reply, rx) = mpsc::channel();
        self.tx.try_send(Req::Cwd { tab: tab.into(), reply }).map_err(|_| TermError::NotFound)?;
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Some(cwd)) => Ok(FileContext { cwd, roots: self.roots() }),
            _ => Err(TermError::NotFound),
        }
    }

    fn roots(&self) -> Vec<PathBuf> {
        self.roots.lock().map(|r| r.clone()).unwrap_or_default()
    }

    fn term_attach(&self, tab: &str, out: mpsc::Sender<TermOut>) -> Result<Box<dyn TermConn>, TermError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply, rx) = mpsc::channel();
        self.tx.try_send(Req::Attach { tab: tab.into(), id, out, reply }).map_err(|_| TermError::NotFound)?;
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(true) => Ok(Box::new(Conn { tab: tab.into(), id, tx: self.tx.clone() })),
            _ => Err(TermError::NotFound),
        }
    }

    fn decide_delegate(&self, id: &str, approve: bool) -> Result<(), DelegateError> {
        let (reply, rx) = mpsc::channel();
        self.tx.try_send(Req::Delegate { id: id.into(), approve, reply }).map_err(|_| DelegateError::Failed("closed".into()))?;
        // 批准要开标签,比按一个键慢一点
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or(Err(DelegateError::Failed("timeout".into())))
    }

    fn start_task(&self, path: &Path, agent: &str, prompt: &str) -> Result<String, TaskError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .try_send(Req::Task { path: path.to_path_buf(), agent: agent.into(), prompt: prompt.into(), reply })
            .map_err(|_| TaskError::Failed("closed".into()))?;
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or(Err(TaskError::Failed("timeout".into())))
    }

    fn device_pending(&self, p: &gtree_remote::devices::PendingDevice) {
        let _ = self.tx.try_send(Req::DevicePending(p.clone()));
    }

    fn convo_attach(&self, tab: &str, cursor: Option<gtree_remote::convo::Cursor>, out: mpsc::Sender<Value>) -> Result<Box<dyn gtree_remote::convo::ConvoConn>, TermError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply, rx) = mpsc::channel();
        self.tx.try_send(Req::Convo(convo::ConvoReq::Attach { tab: tab.into(), id, cursor, out, reply })).map_err(|_| TermError::NotFound)?;
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(true) => Ok(Box::new(convo::Conn { tab: tab.into(), id, tx: self.tx.clone() })),
            _ => Err(TermError::NotFound),
        }
    }

    fn timeline_attach(&self, tab: &str, out: mpsc::Sender<Value>) -> Result<Box<dyn gtree_remote::timeline::TlConn>, TermError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply, rx) = mpsc::channel();
        self.tx.try_send(Req::Tl(tl::TlReq::Attach { tab: tab.into(), id, out, reply })).map_err(|_| TermError::NotFound)?;
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(true) => Ok(Box::new(tl::Conn { tab: tab.into(), id, tx: self.tx.clone() })),
            _ => Err(TermError::NotFound),
        }
    }
}

struct Conn {
    tab: String,
    id: u64,
    tx: async_channel::Sender<Req>,
}

impl TermConn for Conn {
    fn input(&self, data: String) {
        let _ = self.tx.try_send(Req::Input { tab: self.tab.clone(), data });
    }
    fn resize(&self, cols: u16, rows: u16) {
        let _ = self.tx.try_send(Req::Resize { tab: self.tab.clone(), id: self.id, cols, rows });
    }
    fn release(&self) {
        let _ = self.tx.try_send(Req::Release { tab: self.tab.clone(), id: self.id });
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let _ = self.tx.try_send(Req::Detach { tab: self.tab.clone(), id: self.id });
    }
}

// ───────────────────────── 界面线程:终端会话 ─────────────────────────

struct Client {
    id: u64,
    out: mpsc::Sender<TermOut>,
    /// 上一次发给它的画面(不含回滚),下一帧和它比
    last: Snapshot,
    title: String,
    exit_sent: bool,
    dead: bool,
}

struct Sess {
    term: WeakEntity<Terminal>,
    clients: Vec<Client>,
    last_gen: u64,
    /// 正在按它的尺寸操作的那个手机
    operating: Option<u64>,
}

fn nohist(mut s: Snapshot) -> Snapshot {
    s.history.clear();
    s
}

fn frame(s: &Snapshot) -> TermOut {
    TermOut::Frame { d: s.full(), cols: s.cols as u16, rows: s.rows.len() as u16 }
}

impl Sess {
    /// 整屏发给所有人(尺寸变了 / 刚接上)
    fn send_full(&mut self, cx: &mut App) {
        let Some(snap) = self.term.read_with(cx, |t, _| t.ansi_snapshot(HISTORY)).ok() else { return };
        for c in &mut self.clients {
            if c.out.send(frame(&snap)).is_err() {
                c.dead = true;
            }
            c.last = nohist(snap.clone());
        }
    }

    fn release(&mut self, cx: &mut App) {
        self.operating = None;
        let _ = self.term.update(cx, |t, cx| t.remote_release(cx));
        self.send_full(cx);
    }
}

/// `waiting`:上一轮扫描时 hook 说在等你的标签(按键前核对画面用,见 `prompt::decide`)。
fn handle_req(
    view: &mut RootView,
    sessions: &mut HashMap<String, Sess>,
    tls: &mut tl::TlState,
    convos: &mut convo::ConvoState,
    waiting: &std::collections::HashSet<String>,
    req: Req,
    cx: &mut Context<RootView>,
) {
    match req {
        Req::Tl(r) => tl::handle(view, tls, r, cx),
        Req::Convo(r) => convo::handle(view, convos, r, cx),
        // 弹提示 / 开标签要窗口,在服务循环里单独处理(见 start_remote_service)
        Req::DevicePending(_) | Req::Delegate { .. } | Req::Task { .. } => {}
        Req::Answer { tab, key, fp, reply } => {
            let r = match view.find_terminal(&tab, cx) {
                // 当场再认一遍屏幕:和手机看到的是同一块提示才按(画面换成下一个授权框时,「按 1」会放行另一条命令)
                Some(t) => t.update(cx, |t, cx| {
                    if t.exited().is_some() {
                        return Err(AnswerError::NotEmbedded);
                    }
                    let bytes = prompt::decide(&t.screen_text(), waiting.contains(&tab), &key, fp.as_ref())?;
                    t.input(bytes, cx);
                    Ok(())
                }),
                None => Err(AnswerError::NotEmbedded),
            };
            if let Err(e) = &r {
                tracing::info!("remote: answer {tab} {key} refused: {e:?}");
            }
            let _ = reply.send(r);
        }
        Req::Attach { tab, id, out, reply } => {
            let Some(t) = view.find_terminal(&tab, cx) else {
                let _ = reply.send(false);
                return;
            };
            let (snap, title) = t.read_with(cx, |t, _| (t.ansi_snapshot(HISTORY), t.title().to_string()));
            let _ = out.send(frame(&snap));
            if !title.is_empty() {
                let _ = out.send(TermOut::Title(title.clone()));
            }
            let sess = sessions.entry(tab).or_insert_with(|| Sess { term: t.downgrade(), clients: Vec::new(), last_gen: 0, operating: None });
            sess.clients.push(Client { id, out, last: nohist(snap), title, exit_sent: false, dead: false });
            let _ = reply.send(true);
        }
        Req::Input { tab, data } => {
            if let Some(s) = sessions.get(&tab) {
                let _ = s.term.update(cx, |t, cx| t.input(data.into_bytes(), cx));
            }
        }
        Req::Resize { tab, id, cols, rows } => {
            if let Some(s) = sessions.get_mut(&tab) {
                let _ = s.term.update(cx, |t, cx| t.remote_resize(cols as usize, rows as usize, cx));
                s.operating = Some(id);
                s.send_full(cx);
            }
        }
        Req::Release { tab, id } => {
            if let Some(s) = sessions.get_mut(&tab) {
                if s.operating == Some(id) {
                    s.release(cx);
                }
            }
        }
        Req::Cwd { tab, reply } => {
            let r = view.find_terminal(&tab, cx).map(|t| t.read(cx).current_dir());
            let _ = reply.send(r);
        }
        Req::Detach { tab, id } => {
            if let Some(s) = sessions.get_mut(&tab) {
                s.clients.retain(|c| c.id != id);
                if s.operating == Some(id) {
                    s.release(cx);
                }
                if s.clients.is_empty() {
                    sessions.remove(&tab);
                }
            }
        }
    }
}

/// 每一拍:谁的终端变了,就算一次快照,和每个手机上次收到的比,只发变了的行。
fn pump(sessions: &mut HashMap<String, Sess>, cx: &mut App) {
    sessions.retain(|_, s| {
        // 终端已经被关掉(标签没了):告诉手机,会话结束
        let Ok((gen, title, exited)) = s.term.read_with(cx, |t, _| (t.generation(), t.title().to_string(), t.exited().is_some())) else {
            for c in &s.clients {
                let _ = c.out.send(TermOut::Exit);
            }
            return false;
        };
        let snap = (gen != s.last_gen).then(|| s.term.read_with(cx, |t, _| t.ansi_snapshot(0)).ok()).flatten();
        s.last_gen = gen;
        for c in &mut s.clients {
            if let Some(snap) = &snap {
                if let Some(d) = snap.diff(&c.last) {
                    c.dead |= c.out.send(TermOut::Frame { d, cols: snap.cols as u16, rows: snap.rows.len() as u16 }).is_err();
                    c.last = snap.clone();
                }
            }
            if title != c.title {
                c.title = title.clone();
                c.dead |= c.out.send(TermOut::Title(title.clone())).is_err();
            }
            if exited && !c.exit_sent {
                c.exit_sent = true;
                c.dead |= c.out.send(TermOut::Exit).is_err();
            }
        }
        // 服务那头已经断了的连接(收不到 Detach 之前先清掉)
        if s.clients.iter().any(|c| c.dead) {
            let gone: Vec<u64> = s.clients.iter().filter(|c| c.dead).map(|c| c.id).collect();
            s.clients.retain(|c| !c.dead);
            if s.operating.is_some_and(|o| gone.contains(&o)) {
                s.release(cx);
            }
        }
        !s.clients.is_empty()
    });
}

// ───────────────────────── agent 状态 JSON ─────────────────────────

/// `/api/agents` 那份 JSON 并上待批准的委派卡片(`delegates`,手机「等你」页显示、可批准 / 拒绝)。
/// 「这个项目总是允许」不给手机:只在电脑上点。
fn with_delegates(v: &Value, cards: &[crate::views::gui_rpc::CardInfo]) -> Value {
    let mut out = v.clone();
    if let Value::Object(m) = &mut out {
        let list: Vec<Value> = cards
            .iter()
            .map(|c| {
                json!({
                    "id": c.id,
                    "kind": c.kind,
                    "from": c.from,
                    "to": c.to,
                    "program": c.program,
                    "line": c.line,
                    "body": c.body,
                    "opens_tab": c.opens_tab,
                    "verified": c.source_verified,
                    "since": c.since,
                })
            })
            .collect();
        m.insert("delegates".into(), Value::Array(list));
    }
    out
}

struct Wt {
    path: PathBuf,
    branch: String,
    main: bool,
}

/// `git worktree list --porcelain`(比 `list_worktrees` 轻得多:不算改动数)。
fn list_wts(root: &std::path::Path) -> Vec<Wt> {
    let Ok(out) = std::process::Command::new("git").arg("-C").arg(root).args(["worktree", "list", "--porcelain"]).output() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut v: Vec<Wt> = Vec::new();
    for l in text.lines() {
        if let Some(p) = l.strip_prefix("worktree ") {
            let main = v.is_empty();
            v.push(Wt { path: PathBuf::from(p), branch: String::new(), main });
        } else if let (Some(b), Some(w)) = (l.strip_prefix("branch "), v.last_mut()) {
            w.branch = b.strip_prefix("refs/heads/").unwrap_or(b).to_string();
        } else if l == "detached" {
            if let Some(w) = v.last_mut() {
                w.branch = "(detached)".into();
            }
        }
    }
    v
}

/// agents JSON 里出现的所有项目根 / worktree 目录。
fn known_roots(v: &Value) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in v["projects"].as_array().into_iter().flatten() {
        out.extend(p["root"].as_str().map(PathBuf::from));
        for w in p["worktrees"].as_array().into_iter().flatten() {
            out.extend(w["path"].as_str().map(PathBuf::from));
        }
    }
    out
}

fn phase_name(p: AgentPhase) -> &'static str {
    match p {
        AgentPhase::Idle => "idle",
        AgentPhase::Working => "working",
        AgentPhase::Tool => "tool",
        AgentPhase::Waiting => "waiting",
        AgentPhase::Error => "error",
    }
}

/// 在等你的会话:授权 / 提问 / 做完一轮等下一句。选项、命令不在这里猜:扫描结果回到界面线程后,
/// 从那个终端此刻的画面里认(`prompt::enrich`),认不出就不给选项。
fn waiting_json(detail: &str) -> Value {
    let text = crate::i18n::agent_detail(detail);
    if detail == gtree_core::agent::IDLE_WAIT_MESSAGE {
        return json!({ "kind": "idle", "text": text });
    }
    if detail == "在问你" {
        return json!({ "kind": "question", "text": text });
    }
    json!({ "kind": "permission", "text": text })
}

fn agent_json(st: &gtree_core::AgentState, now: i64) -> Value {
    let phase = st.effective_phase(now);
    let mut v = json!({
        "id": st.session,
        "tab": st.tab,
        "agent": st.agent,
        "phase": phase_name(phase),
        "detail": crate::i18n::agent_detail(&st.detail),
        "prompt": st.prompt,
        // waiting 时是开始等的时刻(状态一进 Waiting 就不再刷新,见 agent.rs)
        "updated_at": st.updated_at,
    });
    if phase == AgentPhase::Waiting {
        v["waiting"] = waiting_json(&st.detail);
    }
    if let Some(i) = st.interruption.as_ref().filter(|_| phase == AgentPhase::Error) {
        v["stop"] = stop_json(i, now);
    }
    v
}

/// 被迫停下(额度用完、断网……):原因、几点恢复、界面语言的那一句和「怎么办」,以及推送用的键和正文
/// (断网不推;额度用完的停下时一条、到点恢复时一条)。见 `views/stopped.rs`。
fn stop_json(i: &gtree_core::Interruption, now: i64) -> Value {
    use crate::views::stopped;
    let mut v = json!({
        "kind": serde_json::to_value(i.kind).unwrap_or(Value::Null),
        "resets_at": i.resets_at,
        "at": i.at,
        "tag": stopped::tag(i),
        "text": stopped::subtitle(i, now),
        "advice": stopped::advice(i),
        "urgent": stopped::urgent(i, now),
    });
    if stopped::notifies(i) {
        let recovered = i.kind == gtree_core::InterruptKind::UsageLimit && i.resets_at.is_some_and(|r| r <= now);
        let (key, body) = if recovered {
            (format!("r:{}", i.resets_at.unwrap_or(0)), crate::i18n::t().stop.recovered.to_string())
        } else {
            (format!("s:{}", i.at), format!("{}\n{}", stopped::subtitle(i, now), stopped::advice(i)))
        };
        v["push_key"] = json!(key);
        v["push_body"] = json!(body);
    }
    v
}

/// 在后台线程跑:所有项目 → worktree → 会话。`wt_cache` 里的 worktree 列表 30 秒才重读。
fn build_agents(roots: &[(PathBuf, String)], wt_cache: &mut HashMap<PathBuf, (Instant, Vec<Wt>)>) -> Value {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut projects = Vec::new();
    for (root, name) in roots {
        let common = root.join(".git");
        if !common.is_dir() {
            continue;
        }
        let stale = wt_cache.get(root).is_none_or(|(t, _)| t.elapsed() > Duration::from_secs(30));
        if stale {
            wt_cache.insert(root.clone(), (Instant::now(), list_wts(root)));
        }
        let wts = &wt_cache[root].1;
        // 状态文件由界面的 agent_watch 统一扫(2 秒一轮,签名没变不解析),这里取它最近一轮的;没扫到才自己读
        let sessions: Vec<gtree_core::AgentState> = crate::views::agent_watch::sessions_snapshot(root)
            .unwrap_or_else(|| gtree_core::agent::load_sessions(&common))
            .into_iter()
            .filter(|s| !gtree_core::worktree::is_ai_temp_path(&s.workdir))
            .collect();
        let mut used = vec![false; sessions.len()];
        let mut worktrees: Vec<Value> = Vec::new();
        let entry = |path: &PathBuf, branch: &str, main: bool, used: &mut Vec<bool>| {
            let mut agents: Vec<&gtree_core::AgentState> = Vec::new();
            for (i, s) in sessions.iter().enumerate() {
                if same_path(&s.workdir, path) {
                    used[i] = true;
                    agents.push(s);
                }
            }
            agents.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
            // 「最近有动静」:这条线上 agent 最后一次更新(手机新开任务时按它排、默认选,见 mobile.md 1b);没有过就不给
            let active_at = agents.first().map(|s| s.updated_at);
            json!({
                "name": if main { name.clone() } else { path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() },
                "branch": branch,
                "path": path,
                "main": main,
                "active_at": active_at,
                "agents": agents.iter().map(|s| agent_json(s, now)).collect::<Vec<_>>(),
            })
        };
        // AI 临时 worktree(`.claude/worktrees/agent-*` 这类)不给手机:它们用完即删,也不该在上面新开任务
        for w in wts.iter().filter(|w| !gtree_core::worktree::is_ai_temp_path(&w.path)) {
            worktrees.push(entry(&w.path, &w.branch, w.main, &mut used));
        }
        // git 没列出来的目录(子目录里开的会话)
        let mut seen: Vec<PathBuf> = Vec::new();
        for (i, s) in sessions.iter().enumerate() {
            if !used[i] && !seen.iter().any(|p| same_path(p, &s.workdir)) {
                seen.push(s.workdir.clone());
                worktrees.push(entry(&s.workdir, "", false, &mut used));
            }
        }
        projects.push(json!({ "name": name, "root": root, "worktrees": worktrees }));
    }
    projects.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    json!({ "projects": projects, "starters": starters() })
}

/// 手机上「新任务」能选哪几个 agent:这台电脑上装了、能开标签交代任务的(和委派同一个口径)。
fn starters() -> Value {
    let reg = crate::agent_providers::init_registry();
    let list: Vec<Value> = reg
        .all()
        .into_iter()
        .filter(|p| p.supports_delegation() && (p.always_visible() || p.is_detected()))
        .map(|p| json!({ "id": p.id(), "name": p.name() }))
        .collect();
    Value::Array(list)
}

// ───────────────────────── RootView 一侧 ─────────────────────────

impl RootView {
    /// 启动常驻的手机服务循环(RootView 建好时调一次)。
    pub(crate) fn start_remote_service(window: &mut Window, cx: &mut Context<Self>) {
        init(cx);
        let Some(rx) = cx.global_mut::<RemoteState>().rx.take() else { return };
        // 设置里的「中继地址」「注册密钥」输入框:回车 / 失焦时生效
        let st_t = &crate::i18n::t().settings;
        let url_input = cx.new(|cx| gpui_component::input::InputState::new(window, cx).placeholder(st_t.remote_relay_ph).default_value(relay_url()));
        let key_input = cx.new(|cx| gpui_component::input::InputState::new(window, cx).placeholder(st_t.remote_relay_key_ph).masked(true).default_value(relay_key()));
        for input in [url_input.clone(), key_input.clone()] {
            cx.subscribe(&input, |_this, _input, ev: &gpui_component::input::InputEvent, cx| {
                if matches!(ev, gpui_component::input::InputEvent::PressEnter { .. } | gpui_component::input::InputEvent::Blur) {
                    let (u, k) = {
                        let st = cx.global::<RemoteState>();
                        match (&st.relay_input, &st.key_input) {
                            (Some(u), Some(k)) => (u.read(cx).value().to_string(), k.read(cx).value().to_string()),
                            _ => return,
                        }
                    };
                    set_relay(u, k, cx);
                }
            })
            .detach();
        }
        let st = cx.global_mut::<RemoteState>();
        st.relay_input = Some(url_input);
        st.key_input = Some(key_input);
        cx.spawn_in(window, async move |this, cx| {
            let mut sessions: HashMap<String, Sess> = HashMap::new();
            let mut tls = tl::TlState::default();
            let mut convos = convo::ConvoState::default();
            let mut roots: Vec<(PathBuf, String)> = Vec::new();
            let mut roots_at: Option<Instant> = None;
            let mut agents_at: Option<Instant> = None;
            let (atx, arx) = mpsc::channel::<(Vec<(PathBuf, String)>, Value)>();
            let mut inflight = false;
            let mut last_relay: Option<TunnelStatus> = None;
            let wt_cache = Arc::new(std::sync::Mutex::new(HashMap::<PathBuf, (Instant, Vec<Wt>)>::new()));
            // 手机刚按过键的一小段时间里拍子加快(8ms):回显、菜单变化马上推回去
            let mut fast_until: Option<Instant> = None;
            // 推送:同一件事只推一次(见 gtree_remote::notify)
            let mut notifier = gtree_remote::notify::Notifier::default();
            // 上一轮扫描时在等你的标签(按键前核对用)
            let mut waiting_tabs: std::collections::HashSet<String> = Default::default();
            // 上一轮扫描的 agent 状态(委派卡片一变就并上最新的卡片重推)和当时的卡片 id
            let mut last_agents = json!({ "projects": [] });
            let mut card_sig = String::new();
            // 局域网地址变了要重新绑(每 10 秒在后台看一眼)
            let mut lan_at = Instant::now();
            let (ltx, lrx) = mpsc::channel::<Option<Ipv4Addr>>();
            loop {
                let Ok(on) = this.update(cx, |_, cx| running(cx)) else { break };
                let fast = fast_until.is_some_and(|t| Instant::now() < t);
                let ms = if !on { 1000 } else if fast { 8 } else if sessions.is_empty() && !tls.active() && !convos.active() { 100 } else { 33 };
                // 拍子到了或者来了请求,谁先到算谁:按键不用等下一拍
                let first = if on { race_req(cx.background_executor().timer(Duration::from_millis(ms)), &rx).await } else {
                    cx.background_executor().timer(Duration::from_millis(ms)).await;
                    None
                };
                if !on {
                    // 关了:放掉所有会话(手机占着的尺寸还给桌面),丢掉没处理的请求
                    if !sessions.is_empty() || tls.active() {
                        let _ = this.update(cx, |_, cx| {
                            for s in sessions.values_mut() {
                                s.release(cx);
                            }
                            tls.release_all(cx);
                        });
                        sessions.clear();
                        convos = convo::ConvoState::default();
                    }
                    while rx.try_recv().is_ok() {}
                    continue;
                }
                let mut reqs: Vec<Req> = first.into_iter().collect();
                while let Ok(r) = rx.try_recv() {
                    reqs.push(r);
                }
                if reqs.iter().any(|r| matches!(r, Req::Input { .. } | Req::Tl(tl::TlReq::Msg { .. }) | Req::Convo(convo::ConvoReq::Msg { .. }))) {
                    fast_until = Some(Instant::now() + Duration::from_millis(400));
                }
                for r in &reqs {
                    match r {
                        Req::DevicePending(p) => {
                            let p = p.clone();
                            // 异步任务里推通知要走窗口句柄(见 CLAUDE.md「异步任务里要 push_notification」那条)
                            let _ = cx.update(|window, cx| pairing_prompt(p, window, cx));
                        }
                        // 手机上批准 / 拒绝委派:和电脑上点同一条路(护栏照查),卡片已经不在了回 Gone
                        Req::Delegate { id, approve, reply } => {
                            let ok = this.update_in(cx, |v, window, cx| v.rpc_decide_remote(id, *approve, window, cx)).unwrap_or(false);
                            let _ = reply.send(if ok { Ok(()) } else { Err(DelegateError::Gone) });
                        }
                        Req::Task { path, agent, prompt, reply } => {
                            let r = this.update_in(cx, |v, window, cx| v.remote_start_task(path, agent, prompt, window, cx)).unwrap_or(Err(TaskError::Failed("closed".into())));
                            let _ = reply.send(r);
                        }
                        _ => {}
                    }
                }
                // 委派卡片变了(新弹出、电脑 / 手机上处理掉、发起方不等了):马上推给手机,不等下一轮 agent 扫描
                if let Ok(cards) = this.update(cx, |v, cx| v.rpc_cards(cx)) {
                    let sig: Vec<&str> = cards.iter().map(|c| c.id.as_str()).collect();
                    if sig.join(",") != card_sig {
                        card_sig = sig.join(",");
                        let _ = this.update(cx, |_, cx| {
                            if let Some(s) = cx.try_global::<RemoteState>().and_then(|st| st.server.as_ref()) {
                                s.set_agents(with_delegates(&last_agents, &cards));
                            }
                        });
                    }
                }
                // 需要的话开一轮 agent 状态扫描(后台),结果下一拍收
                let want_scan = !inflight && agents_at.is_none_or(|t| t.elapsed() > Duration::from_millis(1500));
                let opened = if want_scan {
                    this.update(cx, |this, cx| this.workspaces.iter().map(|w| (w.read(cx).root.clone(), w.read(cx).root_name())).collect::<Vec<_>>()).ok()
                } else {
                    None
                };
                let r = this.update(cx, |this, cx| {
                    for r in reqs {
                        handle_req(this, &mut sessions, &mut tls, &mut convos, &waiting_tabs, r, cx);
                    }
                    pump(&mut sessions, cx);
                    tl::pump(this, &mut tls, cx);
                    convo::pump(this, &mut convos, cx);
                    let n = cx.try_global::<RemoteState>().and_then(|s| s.server.as_ref().map(|s| s.activity().ws)).unwrap_or(0);
                    if cx.global::<RemoteState>().phones != n {
                        cx.global_mut::<RemoteState>().phones = n;
                        cx.notify();
                        cx.refresh_windows();
                    }
                    // 中继连接状态变了(状态栏、设置里显示)
                    let rs = relay_status(cx);
                    if sync_relay_pages(cx) {
                        cx.notify();
                        cx.refresh_windows();
                    }
                    if rs != last_relay {
                        tracing::info!("remote: relay status {rs:?}");
                        last_relay = rs;
                        cx.notify();
                        cx.refresh_windows();
                    }
                });
                if r.is_err() {
                    break;
                }
                if on && lan_at.elapsed() > Duration::from_secs(10) {
                    lan_at = Instant::now();
                    let ltx = ltx.clone();
                    cx.background_executor().spawn(async move { ltx.send(gtree_remote::net::lan_ip()).ok() }).detach();
                }
                if let Ok(now) = lrx.try_recv() {
                    let _ = this.update(cx, |_, cx| {
                        if lan_changed(cx, now) {
                            tracing::info!(?now, "remote: LAN address changed, rebinding");
                            apply(cx);
                        }
                    });
                }
                if let Ok((r, mut v)) = arx.try_recv() {
                    inflight = false;
                    roots = r;
                    let known = known_roots(&v);
                    let _ = this.update(cx, |this, cx| {
                        let cards = this.rpc_cards(cx);
                        // 授权提示的选项和命令从终端画面认(只读在等你的那几个终端的当前一屏)
                        waiting_tabs = prompt::enrich(&mut v, |tab| {
                            this.find_terminal(tab, cx).map(|t| t.read(cx)).filter(|t| t.exited().is_none()).map(|t| t.screen_text())
                        });
                        let mut items = gtree_remote::notify::waiting_items(&v);
                        // agent 被迫停下(额度用完、要重新登录……;断网不推)
                        items.extend(gtree_remote::notify::stop_items(&v));
                        if let Some(st) = cx.try_global::<RemoteState>() {
                            if let Ok(mut r) = st.roots.lock() {
                                *r = known;
                            }
                            if let Some(s) = st.server.as_ref() {
                                s.set_agents(with_delegates(&v, &cards));
                            }
                        }
                        card_sig = cards.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(",");
                        last_agents = v;
                        // 委派卡片等你批准,也算「在等你」;点推送直达那张卡(手机上委派卡的 id 是 `d:<卡片 id>`)。
                        // 卡片里那句「谁、要在哪、做什么」不进推送(推送只说「委派待批」)
                        for c in cards {
                            items.push(gtree_remote::notify::Item {
                                key: format!("d:{}", c.id),
                                card: format!("d:{}", c.id),
                                tab: String::new(),
                                kind: "delegate".into(),
                                place: String::new(),
                                body: String::new(),
                            });
                        }
                        let fresh = notifier.fresh(&items);
                        if !fresh.is_empty() {
                            send_pushes(fresh, cx);
                        }
                    });
                }
                if let Some(opened) = opened {
                    agents_at = Some(Instant::now());
                    inflight = true;
                    let reload = roots_at.is_none_or(|t| t.elapsed() > Duration::from_secs(30));
                    if reload {
                        roots_at = Some(Instant::now());
                    }
                    let known = std::mem::take(&mut roots);
                    let (atx, cache) = (atx.clone(), wt_cache.clone());
                    cx.background_executor()
                        .spawn(async move {
                            let mut roots: Vec<(PathBuf, String)> = if reload {
                                gtree_net::ledger::Ledger::open_default()
                                    .and_then(|l| l.projects())
                                    .map(|ps| ps.into_iter().map(|p| (p.root, p.name)).filter(|(r, _)| r.exists()).collect())
                                    .unwrap_or_default()
                            } else {
                                known
                            };
                            for (r, name) in opened {
                                match roots.iter_mut().find(|(x, _)| same_path(x, &r)) {
                                    Some(e) => e.1 = name,
                                    None => roots.push((r, name)),
                                }
                            }
                            let v = build_agents(&roots, &mut cache.lock().unwrap());
                            let _ = atx.send((roots, v));
                        })
                        .detach();
                }
            }
        })
        .detach();
    }
}

impl RootView {
    /// 所有正在跑的内嵌终端:(标签记号, 终端, 是不是只有 shell)。时间线要对每个都持续收行。
    pub(crate) fn all_terminals(&self, cx: &App) -> Vec<(String, Entity<Terminal>, bool)> {
        self.ai_terminals
            .values()
            .flat_map(|w| w.tabs.iter())
            .filter_map(|t| match t {
                crate::views::ai_terminal::AiTerminal::Running(v, _) => Some((t.id().to_string(), v.read(cx).terminal().clone(), t.agent_kind() == "shell")),
                _ => None,
            })
            .collect()
    }
}

/// 等定时器或者等来一个请求,谁先到算谁(手写的 select,不为它加依赖)。
async fn race_req(timer: impl std::future::Future<Output = ()>, rx: &async_channel::Receiver<Req>) -> Option<Req> {
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context as TaskCx, Poll};
    struct Race<'a> {
        timer: Pin<Box<dyn Future<Output = ()> + 'a>>,
        recv: Pin<Box<dyn Future<Output = Result<Req, async_channel::RecvError>> + 'a>>,
    }
    impl Future for Race<'_> {
        type Output = Option<Req>;
        fn poll(mut self: Pin<&mut Self>, cx: &mut TaskCx<'_>) -> Poll<Option<Req>> {
            if let Poll::Ready(r) = self.recv.as_mut().poll(cx) {
                return Poll::Ready(r.ok());
            }
            if self.timer.as_mut().poll(cx).is_ready() {
                return Poll::Ready(None);
            }
            Poll::Pending
        }
    }
    Race { timer: Box::pin(timer), recv: Box::pin(rx.recv()) }.await
}

// ───────────────────────── 推送 ─────────────────────────

/// 新进入「在等你」的几件事:推给开了推送、又没开着在看的手机。网页走 Web Push(电脑直接发),iOS App 走推送转发服务
/// (内容用手机给的推送密钥加密、电脑身份签名,见 `gtree_remote::apns`)。发送是阻塞的网络请求,放在自己的线程里;
/// 一台手机失败(超时、转发服务出错)只记一行日志,不影响别的手机。
fn send_pushes(items: Vec<gtree_remote::notify::Item>, cx: &App) {
    use gtree_remote::apns::{self, ApnsError};
    use gtree_remote::notify::Via;
    use gtree_remote::push::{self, PushError};
    let Some(st) = cx.try_global::<RemoteState>() else { return };
    let Some(server) = st.server.as_ref() else { return };
    let (vapid, host_key) = (st.vapid.clone(), st.host_key.clone());
    let targets = gtree_remote::notify::targets(&st.devices.list(), &server.foreground(), gtree_remote::devices::now());
    if targets.is_empty() {
        return;
    }
    let s = &crate::i18n::t().settings;
    // 推送里只说谁在等你、等什么;命令 / 问题 / 委派内容一律不带(经推送服务器、显示在锁屏上),点开在「等你」页看
    let texts = gtree_remote::notify::PushTexts { permission: s.push_title_permission, question: s.push_title_question, delegate: s.push_title_delegate, body: s.push_body };
    let msgs: Vec<(Vec<u8>, String)> = items.iter().map(|it| gtree_remote::notify::payload(it, &texts)).collect();
    let devices = st.devices.clone();
    let spawned = std::thread::Builder::new().name("gtree-push".into()).spawn(move || {
        for t in &targets {
            let id = &t.id[..6.min(t.id.len())];
            match &t.via {
                Via::Web(sub) => {
                    let Some(vapid) = vapid.as_ref() else { continue };
                    for (payload, topic) in &msgs {
                        let opt = push::Options { topic: Some(topic.clone()), ..Default::default() };
                        match push::send(vapid, sub, payload, &opt) {
                            Ok(()) => tracing::info!("remote: push sent to device {id}…"),
                            Err(PushError::Gone) => {
                                // 手机上关了通知 / 清了网站数据:这条订阅作废
                                tracing::info!("remote: push subscription gone for device {id}…");
                                devices.drop_push(&t.id, &sub.endpoint);
                                break;
                            }
                            Err(e) => tracing::warn!("remote: push to device {id}… failed: {e}"),
                        }
                    }
                }
                Via::App(reg) => {
                    let Some(host_key) = host_key.as_ref() else { continue };
                    for (payload, topic) in &msgs {
                        match apns::send(host_key, reg, payload, topic) {
                            Ok(()) => tracing::info!("remote: app push sent to device {id}…"),
                            Err(ApnsError::Gone) => {
                                // 票过期 / 设备令牌作废(App 删了、关了通知):删掉这张票,手机下次连上会重新注册
                                tracing::info!("remote: app push ticket gone for device {id}…");
                                devices.drop_apns(&t.id, &reg.ticket);
                                break;
                            }
                            // 连不上转发服务:这台手机剩下的也别再一条条等超时了
                            Err(e @ ApnsError::Io(_)) => {
                                tracing::warn!("remote: app push to device {id}… failed: {e}");
                                break;
                            }
                            Err(e) => tracing::warn!("remote: app push to device {id}… failed: {e}"),
                        }
                    }
                }
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!("remote: push thread: {e}");
    }
}

/// 设置里「停掉推送」:电脑不再给这台手机推(手机上开关随之显示为关,想要再在手机上打开)。
pub(crate) fn set_device_task(id: &str, on: bool, cx: &mut App) {
    init(cx);
    cx.global::<RemoteState>().devices.set_can_task(id, on);
    cx.refresh_windows();
}

pub(crate) fn stop_push(id: &str, cx: &mut App) {
    init(cx);
    let devices = &cx.global::<RemoteState>().devices;
    devices.set_push(id, None);
    devices.set_apns(id, None);
    cx.refresh_windows();
}

// ───────────────────────── 设备配对 ─────────────────────────

/// 通知的类型标记(按设备 id 区分,点了允许 / 拒绝、过期都按它收起)
struct PairPrompt;

fn via_label(via: &str) -> &'static str {
    let s = &crate::i18n::t().settings;
    match via {
        "tailscale" => s.remote_via_ts,
        "relay" => s.remote_via_relay,
        _ => s.remote_via_lan,
    }
}

/// 新手机想连:记进待确认,弹一个不会自己消失的通知(允许 / 拒绝);2 分钟后核心库那边作废,这里也收起。
fn pairing_prompt(p: gtree_remote::devices::PendingDevice, window: &mut Window, cx: &mut App) {
    // 调试版端到端验证:`GTREE_DEBUG_ALLOW_DEVICES=1` 自动允许(只在调试版;配临时 HOME 用,别在真机器的设备表上开)
    if cfg!(debug_assertions) && std::env::var("GTREE_DEBUG_ALLOW_DEVICES").is_ok_and(|v| v == "1") {
        tracing::info!(id = %p.id, "remote-debug auto-allow device");
        decide_device(&p, true, window, cx);
        return;
    }
    use gpui_component::button::{Button, ButtonVariants};
    use gpui_component::notification::Notification;
    use gpui_component::Sizable;
    use gpui_component::WindowExt;
    init(cx);
    {
        let st = cx.global_mut::<RemoteState>();
        st.pending.retain(|(q, _)| q.id != p.id);
        st.pending.push((p.clone(), Instant::now()));
    }
    let s = &crate::i18n::t().settings;
    let key = SharedString::from(p.id.clone());
    let body = (s.remote_pair_body)(&p.name, via_label(&p.via));
    // 新手机的校验码由这次连接的握手派生(每次连接都不同,手机重连后核心库会带着新码再调一次这里,通知原地换掉)
    let check = (s.remote_pair_check)(&p.check);
    let pd = p.clone();
    let note = Notification::new()
        .id1::<PairPrompt>(key.clone())
        .title(s.remote_pair_title)
        .autohide(false)
        .content(move |_, _, _| {
            let (allow, deny) = (pd.clone(), pd.clone());
            gpui_component::v_flex()
                .gap_2()
                .child(div().text_sm().child(body.clone()))
                .child(div().text_lg().font_weight(gpui::FontWeight::BOLD).child(check.clone()))
                .child(div().text_xs().child(crate::i18n::t().settings.remote_pair_check_hint))
                .child(
                    gpui_component::h_flex()
                        .gap_2()
                        .child(
                            Button::new("pair-allow")
                                .small()
                                .primary()
                                .label(crate::i18n::t().settings.remote_pair_allow)
                                .on_click(move |_, window, cx| decide_device(&allow, true, window, cx)),
                        )
                        .child(
                            Button::new("pair-deny")
                                .small()
                                .label(crate::i18n::t().settings.remote_pair_deny)
                                .on_click(move |_, window, cx| decide_device(&deny, false, window, cx)),
                        ),
                )
                .into_any_element()
        });
    // 同一台手机重连换了校验码:先收起旧的那条,免得两条并排
    window.remove_notification1::<PairPrompt>(key.clone(), cx);
    window.push_notification(note, cx);
    cx.refresh_windows();
    // 过期收起(核心库那边 2 分钟后作废,再来会重新弹)
    let id = p.id.clone();
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(gtree_remote::devices::PENDING_TTL)).await;
        let _ = cx.update(|cx| {
            if let Some(st) = cx.try_global::<RemoteState>() {
                if !st.pending.iter().any(|(q, _)| q.id == id) {
                    return;
                }
            }
            cx.global_mut::<RemoteState>().pending.retain(|(q, _)| q.id != id);
            let _ = cx.update_window(handle, |_, window, cx| window.remove_notification1::<PairPrompt>(SharedString::from(id.clone()), cx));
            cx.refresh_windows();
        });
    })
    .detach();
}

/// 电脑上点了「允许」/「拒绝」(通知里、设置里同一条路)。
pub(crate) fn decide_device(p: &gtree_remote::devices::PendingDevice, allow: bool, window: &mut Window, cx: &mut App) {
    use gpui_component::WindowExt;
    init(cx);
    let st = cx.global_mut::<RemoteState>();
    if allow {
        st.devices.allow(&p.id, &p.name, &p.via);
    } else {
        st.devices.deny(&p.id);
    }
    st.pending.retain(|(q, _)| q.id != p.id);
    tracing::info!("remote: device {} {}", p.name, if allow { "allowed" } else { "denied" });
    window.remove_notification1::<PairPrompt>(SharedString::from(p.id.clone()), cx);
    cx.refresh_windows();
}

/// 设置里「移除」:立刻断开它的所有连接,下次要重新配对。
pub(crate) fn remove_device(id: &str, cx: &mut App) {
    init(cx);
    cx.global::<RemoteState>().devices.remove(id);
    cx.refresh_windows();
}

/// 设置里显示的:允许过的设备 + 还在等确认的。
pub(crate) fn device_rows(cx: &App) -> (Vec<gtree_remote::devices::Device>, Vec<gtree_remote::devices::PendingDevice>) {
    let Some(st) = cx.try_global::<RemoteState>() else { return (Vec::new(), Vec::new()) };
    let ttl = Duration::from_secs(gtree_remote::devices::PENDING_TTL);
    (st.devices.list(), st.pending.iter().filter(|(_, t)| t.elapsed() < ttl).map(|(p, _)| p.clone()).collect())
}

/// 旧手机(没签名)过渡期还剩几天(0 = 已过;None = 没起算)。设置里的设备行写「旧版 · 还剩 N 天」。
pub(crate) fn legacy_days_left(cx: &App) -> Option<u64> {
    cx.try_global::<RemoteState>().and_then(|st| st.devices.legacy_days_left())
}

pub(crate) fn device_via_label(via: &str) -> &'static str {
    via_label(via)
}

#[cfg(test)]
mod delegate_json_tests {
    use super::with_delegates;
    use crate::views::gui_rpc::CardInfo;
    use serde_json::json;

    /// 委派卡片并进 agent 状态:原有的项目不动;手机拿到的字段里没有「总是允许」(只在电脑上给)。
    #[test]
    fn 委派卡片并进_agents() {
        let v = json!({ "projects": [{ "name": "p" }] });
        let card = CardInfo {
            id: "abc".into(),
            kind: "open",
            from: "gtree / main".into(),
            to: "web / fix".into(),
            program: "Claude Code".into(),
            since: 100,
            line: "l".into(),
            body: "做这个".into(),
            opens_tab: true,
            source_verified: false,
        };
        let out = with_delegates(&v, &[card]);
        assert_eq!(out["projects"], v["projects"]);
        let d = &out["delegates"][0];
        assert_eq!((d["id"].as_str(), d["kind"].as_str(), d["to"].as_str(), d["verified"].as_bool()), (Some("abc"), Some("open"), Some("web / fix"), Some(false)));
        assert!(d.as_object().unwrap().keys().all(|k| !k.contains("always") && !k.contains("trust")));
        assert_eq!(with_delegates(&v, &[])["delegates"], json!([]));
    }
}

#[cfg(test)]
mod relay_qr_tests {
    use super::relay_entry_url;

    /// 中继二维码格式(安全审查 H1):新中继(托管手机网页)用 `/?r=`;旧中继 / 还没读到 `/healthz` 用旧格式(新中继上也会被 302 过去)。
    #[test]
    fn 按中继能力选二维码格式() {
        let (old, new) = ("https://r.example/c/T/#k=C", "https://r.example/?r=T#k=C");
        assert_eq!(relay_entry_url(old, new, None), old);
        assert_eq!(relay_entry_url(old, new, Some(0)), old);
        assert_eq!(relay_entry_url(old, new, Some(1)), new);
        assert_eq!(relay_entry_url(old, new, Some(2)), new);
    }
}

#[cfg(test)]
mod method_tests {
    use super::{resolve_methods, Method};
    use Method::*;

    #[test]
    fn 新偏好_几种可以同时开() {
        assert_eq!(resolve_methods(Some("lan,relay"), Some("tailscale"), [false; 3], false, false), vec![Lan, Relay]);
        assert_eq!(resolve_methods(Some("relay, lan,tailscale"), None, [false; 3], false, false), vec![Lan, Tailscale, Relay]);
        // 空串 = 全关(不退回老偏好)
        assert_eq!(resolve_methods(Some(""), Some("lan"), [true; 3], false, false), vec![]);
        assert_eq!(resolve_methods(Some("lan,bogus"), None, [false; 3], false, false), vec![Lan]);
    }

    #[test]
    fn 迁移_三选一选了哪种就开哪种() {
        assert_eq!(resolve_methods(None, Some("tailscale"), [true, true, true], false, false), vec![Tailscale]);
        assert_eq!(resolve_methods(None, Some("relay"), [false; 3], false, false), vec![Relay]);
        assert_eq!(resolve_methods(None, Some("off"), [true, true, true], false, false), vec![]);
    }

    #[test]
    fn 迁移_更老的三个开关开了几个就开几个() {
        assert_eq!(resolve_methods(None, None, [true, false, true], false, false), vec![Lan, Relay]);
        assert_eq!(resolve_methods(None, None, [false; 3], false, false), vec![]);
    }

    #[test]
    fn debug_env() {
        // 给了中继地址:加上中继
        assert_eq!(resolve_methods(Some("lan"), None, [false; 3], true, false), vec![Lan, Relay]);
        // GTREE_REMOTE=1 只在全关时顶上局域网
        assert_eq!(resolve_methods(Some(""), None, [false; 3], false, true), vec![Lan]);
        assert_eq!(resolve_methods(Some("tailscale"), None, [false; 3], false, true), vec![Tailscale]);
    }
}

#[cfg(test)]
mod link_tests {
    use super::links::*;

    fn parts<'a>(relay: Option<&'a str>) -> Parts<'a> {
        Parts { code: "c0de", fp: "f1f2", lan: Some("192.168.1.5:17353".parse().unwrap()), ts: Some("100.101.2.3:17353".parse().unwrap()), relay }
    }

    #[test]
    fn app_链接带上所有路线() {
        assert_eq!(
            app_link(&parts(Some("https://relay.dobbylab.com"))),
            "gtree://pair?k=c0de&v=2&h=f1f2&lan=192.168.1.5:17353&ts=100.101.2.3:17353&relay=relay.dobbylab.com"
        );
        // 自建的 http 中继写完整地址(编码后)
        assert!(app_link(&parts(Some("http://10.0.0.2:8787"))).ends_with("&relay=http:%2F%2F10.0.0.2:8787"));
        let none = Parts { code: "c", fp: "f", lan: None, ts: None, relay: None };
        assert_eq!(app_link(&none), "gtree://pair?k=c&v=2&h=f");
    }

    #[test]
    fn 网页链接_连接码和路线都在井号后面() {
        let w = web_link("https://relay.dobbylab.com/?r=TOK#k=c0de", &parts(Some("https://relay.dobbylab.com")));
        assert_eq!(w, "https://relay.dobbylab.com/?r=TOK#k=c0de&v=2&h=f1f2&lan=192.168.1.5:17353&ts=100.101.2.3:17353&relay=relay.dobbylab.com");
        let (before, after) = w.split_once('#').unwrap();
        assert!(!before.contains("c0de") && !before.contains("192.168"), "连接码 / 地址不进服务器能看到的部分");
        assert!(after.starts_with("k=c0de&"), "老网页只认 #k=,它要在最前");
        assert_eq!(web_link("", &parts(None)), "");
    }

    #[test]
    fn state_里的路线() {
        let r = routes(&parts(Some("https://relay.dobbylab.com/")), "TOK");
        let got: Vec<(String, String)> = r.iter().map(|v| (v["kind"].as_str().unwrap().into(), v["base"].as_str().unwrap().into())).collect();
        assert_eq!(
            got,
            vec![
                ("lan".into(), "http://192.168.1.5:17353".into()),
                ("tailscale".into(), "http://100.101.2.3:17353".into()),
                ("relay".into(), "https://relay.dobbylab.com/c/TOK".into())
            ]
        );
    }
}

#[cfg(test)]
mod lan_rebind_tests {
    use super::lan_rebind_needed;
    use std::net::Ipv4Addr;

    /// 默认路由走 Tailscale:`start` 把它滤掉、记成「没有局域网地址」;之后每 10 秒探到的还是它,不能当成「刚连上网」重启服务。
    #[test]
    fn 局域网地址就是_tailscale_地址时不重绑() {
        let ts = Some(Ipv4Addr::new(100, 64, 0, 7));
        assert!(!lan_rebind_needed(None, ts, ts, true));
        // 真换了 Wi-Fi、拿到局域网地址:照常重绑
        let lan = Some(Ipv4Addr::new(192, 168, 1, 9));
        assert!(lan_rebind_needed(None, lan, ts, true));
        assert!(lan_rebind_needed(Some(Ipv4Addr::new(192, 168, 1, 8)), lan, ts, false));
        assert!(!lan_rebind_needed(lan, lan, ts, false));
        // 绑着局域网、默认路由切到 Tailscale:不算换地址(滤掉后是 None)
        assert!(!lan_rebind_needed(lan, ts, ts, false));
    }
}
