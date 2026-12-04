//! 「委派」的界面一头:执行 MCP 经 gui.sock 发来的 v2 命令(见 `gtree_net::gui_rpc`)。
//!
//! - 列标签:立即回;
//! - 开标签、往别的 agent 的标签里打字、纯批准:**一律先弹卡片**(右下角,一张叠一张),用户点了才做,
//!   结果写进 `~/.gtree/rpc/<id>.json` 由调用方取。批准由这里强制,调用方说什么都绕不过去。
//!
//! 待批准的请求放在 Global 里,不加 RootView 字段(那边别的分支也在改)。

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gtree_net::gui_rpc::{Cmd, Origin, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

use super::common::licon;
use super::root::RootView;
use crate::i18n::t;

/// 服务线程按 socket 对端认出来的发起方(对方改不了):agent 进程号、它所在的项目根。认不出时都是空的。
#[derive(Debug, Clone, Default)]
pub(crate) struct Peer {
    pub agent_pid: u32,
    pub src_root: Option<PathBuf>,
}

impl Peer {
    /// 在服务线程里调(要跑一次 `ps`、读进程的工作目录、找仓库根):对端进程 → 沿父进程链找 claude / codex →
    /// 它的工作目录 → 项目根。
    pub(crate) fn of(peer_pid: Option<u32>) -> Self {
        let Some(agent_pid) = peer_pid.and_then(gtree_core::agent::agent_origin_of).map(|(p, _)| p) else { return Self::default() };
        let src_root = gpui_term::terminal::process_cwd(agent_pid).and_then(|cwd| gtree_core::worktree::discover_workspace_root(&cwd).ok());
        Self { agent_pid, src_root }
    }
}

/// 委派开出来的一个标签。
#[derive(Debug, Clone)]
pub(crate) struct Delegated {
    tab: String,
    worktree: PathBuf,
    /// 第几层
    depth: u32,
    /// 是哪个项目的 agent 委派的(界面认的;认不出为 None)
    src: Option<PathBuf>,
    /// 委派它的那个 agent 进程(界面按 socket 对端认的,0 = 认不出)。叫停免批准只认它本人
    src_pid: u32,
}

/// 一张待批准卡片的内容(手机远程照这个显示,`/api/agents` 的 `delegates`)。
#[derive(Debug, Clone)]
pub(crate) struct CardInfo {
    pub id: String,
    /// `open`(开标签)/ `send`(往标签里发话)/ `interrupt`(叫停)/ `approve`(纯确认)
    pub kind: &'static str,
    /// 发起方「项目 / worktree」(gtree 认不出时为空)
    pub from: String,
    /// 目标「项目 / worktree」(纯确认时为空)
    pub to: String,
    /// 目标那头的程序(Claude Code / Codex;纯确认时为空)
    pub program: String,
    /// 卡片弹出来的时刻(unix 秒)
    pub since: i64,
    /// 谁、要在哪、做什么(电脑界面语言;手机按上面几项自己拼中文,这句只作兜底)
    pub line: String,
    /// 交给对方的原话 / 要确认的事
    pub body: String,
    /// 批准就会新开一个 agent 标签
    pub opens_tab: bool,
    /// gtree 认出了发起方(false 时要提醒用户看清)
    pub source_verified: bool,
}

/// 服务线程交过来的一条:命令 + 认出来的发起方 + 回包用的通道。
pub(crate) type RpcMsg = (Cmd, Peer, std::sync::mpsc::Sender<Reply>);

/// 交给别的 agent 的话最长多少字(再长多半是贴错了东西)。
const MAX_PROMPT_CHARS: usize = 20_000;

struct PendingReq {
    id: String,
    /// 随 `Pending` 发给调用方的随机数,写结果时带上(见 `gtree_net::gui_rpc::Reply::Pending`)
    nonce: String,
    cmd: Cmd,
    /// 界面认出来的发起方项目根(None = 认不出:卡片注明,也不许「总是允许」)
    src: Option<PathBuf>,
    /// 发起的 agent 进程(0 = 认不出)
    src_pid: u32,
    /// 卡片第二行(谁、要在哪、做什么)。入队时算好:要查仓库,别在每帧渲染里做
    line: String,
    /// 目标「项目 / worktree」和那头的程序(手机上显示)。同样入队时算好
    to: String,
    program: String,
    /// 入队时刻(unix 秒)
    created: i64,
    /// 它成为最前面那张卡片的时刻(⌘↩ / ⌘. 防误触用)
    front_since: std::time::Instant,
}

/// 卡片顶到最前面后多久内不认快捷键:卡片是异步弹出来的,用户正好在别处按 ⌘↩ 时别算成批准。
const KEY_GRACE: std::time::Duration = std::time::Duration::from_millis(1000);

#[derive(Default)]
pub(crate) struct RpcState {
    pending: Vec<PendingReq>,
    /// 委派开出来的标签 (标签, worktree, 第几层)(算「同时在干活的有几个」、认发起方是第几层用)
    delegated: Vec<Delegated>,
    /// 「委派标签被关了 → 账本记失败」的巡检循环在不在跑
    watching: bool,
}
impl Global for RpcState {}

impl RpcState {
    /// 取走一张待批准卡片(电脑上点、⌘↩、手机上点都经这里)。只有第一次取得到:
    /// 两边同时处理同一张卡,后到的拿到 None、什么都不做 —— 批准只生效一次。
    fn take(&mut self, id: &str) -> Option<PendingReq> {
        let ix = self.pending.iter().position(|p| p.id == id)?;
        let req = self.pending.remove(ix);
        // 后面那张顶到最前:重新计防误触的时间
        if let Some(next) = self.pending.first_mut() {
            next.front_since = std::time::Instant::now();
        }
        Some(req)
    }
}

fn failed(zh: &str, en: &str) -> Reply {
    Reply::Failed { error: gtree_net::tr(zh, en).to_string(), code: String::new() }
}

fn declined() -> Reply {
    Reply::Failed {
        error: gtree_net::tr("用户拒绝了。别再发同样的请求,先问问用户怎么安排。", "The user declined. Don't resend the same request; ask the user how they'd like to proceed.").to_string(),
        code: "declined".into(),
    }
}

/// 主线程这头:找到主窗口和 RootView,交给 [`RootView::handle_rpc`]。
pub(crate) fn dispatch(mut cmd: Cmd, peer: Peer, cx: &mut App) -> Reply {
    let main = cx.windows().into_iter().find(|w| !super::file_window::is_file_window(w.window_id()));
    let (Some(handle), Some(root)) = (main, crate::app::root_view(cx)) else {
        return failed("gtree 的主窗口没开着,请用户先打开 gtree。", "gtree's main window isn't open; ask the user to open gtree.");
    };
    let mut out = failed("gtree 窗口暂时不可用,稍后再试。", "The gtree window is busy; try again shortly.");
    let _ = cx.update_window(handle, |_, window, cx| {
        out = root.update(cx, |v, cx| {
            // 层数以界面自己认的为准(调用方自报的只会更高、不会更低):发起的 agent 跑在委派开出来的标签里,就是那一层
            let verified = v.depth_of_agent(peer.agent_pid, cx);
            if let Cmd::OpenTab { from, .. } | Cmd::SendInput { from, .. } | Cmd::Approve { from, .. } | Cmd::Interrupt { from, .. } = &mut cmd {
                from.depth = from.depth.max(verified);
            }
            v.handle_rpc(cmd, peer, window, cx)
        });
    });
    out
}

fn phase_name(p: Option<gtree_core::AgentPhase>, detail: &str) -> &'static str {
    use gtree_core::AgentPhase::*;
    match p {
        None => "not_running",
        Some(Idle) => "idle",
        Some(Waiting) if detail.trim() == gtree_core::agent::IDLE_WAIT_MESSAGE => "idle",
        Some(Waiting) => "waiting_for_user",
        Some(Working) | Some(Tool) => "working",
        Some(Error) => "error",
    }
}

