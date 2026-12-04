//! `/__e2e__`:一条 WS 里走握手和加密帧,解密出的 req / ws 回环给自己的接口处理(见 e2e.rs 和 docs/mobile.md)。
//!
//! 帧内 JSON(明文,经 `e2e::Channel` 加密后作为 WS 二进制消息):
//! ```text
//! 手机→电脑  {t:"hello", device, name, proto, min, key?, sig?, ns?}   握手完成后的第一帧,设备配对在这条通道里做。
//!            新手机(proto ≥ 3)带 key / sig / ns:Ed25519 对这次握手签名(见 ident.rs),电脑验过才认;签名不对回
//!            `{t:"error", error:"bad_signature"}` 断开。不带的是旧手机,过渡期照旧按 device 认(设置里标「旧版」)
//!            {t:"req", id, method, path, headers?, body?(base64)}
//!            {t:"wsopen", id, path} / {t:"ws", id, d(文本) | b(base64)} / {t:"wsclose", id}
//! 电脑→手机  {t:"state", state:"allowed"|"pending"|"denied"|"limited", check?, host?, routes?}   hello 的回应,之后状态变了再推;
//!            host = {key, sig}:电脑对这次握手的签名(proto ≥ 4,见 ident.rs「电脑身份」);routes = 这台电脑开着的所有路线
//!            `[{kind, base}]`,只在 allowed 时带;
//!            pending 时带配对校验码 check(4 位数,电脑上的提示里显示同一个)。签名的新手机自己由这次握手算
//!            (每次连接都不同),不看这个字段;旧手机显示它
//!            {t:"res", id, status, headers} + {t:"chunk", id, b(base64)}* + {t:"end", id}
//!            {t:"wsopened", id} / {t:"wserr", id, message, status?(本机拒绝升级时的 HTTP 状态码,404 = 没有这个终端)} / {t:"ws", …} / {t:"wsclose", id, code?}
//! ```
//! **协议版本**(B13 第 9 步):hello 带 `proto`(这一版的协议号)和 `min`(要求对方至少是几);state 也带这两个。
//! 手机太旧(`proto` < 电脑的 [`e2e::MIN_PEER_PROTO`])回 `{t:"error", error:"phone_too_old"}` 并断开;
//! 电脑太旧由手机判断(state 里的 `proto` 小于它的 `min`),手机提示升级电脑上的 gtree。老手机不带 `proto`,按 1 算。
//! **外发顺序**:终端 / 事件帧优先,HTTP 回应按请求轮流发、回应体分块(见 `outq.rs`)。
//!
//! 设备没被允许前 `req` / `wsopen` 一律回 403(`device_pending`(带 check)/ `device_denied` / `device_limited`)。路径只许 `/api/…`。

use std::collections::HashMap;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;

use super::*;
use crate::devices::Claim;
use crate::{e2e, ident};
use crate::loopback::{self, WsEvent, WsIn};
use super::outq::{self, Out, OutQueue};

/// 主循环每一轮最多发这么多字节的低优先帧,然后回去读手机的输入(按键不被大文件堵住)。
const LO_BUDGET: usize = 256 * 1024;

const HANDSHAKE_WAIT: Duration = Duration::from_secs(10);
const MAX_LIVE: usize = 64;
/// 已允许的旧手机(没签名)多久看一次过渡期到没到
const LEGACY_RECHECK: Duration = Duration::from_secs(60);

/// 旧手机过渡期过了、hello 没签名:和「手机太旧」同一个码 —— 老页面(还不会签名的)认得它,
/// 提示「这个页面太旧了,重新扫码打开最新的页面」。`reason` 给新页面 / 调试看。
fn sunset_error() -> Value {
    json!({ "t": "error", "error": "phone_too_old", "reason": "unsigned", "proto": e2e::PROTO, "min": e2e::MIN_PEER_PROTO })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DevState {
    /// 还没收到 hello
    Unknown,
    Pending,
    Allowed,
    Denied,
    /// 电脑那边最近新提示太多,这次没弹(过一会儿再试)
    Limited,
}

impl DevState {
    fn name(self) -> &'static str {
        match self {
            DevState::Allowed => "allowed",
            DevState::Denied => "denied",
            DevState::Limited => "limited",
            _ => "pending",
        }
    }
}

