//! 终端时间线的会话(docs/mobile.md 第八节,协议见 `gtree_remote::timeline`)。
//!
//! 每个终端标签一份 [`Timeline`](收滚出去的行,序号一直往上数)。开着远程访问时**所有**终端都持续收(每拍、终端有新输出时),
//! 不只是手机正看着的那个 —— 否则两次同步之间滚出去超过回滚上限(1 万行)就丢了。手机断开后时间线留着,下次接上序号、
//! 块指纹都不变,手机缓存的块照样能用。标签关了才丢。每个终端最多留 3 万行。
//! 推送规则:手机停在底部(跟随)时,实时区的变化和新定稿的行合成一条,最多每 [`LIVE_MIN`] 一条 ——
//! 安静了一阵之后的第一下立刻发(打字马上有回显);往上翻着时只每秒说一次「一共多少行了」。

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui::*;
use gpui_term::ansi::Snapshot;
use gpui_term::timeline::{Timeline, TlLine, BLOCK};
use gpui_term::Terminal;
use gtree_remote::timeline::{self as proto, LineRef, TlConn, TlIn};
use serde_json::Value;

use super::Req;
use crate::views::root::RootView;

/// 跟随时两次推送的最小间隔(每秒最多 8 条)
const LIVE_MIN: Duration = Duration::from_millis(125);
/// 往上翻着时「一共多少行了」的最小间隔
const MORE_MIN: Duration = Duration::from_secs(1);
/// 一次 live 最多带多少新定稿的行(落后更多时手机自己按块 / 按段要)
const ADD_MAX: u64 = 1024;

pub(super) enum TlReq {
    Attach { tab: String, id: u64, out: mpsc::Sender<Value>, reply: mpsc::Sender<bool> },
    Msg { tab: String, id: u64, m: TlIn },
    Detach { tab: String, id: u64 },
}

/// 服务线程那头的一条连接:收到的消息转给界面线程,Drop = 断开。
pub(super) struct Conn {
    pub tab: String,
    pub id: u64,
    pub tx: async_channel::Sender<Req>,
}

impl TlConn for Conn {
    fn recv(&self, m: TlIn) {
        let _ = self.tx.try_send(Req::Tl(TlReq::Msg { tab: self.tab.clone(), id: self.id, m }));
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        let _ = self.tx.try_send(Req::Tl(TlReq::Detach { tab: self.tab.clone(), id: self.id }));
    }
}

struct Client {
    id: u64,
    out: mpsc::Sender<Value>,
    /// 上次发出去的实时区;None = 下次发整屏
    last: Option<Snapshot>,
    follow: bool,
    /// 手机手上连续的行到哪一行(不含)
    sent: u64,
    /// 已告诉它指纹的块到哪一块(不含)
    fps_end: u64,
    /// 已告诉它的锚点到哪一行(不含)
    anchors_end: u64,
    /// 上次告诉它的「也在屏幕上」的起点
    shown: u64,
    last_send: Option<Instant>,
    more_total: u64,
    more_at: Option<Instant>,
    title: String,
    exit_sent: bool,
    dead: bool,
    /// 上次告诉它的「终端是不是按你的尺寸」
    own: bool,
}

impl Client {
    fn send(&mut self, v: Value) {
        self.dead |= self.out.send(v).is_err();
    }
}

struct Sess {
    term: WeakEntity<Terminal>,
    tl: Timeline,
    clients: Vec<Client>,
    gen: Option<u64>,
    snap: Option<Snapshot>,
    /// 正在按它的尺寸操作的那个手机
    operating: Option<u64>,
}

fn refs(lines: &[TlLine]) -> impl Iterator<Item = LineRef<'_>> {
    lines.iter().map(|l| LineRef { text: &l.text, spans: &l.spans })
}

impl Sess {
    /// `shell`:只有 shell 的标签少留一些(5000 行),agent 的标签 3 万行
    fn new(t: &Entity<Terminal>, shell: bool) -> Self {
        let tl = if shell { Timeline::for_shell(5_000) } else { Timeline::default() };
        Sess { term: t.downgrade(), tl, clients: Vec::new(), gen: None, snap: None, operating: None }
    }

    /// 终端变了就收新行;`want_snap`(有手机看着)时再取画面。终端已经没了返回 false。
    fn refresh(&mut self, want_snap: bool, cx: &mut App) -> bool {
        let Ok(gen) = self.term.read_with(cx, |t, _| t.generation()) else { return false };
        if self.gen != Some(gen) || (want_snap && self.snap.is_none()) {
            let tl = &mut self.tl;
            if self.term.update(cx, |t, _| t.timeline_sync(tl)).is_err() {
                return false;
            }
            self.snap = if want_snap { self.term.read_with(cx, |t, _| t.ansi_snapshot(0)).ok() } else { None };
            self.gen = Some(gen);
        }
        true
    }