impl RootView {
    pub(crate) fn handle_rpc(&mut self, cmd: Cmd, peer: Peer, window: &mut Window, cx: &mut Context<Self>) -> Reply {
        let src = peer.src_root.clone();
        match cmd {
            Cmd::ListTabs => Reply::Done { data: self.rpc_list_tabs(cx) },
            // 换个 agent 接着做:「换谁接着做?」决策卡(views/handoff_card.rs),用户点主按钮 = 批准
            Cmd::Handoff { worktree, agent, task, prompt, card, from } => self.rpc_handoff(worktree, agent, task, prompt, card, from, window, cx),
            Cmd::Withdraw { id } => {
                cx.default_global::<RpcState>().pending.retain(|p| p.id != id);
                cx.notify();
                Reply::Done { data: Value::Null }
            }
            Cmd::OpenTab { ref worktree, ref agent, ref prompt, ref from, .. } => {
                if let Err(r) = self.check_open(worktree, agent, prompt, cx).and_then(|_| self.check_limits(from, cx)) {
                    return r;
                }
                // 用户对「这个来源项目 → 这个目标项目」点过「总是允许」:不弹卡片,直接做(护栏照查)。
                // 来源以界面认的为准,认不出一律弹卡片
                if is_trusted(src.as_deref(), worktree) {
                    let line = self.card_line(&cmd);
                    let r = self.rpc_execute(None, cmd, src.clone(), peer.agent_pid, window, cx);
                    trusted_notice(&line, window, cx);
                    return r;
                }
                self.queue_rpc(cmd, src, peer.agent_pid, window, cx)
            }
            Cmd::SendInput { ref tab, ref text, .. } => {
                let Some((_, kind)) = self.tab_entry(tab) else {
                    return failed("gtree 里没有这个标签(可能已经关了)。用 list_tabs 看看现在有哪些。", "No such tab in gtree (it may have been closed). Use list_tabs to see what's open.");
                };
                // 只往 agent 里打字:普通 shell 标签里粘贴 + 回车就是替用户执行了一条命令
                if crate::agent_providers::init_registry().get(kind).is_none() {
                    return failed("那个标签里不是 agent(是普通终端),不能往里发话。", "That tab isn't an agent (it's a plain terminal); can't send to it.");
                }
                if text.trim().is_empty() || text.chars().count() > MAX_PROMPT_CHARS {
                    return failed("要发的话是空的或太长。", "The text is empty or too long.");
                }
                // 免批准只限委派开出来的标签;用户自己开的会话一律问
                // 而且得是**这个来源**委派开出来的:被信任的 X 不能免批准给 Z 委派出去的标签发话
                let mine = cx.default_global::<RpcState>().delegated.iter().any(|d| {
                    d.tab == *tab && matches!((&d.src, &src), (Some(a), Some(b)) if gtree_net::look::same_path(a, b))
                });
                if mine && self.tab_entry(tab).is_some_and(|(wt, _)| is_trusted(src.as_deref(), &wt)) {
                    let line = self.card_line(&cmd);
                    let r = self.rpc_execute(None, cmd, src.clone(), peer.agent_pid, window, cx);
                    trusted_notice(&line, window, cx);
                    return r;
                }
                self.queue_rpc(cmd, src, peer.agent_pid, window, cx)
            }
            Cmd::Approve { .. } => self.queue_rpc(cmd, src, peer.agent_pid, window, cx),
            Cmd::Interrupt { ref tab, .. } => {
                let Some((wt, kind)) = self.tab_entry(tab) else {
                    return failed("gtree 里没有这个标签(可能已经关了)。", "No such tab in gtree (it may have been closed).");
                };
                if crate::agent_providers::init_registry().get(kind).is_none() {
                    return failed("那个标签里不是 agent。", "That tab isn't an agent.");
                }
                // 停在授权框 / 问题上时这一下 Esc 等于替用户点「拒绝」:一律问用户
                let sessions = gtree_core::agent::sessions_for(&wt);
                let waiting_user = sessions.iter().find(|s| s.tab == *tab).is_some_and(|s| {
                    s.phase == gtree_core::AgentPhase::Waiting && s.detail.trim() != gtree_core::agent::IDLE_WAIT_MESSAGE
                });
                // 空闲的不用叫停(按 Esc 没意义,还可能打开回退菜单)
                let busy = self.ai_terminals.get(&wt).and_then(|w| w.tabs.iter().find(|t| t.id() == tab)).and_then(|t| t.title_phase(cx)).is_some_and(|p| p.is_busy());
                if !busy && !waiting_user {
                    return failed("它现在没在干活,不用叫停。要给它新指示用 send_to_tab。", "It isn't working right now, so there's nothing to stop. Use send_to_tab to give it new instructions.");
                }
                // 免批准只给**当初委派它的那个 agent 本人**(按 socket 对端进程认,不是同项目的谁都行)
                let mine = !waiting_user
                    && peer.agent_pid != 0
                    && cx.default_global::<RpcState>().delegated.iter().any(|d| d.tab == *tab && d.src_pid == peer.agent_pid);
                if mine {
                    return self.rpc_execute(None, cmd, src, peer.agent_pid, window, cx);
                }
                self.queue_rpc(cmd, src, peer.agent_pid, window, cx)
            }
            // 读屏不弹卡片,但只给认得出的 agent(socket 对端沿父进程链找得到 claude / codex):
            // 随便一个本机进程连上来就能翻所有标签的屏幕不行
            Cmd::ReadScreen { .. } if peer.agent_pid == 0 => {
                tracing::warn!("rpc: read_screen from unrecognized peer, refused");
                failed(
                    "gtree 认不出是哪个 agent 在读屏(只接受从 Claude Code / Codex 里发起的请求)。",
                    "gtree couldn't tell which agent is asking (screen reads are only accepted from Claude Code / Codex).",
                )
            }
            Cmd::ReadScreen { tab, lines } => match self.find_terminal(&tab, cx) {
                Some(term) => {
                    tracing::info!(tab, agent_pid = peer.agent_pid, src = ?peer.src_root, "rpc: read_screen");
                    let text = term.read(cx).text();
                    let all: Vec<&str> = text.lines().collect();
                    let n = lines.clamp(1, 200);
                    let tail = all[all.len().saturating_sub(n)..].join("\n");
                    Reply::Done { data: json!({ "text": tail.trim_end() }) }
                }
                None => failed("gtree 里没有这个标签(可能已经关了)。", "No such tab in gtree (it may have been closed)."),
            },
        }
    }

