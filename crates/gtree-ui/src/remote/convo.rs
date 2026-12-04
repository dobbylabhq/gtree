//! 对话视图的会话(todo B15,协议见 `gtree_remote::convo`)。
//!
//! 每个有手机看着的标签一份 [`Sess`]:
//! - **读会话记录在它自己的后台线程里**([`reader`]):接上时从末尾找最后几轮发 `init`(手机带的游标对得上就只补之后的),
//!   之后每 250ms 看一眼文件有没有长,新事件合成一条 `ev`;往上翻(`before`)也在这个线程里读。界面线程不碰文件。
//! - 界面线程每拍做:找这个标签现在对应哪份记录(`/clear` 换会话时换文件,让读线程 `reset`)、合出状态(变了才发 `status`)、
//!   处理手机发来的话 / 按键 / 图片块。
//!
//! 手机断开就把它从会话里拿掉;没人看了会话连同读线程一起结束(下次接上重新找最后几轮,手机带游标的话只补缺的)。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui::*;
use gtree_core::convo::{self as core, ConvoEvent, EventKind, Notice};
use gtree_remote::convo::{ConvoConn, ConvoIn, Cursor, ImgUpload, Key};
use serde_json::{json, Value};

use super::Req;
use crate::views::ai_terminal::{combine_phase, AiTerminal};
use crate::views::root::RootView;
use crate::views::say::{SayError, SayPolicy};

/// 读线程多久看一次文件。
const POLL: Duration = Duration::from_millis(250);
/// 接上时发最近几轮。
const INIT_TURNS: usize = 3;
/// 一次最多读多少字节(大会话接上时分几次读完,中间照样能响应)。
const READ_MAX: u64 = 2 << 20;
/// 状态最快多久发一次。
const STATUS_MIN: Duration = Duration::from_millis(500);

pub(super) enum ConvoReq {
    Attach { tab: String, id: u64, cursor: Option<Cursor>, out: mpsc::Sender<Value>, reply: mpsc::Sender<bool> },
    Msg { tab: String, id: u64, m: ConvoIn },
    Detach { tab: String, id: u64 },
}

/// 服务线程那头的一条连接:收到的消息转给界面线程,Drop = 断开。
pub(super) struct Conn {
    pub tab: String,
    pub id: u64,
    pub tx: async_channel::Sender<Req>,
}

impl ConvoConn for Conn {
    fn recv(&self, m: ConvoIn) {
        let _ = self.tx.try_send(Req::Convo(ConvoReq::Msg { tab: self.tab.clone(), id: self.id, m }));
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let _ = self.tx.try_send(Req::Convo(ConvoReq::Detach { tab: self.tab.clone(), id: self.id }));
    }
}

/// 发给读线程的。
enum Ctl {
    /// 新来一台手机
    Join { id: u64, cursor: Option<Cursor>, out: mpsc::Sender<Value> },
    Leave { id: u64 },
    /// 往上翻
    Before { id: u64, off: u64, turns: u32 },
    /// 这个标签换了一份会话记录(`/clear`、`--resume`)
    Switch { path: PathBuf, sid: String },
}

struct Client {
    id: u64,
    out: mpsc::Sender<Value>,
    /// 正在传的图
    uploads: HashMap<String, ImgUpload>,
    /// 传好的图:id → 存在本机的路径
    images: HashMap<String, PathBuf>,
}

struct Sess {
    ctl: mpsc::Sender<Ctl>,
    clients: Vec<Client>,
    path: PathBuf,
    /// 上次发出去的状态
    status: Value,
    status_at: Option<Instant>,
    /// 状态从什么时候开始是现在这样(手机显示「在想 · 12 秒」)
    since: i64,
}

#[derive(Default)]
pub(super) struct ConvoState {
    sessions: HashMap<String, Sess>,
    /// 刚开的 Claude Code 标签还没有会话记录(claude 还在启动、SessionStart 还没报):先挂着,每拍再找,
    /// 找到了照常接上,到点还没有才回 `none`(手机上新开任务后马上进对话页,见 mobile.md 1b)
    starting: Vec<Starting>,
}