    fn fps(&mut self, from: u64, to: u64) -> Vec<String> {
        (from..to).filter_map(|i| self.tl.block(i).map(|(fp, _)| fp)).collect()
    }

    fn release(&mut self, cx: &mut App) {
        self.operating = None;
        let _ = self.term.update(cx, |t, cx| t.remote_release(cx));
        self.gen = None;
        for c in &mut self.clients {
            c.last = None;
        }
    }
}

#[derive(Default)]
pub(super) struct TlState {
    sessions: HashMap<String, Sess>,
}

impl TlState {
    /// 有手机连着(推送循环要快一点拍)
    pub fn active(&self) -> bool {
        self.sessions.values().any(|s| !s.clients.is_empty())
    }

    /// 远程服务关了:放掉手机占着的尺寸,断开所有人(时间线留着)
    pub fn release_all(&mut self, cx: &mut App) {
        for s in self.sessions.values_mut() {
            if s.operating.is_some() {
                s.release(cx);
            }
            s.clients.clear();
        }
    }
}

pub(super) fn handle(view: &RootView, st: &mut TlState, req: TlReq, cx: &mut Context<RootView>) {
    match req {
        TlReq::Attach { tab, id, out, reply } => {
            let Some(t) = view.find_terminal(&tab, cx) else {
                let _ = reply.send(false);
                return;
            };
            let shell = view.all_terminals(cx).into_iter().any(|(id, _, sh)| id == tab && sh);
            let s = st.sessions.entry(tab).or_insert_with(|| Sess::new(&t, shell));
            if s.term.entity_id() != t.entity_id() {
                // 同一个标签记号换了终端(不该发生):重新来过
                *s = Sess::new(&t, shell);
            }
            // 接上的这一刻要画面
            s.snap = None;
            if !s.refresh(true, cx) {
                let _ = reply.send(false);
                return;
            }
            let Some(snap) = s.snap.clone() else {
                let _ = reply.send(false);
                return;
            };
            let title = t.read(cx).title().to_string();
            let (first, full_end, total) = (s.tl.first_block(), s.tl.full_blocks_end(), s.tl.total());
            let fps = s.fps(first, full_end);
            let anchors = s.tl.anchors().to_vec();
            let tail_from = (full_end * BLOCK as u64).max(first * BLOCK as u64);
            let (tail_from, tail) = s.tl.lines_from(tail_from);
            let msg = proto::init(proto::Init {
                d: snap.full(),
                cols: snap.cols as u16,
                rows: snap.rows.len() as u16,
                alt: snap.modes.alt_screen,
                // 桌面不再按远程开关切经典渲染,「开远程前起的」这一说没了;字段留着兼容手机网页
                pre_remote: false,
                title: title.clone(),
                first,
                total,
                fps,
                anchors,
                tail_from,
                tail: refs(tail),
                shown: s.tl.shown_from(),
                // 刚接上:终端是电脑(或别的手机)的尺寸,手机按它缩放显示;打开「用手机尺寸」后再推一条 own
                own: false,
            });
            let mut c = Client {
                id,
                out,
                last: Some(snap),
                follow: true,
                sent: total,
                fps_end: full_end,
                anchors_end: total,
                shown: s.tl.shown_from(),
                last_send: Some(Instant::now()),
                more_total: total,
                more_at: None,
                title,
                exit_sent: false,
                dead: false,
                own: false,
            };
            c.send(msg);
            s.clients.push(c);
            let _ = reply.send(true);
        }
        TlReq::Msg { tab, id, m } => {
            let Some(s) = st.sessions.get_mut(&tab) else { return };
            match m {
                TlIn::Follow { on, have } => {
                    let total = s.tl.total();
                    if let Some(c) = s.clients.iter_mut().find(|c| c.id == id) {
                        c.follow = on;
                        if on {
                            if let Some(h) = have {
                                c.sent = h.min(total);
                            }
                            // 回到底部:马上补上落下的
                            c.last_send = None;
                        } else {
                            c.more_total = total;
                        }
                    }
                }
                TlIn::Blocks(ids) => {
                    let mut list = Vec::new();
                    for i in ids {
                        if let Some((fp, lines)) = s.tl.block(i) {
                            list.push((i, fp, lines.to_vec()));
                        }
                    }
                    let msg = proto::blocks(list.iter().map(|(i, fp, lines)| (*i, fp.clone(), refs(lines).collect())));
                    if let Some(c) = s.clients.iter_mut().find(|c| c.id == id) {
                        c.send(msg);
                    }
                }
                TlIn::Range { from, to } => {
                    let (from, lines) = s.tl.lines_from(from);
                    let n = to.saturating_sub(from).min(lines.len() as u64) as usize;
                    let msg = proto::range(from, refs(&lines[..n]));
                    if let Some(c) = s.clients.iter_mut().find(|c| c.id == id) {
                        c.send(msg);
                    }
                }
                TlIn::Input(d) => {
                    // 输入不改尺寸:手机默认按电脑的尺寸看,打开「用手机尺寸」才接管(见 gpui-term 的 size_owner)
                    let _ = s.term.update(cx, |t, cx| t.input(d.into_bytes(), cx));
                }
                TlIn::Resize { cols, rows } => {
                    let _ = s.term.update(cx, |t, cx| t.remote_resize(cols as usize, rows as usize, cx));
                    s.operating = Some(id);
                    s.gen = None;
                    for c in &mut s.clients {
                        c.last = None;
                        c.last_send = None;
                    }
                }
                TlIn::Release => {
                    if s.operating == Some(id) {
                        s.release(cx);
                    }
                }
            }
        }
        TlReq::Detach { tab, id } => {
            if let Some(s) = st.sessions.get_mut(&tab) {
                s.clients.retain(|c| c.id != id);
                if s.operating == Some(id) {
                    s.release(cx);
                }
            }
        }
    }
}