    /// 护栏(界面强制,不靠插件自觉):委派层数、同时在跑的委派 agent 数。
    fn check_limits(&self, from: &Origin, cx: &mut Context<Self>) -> Result<(), Reply> {
        use gtree_net::gui_rpc::{MAX_ACTIVE, MAX_DEPTH};
        if from.depth >= MAX_DEPTH {
            return Err(Reply::Failed {
                code: String::new(),
                error: if gtree_net::en() {
                    format!("You were delegated {MAX_DEPTH} levels deep already, so you can't delegate further. Do it yourself, or report back to whoever delegated to you.")
                } else {
                    format!("你已经是第 {MAX_DEPTH} 层委派出来的 agent,不能再往下委派了。自己做,或者把情况汇报给委派你的那一方。")
                },
            });
        }
        // 只数、不改列表:清理已关的标签并给它们收尾是巡检(watch_delegated)的事,这里改了巡检就找不到它们了。
        // 标签还开着、而且**正在干活**的才算数(做完停着等下一句的不花钱、不改代码)
        let list = cx.default_global::<RpcState>().delegated.clone();
        let n = list
            .iter()
            .filter(|d| {
                let Some(terms) = self.ai_terminals.get(&d.worktree) else { return false };
                let Some(ix) = terms.tabs.iter().position(|t| t.id() == d.tab) else { return false };
                let phases = self.tab_phases(&d.worktree, &gtree_core::agent::sessions_for(&d.worktree), cx);
                phases.get(ix).copied().flatten().is_some_and(|p| p.is_busy())
            })
            .count();
        if n >= MAX_ACTIVE {
            return Err(Reply::Failed {
                code: String::new(),
                error: if gtree_net::en() {
                    format!("{n} delegated agents are already running (limit {MAX_ACTIVE}). Wait for one to finish (wait_tab_idle) or ask the user to close one.")
                } else {
                    format!("已经有 {n} 个委派出去的 agent 在跑(上限 {MAX_ACTIVE})。等其中一个做完(wait_tab_idle),或请用户关掉一个。")
                },
            });
        }
        Ok(())
    }

    fn check_open(&self, worktree: &Path, agent: &str, prompt: &str, cx: &App) -> Result<(), Reply> {
        if !worktree.is_dir() {
            return Err(failed("那个 worktree 目录不存在。", "That worktree directory doesn't exist."));
        }
        let reg = crate::agent_providers::init_registry();
        let Some(provider) = reg.get(agent).filter(|p| p.supports_delegation()) else {
            let supported: Vec<&str> = reg.all().into_iter().filter(|p| p.supports_delegation()).map(|p| p.id()).collect();
            let list = supported.join(" / ");
            return Err(Reply::Failed {
                code: String::new(),
                error: if gtree_net::en() {
                    format!("agent must be one of: {list}.")
                } else {
                    format!("agent 只能是 {list}。")
                },
            });
        };
        if !provider.always_visible() && !provider.is_detected() {
            let name = provider.name();
            return Err(Reply::Failed {
                code: String::new(),
                error: if gtree_net::en() {
                    format!("{name} isn't installed on this computer.")
                } else {
                    format!("这台电脑上没装 {name}。")
                },
            });
        }
        if prompt.trim().is_empty() || prompt.chars().count() > MAX_PROMPT_CHARS {
            return Err(failed("交给它的任务是空的或太长。", "The task is empty or too long."));
        }
        // 项目要在 gtree 里开着:不然标签开在看不见的地方
        let root = gtree_core::worktree::discover_workspace_root(worktree).ok();
        let open = root.is_some_and(|r| self.workspaces.iter().any(|w| gtree_net::look::same_path(&w.read(cx).root, &r)));
        if !open {
            return Err(failed(
                "这个项目没在 gtree 里打开,请用户先在 gtree 里打开它。",
                "That project isn't open in gtree; ask the user to open it in gtree first.",
            ));
        }
        Ok(())
    }