struct Starting {
    tab: String,
    id: u64,
    cursor: Option<Cursor>,
    out: mpsc::Sender<Value>,
    until: Instant,
}

/// 刚开的标签等会话记录最多等多久(从标签起算)
const START_WAIT_MS: i64 = 60_000;

impl ConvoState {
    pub fn active(&self) -> bool {
        !self.sessions.is_empty() || !self.starting.is_empty()
    }
}

/// 有会话记录了:接上(同一个标签多台手机共用一个读线程)。
fn join(st: &mut ConvoState, tab: &str, path: PathBuf, sid: String, id: u64, cursor: Option<Cursor>, out: mpsc::Sender<Value>) {
    let s = st.sessions.entry(tab.to_string()).or_insert_with(|| {
        let (ctl, rx) = mpsc::channel();
        let (p, sd) = (path.clone(), sid.clone());
        let _ = std::thread::Builder::new().name("gtree-convo".into()).spawn(move || reader(p, sd, rx));
        Sess { ctl, clients: Vec::new(), path: path.clone(), status: Value::Null, status_at: None, since: now_secs() }
    });
    let _ = s.ctl.send(Ctl::Join { id, cursor, out: out.clone() });
    if !s.status.is_null() {
        let _ = out.send(s.status.clone());
    }
    s.clients.push(Client { id, out, uploads: HashMap::new(), images: HashMap::new() });
    tracing::info!(tab, id, "convo attached");
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn mangle(p: &Path) -> String {
    p.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// 会话记录的路径只认本机 Claude Code 的目录里、`.jsonl` 结尾的(路径来自 hook 写的状态文件,不来自手机)。
fn trusted_transcript(p: &Path) -> bool {
    let Some(root) = gtree_core::claude_sessions::SessionIndex::default_projects_dir() else { return false };
    let root = std::fs::canonicalize(&root).unwrap_or(root);
    let real = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    real.starts_with(&root) && real.extension().is_some_and(|e| e == "jsonl")
}

/// 这个标签现在对应哪份会话记录:(路径, 会话 id)。
fn transcript_of(view: &RootView, tab: &str) -> Option<(PathBuf, String)> {
    // hook 报的(装了集成的都有)
    if let Some(s) = view.tab_sessions.get(tab) {
        let p = PathBuf::from(&s.transcript);
        if !s.transcript.is_empty() && trusted_transcript(&p) {
            return Some((p, s.session.clone()));
        }
    }
    // 没装 hook:从历史「继续」开的标签自己记着续的是哪个会话、在哪个目录开的
    let g = view.running_tabs().find(|g| g.id == tab)?;
    let sid = g.resumed.clone()?;
    let root = gtree_core::claude_sessions::SessionIndex::default_projects_dir()?;
    let p = root.join(mangle(&g.dir)).join(format!("{sid}.jsonl"));
    trusted_transcript(&p).then_some((p, sid))
}

/// 一个事件 → 发给手机的 JSON。
pub(crate) fn event_json(e: &ConvoEvent) -> Value {
    let mut v = match &e.kind {
        EventKind::User { text, images, queued } => json!({ "k": "user", "text": text, "images": images, "queued": queued }),
        EventKind::Text { md } => json!({ "k": "text", "md": md }),
        EventKind::Thinking { ms } => json!({ "k": "think", "ms": ms }),
        EventKind::ToolStart(t) => {
            let mut v = json!({ "k": "tool", "call": t.call, "tool": t.tool, "title": t.title, "detail": t.detail });
            if !t.questions.is_empty() {
                v["q"] = Value::Array(
                    t.questions
                        .iter()
                        .map(|q| json!({ "q": q.question, "h": q.header, "o": q.options.iter().map(|(l, d)| json!([l, d])).collect::<Vec<_>>() }))
                        .collect(),
                );
            }
            v
        }
        EventKind::ToolEnd(t) => {
            let mut v = json!({ "k": "end", "call": t.call, "ok": t.ok, "preview": t.preview, "lines": t.lines });
            if !t.answers.is_empty() {
                v["ans"] = Value::Array(t.answers.iter().map(|(q, a)| json!([q, a])).collect());
            }
            v
        }
        EventKind::TurnDone { ms } => json!({ "k": "turn", "ms": ms }),
        EventKind::Notice(n) => match n {
            Notice::Interrupted => json!({ "k": "notice", "what": "interrupted" }),
            Notice::TaskDone(s) => json!({ "k": "notice", "what": "task", "text": s }),
            Notice::Recap(s) => json!({ "k": "notice", "what": "recap", "text": s }),
        },
    };
    v["id"] = e.id.clone().into();
    v["off"] = e.off.into();
    v["ts"] = e.ts.clone().into();
    v
}

fn events_json(evs: &[ConvoEvent]) -> Value {
    Value::Array(evs.iter().map(event_json).collect())
}

/// 读 `[from, to)` 之间的事件(`to` 之后新写的不要)。
fn read_range(path: &Path, from: u64, to: u64) -> Vec<ConvoEvent> {
    let mut t = core::Tail::new(path, from);
    let mut out = Vec::new();
    while t.off < to {
        let c = t.read(READ_MAX);
        let done = !c.more || c.events.last().is_some_and(|e| e.off >= to);
        out.extend(c.events.into_iter().filter(|e| e.off <= to));
        if done || c.reset {
            break;
        }
    }
    out
}

/// 读线程:见模块说明。`ctl` 断开(会话结束)就退出。
fn reader(mut path: PathBuf, mut sid: String, ctl: mpsc::Receiver<Ctl>) {
    let len = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mut tail = core::Tail::new(&path, len(&path));
    let mut epoch: u32 = 0;
    let mut outs: Vec<(u64, mpsc::Sender<Value>)> = Vec::new();
    // 会话里能用的技能(手机输入框的「/ 命令」列表):接上时发一次,换会话时重读
    let cmds_of = |p: &Path| json!({ "t": "cmds", "skills": core::skills(p).into_iter().map(|(n, d)| json!([n, d])).collect::<Vec<_>>() });
    let mut cmds = cmds_of(&path);
    let init = |path: &Path, sid: &str, epoch: u32, upto: u64, out: &mpsc::Sender<Value>| {
        let from = core::start_of_turns_before(path, upto, INIT_TURNS);
        let evs = read_range(path, from, upto);
        let _ = out.send(json!({
            "t": "init", "v": gtree_remote::convo::VERSION, "sid": sid, "epoch": epoch,
            "from": from, "off": upto, "events": events_json(&evs), "more_before": from > 0,
        }));
    };
    loop {
        // 控制消息:有就马上处理,没有就等到下一拍
        let first = match ctl.recv_timeout(POLL) {
            Ok(m) => Some(m),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        let mut msgs: Vec<Ctl> = first.into_iter().collect();
        while let Ok(m) = ctl.try_recv() {
            msgs.push(m);
        }
        for m in msgs {
            match m {
                Ctl::Join { id, cursor, out } => {
                    // 游标对得上(同一个会话、同一次重写、没超过已读到的位置):只补之后的;否则发最近几轮
                    match cursor {
                        Some(c) if c.sid == sid && c.epoch == epoch && c.off <= tail.off => {
                            let evs = read_range(&path, c.off, tail.off);
                            let _ = out.send(json!({ "t": "ev", "sid": sid, "epoch": epoch, "off": tail.off, "events": events_json(&evs) }));
                        }
                        _ => init(&path, &sid, epoch, tail.off, &out),
                    }
                    let _ = out.send(cmds.clone());
                    outs.push((id, out));
                }
                Ctl::Leave { id } => outs.retain(|(i, _)| *i != id),
                Ctl::Before { id, off, turns } => {
                    let off = off.min(tail.off);
                    let from = core::start_of_turns_before(&path, off, turns as usize);
                    let evs = read_range(&path, from, off);
                    if let Some((_, out)) = outs.iter().find(|(i, _)| *i == id) {
                        let _ = out.send(json!({ "t": "page", "from": from, "events": events_json(&evs), "more_before": from > 0 }));
                    }
                }
                Ctl::Switch { path: p, sid: s } => {
                    path = p;
                    sid = s;
                    epoch += 1;
                    tail = core::Tail::new(&path, len(&path));
                    cmds = cmds_of(&path);
                    for (_, out) in &outs {
                        let _ = out.send(json!({ "t": "reset" }));
                        init(&path, &sid, epoch, tail.off, out);
                        let _ = out.send(cmds.clone());
                    }
                }
            }
        }
        if outs.is_empty() {
            continue;
        }
        let c = tail.read(READ_MAX);
        if c.reset {
            epoch += 1;
            for (_, out) in &outs {
                let _ = out.send(json!({ "t": "reset" }));
                init(&path, &sid, epoch, tail.off, out);
            }
            continue;
        }
        if !c.events.is_empty() {
            let msg = json!({ "t": "ev", "sid": sid, "epoch": epoch, "off": tail.off, "events": events_json(&c.events) });
            outs.retain(|(_, out)| out.send(msg.clone()).is_ok());
        }
    }
}

/// 屏幕底部状态栏里的权限模式(⇧Tab 轮换的那个;2.1.322 实测的几种写法)。
pub(crate) fn mode_from_screen(screen: &str) -> Option<&'static str> {
    // 屏幕底下可能还有空行(终端比程序画的高):跳过空行再看最后几行
    for line in screen.lines().rev().filter(|l| !l.trim().is_empty()).take(6) {
        let l = line.trim();
        for (pat, mode) in [
            ("bypass permissions on", "bypass"),
            ("accept edits on", "accept_edits"),
            ("plan mode on", "plan"),
            ("auto mode on", "auto"),
            ("manual mode on", "manual"),
        ] {
            if l.contains(pat) {
                return Some(mode);
            }
        }
    }
    None
}

fn phase_name(p: Option<gtree_core::AgentPhase>, exited: bool) -> &'static str {
    use gtree_core::AgentPhase as P;
    if exited {
        return "exited";
    }
    match p {
        Some(P::Working) => "working",
        Some(P::Tool) => "tool",
        Some(P::Waiting) => "waiting",
        Some(P::Error) => "error",
        _ => "idle",
    }
}

fn say_err(e: SayError) -> &'static str {
    match e {
        SayError::Closed => "closed",
        SayError::NotAgent => "not_agent",
        SayError::Busy => "busy",
        SayError::WaitingUser => "waiting_user",
        SayError::Draft => "draft",
        SayError::NoInputBox => "no_input_box",
        SayError::NoPaste => "no_paste",
    }
}