/// hello 里这台设备说自己是谁(每次问设备表都用它)。
struct Who {
    /// 验过签名的身份;None = 旧手机
    signed: Option<ident::Signed>,
    /// hello 的 device 字段
    id: String,
    name: String,
    /// 这次连接的配对校验码
    check: String,
}

impl Who {
    fn claim(&self) -> Claim<'_> {
        match &self.signed {
            Some(s) => Claim::Signed { key: &s.key, legacy: s.legacy.as_deref() },
            None => Claim::Unsigned(&self.id),
        }
    }
}

#[derive(Default)]
struct Live {
    reqs: HashMap<String, Arc<AtomicBool>>,
    wss: HashMap<String, Sender<WsIn>>,
}

fn read_binary(ws: &mut WebSocket<TcpStream>, sh: &Shared, wait: Duration) -> Option<Vec<u8>> {
    let end = Instant::now() + wait;
    loop {
        if sh.stop.load(Ordering::SeqCst) || Instant::now() > end {
            return None;
        }
        match ws.read() {
            Ok(Message::Binary(b)) => return Some(b.to_vec()),
            Ok(Message::Close(_)) => return None,
            Ok(_) => {}
            Err(e) if is_timeout(&e) => {}
            Err(_) => return None,
        }
    }
}

fn close_with(ws: &mut WebSocket<TcpStream>, code: u16) {
    let _ = ws.close(Some(tungstenite::protocol::CloseFrame { code: code.into(), reason: "".into() }));
    let _ = ws.flush();
    let _ = ws.get_ref().shutdown(Shutdown::Both);
}