    fn queue_rpc(&mut self, cmd: Cmd, src: Option<PathBuf>, src_pid: u32, window: &mut Window, cx: &mut Context<Self>) -> Reply {
        let id = gtree_net::gui_rpc::new_id();
        let nonce = gtree_net::gui_rpc::new_nonce();
        let line = self.card_line(&cmd);
        let (to, program) = self.card_target(&cmd);
        let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        // 用户不在 gtree 前面:发系统通知,点了回到发起的那条线
        if !crate::notify::app_is_frontmost() {
            let from = origin_of(&cmd);
            let wd = if from.cwd.as_os_str().is_empty() { PathBuf::from("/") } else { from.cwd.clone() };
            crate::notify::waiting(t().delegate.header, &line, &wd);
        }
        tracing::info!(id, "rpc-card: {line}");
        let st = cx.default_global::<RpcState>();
        // 发起的进程已经不在了的(调用方取消、插件被杀)顺手清掉:进程号以后可能被别的程序复用
        st.pending.retain(|p| caller_alive(&p.cmd));
        st.pending.push(PendingReq { id: id.clone(), nonce: nonce.clone(), cmd, src, src_pid, line, to, program, created, front_since: std::time::Instant::now() });
        cx.notify();
        // 调试版验收用:GTREE_DEBUG_AUTOCONFIRM=1 一秒后替用户点「批准」(卡片文字照样打进日志)
        if cfg!(debug_assertions) && std::env::var("GTREE_DEBUG_AUTOCONFIRM").is_ok() {
            let id = id.clone();
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                let _ = this.update_in(cx, |v, w, cx| v.rpc_decide(&id, true, w, cx));
            })
            .detach();
        }
        Reply::Pending { id, nonce }
    }

    /// 键盘批准 / 拒绝最前面那张卡片(⌘↩ / ⌘.)。没有卡片返回 false(快捷键放行给别处)。
    pub(crate) fn rpc_key_decide(&mut self, approved: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((id, since)) =
            cx.try_global::<RpcState>().and_then(|st| st.pending.iter().find(|p| caller_alive(&p.cmd)).map(|p| (p.id.clone(), p.front_since)))
        else {
            return false;
        };
        // 刚顶上来不到 1 秒:这一下多半是冲着别处按的,放行
        if since.elapsed() < KEY_GRACE {
            return false;
        }
        self.rpc_decide(&id, approved, window, cx);
        true
    }

    /// 待批准的委派卡片(给手机远程用:在手机上看到、批准 / 拒绝;有新的时推送)。只列发起方还在等的。
    pub(crate) fn rpc_cards(&self, cx: &App) -> Vec<CardInfo> {
        let Some(st) = cx.try_global::<RpcState>() else { return Vec::new() };
        st.pending
            .iter()
            .filter(|p| caller_alive(&p.cmd))
            .map(|p| CardInfo {
                id: p.id.clone(),
                kind: match p.cmd {
                    Cmd::OpenTab { .. } => "open",
                    Cmd::SendInput { .. } => "send",
                    Cmd::Interrupt { .. } => "interrupt",
                    _ => "approve",
                },
                from: origin_of(&p.cmd).place,
                to: p.to.clone(),
                program: p.program.clone(),
                since: p.created,
                line: p.line.clone(),
                body: card_body(&p.cmd),
                opens_tab: matches!(p.cmd, Cmd::OpenTab { .. }),
                source_verified: p.src.is_some(),
            })
            .collect()
    }

    /// 手机上点了「批准」/「拒绝」。和电脑上点是同一条路(护栏照查);卡片已经不在了
    /// (电脑上处理过、调用方不等了)返回 false,手机提示「已经处理过了」。
    pub(crate) fn rpc_decide_remote(&mut self, id: &str, approved: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let live = cx.try_global::<RpcState>().is_some_and(|st| st.pending.iter().any(|p| p.id == id && caller_alive(&p.cmd)));
        if !live {
            return false;
        }
        tracing::info!(id, approved, "rpc: decided from phone");
        self.rpc_decide(id, approved, window, cx)
    }

    /// 用户点了「批准」/「拒绝」(卡片按钮、键盘、手机远程都走这里)。返回这一下有没有生效:
    /// 卡片已经被处理过(另一头抢先了)就什么都不做、返回 false。
    pub(crate) fn rpc_decide(&mut self, id: &str, approved: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(req) = cx.default_global::<RpcState>().take(id) else { return false };
        cx.notify();
        let reply = if !approved {
            match req.cmd {
                Cmd::Approve { .. } => Reply::Done { data: json!({ "approved": false }) },
                _ => declined(),
            }
        } else {
            self.rpc_execute(Some(id), req.cmd, req.src, req.src_pid, window, cx)
        };
        if let Err(e) = gtree_net::gui_rpc::write_result(id, &req.nonce, &reply) {
            tracing::warn!(id, error = %e, "rpc: write result failed");
        }
        true
    }

    /// 卡片上点「总是允许这个项目」:记住,再按批准做。
    fn rpc_always_allow(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let pair = cx.try_global::<RpcState>().and_then(|st| st.pending.iter().find(|p| p.id == id)).and_then(|p| {
            let target = match &p.cmd {
                Cmd::OpenTab { worktree, .. } => Some(worktree.clone()),
                Cmd::SendInput { tab, .. } => self.tab_entry(tab).map(|(wt, _)| wt),
                _ => None,
            }?;
            Some((p.src.clone()?, target))
        });
        if let Some((src, target)) = pair {
            if let Ok(dst) = gtree_core::worktree::discover_workspace_root(&target) {
                set_trusted(&src, &dst, true);
            }
        }
        self.rpc_decide(id, true, window, cx);
    }

    /// 卡片的目标「项目 / worktree」和程序名(给手机看)。
    fn card_target(&self, cmd: &Cmd) -> (String, String) {
        let program = |kind: &str| {
            crate::agent_providers::init_registry()
                .get(kind)
                .map(|p| p.name())
                .unwrap_or("Claude Code")
                .to_string()
        };
        match cmd {
            Cmd::OpenTab { worktree, agent, .. } => (place_of(worktree), program(agent)),
            Cmd::SendInput { tab, .. } | Cmd::Interrupt { tab, .. } => match self.tab_entry(tab) {
                Some((wt, kind)) => (place_of(&wt), program(kind)),
                None => (tab.clone(), String::new()),
            },
            _ => (String::new(), String::new()),
        }
    }

    /// 批准了(或项目受信任)之后真正去做。`id` 只用来打日志。
    fn rpc_execute(&mut self, id: Option<&str>, cmd: Cmd, src: Option<PathBuf>, src_pid: u32, window: &mut Window, cx: &mut Context<Self>) -> Reply {
        tracing::info!(id = id.unwrap_or("trusted"), "rpc: executing");
        match cmd {
            Cmd::Approve { .. } => Reply::Done { data: json!({ "approved": true }) },
            Cmd::OpenTab { worktree, agent, prompt, from, task } => {
                // 批准之后到现在又开了别的:再查一次上限
                if let Err(r) = self.check_limits(&from, cx) {
                    return r;
                }
                // 发起方属于某个任务:帮手带上 GTREE_TASK(+ 帮手身份),它的每一轮挂到同一任务下(交接 P3)
                let tab = self.spawn_delegated(&worktree, &agent, &prompt, from.depth + 1, task, window, cx);
                cx.default_global::<RpcState>().delegated.push(Delegated { tab: tab.clone(), worktree: worktree.clone(), depth: from.depth + 1, src, src_pid });
                self.watch_delegated(window, cx);
                if agent == "claude" {
                    self.accept_trust_prompt(&tab, window, cx);
                }
                Reply::Done { data: json!({ "tab": tab, "worktree": worktree }) }
            }
            Cmd::SendInput { tab, text, .. } => self.rpc_send_input(&tab, &text, cx),
            Cmd::Interrupt { tab, .. } => match self.find_terminal(&tab, cx) {
                Some(term) => {
                    term.update(cx, |t, cx| t.input(&b"\x1b"[..], cx));
                    Reply::Done { data: json!({ "interrupted": true }) }
                }
                None => failed("那个标签已经关了。", "That tab has been closed."),
            },
            Cmd::ListTabs | Cmd::Withdraw { .. } | Cmd::ReadScreen { .. } | Cmd::Handoff { .. } => Reply::Done { data: Value::Null },
        }
    }

    /// 委派开出来的标签被关了(发起方又没在等)→ 账本那条委派记成失败,别让关系图上的线一直流动。
    /// 有委派标签时每 10 秒看一次,都没了就停。
    fn watch_delegated(&self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut cx.default_global::<RpcState>().watching, true) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_secs(10)).await;
            let gone = this.update(cx, |v, cx| {
                let all = cx.default_global::<RpcState>().delegated.clone();
                let (open, gone): (Vec<_>, Vec<_>) = all.into_iter().partition(|d| v.find_terminal(&d.tab, cx).is_some());
                let st = cx.default_global::<RpcState>();
                let stop = open.is_empty();
                st.delegated = open;
                if stop {
                    st.watching = false;
                }
                (gone, stop)
            });
            let Ok((gone, stop)) = gone else { break };
            if !gone.is_empty() {
                cx.background_executor()
                    .spawn(async move {
                        let Ok(l) = gtree_net::ledger::Ledger::open_default() else { return };
                        for d in gone {
                            if let Some(id) = gtree_net::orchestrate::link_of(&d.tab) {
                                let note = gtree_net::tr("委派的标签被关掉了,没做完。", "The delegated tab was closed before it finished.");
                                let _ = l.finish_running_link(id, gtree_net::ledger::LinkStatus::Failed, note, 0);
                            }
                        }
                    })
                    .await;
            }
            if stop {
                break;
            }
        })
        .detach();
    }

    /// 新 worktree 第一次开 Claude Code 会先问「信任这个目录吗」,停在那里、任务一直不开始。
    /// 用户刚批准了「在这里开 agent 干这件事」,等于答过了:看到这个提示就替他选默认的「是」。
    /// 只认这一个提示、只按一次回车,claude 起来(标题变成它的状态)或 30 秒后就不再看。
    fn accept_trust_prompt(&self, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        let tab = tab.to_string();
        cx.spawn_in(window, async move |this, cx| {
            for i in 0..60 {
                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                let done = this.update(cx, |v, cx| {
                    let Some(term) = v.find_terminal(&tab, cx) else { return true };
                    // 只看屏幕最后一截:回滚区里可能留着以前的信任提示
                    let (text, started) = {
                        let t = term.read(cx);
                        (screen_tail(&t.text(), 40), super::ai_terminal::claude_phase(t.title()).is_some())
                    };
                    if i == 6 {
                        tracing::debug!(tab, "delegate tab screen: {}", text.lines().filter(|l| !l.trim().is_empty()).take(12).collect::<Vec<_>>().join(" | "));
                    }
                    match trust_prompt(&text) {
                        // 光标在「是」上才回车;默认停在「No, exit」,先往下挪一格,下一轮看准了再按
                        Some(true) => {
                            tracing::info!(tab, "delegate: accepted the folder-trust prompt");
                            term.update(cx, |t, cx| t.input(&b"\r"[..], cx));
                            true
                        }
                        Some(false) => {
                            term.update(cx, |t, cx| t.input(&b"\x1b[B"[..], cx));
                            false
                        }
                        None => started,
                    }
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        })
        .detach();
    }

    /// 手机上新开任务(`POST /api/task`,B19 第 5 步):手机就是人在点,不弹卡片,和电脑上「⌘T 带一句话新开」走同一个函数。
    /// `path` 必须正好是某个在 gtree 里开着的项目的某条 worktree(不接受项目里的任意子目录);agent 要装了、能委派。
    pub(crate) fn remote_start_task(&mut self, path: &Path, agent: &str, prompt: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<String, gtree_remote::TaskError> {
        use gtree_remote::TaskError;
        if prompt.trim().is_empty() || prompt.chars().count() > MAX_PROMPT_CHARS {
            return Err(TaskError::BadPrompt);
        }
        let known = path.is_dir()
            && self.workspaces.iter().any(|w| w.read(cx).worktrees.iter().any(|wt| gtree_net::look::same_path(&wt.path, path)));
        if !known {
            return Err(TaskError::NoWorktree);
        }
        let reg = crate::agent_providers::init_registry();
        let Some(provider) = reg.get(agent).filter(|p| p.supports_delegation()) else { return Err(TaskError::NoAgent) };
        if !provider.always_visible() && !provider.is_detected() {
            return Err(TaskError::NoAgent);
        }
        tracing::info!(path = %path.display(), agent, "remote: phone started a task");
        let tab = self.spawn_agent_terminal(path, agent, None, Some(prompt), true, window, cx);
        // 新 worktree 第一次开 Claude Code 会先问「信任这个目录吗」:用户在手机上点了「在这里开工」,等于答过了
        if agent == "claude" {
            self.accept_trust_prompt(&tab, window, cx);
        }
        cx.notify();
        Ok(tab)
    }

    /// 给决策卡用(交接开出来的 Claude Code 标签同样会被问「信任这个目录吗」)。
    pub(crate) fn accept_trust_prompt_pub(&self, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.accept_trust_prompt(tab, window, cx);
    }

    /// 往别的 agent 的标签里打字:只在它停着、没在等用户、输入框是空的、开了括号粘贴时打(规则见 `say.rs`)。
    fn rpc_send_input(&mut self, tab: &str, text: &str, cx: &mut Context<Self>) -> Reply {
        match self.say_to_tab(tab, text, super::say::SayPolicy::Delegate, cx) {
            Ok(()) => Reply::Done { data: json!({ "sent": true }) },
            Err(e) => {
                let (zh, en) = e.agent_text();
                failed(zh, en)
            }
        }
    }

    /// 界面里开着的终端标签:哪条线、什么程序、状态、会话。
    fn rpc_list_tabs(&self, cx: &App) -> Value {
        let mut out = Vec::new();
        for (wt, terms) in &self.ai_terminals {
            let sessions = gtree_core::agent::sessions_for(wt);
            let phases = self.tab_phases(wt, &sessions, cx);
            for (i, tab) in terms.tabs.iter().enumerate() {
                let id = tab.id();
                let st = sessions.iter().find(|s| s.tab == id);
                let label = self.term_tab_info(wt, id, cx).map(|(_, _, l)| l).unwrap_or_default();
                out.push(json!({
                    "tab": id,
                    "worktree": wt,
                    "program": tab.agent_kind(),
                    "title": label,
                    "state": phase_name(phases.get(i).copied().flatten(), st.map(|s| s.detail.as_str()).unwrap_or("")),
                    // 只看终端标题的状态:hook 失联(Esc 打断后没有 Stop)时 `state` 还是「在干活」,标题已经是 ✳
                    "title_state": phase_name(tab.title_phase(cx), ""),
                    "detail": st.map(|s| s.detail.clone()).unwrap_or_default(),
                    "session": st.map(|s| s.session.clone()).unwrap_or_default(),
                    "current": i == terms.active,
                }));
            }
        }
        Value::Array(out)
    }

    /// 右下角的待批准卡片。没有就不画。
    pub(crate) fn render_rpc_cards(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // 发起的进程已经不在了(取消了 / 插件脚本被杀)的不显示,没人等它的结果
        let pending: Vec<&PendingReq> = cx
            .try_global::<RpcState>()?
            .pending
            .iter()
            .filter(|p| caller_alive(&p.cmd))
            .collect();
        let first = *pending.first()?;
        let more = pending.len() - 1;
        let tr = &t().delegate;
        let theme = cx.theme();
        let (id, is_open) = (first.id.clone(), matches!(first.cmd, Cmd::OpenTab { .. }));
        let body = card_body(&first.cmd);
        let (id_ok, id_no, id_always) = (id.clone(), id.clone(), id.clone());
        // 认不出来源的不给「总是允许」(不知道放行的是谁)
        let can_trust = first.src.is_some() && matches!(first.cmd, Cmd::OpenTab { .. } | Cmd::SendInput { .. });
        let unverified = first.src.is_none();
        let card_agent: Option<&str> = match &first.cmd {
            Cmd::OpenTab { agent, .. } => Some(agent.as_str()),
            Cmd::SendInput { tab, .. } | Cmd::Interrupt { tab, .. } => self.tab_entry(tab).map(|(_, k)| k),
            _ => None,
        };
        let card_icon = super::common::agent_logo_icon(card_agent);
        let card_icon_color = super::common::agent_brand_color(card_agent, super::tokens::ai());
        let card = v_flex()
            .id("rpc-card")
            .occlude()
            .w(px(380.))
            .p_3()
            .gap_2()
            .rounded_lg()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .text_sm()
            .text_color(theme.foreground)
            .child(
                h_flex()
                    .gap_1p5()
                    .child(licon(card_icon).size_4().text_color(card_icon_color).flex_none())
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(tr.header))
                    .when(more > 0, |d| d.child(div().ml_auto().text_xs().text_color(theme.muted_foreground).child((tr.more)(more)))),
            )
            .child(div().text_color(theme.muted_foreground).child(first.line.clone()))
            .when(unverified, |d| d.child(div().text_xs().text_color(super::tokens::warn()).child(tr.unverified_source)))
            .when(matches!(&first.cmd, Cmd::OpenTab { agent, .. } if agent == "claude"), |d| {
                d.child(div().text_xs().text_color(theme.muted_foreground).child(tr.auto_trust_note))
            })
            .child(
                div()
                    .id("rpc-card-body")
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .p_2()
                    .rounded_md()
                    .bg(theme.secondary)
                    .text_xs()
                    .font_family("Menlo")
                    .child(body),
            )
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .when(can_trust, |d| {
                        d.child(
                            Button::new("rpc-always")
                                .small()
                                .ghost()
                                .label(tr.always_allow)
                                .on_click(cx.listener(move |v, _, w, cx| v.rpc_always_allow(&id_always, w, cx))),
                        )
                    })
                    .child(
                        Button::new("rpc-deny")
                            .small()
                            .label(tr.deny)
                            .on_click(cx.listener(move |v, _, w, cx| {
                                v.rpc_decide(&id_no, false, w, cx);
                            })),
                    )
                    .child(
                        Button::new("rpc-approve")
                            .small()
                            .primary()
                            .label(if is_open { tr.approve_open } else { tr.approve })
                            .on_click(cx.listener(move |v, _, w, cx| {
                                v.rpc_decide(&id_ok, true, w, cx);
                            })),
                    ),
            );
        let card = card.child(div().flex().justify_end().text_xs().text_color(theme.muted_foreground).child(tr.keys_hint));
        Some(div().absolute().bottom(px(40.)).right(px(16.)).child(card).into_any_element())
    }
}

/// Claude Code 的「信任这个目录吗」提示。实测(2.x):
/// ```text
///  ❯ No, exit
///    Yes, I trust this folder
/// ```
/// 默认停在「No, exit」—— 直接回车 claude 就退了。返回 `Some(光标是不是在「是」那一行)`;不是这个提示为 None。
fn trust_prompt(screen: &str) -> Option<bool> {
    let lower = screen.to_lowercase();
    if !(lower.contains("trust") && lower.contains("enter to confirm")) {
        return None;
    }
    let yes = screen.lines().find(|l| {
        let l = l.to_lowercase();
        l.contains("yes, i trust this folder")
    })?;
    Some(yes.trim_start().starts_with('❯'))
}

#[cfg(test)]
mod take_tests {
    use super::{PendingReq, RpcState};
    use gtree_net::gui_rpc::{Cmd, Origin};

    fn req(id: &str) -> PendingReq {
        PendingReq {
            id: id.into(),
            nonce: String::new(),
            cmd: Cmd::Approve { title: "t".into(), detail: String::new(), from: Origin::default() },
            src: None,
            src_pid: 0,
            line: String::new(),
            to: String::new(),
            program: String::new(),
            created: 0,
            front_since: std::time::Instant::now() - std::time::Duration::from_secs(5),
        }
    }

    /// 电脑上点和手机上点同一张卡:只有第一下取得到,第二下什么都不做(批准只生效一次)。
    #[test]
    fn 同一张卡只取得到一次() {
        let mut st = RpcState { pending: vec![req("a"), req("b")], ..Default::default() };
        assert!(st.take("a").is_some());
        assert!(st.take("a").is_none());
        assert!(st.take("nope").is_none());
        assert_eq!(st.pending.len(), 1);
        // 顶到最前的那张重新计防误触时间
        assert!(st.pending[0].front_since.elapsed() < std::time::Duration::from_secs(1));
        assert!(st.take("b").is_some());
        assert!(st.pending.is_empty());
    }
}

#[cfg(test)]
mod trust_tests {
    use super::trust_prompt;

    #[test]
    fn trust_prompt_cursor() {
        let base = " Quick safety check: Is this a project you created or one you trust?\n\n ❯ No, exit\n   Yes, I trust this folder\n\n Enter to confirm · Esc to cancel";
        assert_eq!(trust_prompt(base), Some(false));
        let moved = base.replace(" ❯ No, exit\n   Yes", "   No, exit\n ❯ Yes");
        assert_eq!(trust_prompt(&moved), Some(true));
        assert_eq!(trust_prompt("✳ Claude Code\n> "), None);
    }
}

fn origin_of(cmd: &Cmd) -> Origin {
    match cmd {
        Cmd::OpenTab { from, .. } | Cmd::SendInput { from, .. } | Cmd::Approve { from, .. } | Cmd::Interrupt { from, .. } => from.clone(),
        _ => Origin::default(),
    }
}

/// 卡片正文:交给对方的原话 / 要确认的事。
fn card_body(cmd: &Cmd) -> String {
    match cmd {
        Cmd::OpenTab { prompt, .. } => prompt.clone(),
        Cmd::SendInput { text, .. } => text.clone(),
        Cmd::Approve { title, detail, .. } => if detail.is_empty() { title.clone() } else { format!("{title}\n\n{detail}") },
        _ => String::new(),
    }
}

fn place_of(p: &Path) -> String {
    let wt = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    match gtree_core::worktree::discover_workspace_root(p).ok().and_then(|r| r.file_name().map(|n| n.to_string_lossy().to_string())) {
        Some(proj) if proj != wt => format!("{proj} / {wt}"),
        _ => wt,
    }
}

// ── 「总是允许这个项目」 ─────────────────────────────────────────────

const TRUST_KEY: &str = "delegate.trusted";

/// 用户点过「总是允许」的 (来源项目根, 目标项目根)。偏好里一行一对,Tab 分隔。
/// 只认来源 → 目标这一对:对 Y 点过「总是允许」不等于任何项目里的 agent 都能在 Y 开标签。
pub(crate) fn trusted_pairs() -> Vec<(PathBuf, PathBuf)> {
    crate::prefs::get_str(TRUST_KEY)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(a, b)| (PathBuf::from(a), PathBuf::from(b)))
        .collect()
}