/// 每一拍:所有终端有新输出就收新行;有手机看着的再取画面,按每个手机的状态推。
pub(super) fn pump(view: &RootView, st: &mut TlState, cx: &mut App) {
    let now = Instant::now();
    // 新开的终端也要从一开始就收(开着远程访问时)
    for (tab, t, shell) in view.all_terminals(cx) {
        st.sessions.entry(tab).or_insert_with(|| Sess::new(&t, shell));
    }
    st.sessions.retain(|_, s| {
        let watched = !s.clients.is_empty();
        if !s.refresh(watched, cx) {
            for c in &mut s.clients {
                c.send(proto::exit());
            }
            return false;
        }
        if s.clients.is_empty() {
            return true;
        }
        let (title, exited, phone_size) = s.term.read_with(cx, |t, _| (t.title().to_string(), t.exited().is_some(), t.phone_owner())).unwrap_or_default();
        let operating = s.operating;
        let (total, first, full_end) = (s.tl.total(), s.tl.first_block(), s.tl.full_blocks_end());
        let Some(snap) = s.snap.clone() else { return true };
        // 先把要用到的指纹算好(block() 要 &mut)
        let min_fps = s.clients.iter().filter(|c| c.follow).map(|c| c.fps_end.max(first)).min().unwrap_or(full_end);
        let fps = s.fps(min_fps, full_end);
        let anchors = s.tl.anchors().to_vec();
        let shown = s.tl.shown_from();
        for c in &mut s.clients {
            let own = phone_size && operating == Some(c.id);
            if c.follow {
                let due = c.last_send.is_none_or(|t| now.duration_since(t) >= LIVE_MIN);
                let changed = c.last.as_ref() != Some(&snap) || c.sent < total || c.fps_end < full_end || c.shown != shown || c.own != own;
                if due && changed {
                    let d = match &c.last {
                        None => Some(snap.full()),
                        Some(l) => snap.diff(l),
                    };
                    let from = c.sent.max(total.saturating_sub(ADD_MAX));
                    let (from, add) = s.tl.lines_from(from);
                    let fps_from = c.fps_end.max(first);
                    let m = proto::Live {
                        d,
                        cols: snap.cols as u16,
                        rows: snap.rows.len() as u16,
                        alt: snap.modes.alt_screen,
                        from,
                        add: refs(add).collect(),
                        total,
                        fps_from,
                        fps: fps[(fps_from - min_fps) as usize..].to_vec(),
                        anchors: anchors.iter().copied().filter(|&a| a >= c.anchors_end).collect(),
                        shown,
                        own,
                    };
                    let empty = m.is_empty() && c.shown == shown && c.own == own;
                    c.shown = shown;
                    c.own = own;
                    if !empty {
                        c.dead |= c.out.send(proto::live(m)).is_err();
                        c.last_send = Some(now);
                    }
                    c.last = Some(snap.clone());
                    c.sent = total;
                    c.fps_end = full_end;
                    c.anchors_end = total;
                }
            } else if c.more_total != total && c.more_at.is_none_or(|t| now.duration_since(t) >= MORE_MIN) {
                c.more_total = total;
                c.more_at = Some(now);
                c.send(proto::more(total));
            }
            if title != c.title {
                c.title = title.clone();
                c.send(proto::title(&title));
            }
            if exited && !c.exit_sent {
                c.exit_sent = true;
                c.send(proto::exit());
            }
        }
        if s.clients.iter().any(|c| c.dead) {
            let gone: Vec<u64> = s.clients.iter().filter(|c| c.dead).map(|c| c.id).collect();
            s.clients.retain(|c| !c.dead);
            if s.operating.is_some_and(|o| gone.contains(&o)) {
                s.release(cx);
            }
        }
        true
    });
}