/// 手机传上来的图存在哪(按标签分目录,标签关了不急着删:Claude Code 可能还要读)。
fn upload_dir(tab: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".gtree").join("uploads").join(tab))
}

pub(super) fn handle(view: &mut RootView, st: &mut ConvoState, r: ConvoReq, cx: &mut Context<RootView>) {
    match r {
        ConvoReq::Attach { tab, id, cursor, out, reply } => {
            if view.find_terminal(&tab, cx).is_none() {
                let _ = reply.send(false);
                return;
            }
            let _ = reply.send(true);
            let Some((path, sid)) = transcript_of(view, &tab) else {
                // 刚开的 Claude Code 标签:会话记录还没出来,先挂着等(手机显示「正在启动」)
                let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
                if let Some(g) = view.running_tabs().find(|g| g.id == tab && g.agent == "claude" && now_ms - g.started_ms < START_WAIT_MS) {
                    let left = (START_WAIT_MS - (now_ms - g.started_ms)).max(0) as u64;
                    let _ = out.send(json!({ "t": "starting" }));
                    st.starting.push(Starting { tab, id, cursor, out, until: Instant::now() + Duration::from_millis(left) });
                    return;
                }
                // 找不到会话记录(没装 hook、标签里不是 Claude Code):手机退到终端入口
                let _ = out.send(json!({ "t": "none", "reason": "no_transcript" }));
                return;
            };
            join(st, &tab, path, sid, id, cursor, out);
        }
        ConvoReq::Detach { tab, id } => {
            st.starting.retain(|w| !(w.tab == tab && w.id == id));
            if let Some(s) = st.sessions.get_mut(&tab) {
                s.clients.retain(|c| c.id != id);
                let _ = s.ctl.send(Ctl::Leave { id });
                if s.clients.is_empty() {
                    // 没人看了:丢掉会话,ctl 断开读线程自己退出
                    st.sessions.remove(&tab);
                }
            }
        }
        ConvoReq::Msg { tab, id, m } => {
            let Some(s) = st.sessions.get_mut(&tab) else { return };
            let Some(c) = s.clients.iter_mut().find(|c| c.id == id) else { return };
            match m {
                ConvoIn::Before { off, turns } => {
                    let _ = s.ctl.send(Ctl::Before { id, off, turns });
                }
                ConvoIn::Img { id: img, seq, last, data } => {
                    let r = c.uploads.entry(img.clone()).or_default().push(seq, last, &data);
                    match r {
                        Ok(None) => {}
                        Ok(Some(ext)) => {
                            let bytes = c.uploads.remove(&img).map(|u| u.data).unwrap_or_default();
                            let saved = upload_dir(&tab).and_then(|d| {
                                std::fs::create_dir_all(&d).ok()?;
                                let p = d.join(format!("{img}.{ext}"));
                                std::fs::write(&p, &bytes).ok().map(|_| p)
                            });
                            match saved {
                                Some(p) => {
                                    c.images.insert(img.clone(), p);
                                    let _ = c.out.send(json!({ "t": "img_ok", "id": img }));
                                }
                                None => {
                                    let _ = c.out.send(json!({ "t": "img_err", "id": img, "err": "save_failed" }));
                                }
                            }
                        }
                        Err(e) => {
                            c.uploads.remove(&img);
                            let _ = c.out.send(json!({ "t": "img_err", "id": img, "err": e.code() }));
                        }
                    }
                }
                ConvoIn::Say { text, cid, images } => {
                    // 图片 id 都得是这台手机传好的
                    let paths: Option<Vec<PathBuf>> = images.iter().map(|i| c.images.get(i).cloned()).collect();
                    let out = c.out.clone();
                    let Some(paths) = paths else {
                        let _ = out.send(json!({ "t": "said", "cid": cid, "ok": false, "err": "missing_image" }));
                        return;
                    };
                    let r = view.say_to_tab_with(&tab, &text, &paths, SayPolicy::User, cx);
                    let _ = out.send(match r {
                        Ok(()) => json!({ "t": "said", "cid": cid, "ok": true }),
                        Err(e) => json!({ "t": "said", "cid": cid, "ok": false, "err": say_err(e) }),
                    });
                }
                ConvoIn::Key { k } => {
                    if let Some(term) = view.find_terminal(&tab, cx) {
                        let bytes: &'static [u8] = match k {
                            Key::Esc => b"\x1b",
                            Key::ShiftTab => b"\x1b[Z",
                        };
                        term.update(cx, |t, cx| t.input(bytes, cx));
                        // 模式切了马上让下一拍重发状态
                        s.status_at = None;
                    }
                }
            }
        }
    }
}