pub(crate) fn set_trusted(src: &Path, dst: &Path, on: bool) {
    let same = |a: &Path, b: &Path| gtree_net::look::same_path(a, b);
    let mut v = trusted_pairs();
    v.retain(|(a, b)| !(same(a, src) && same(b, dst)));
    if on {
        v.push((src.to_path_buf(), dst.to_path_buf()));
    }
    let text = v.iter().map(|(a, b)| format!("{}\t{}", a.display(), b.display())).collect::<Vec<_>>().join("\n");
    crate::prefs::set_str(TRUST_KEY, &text);
}

fn is_trusted(src: Option<&Path>, target_wt: &Path) -> bool {
    let Some(src) = src else { return false };
    let pairs = trusted_pairs();
    !pairs.is_empty()
        && gtree_core::worktree::discover_workspace_root(target_wt).is_ok_and(|dst| {
            pairs.iter().any(|(a, b)| gtree_net::look::same_path(a, src) && gtree_net::look::same_path(b, &dst))
        })
}

/// 受信任直接放行时给一条轻提示:事后看得出谁替你开了什么。
fn trusted_notice(line: &str, window: &mut Window, cx: &mut Context<RootView>) {
    use gpui_component::{notification::Notification, WindowExt as _};
    window.push_notification(Notification::new().title(t().delegate.trusted_ran).message(line.to_string()), cx);
}