pub(super) fn e2e_session(sh: &Arc<Shared>, stream: TcpStream, req: &Request, ctx: &Ctx) {
    let Some(mut ws) = upgrade(stream, req) else { return };
    let code = sh.token.read().unwrap().clone();
    let ver = sh.token_ver.load(Ordering::SeqCst);

    // ---- 握手
    let Some(msg1) = read_binary(&mut ws, sh, HANDSHAKE_WAIT) else { return close_with(&mut ws, 4400) };
    let Ok((msg2, wait)) = e2e::server_accept(&code, &msg1) else { return close_with(&mut ws, 4400) };
    if ws.send(Message::binary(msg2)).is_err() {
        return;
    }
    let Some(msg3) = read_binary(&mut ws, sh, HANDSHAKE_WAIT) else { return close_with(&mut ws, 4400) };
    // 连接码不对在这里露馅:不回 msg4,直接断
    let Ok((msg4, mut chan)) = wait.on_msg3(&msg3) else { return close_with(&mut ws, 4401) };
    if ws.send(Message::binary(msg4)).is_err() {
        return;
    }
    let _g = WsGuard::new(sh);

    // ---- 加密通道
    let (out_tx, out_rx) = channel::<Out>();
    let mut outq = OutQueue::default();
    let live = Arc::new(Mutex::new(Live::default()));
    let workers = Arc::new(AtomicUsize::new(0));
    let stop_all = Arc::new(AtomicBool::new(false));
    // (设备表里的 id, 名字):回环请求带的就是它
    let mut dev: Option<(String, String)> = None;
    let mut who: Option<Who> = None;
    let mut state = DevState::Unknown;
    let mut dev_ver = sh.devices.version();
    let (mut last_rx, mut last_ping, mut last_poll) = (Instant::now(), Instant::now(), Instant::now());
    let mut close_after_flush = false;
    let push = |v: Value| {
        let _ = out_tx.send(Out::Hi(v.to_string()));
    };
    let push_lo = |id: &str, v: Value| {
        let _ = out_tx.send(Out::Lo(id.to_string(), v.to_string()));
    };
    // 电脑对这次握手的签名(手机认「还是那台电脑」,见 ident.rs「电脑身份」):每条 state 都带,手机只看第一条
    let host_sig = sh.host_key.as_ref().map(|k| k.sign(chan.binding()));
    let set_state = |s: DevState, check: &str| {
        let mut m = json!({ "t": "state", "state": s.name(), "proto": e2e::PROTO, "min": e2e::MIN_PEER_PROTO });
        if s == DevState::Pending {
            m["check"] = json!(check);
        }
        if let Some(h) = &host_sig {
            m["host"] = h.clone();
        }
        // 路线(含局域网 / Tailscale 地址)只给已被允许的设备
        if s == DevState::Allowed {
            let routes = sh.routes.read().unwrap();
            if !routes.is_empty() {
                m["routes"] = json!(*routes);
            }
            // 合并握手(PROTO 4):电脑名 / 版本 / 语言和 agent 快照直接放进 state,手机不再单独 GET /api/hello、/api/agents;
            // `asig` = 这份快照的指纹,手机开事件连接时带 `?have=`,一样就不重推
            let h = sh.host.hello();
            m["hello"] = json!({ "name": h.name, "version": h.version, "lang": h.lang });
            let (v, msg) = sh.agents.lock().unwrap().clone();
            m["agents"] = v;
            m["asig"] = json!(super::agents_sig(&msg));
        }
        push(m)
    };
    let verdict_state = |v: Verdict| match v {
        Verdict::Allowed => DevState::Allowed,
        Verdict::Pending | Verdict::NewPending => DevState::Pending,
        Verdict::Denied | Verdict::Rekeyed | Verdict::Sunset => DevState::Denied,
        Verdict::Limited => DevState::Limited,
    };

    // 最近一次有动静(收到手机的帧 / 往外发过东西):之后 2 秒里快拍,外发不用等满 30ms(见 server.rs 的 WS_POLL_FAST)
    let mut active: Option<Instant> = None;
    'main: loop {
        if sh.stop.load(Ordering::SeqCst) || sh.token_ver.load(Ordering::SeqCst) != ver {
            break;
        }
        if !super::old_poll() {
            let _ = ws.get_ref().set_read_timeout(Some(super::poll_for(active, WS_POLL)));
        }
        match ws.read() {
            Ok(Message::Binary(b)) => {
                last_rx = Instant::now();
                active = Some(last_rx);
                // 解不开(篡改 / 重放 / 乱序)= 对方不可信,直接断
                let Ok(pt) = chan.open(&b) else {
                    close_with(&mut ws, 4402);
                    break;
                };
                let Ok(m) = serde_json::from_slice::<Value>(&pt) else { break };
                match m["t"].as_str().unwrap_or("") {
                    "hello" => {
                        if who.is_some() {
                            continue;
                        }
                        let (id, name) = (m["device"].as_str().unwrap_or(""), m["name"].as_str().unwrap_or(""));
                        // 老手机不带协议号,按 1 算
                        let proto = m["proto"].as_u64().unwrap_or(1);
                        if proto < e2e::MIN_PEER_PROTO as u64 {
                            push(json!({ "t": "error", "error": "phone_too_old", "proto": e2e::PROTO, "min": e2e::MIN_PEER_PROTO }));
                            close_after_flush = true;
                        } else if !devices::valid_id(id) {
                            push(json!({ "t": "error", "error": "bad_device" }));
                            close_after_flush = true;
                        } else {
                            let name = devices::sanitize_name(name);
                            // 带了钥匙就必须验得过;验不过不退回「当旧手机」(那等于签名可有可无)
                            let signed = match m["key"].as_str() {
                                Some(key) => ident::verify(chan.binding(), id, key, m["sig"].as_str().unwrap_or(""), m["ns"].as_str().unwrap_or("")).map(Some),
                                None => Ok(None),
                            };
                            match signed {
                                // 签名不对(不是这把钥匙 / 不是这次握手 / ns 对不上承诺):断开
                                Err(_) => {
                                    push(json!({ "t": "error", "error": "bad_signature" }));
                                    close_after_flush = true;
                                }
                                Ok(signed) => {
                                    let check = signed.as_ref().map(|s| s.check.clone()).unwrap_or_else(|| devices::check_code(id));
                                    let w = Who { signed, id: id.to_string(), name, check };
                                    let (v, rid) = check_device(sh, w.claim(), &w.name, &w.check, ctx);
                                    if v == Verdict::Sunset {
                                        // 旧手机过渡期过了、没签名:回「手机太旧」(老页面认得,提示重新扫码打开最新的页面)并断开
                                        push(sunset_error());
                                        close_after_flush = true;
                                        continue;
                                    }
                                    state = verdict_state(v);
                                    dev = Some((rid, w.name.clone()));
                                    dev_ver = sh.devices.version();
                                    set_state(state, &w.check);
                                    close_after_flush = state == DevState::Denied;
                                    who = Some(w);
                                }
                            }
                        }
                    }
                    "req" | "wsopen" if state != DevState::Allowed => {
                        let id = m["id"].as_str().unwrap_or("").to_string();
                        let e = match state {
                            DevState::Denied => "device_denied",
                            DevState::Limited => "device_limited",
                            _ => "device_pending",
                        };
                        if m["t"] == "req" {
                            let hdrs = json!({ "content-type": "application/json" });
                            let mut body = json!({ "error": e });
                            if let (DevState::Pending, Some(w)) = (state, &who) {
                                body["check"] = json!(w.check);
                            }
                            push_lo(&id, json!({ "t": "res", "id": id, "status": 403, "headers": hdrs }));
                            push_lo(&id, json!({ "t": "chunk", "id": id, "b": STANDARD.encode(body.to_string()) }));
                            push_lo(&id, json!({ "t": "end", "id": id }));
                        } else {
                            push(json!({ "t": "wserr", "id": id, "message": e }));
                        }
                    }
                    "req" => {
                        let Some(id) = m["id"].as_str().filter(|i| !i.is_empty() && i.len() <= 64).map(str::to_string) else { continue };
                        let path = m["path"].as_str().unwrap_or("").to_string();
                        let method = m["method"].as_str().unwrap_or("GET").to_string();
                        if !path.starts_with("/api/") {
                            push_lo(&id, json!({ "t": "res", "id": id, "status": 404, "headers": {} }));
                            push_lo(&id, json!({ "t": "end", "id": id }));
                            continue;
                        }
                        let (did, dname) = dev.clone().unwrap();
                        let mut headers = internal_headers(sh, &code, &did, &dname);
                        for (k, v) in m["headers"].as_object().into_iter().flatten() {
                            let lk = k.to_ascii_lowercase();
                            if lk == "authorization" || lk == "cookie" || lk.starts_with("x-gtree-") {
                                continue;
                            }
                            if let Some(v) = v.as_str() {
                                headers.push((lk, v.to_string()));
                            }
                        }
                        let body = m["body"].as_str().and_then(|b| STANDARD.decode(b).ok()).unwrap_or_default();
                        let cancel = Arc::new(AtomicBool::new(false));
                        live.lock().unwrap().reqs.insert(id.clone(), cancel.clone());
                        let (out, live2, id2, local) = (out_tx.clone(), live.clone(), id.clone(), ctx.local);
                        let ok = spawn(&workers, move || {
                            let (o1, o2, i1, i2) = (out.clone(), out.clone(), id2.clone(), id2.clone());
                            let lo = |id: &str, v: Value| out.send(Out::Lo(id.to_string(), v.to_string()));
                            let r = loopback::http_forward(
                                local,
                                &method,
                                &path,
                                &headers,
                                &body,
                                &cancel,
                                &mut |status, h| o1.send(Out::Lo(i1.clone(), json!({ "t": "res", "id": i1, "status": status, "headers": h }).to_string())).map_err(|e| e.to_string()),
                                // 回应体分块:每块有上限,终端帧和别的请求能插进来
                                &mut |c| {
                                    for part in outq::split(c) {
                                        o2.send(Out::Lo(i2.clone(), json!({ "t": "chunk", "id": i2, "b": STANDARD.encode(part) }).to_string())).map_err(|e| e.to_string())?;
                                    }
                                    Ok(())
                                },
                            );
                            if !cancel.load(Ordering::SeqCst) {
                                if let Err(msg) = r {
                                    let _ = lo(&id2, json!({ "t": "res", "id": id2, "status": 502, "headers": {} }));
                                    let _ = lo(&id2, json!({ "t": "chunk", "id": id2, "b": STANDARD.encode(json!({ "error": "upstream", "message": msg }).to_string()) }));
                                }
                                let _ = lo(&id2, json!({ "t": "end", "id": id2 }));
                            }
                            live2.lock().unwrap().reqs.remove(&id2);
                        });
                        if !ok {
                            live.lock().unwrap().reqs.remove(&id);
                            push_lo(&id, json!({ "t": "res", "id": id, "status": 503, "headers": {} }));
                            push_lo(&id, json!({ "t": "end", "id": id }));
                        }
                    }
                    "wsopen" => {
                        let Some(id) = m["id"].as_str().filter(|i| !i.is_empty() && i.len() <= 64).map(str::to_string) else { continue };
                        let path = m["path"].as_str().unwrap_or("").to_string();
                        if !path.starts_with("/api/") {
                            push(json!({ "t": "wserr", "id": id, "message": "bad_path" }));
                            continue;
                        }
                        let (did, dname) = dev.clone().unwrap();
                        // WS 回环请求靠 internal 头过「禁止明文」,连接码 / 设备 id 也走头(服务端两处都认头)
                        let headers = internal_headers(sh, &code, &did, &dname);
                        let (tx, rx) = channel::<WsIn>();
                        live.lock().unwrap().wss.insert(id.clone(), tx);
                        let (out, live2, id2, local, stop2) = (out_tx.clone(), live.clone(), id.clone(), ctx.local, stop_all.clone());
                        let ok = spawn(&workers, move || {
                            let hs: Vec<(&str, String)> = headers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
                            let id3 = id2.clone();
                            loopback::ws_bridge(
                                local,
                                &path,
                                &hs,
                                &rx,
                                &mut |ev| {
                                    let f = match ev {
                                        WsEvent::Opened => json!({ "t": "wsopened", "id": id3 }),
                                        WsEvent::Text(s) => json!({ "t": "ws", "id": id3, "d": s }),
                                        WsEvent::Bin(b) => json!({ "t": "ws", "id": id3, "b": STANDARD.encode(b) }),
                                        WsEvent::Closed(c) => json!({ "t": "wsclose", "id": id3, "code": c }),
                                        WsEvent::Failed(m) => json!({ "t": "wserr", "id": id3, "message": m }),
                                        WsEvent::Rejected(status) => json!({ "t": "wserr", "id": id3, "message": "rejected", "status": status }),
                                    };
                                    let _ = out.send(Out::Hi(f.to_string()));
                                },
                                &stop2,
                            );
                            live2.lock().unwrap().wss.remove(&id2);
                        });
                        if !ok {
                            live.lock().unwrap().wss.remove(&id);
                            push(json!({ "t": "wserr", "id": id, "message": "busy" }));
                        }
                    }
                    "ws" => {
                        let tx = m["id"].as_str().and_then(|id| live.lock().unwrap().wss.get(id).cloned());
                        if let Some(tx) = tx {
                            if let Some(d) = m["d"].as_str() {
                                let _ = tx.send(WsIn::Text(d.to_string()));
                            } else if let Some(b) = m["b"].as_str().and_then(|b| STANDARD.decode(b).ok()) {
                                let _ = tx.send(WsIn::Bin(b));
                            }
                        }
                    }
                    "wsclose" => {
                        let tx = m["id"].as_str().and_then(|id| live.lock().unwrap().wss.remove(id));
                        if let Some(tx) = tx {
                            let _ = tx.send(WsIn::Close);
                        }
                    }
                    "req_cancel" => {
                        if let Some(c) = m["id"].as_str().and_then(|id| live.lock().unwrap().reqs.get(id).cloned()) {
                            c.store(true, Ordering::SeqCst);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Message::Close(_)) => break,
            // 这条通道里只许二进制加密帧;文本是协议错误
            Ok(Message::Text(_)) => {
                close_with(&mut ws, 4403);
                break;
            }
            Ok(_) => last_rx = Instant::now(),
            Err(e) if is_timeout(&e) => {}
            Err(_) => break,
        }
        // 外发:工人线程 / 本循环交过来的明文,在这里加密(计数器只有这一处在动)。终端帧优先、HTTP 回应按请求轮流;
        // 每发一帧都把新来的收进队列(大图发到一半来了终端帧,下一帧就是它);低优先的每轮有上限,然后回去读手机的输入
        let mut sent_lo = 0usize;
        loop {
            while let Ok(o) = out_rx.try_recv() {
                outq.push(o);
            }
            if outq.hi_empty() && sent_lo >= LO_BUDGET {
                break;
            }
            let Some((s, low)) = outq.pop_kind() else { break };
            if low {
                sent_lo += s.len();
            }
            match chan.seal(s.as_bytes()) {
                Ok(f) => {
                    active = Some(Instant::now());
                    if ws.send(Message::binary(f)).is_err() {
                        break 'main;
                    }
                }
                Err(_) => break 'main,
            }
        }
        if close_after_flush && outq.is_empty() {
            break;
        }
        // 设备状态:等确认时每 0.5 秒问一次;允许后看有没有被移除
        if let Some(w) = &who {
            if matches!(state, DevState::Pending | DevState::Limited) && last_poll.elapsed() > Duration::from_millis(500) {
                last_poll = Instant::now();
                let (v, rid) = check_device(sh, w.claim(), &w.name, &w.check, ctx);
                if v == Verdict::Sunset {
                    push(sunset_error());
                    state = DevState::Denied;
                    close_after_flush = true;
                }
                let ns = verdict_state(v);
                dev = Some((rid, w.name.clone()));
                if ns != state {
                    state = ns;
                    set_state(state, &w.check);
                    close_after_flush = state == DevState::Denied;
                }
            }
            // 没签名的旧手机连着时过渡期到了:别让一直开着的连接绕过期限
            if state == DevState::Allowed && w.signed.is_none() && last_poll.elapsed() > LEGACY_RECHECK {
                last_poll = Instant::now();
                if !sh.devices.legacy_ok() {
                    push(sunset_error());
                    state = DevState::Denied;
                    close_after_flush = true;
                }
            }
            if state == DevState::Allowed && sh.devices.version() != dev_ver {
                dev_ver = sh.devices.version();
                if !dev.as_ref().is_some_and(|(id, _)| sh.devices.is_allowed(id)) {
                    break;
                }
            }
        }
        if last_rx.elapsed() > DEAD_AFTER {
            break;
        }
        if last_ping.elapsed() > PING_EVERY {
            last_ping = Instant::now();
            if ws.send(Message::Ping(Vec::new().into())).is_err() {
                break;
            }
        }
    }
    // 收尾:取消在飞的请求、关掉桥接的 WS
    stop_all.store(true, Ordering::SeqCst);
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
    close_with(&mut ws, 1000);
}

/// 回环请求带的头:连接码、设备、内部暗号。
fn internal_headers(sh: &Shared, code: &str, id: &str, name: &str) -> Vec<(String, String)> {
    vec![
        ("authorization".into(), format!("Bearer {code}")),
        ("x-gtree-device".into(), id.to_string()),
        ("x-gtree-device-name".into(), name.to_string()),
        ("x-gtree-internal".into(), sh.internal.clone()),
    ]
}

fn spawn(workers: &Arc<AtomicUsize>, f: impl FnOnce() + Send + 'static) -> bool {
    if workers.fetch_add(1, Ordering::SeqCst) >= MAX_LIVE {
        workers.fetch_sub(1, Ordering::SeqCst);
        return false;
    }
    let w = workers.clone();
    let ok = std::thread::Builder::new()
        .name("gtree-e2e-w".into())
        .spawn(move || {
            struct G(Arc<AtomicUsize>);
            impl Drop for G {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::SeqCst);
                }
            }
            let _g = G(w);
            f()
        })
        .is_ok();
    if !ok {
        workers.fetch_sub(1, Ordering::SeqCst);
    }
    ok
}