/// 每拍:标签关了就结束会话;换了会话记录就让读线程换;状态变了就发。
pub(super) fn pump(view: &RootView, st: &mut ConvoState, cx: &mut Context<RootView>) {
    let now = Instant::now();
    // 等会话记录的:标签没了 → exit;记录出来了 → 接上;到点 → none
    for w in std::mem::take(&mut st.starting) {
        if !view.running_tabs().any(|g| g.id == w.tab) {
            let _ = w.out.send(json!({ "t": "exit" }));
        } else if let Some((path, sid)) = transcript_of(view, &w.tab) {
            join(st, &w.tab, path, sid, w.id, w.cursor, w.out);
        } else if now >= w.until {
            let _ = w.out.send(json!({ "t": "none", "reason": "no_transcript" }));
        } else {
            st.starting.push(w);
        }
    }
    st.sessions.retain(|tab, s| {
        let Some(t) = view.ai_terminals.values().flat_map(|w| w.tabs.iter()).find(|t| t.id() == tab) else {
            for c in &s.clients {
                let _ = c.out.send(json!({ "t": "exit" }));
            }
            return false;
        };
        if let Some((path, sid)) = transcript_of(view, tab) {
            if path != s.path {
                s.path = path.clone();
                let _ = s.ctl.send(Ctl::Switch { path, sid });
            }
        }
        if s.status_at.is_some_and(|t| now.duration_since(t) < STATUS_MIN) {
            return true;
        }
        let AiTerminal::Running(v, g) = t else { return true };
        let outer = g.outer.borrow().clone();
        let hook = view.tab_sessions.get(tab);
        let phase = combine_phase(hook.map(|h| h.effective_phase(now_secs())), outer.phase);
        let mode = mode_from_screen(&v.read(cx).terminal().read(cx).screen_text());
        let name = phase_name(phase, outer.exited.is_some());
        let detail = hook.map(|h| h.detail.clone()).unwrap_or_default();
        let prev = s.status.get("phase").and_then(Value::as_str).unwrap_or("");
        if prev != name {
            s.since = now_secs();
        }
        let status = json!({ "t": "status", "phase": name, "mode": mode, "since": s.since, "detail": detail });
        s.status_at = Some(now);
        if status != s.status {
            s.status = status.clone();
            s.clients.retain(|c| c.out.send(status.clone()).is_ok());
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::{mode_from_screen, read_range};
    use gtree_core::convo::EventKind;

    #[test]
    fn modes() {
        assert_eq!(mode_from_screen("❯\n────\n  ⏵⏵ auto mode on (shift+tab to cycle) · ← 1 agent"), Some("auto"));
        assert_eq!(mode_from_screen("  ⏸ plan mode on (shift+tab to cycle)"), Some("plan"));
        assert_eq!(mode_from_screen("  ⏵⏵ accept edits on (shift+tab to cycle)"), Some("accept_edits"));
        assert_eq!(mode_from_screen("  ⏸ manual mode on · ← 1 agent"), Some("manual"));
        assert_eq!(mode_from_screen("  ▸▸ bypass permissions on (shift+tab to cycle)"), Some("bypass"));
        assert_eq!(mode_from_screen("没有状态栏"), None);
        // 状态栏下面还有一堆空行
        assert_eq!(mode_from_screen("❯\n  ⏵⏵ auto mode on (shift+tab to cycle)\n\n\n\n\n\n\n\n"), Some("auto"));
    }

    #[test]
    fn range_stops_at_end() {
        let p = std::env::temp_dir().join(format!("gtree-convo-ui-{}", std::process::id()));
        let line = |u: &str, t: &str| serde_json::json!({"type":"user","uuid":u,"message":{"content":t}}).to_string();
        let a = line("u1", "一");
        let b = line("u2", "二");
        std::fs::write(&p, format!("{a}\n{b}\n")).unwrap();
        let to = a.len() as u64 + 1;
        let evs = read_range(&p, 0, to);
        assert_eq!(evs.len(), 1);
        assert!(matches!(&evs[0].kind, EventKind::User { text, .. } if text == "一"));
        let _ = std::fs::remove_file(&p);
    }
}