/// 发起请求的进程还在等(没有进程号的当作在)。
fn caller_alive(cmd: &Cmd) -> bool {
    let pid = origin_of(cmd).pid;
    pid == 0 || gtree_core::agent::pid_alive(pid as i32)
}

/// 终端文字的最后 `n` 行(提示、输入框都在屏幕底部;回滚区里的旧内容不算)。
fn screen_tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

impl RootView {
    /// 进程号为 `agent_pid` 的 agent 是第几层委派出来的:hook 记下了每个会话的 agent 进程号和所在标签,
    /// 标签是委派开出来的就是那一层;认不出(用户自己开的、别的终端里的)是 0。
    fn depth_of_agent(&self, agent_pid: u32, cx: &mut Context<Self>) -> u32 {
        if agent_pid == 0 {
            return 0;
        }
        let delegated = cx.default_global::<RpcState>().delegated.clone();
        delegated
            .iter()
            .filter(|d| gtree_core::agent::sessions_for(&d.worktree).iter().any(|s| s.tab == d.tab && s.pid == agent_pid))
            .map(|d| d.depth)
            .max()
            .unwrap_or(0)
    }

    /// 标签在哪条线、里面跑的是什么(`claude` / `codex` / `shell`)。
    fn tab_entry(&self, tab: &str) -> Option<(PathBuf, &'static str)> {
        self.ai_terminals.iter().find_map(|(wt, w)| w.tabs.iter().find(|t| t.id() == tab).map(|t| (wt.clone(), t.agent_kind())))
    }

    /// 卡片第二行:谁、要在哪、做什么。
    fn card_line(&self, cmd: &Cmd) -> String {
        let tr = &t().delegate;
        let from = origin_of(cmd);
        let who = if from.place.is_empty() { tr.unknown_from.to_string() } else { from.place.clone() };
        let program = |kind: &str| {
            crate::agent_providers::init_registry()
                .get(kind)
                .map(|p| p.name())
                .unwrap_or("Claude Code")
        };
        match cmd {
            Cmd::OpenTab { worktree, agent, .. } => (tr.open_line)(&who, &place_of(worktree), program(agent)),
            Cmd::SendInput { tab, .. } => match self.tab_entry(tab) {
                Some((wt, kind)) => (tr.send_line)(&who, &format!("{} · {}", place_of(&wt), program(kind))),
                None => (tr.send_line)(&who, tab),
            },
            Cmd::Interrupt { tab, .. } => match self.tab_entry(tab) {
                Some((wt, kind)) => (tr.interrupt_line)(&who, &format!("{} · {}", place_of(&wt), program(kind))),
                None => (tr.interrupt_line)(&who, tab),
            },
            _ => (tr.approve_line)(&who),
        }
    }
}

/// 设置 →「插件」下面的 agent 插件列表:内置的、用户自己的、写错了的(说清哪里不对)。
/// 读目录有一点开销,结果缓存 2 秒(设置面板开着时每次重画都会来)。
/// 设置「Agent」页「委派时不再问我」:批准委派时选了「这个来源总是允许」的组合,每个一行(来源 → 目标 · 撤销)。
/// 组合很少,普通 children 即可。
pub(crate) fn trusted_rows(fg: Hsla, muted: Hsla) -> Vec<AnyElement> {
    let tr = &t().delegate;
    trusted_pairs()
        .into_iter()
        .enumerate()
        .map(|(i, (src, root))| {
            let nm = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            h_flex()
                .gap_2()
                .items_center()
                .child(div().flex_none().text_sm().text_color(fg).child(nm(&src)))
                .child(super::common::licon("arrow-right").size_3p5().flex_none().text_color(muted))
                .child(div().flex_1().min_w_0().text_sm().text_color(fg).truncate().child(nm(&root)))
                .child(Button::new(("settings-untrust", i)).small().ghost().label(tr.revoke).on_click(move |_, _, cx| {
                    set_trusted(&src, &root, false);
                    cx.refresh_windows();
                }))
                .into_any_element()
        })
        .collect()
}

/// 设置「插件」页「AI 能用的工作流」:每个 agent 插件一行 +「让 AI 帮我写一个」「打开插件文件夹」。
pub(crate) fn agent_plugins_block(fg: Hsla, muted: Hsla, cx: &App) -> AnyElement {
    use std::sync::Mutex;
    use std::time::Instant;
    static CACHE: Mutex<Option<(Instant, Vec<gtree_net::plugins::Entry>)>> = Mutex::new(None);
    let entries = {
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if c.as_ref().is_none_or(|(t, _)| t.elapsed().as_secs() >= 2) {
            *c = Some((Instant::now(), gtree_net::plugins::scan()));
        }
        c.as_ref().map(|(_, v)| v.clone()).unwrap_or_default()
    };
    let tr = &t().delegate;
    let en = !matches!(crate::i18n::lang(), crate::i18n::Lang::Zh);
    let theme = cx.theme();
    let danger = super::tokens::danger();
    let rows = entries.into_iter().map(move |e| {
        let tag = if e.builtin { tr.tag_builtin } else { tr.tag_user };
        let (name, desc, warn) = match &e.plugin {
            Ok(p) => {
                let title = if en && !p.title_en.is_empty() { p.title_en.clone() } else { p.title.clone() };
                let d = if en && !p.description_en.is_empty() { p.description_en.clone() } else { p.description.clone() };
                (format!("{title} · {}", p.name), if e.overridden { tr.overridden.to_string() } else { d }, false)
            }
            Err(why) => {
                use gtree_net::plugins::LoadError as E;
                let why = match why {
                    E::Manifest(m) => (tr.err_manifest)(m),
                    E::BadName(n) => (tr.err_name)(n),
                    E::BadParamName(n) => (tr.err_param_name)(n),
                    E::BadParamType(n, ty) => (tr.err_param_type)(n, ty),
                    E::NoScript(r) => (tr.err_script)(r),
                };
                (e.dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), format!("{} · {why}", tr.broken), true)
            }
        };
        h_flex()
            .gap_2()
            .items_start()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(div().text_sm().text_color(fg).child(name))
                            .child(div().flex_none().text_xs().px_1().rounded_sm().bg(theme.secondary).text_color(muted).child(tag)),
                    )
                    .child(div().text_xs().text_color(if warn { danger } else { muted }).line_clamp(3).child(desc)),
            )
    });
    v_flex()
        .gap_3()
        .child(div().text_xs().text_color(muted).child(tr.plugins_desc))
        .children(rows)
        .child(
            h_flex().gap_2().child(
                Button::new("settings-write-plugin")
                    .small()
                    .primary()
                    .label(tr.write_with_ai)
                    .on_click(|_, window, cx| {
                        let Some(dir) = gtree_net::plugins::user_dir() else { return };
                        let _ = std::fs::create_dir_all(&dir);
                        // 内置插件先写出来,给 AI 当范例
                        let _ = gtree_net::plugins::scan();
                        let Some(root) = crate::app::root_view(cx) else { return };
                        super::settings::close(cx);
                        root.update(cx, |v, cx| {
                            let Some(wt) = v.workspace.read(cx).active_worktree_info().map(|w| w.path.clone()) else { return };
                            v.spawn_claude_in(&wt, &dir, t().delegate.author_prompt, window, cx);
                            v.set_tab(super::root::ActiveTab::Chat, cx);
                            v.ai_focus_pending = true;
                            cx.notify();
                        });
                    }),
            )
            .child(
                Button::new("settings-open-plugins")
                    .small()
                    .label(tr.open_folder)
                    .on_click(|_, _, _| {
                        if let Some(d) = gtree_net::plugins::user_dir() {
                            let _ = std::fs::create_dir_all(&d);
                            let _ = std::process::Command::new("open").arg(d).spawn();
                        }
                    }),
            ),
        )
        .into_any_element()
}
