//! 「换谁接着做?」决策卡(交接 P2 界面,产品评审定稿 2026-11-30;设计见 docs/handoff.md)。
//!
//! 三种来由,同一张卡,挂在出问题的那个终端下方(P1 提示条展开的样子):
//! ① 被迫停下(P1 提示条上点「换谁接着做?」)② agent 主动交出(MCP `handoff`)/ 命令 `gtree handoff`(经 gui.sock)
//! ③ 用户自己点(标签右键)。②走 gui_rpc 的 `Cmd::Handoff`:用户点主按钮 = 批准,结果写回调用方(它记账本);
//! ①③在界面里发起:交接包在后台拼,批准后后台记账本。
//!
//! 候选的可用状态(装没装 / 登没登录 / 额度)在卡片打开时后台读一次(`AgentProvider::availability`,有缓存),不轮询。
//! 接手之后:新标签名「codex 1 · 接手」,原标签灰掉「… · 已交给 Codex」、下方提示条「已交给 Codex 接着做 · 去看看」;
//! 原 agent 恢复(额度到点)且接手方空闲时,在接手方终端下方、待处理「也许要留意」里提「交回」,并发一条电脑通知。
//!
//! 状态放 Global(同 `gui_rpc.rs`,不加 RootView 字段)。

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gtree_net::gui_rpc::{HandoffCard, Origin, Reply};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::common::licon;
use super::root::RootView;
use crate::agent_providers::Availability;
use crate::i18n::t;

/// 卡上的一行。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Row {
    Agent(&'static str, Availability),
    /// 原 agent(只在被迫停下时列):点它 = 关卡片
    Orig,
}

pub(crate) struct Card {
    /// 经 gui_rpc 来的:(id, nonce),结果写回调用方;界面里发起的为 None
    rpc: Option<(String, String)>,
    pub worktree: PathBuf,
    /// 挂在哪个终端标签下面
    pub anchor: String,
    task: i64,
    /// 交接包(界面发起的在后台拼好前为空)
    prompt: String,
    info: HandoffCard,
    /// agent 主动交出 / 命令行点名的接手方
    requested: Option<String>,
    /// 候选(后台读完前为 None)
    cands: Option<Vec<(&'static str, Availability)>>,
    /// 交接包拼好了没有(界面发起的要等后台)
    ready: bool,
    selected: Option<usize>,
    remember: bool,
}

#[derive(Default)]
pub(crate) struct HandoffUi {
    card: Option<Card>,
    focus: Option<FocusHandle>,
    /// 原标签 → (接手的新标签, 接手方)
    handed: HashMap<String, (String, &'static str)>,
    /// 接手的新标签 → 原标签
    took: HashMap<String, String>,
    /// 已经提过 / 用户点了「留给 X」的交回(按原标签)
    back_done: HashSet<String>,
}
impl Global for HandoffUi {}

fn agent_display(id: &str) -> &'static str {
    crate::agent_providers::init_registry().get(id).map(|p| p.name()).unwrap_or("Claude Code")
}

const AUTO_KEY: &str = "handoff.auto";
const LAST_KEY: &str = "handoff.last";

/// 偏好里「项目根\tagent」一行一对。
fn pairs(key: &str) -> Vec<(PathBuf, String)> {
    crate::prefs::get_str(key)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(a, b)| (PathBuf::from(a), b.to_string()))
        .collect()
}

fn pair_of(key: &str, root: &Path) -> Option<String> {
    pairs(key).into_iter().find(|(r, _)| gtree_net::look::same_path(r, root)).map(|(_, a)| a)
}

fn set_pair(key: &str, root: &Path, agent: &str) {
    let mut v = pairs(key);
    v.retain(|(r, _)| !gtree_net::look::same_path(r, root));
    v.push((root.to_path_buf(), agent.to_string()));
    crate::prefs::set_str(key, &v.iter().map(|(r, a)| format!("{}\t{a}", r.display())).collect::<Vec<_>>().join("\n"));
}

fn project_root(wt: &Path) -> PathBuf {
    gtree_core::worktree::discover_workspace_root(wt).unwrap_or_else(|_| wt.to_path_buf())
}

impl Card {
    /// 原 agent 那一行只在被迫停下时列;其余是装了的 agent(不含原 agent)。
    fn rows(&self) -> Vec<Row> {
        let Some(c) = &self.cands else { return Vec::new() };
        let from = if self.info.from_agent.is_empty() { "claude" } else { self.info.from_agent.as_str() };
        let mut v: Vec<Row> = c.iter().filter(|(id, _)| *id != from).map(|(id, a)| Row::Agent(id, a.clone())).collect();
        if self.info.reason == "interrupted" {
            v.push(Row::Orig);
        }
        v
    }

    /// 默认选中哪一行、为什么(点名的 > 上次选的 > 第一个能用的)。
    fn recommended(&self, rows: &[Row]) -> (usize, Option<&'static str>) {
        let ix_of = |id: &str| rows.iter().position(|r| matches!(r, Row::Agent(a, _) if *a == id));
        if let Some(ix) = self.requested.as_deref().and_then(ix_of) {
            return (ix, Some(t().handoff.why_requested));
        }
        if let Some(ix) = pair_of(LAST_KEY, &project_root(&self.worktree)).as_deref().and_then(ix_of) {
            return (ix, Some(t().handoff.why_last));
        }
        let usable = rows.iter().position(|r| matches!(r, Row::Agent(_, a) if a.signed_in != Some(false) && !a.quota.as_ref().is_some_and(|q| q.exhausted)));
        (usable.unwrap_or(0), None)
    }

    fn selected_ix(&self, rows: &[Row]) -> usize {
        self.selected.unwrap_or_else(|| self.recommended(rows).0).min(rows.len().saturating_sub(1))
    }
}

/// 候选行的状态字:可以接着做 / 额度已用 85% / 还没登录。返回 (文字, 是否琥珀)。
fn status_text(a: &Availability) -> (String, bool) {
    let h = &t().handoff;
    if a.signed_in == Some(false) {
        return (h.cand_signed_out.to_string(), false);
    }
    match a.quota.as_ref().and_then(|q| q.used_percent.map(|u| (u, q.exhausted))) {
        Some((u, ex)) if u >= 70.0 || ex => ((h.cand_quota)(u.round().min(100.0) as u32), u >= 90.0 || ex),
        _ => (h.cand_ready.to_string(), false),
    }
}

/// 原 agent 那一行:等它 17:00 恢复 / 在它的终端里重新登录 / 等网好了。
fn orig_text(i: Option<&gtree_core::Interruption>) -> String {
    use gtree_core::InterruptKind as K;
    let h = &t().handoff;
    match i.map(|i| (i.kind, i.resets_at)) {
        Some((K::UsageLimit, Some(at))) => (h.orig_wait_at)(&super::stopped::clock(at)),
        Some((K::UsageLimit, None)) => h.orig_wait.to_string(),
        Some((K::AuthExpired | K::AccountUnavailable, _)) => h.orig_login.to_string(),
        Some((K::Network, _)) => h.orig_network.to_string(),
        _ => h.orig_other.to_string(),
    }
}

/// 「手上的事」第 2 行:还剩 3 步 · 7 个文件没提交 · 停在:写测试。
fn facts_line(info: &HandoffCard) -> String {
    let h = &t().handoff;
    let mut v = Vec::new();
    if let Some(n) = info.todo_left.filter(|n| *n > 0) {
        v.push((h.steps_left)(n));
    }
    if info.dirty > 0 {
        v.push((h.dirty)(info.dirty));
    }
    if !info.stopped_at.trim().is_empty() {
        v.push((h.stopped_at)(info.stopped_at.trim()));
    }
    v.join(h.sep)
}

impl RootView {
    // ── 打开卡片 ─────────────────────────────────────────────────────

    /// gui_rpc 来的 `Cmd::Handoff`(MCP `handoff` / 命令 `gtree handoff`)。用户点主按钮 = 批准。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn rpc_handoff(
        &mut self,
        worktree: PathBuf,
        agent: String,
        task: i64,
        prompt: String,
        info: HandoffCard,
        from: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let fail = |zh: &str, en: &str| Reply::Failed { error: gtree_net::tr(zh, en).to_string(), code: String::new() };
        if !worktree.is_dir() {
            return fail("那个 worktree 目录不存在。", "That worktree directory doesn't exist.");
        }
        let root = project_root(&worktree);
        if !self.workspaces.iter().any(|w| gtree_net::look::same_path(&w.read(cx).root, &root)) {
            return fail("这个项目没在 gtree 里打开,请用户先在 gtree 里打开它。", "That project isn't open in gtree; ask the user to open it in gtree first.");
        }
        if prompt.trim().is_empty() || prompt.chars().count() > 20_000 {
            return fail("交接说明是空的或太长。", "The handover text is empty or too long.");
        }
        if crate::agent_providers::init_registry().get(&agent).is_none() {
            return fail("没有这个 agent。", "No such agent.");
        }
        // 这个项目设了「以后不再问,直接交给 X」:直接做,仍提示一下
        if let Some(auto) = pair_of(AUTO_KEY, &root).filter(|a| crate::agent_providers::init_registry().get(a).is_some()) {
            let anchor = self.anchor_tab(&worktree, &info.from_session, cx);
            let tab = self.execute_handoff(&worktree, &auto, task, &prompt, &info, anchor.as_deref(), window, cx);
            use gpui_component::{notification::Notification, WindowExt as _};
            window.push_notification(Notification::new().title(t().handoff.title).message((t().handoff.auto_ran)(agent_display(&auto))), cx);
            return Reply::Done { data: json!({ "tab": tab, "agent": auto }) };
        }
        if cx.try_global::<HandoffUi>().is_some_and(|u| u.card.is_some()) {
            return fail("另一张「换谁接着做」的卡片还没处理完,稍后再试。", "Another \"who should continue\" card is still open; try again shortly.");
        }
        let anchor = self.anchor_tab(&worktree, &info.from_session, cx).unwrap_or_default();
        let id = gtree_net::gui_rpc::new_id();
        let nonce = gtree_net::gui_rpc::new_nonce();
        let sub = self.card_subtitle(&info, Some(agent.as_str()));
        tracing::info!(id, from = %from.place, "handoff-card: {sub}");
        if !crate::notify::app_is_frontmost() {
            crate::notify::waiting(t().handoff.title, &sub, &worktree);
        }
        let card = Card {
            rpc: Some((id.clone(), nonce.clone())),
            worktree: worktree.clone(),
            anchor,
            task,
            prompt,
            info,
            requested: Some(agent),
            cands: None,
            ready: true,
            selected: None,
            remember: false,
        };
        self.show_card(card, window, cx);
        // 调试版验收:GTREE_DEBUG_AUTOCONFIRM=1 一秒后替用户点主按钮
        if cfg!(debug_assertions) && std::env::var("GTREE_DEBUG_AUTOCONFIRM").is_ok() {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                let _ = this.update_in(cx, |v, w, cx| v.handoff_confirm(w, cx));
            })
            .detach();
        }
        Reply::Pending { id, nonce }
    }

    /// 界面里发起:终端下方提示条上点「换谁接着做?」/ 标签右键。交接包在后台拼。
    pub(crate) fn open_handoff(&mut self, cwd: &Path, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        if cx.try_global::<HandoffUi>().is_some_and(|u| u.card.is_some()) {
            return;
        }
        let st = self.workspace.read(cx).agent_sessions.iter().find(|s| s.tab == tab).cloned();
        let from_agent = st.as_ref().map(|s| s.agent.clone()).or_else(|| self.term_agent_kind(cwd, tab).map(str::to_string)).unwrap_or_default();
        let info = HandoffCard {
            from_agent,
            from_session: st.as_ref().map(|s| s.session.clone()).unwrap_or_default(),
            reason: if st.as_ref().is_some_and(|s| s.interruption.is_some()) { "interrupted" } else { "user" }.into(),
            interruption: st.as_ref().and_then(|s| s.interruption.clone()),
            ..Default::default()
        };
        let card = Card {
            rpc: None,
            worktree: cwd.to_path_buf(),
            anchor: tab.to_string(),
            task: 0,
            prompt: String::new(),
            info,
            requested: None,
            cands: None,
            ready: false,
            selected: None,
            remember: false,
        };
        let session = st.map(|s| s.session).unwrap_or_default();
        let wt = cwd.to_path_buf();
        self.show_card(card, window, cx);
        // 后台:认任务、拼交接包(读账本、会话记录末尾、git diff --stat)
        cx.spawn_in(window, async move |this, cx| {
            let got = cx
                .background_executor()
                .spawn(async move {
                    let ledger = gtree_net::ledger::Ledger::open_default().ok()?;
                    let task = gtree_net::handoff::resolve_task(&ledger, None, &session, Some(&wt)).ok()??;
                    match gtree_net::handoff::prepare(&ledger, &task, "", "", "", true, gtree_net::ledger::now_secs()) {
                        gtree_net::handoff::Prep::Ready(r) => Some((r.task.id, r.brief.clone(), gtree_net::handoff::card(&r))),
                        gtree_net::handoff::Prep::NeedsStop { .. } => None,
                    }
                })
                .await;
            let _ = this.update(cx, |_, cx| {
                if let Some(c) = cx.default_global::<HandoffUi>().card.as_mut().filter(|c| c.rpc.is_none()) {
                    if let Some((task, prompt, mut info)) = got {
                        // 被迫停下的原因以界面这份为准(和提示条一致)
                        if info.interruption.is_none() {
                            info.interruption = c.info.interruption.clone();
                            if info.interruption.is_some() {
                                info.reason = "interrupted".into();
                            }
                        }
                        c.task = task;
                        c.prompt = prompt;
                        c.info = info;
                    }
                    c.ready = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 放上卡片:拿焦点,后台读候选的可用状态。
    fn show_card(&mut self, card: Card, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let ui = cx.default_global::<HandoffUi>();
        ui.card = Some(card);
        ui.focus = Some(focus);
        cx.notify();
        let sessions = self.workspace.read(cx).agent_sessions.clone();
        cx.spawn_in(window, async move |this, cx| {
            let cands = cx
                .background_executor()
                .spawn(async move {
                    let ctx = crate::agent_providers::AvailCtx { sessions: &sessions, now: super::stopped::now() };
                    crate::agent_providers::availability_all(&ctx)
                })
                .await;
            let _ = this.update(cx, |_, cx| {
                if let Some(c) = cx.default_global::<HandoffUi>().card.as_mut() {
                    c.cands = Some(cands);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 某个会话开在这条线的哪个终端标签里;找不到用这条线的当前终端。
    fn anchor_tab(&self, wt: &Path, session: &str, _cx: &App) -> Option<String> {
        let terms = self.ai_terminals.get(wt)?;
        let ix = (!session.is_empty()).then(|| self.session_tab_at(wt, session)).flatten().unwrap_or(terms.active);
        terms.tabs.get(ix).map(|t| t.id().to_string())
    }

    /// 副标题:① 「Claude Code 额度用完 · 17:00 恢复」② 「Claude Code 想交给 Codex 接着做」③ 不写。
    fn card_subtitle(&self, info: &HandoffCard, to: Option<&str>) -> String {
        let from = agent_display(if info.from_agent.is_empty() { "claude" } else { &info.from_agent });
        match (info.reason.as_str(), &info.interruption) {
            (_, Some(i)) => format!("{from} {}", super::stopped::subtitle(i, super::stopped::now())),
            ("requested", None) => (t().handoff.sub_requested)(from, agent_display(to.unwrap_or("codex"))),
            _ => String::new(),
        }
    }

    // ── 操作 ─────────────────────────────────────────────────────────

    fn handoff_select(&mut self, ix: usize, cx: &mut Context<Self>) {
        tracing::debug!(ix, "handoff-card select");
        if let Some(c) = cx.default_global::<HandoffUi>().card.as_mut() {
            let n = c.rows().len();
            if ix < n {
                c.selected = Some(ix);
            }
        }
        cx.notify();
    }

    /// Esc / 点原 agent 那一行:关卡片,焦点还给终端。经 gui_rpc 来的回「用户拒绝」。
    pub(crate) fn handoff_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = cx.default_global::<HandoffUi>().card.take() else { return };
        if let Some((id, nonce)) = &card.rpc {
            let reply = Reply::Failed {
                error: gtree_net::tr("用户先不换人。别再发同样的请求,先问问用户怎么安排。", "The user chose not to switch for now. Don't resend; ask the user how they'd like to proceed.").to_string(),
                code: "declined".into(),
            };
            let _ = gtree_net::gui_rpc::write_result(id, nonce, &reply);
        }
        self.refocus_term(&card.worktree, &card.anchor);
        let _ = window;
        cx.notify();
    }

    pub(crate) fn refocus_term(&mut self, wt: &Path, tab: &str) {
        if let Some(ix) = self.term_index(wt, tab) {
            self.reveal_term(wt, ix);
        } else {
            self.ai_focus_pending = true;
        }
    }

    /// ↩ / 主按钮:按选中的那一行做。
    pub(crate) fn handoff_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(card) = cx.default_global::<HandoffUi>().card.as_ref() else { return };
        if !card.ready || card.cands.is_none() {
            return;
        }
        let rows = card.rows();
        let Some(row) = rows.get(card.selected_ix(&rows)).cloned() else {
            return self.handoff_cancel(window, cx);
        };
        let Row::Agent(agent, _) = row else { return self.handoff_cancel(window, cx) };
        let Some(card) = cx.default_global::<HandoffUi>().card.take() else { return };
        let root = project_root(&card.worktree);
        set_pair(LAST_KEY, &root, agent);
        if card.remember {
            set_pair(AUTO_KEY, &root, agent);
        }
        let anchor = (!card.anchor.is_empty()).then_some(card.anchor.as_str());
        let tab = self.execute_handoff(&card.worktree, agent, card.task, &card.prompt, &card.info, anchor, window, cx);
        match &card.rpc {
            // 调用方(MCP / 命令行)记账本
            Some((id, nonce)) => {
                let _ = gtree_net::gui_rpc::write_result(id, nonce, &Reply::Done { data: json!({ "tab": tab, "agent": agent }) });
            }
            None if card.task > 0 => {
                let task = card.task;
                cx.background_executor()
                    .spawn(async move {
                        let Ok(l) = gtree_net::ledger::Ledger::open_default() else { return };
                        if let Ok(Some(t)) = l.task(task) {
                            let _ = gtree_net::handoff::commit(&l, &t, agent, "", gtree_net::ledger::now_secs());
                        }
                    })
                    .detach();
            }
            None => {}
        }
        cx.notify();
    }

    /// 真正换人:原 agent 还在干活先按 Esc 停下它;同一条线另开一个标签跑 `agent`(首句 = 交接包,带 GTREE_TASK);
    /// 记下「谁交给了谁」(标签名、提示条用)。返回新标签。
    #[allow(clippy::too_many_arguments)]
    fn execute_handoff(
        &mut self,
        wt: &Path,
        agent: &str,
        task: i64,
        prompt: &str,
        info: &HandoffCard,
        anchor: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        // 原来那个会话的标签(交出去的那个)
        let orig = (!info.from_session.is_empty())
            .then(|| self.session_tab_at(wt, &info.from_session))
            .flatten()
            .and_then(|ix| self.ai_terminals.get(wt).and_then(|w| w.tabs.get(ix)).map(|t| t.id().to_string()))
            .or_else(|| anchor.map(str::to_string));
        if info.owner_busy {
            if let Some(term) = orig.as_deref().and_then(|t| self.find_terminal(t, cx)) {
                term.update(cx, |t, cx| t.input(&b"\x1b"[..], cx));
            }
        }
        let tab = self.spawn_handoff(wt, agent, (!prompt.trim().is_empty()).then_some(prompt), task, window, cx);
        let id = crate::agent_providers::init_registry().get(agent).map(|p| p.id()).unwrap_or("claude");
        let ui = cx.default_global::<HandoffUi>();
        if let Some(o) = orig.filter(|o| *o != tab) {
            ui.handed.insert(o.clone(), (tab.clone(), id));
            ui.took.insert(tab.clone(), o);
        }
        if agent == "claude" {
            self.handoff_accept_trust(&tab, window, cx);
        }
        tab
    }

    /// 交回:接手方空闲、原 agent 恢复了 —— 同一个 handoff 反过来(交接包从现在这个任务拼)。
    fn hand_back(&mut self, wt: &Path, taker_tab: &str, orig_tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, _)) = cx.default_global::<HandoffUi>().handed.get(orig_tab).cloned() else { return };
        let orig_agent = self.term_agent_kind(wt, orig_tab).unwrap_or("claude");
        cx.default_global::<HandoffUi>().back_done.insert(orig_tab.to_string());
        let session = self.workspace.read(cx).agent_sessions.iter().find(|s| s.tab == taker_tab).map(|s| s.session.clone()).unwrap_or_default();
        let (wt, taker) = (wt.to_path_buf(), taker_tab.to_string());
        cx.spawn_in(window, async move |this, cx| {
            let wt2 = wt.clone();
            let got = cx
                .background_executor()
                .spawn(async move {
                    let ledger = gtree_net::ledger::Ledger::open_default().ok()?;
                    let task = gtree_net::handoff::resolve_task(&ledger, None, &session, Some(&wt2)).ok()??;
                    let gtree_net::handoff::Prep::Ready(r) = gtree_net::handoff::prepare(&ledger, &task, orig_agent, "", "", true, gtree_net::ledger::now_secs()) else { return None };
                    let _ = gtree_net::handoff::commit(&ledger, &r.task, orig_agent, "", gtree_net::ledger::now_secs());
                    Some((r.task.id, r.brief.clone(), gtree_net::handoff::card(&r)))
                })
                .await;
            let _ = this.update_in(cx, |v, w, cx| {
                let (task, prompt, info) = got.unwrap_or_default();
                v.execute_handoff(&wt, orig_agent, task, &prompt, &info, Some(&taker), w, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// 同委派:新 worktree 第一次开 Claude Code 会先问「信任这个目录吗」—— 用户刚点了「交给它接着做」,替他答「是」。
    fn handoff_accept_trust(&self, tab: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.accept_trust_prompt_pub(tab, window, cx);
    }

    // ── 标签 / 提示条 ────────────────────────────────────────────────

    /// 标签名后缀:新标签「· 接手」(原标签还开着时),原标签「· 已交给 Codex」。返回 (后缀, 是否灰掉)。
    pub(crate) fn handoff_suffix(&self, wt: &Path, tab: &str, cx: &App) -> Option<(String, bool)> {
        let ui = cx.try_global::<HandoffUi>()?;
        if let Some((_, agent)) = ui.handed.get(tab) {
            return Some(((t().handoff.handed_to)(agent_display(agent)), true));
        }
        let orig = ui.took.get(tab)?;
        self.term_index(wt, orig).map(|_| (t().handoff.took_over.to_string(), false))
    }

    /// 原标签交出去之后下方的提示条「已交给 Codex 接着做 · 去看看」。
    pub(crate) fn render_handed_bar(&self, wt: &Path, tab: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (new_tab, agent) = cx.try_global::<HandoffUi>()?.handed.get(tab).cloned()?;
        self.term_index(wt, &new_tab)?;
        let theme = cx.theme();
        let (muted, border, fg) = (theme.muted_foreground, theme.border, theme.foreground);
        let (wt2, nt) = (wt.to_path_buf(), new_tab.clone());
        Some(
            h_flex()
                .flex_none()
                .h(px(26.))
                .pr_3()
                .gap_2()
                .items_center()
                .border_t_1()
                .border_color(border)
                .text_xs()
                .child(licon(super::common::agent_logo_icon(Some(agent))).size_3().flex_none().text_color(super::common::agent_brand_color(Some(agent), muted)))
                .child(div().flex_none().text_color(muted).child((t().handoff.handed_bar)(agent_display(agent))))
                .child(
                    div()
                        .id(SharedString::from(format!("handoff-view-{tab}")))
                        .flex_none()
                        .cursor_pointer()
                        .text_color(fg)
                        .hover(|s| s.underline())
                        .child(t().handoff.view)
                        .on_click(cx.listener(move |v, _, _w, cx| {
                            v.refocus_term(&wt2, &nt);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// 交回的提议:原 agent 恢复了(额度到了恢复时间 / 中断标记没了)且接手方空闲。返回 (原标签, 原 agent)。
    pub(crate) fn hand_back_offer(&self, wt: &Path, taker_tab: &str, cx: &App) -> Option<(String, &'static str)> {
        let ui = cx.try_global::<HandoffUi>()?;
        let orig = ui.took.get(taker_tab)?.clone();
        if ui.back_done.contains(&orig) {
            return None;
        }
        self.term_index(wt, &orig)?;
        let sessions = &self.workspace.read(cx).agent_sessions;
        let now = super::stopped::now();
        let orig_st = sessions.iter().find(|s| s.tab == orig)?;
        // 只认「额度用完、到点了」:断网 / 登录的恢复要 P4 的检测,不猜
        let recovered = orig_st.interruption.as_ref().is_some_and(|i| i.kind == gtree_core::InterruptKind::UsageLimit && i.resets_at.is_some_and(|r| r <= now));
        let taker_idle = sessions.iter().find(|s| s.tab == taker_tab).is_some_and(|s| s.effective_phase(now) == gtree_core::AgentPhase::Idle);
        (recovered && taker_idle).then(|| (orig, self.term_agent_kind(wt, &ui.took[taker_tab]).unwrap_or("claude")))
    }

    /// 接手方终端下方的「Claude Code 恢复了,可以交回 [交回 Claude Code] [留给 Codex]」;第一次出现时发一条电脑通知。
    pub(crate) fn render_back_bar(&mut self, wt: &Path, tab: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (orig, orig_agent) = self.hand_back_offer(wt, tab, cx)?;
        let taker_agent = self.term_agent_kind(wt, tab).unwrap_or("codex");
        let h = &t().handoff;
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let (wt1, tab1, orig1) = (wt.to_path_buf(), tab.to_string(), orig.clone());
        let orig2 = orig.clone();
        Some(
            h_flex()
                .flex_none()
                .h(px(30.))
                .pr_3()
                .gap_2()
                .items_center()
                .border_t_1()
                .border_color(border)
                .text_xs()
                .child(licon("rotate-ccw").size_3().flex_none().text_color(muted))
                .child(div().flex_1().min_w_0().truncate().text_color(muted).child((h.back_row)(agent_display(orig_agent))))
                .child(
                    Button::new(SharedString::from(format!("handoff-back-{tab}")))
                        .xsmall()
                        .label((h.back_btn)(agent_display(orig_agent)))
                        .on_click(cx.listener(move |v, _, w, cx| v.hand_back(&wt1, &tab1, &orig1, w, cx))),
                )
                .child(
                    Button::new(SharedString::from(format!("handoff-keep-{tab}")))
                        .xsmall()
                        .ghost()
                        .label((h.keep_btn)(agent_display(taker_agent)))
                        .on_click(cx.listener(move |_, _, _w, cx| {
                            cx.default_global::<HandoffUi>().back_done.insert(orig2.clone());
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// agent_watch 每轮扫描后调:新出现的交回提议发一条电脑通知(每对一次)。
    pub(crate) fn notify_hand_back(&mut self, cx: &mut Context<Self>) {
        for (wt, taker, from) in self.hand_back_offers(cx) {
            let key = format!("notified:{taker}");
            let ui = cx.default_global::<HandoffUi>();
            if ui.back_done.insert(key) {
                crate::notify::waiting(from, &(t().handoff.back_notify)(from), &wt);
                cx.notify();
            }
        }
    }

    /// 待处理「也许要留意」里的交回提议(不弹红、不推手机):(worktree, 接手标签, 原 agent 显示名)。
    pub(crate) fn hand_back_offers(&self, cx: &App) -> Vec<(PathBuf, String, &'static str)> {
        let Some(ui) = cx.try_global::<HandoffUi>() else { return Vec::new() };
        let mut out = Vec::new();
        for taker in ui.took.keys() {
            let Some(wt) = self.ai_terminals.iter().find(|(_, w)| w.tabs.iter().any(|t| t.id() == taker)).map(|(p, _)| p.clone()) else { continue };
            if let Some((_, a)) = self.hand_back_offer(&wt, taker, cx) {
                out.push((wt, taker.clone(), agent_display(a)));
            }
        }
        out
    }

    /// 从待处理里点了「交回」。
    pub(crate) fn hand_back_from_inbox(&mut self, wt: &Path, taker: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(orig) = cx.try_global::<HandoffUi>().and_then(|u| u.took.get(taker).cloned()) else { return };
        self.hand_back(wt, taker, &orig, window, cx);
    }

    // ── 卡片 ─────────────────────────────────────────────────────────

    /// 卡片挂在 `tab` 这个终端下方吗。
    pub(crate) fn handoff_card_on(&self, tab: &str, cx: &App) -> bool {
        cx.try_global::<HandoffUi>().and_then(|u| u.card.as_ref()).is_some_and(|c| c.anchor == tab)
    }

    /// 这个终端此刻在眼前吗:AI 视图、当前这条线、某一块正显示着它。
    fn anchor_visible(&self, wt: &Path, tab: &str, cx: &App) -> bool {
        if tab.is_empty() || self.active_tab != super::root::ActiveTab::Chat {
            return false;
        }
        let cur = self.workspace.read(cx).active_worktree_info().map(|w| w.path.clone());
        if !cur.is_some_and(|c| gtree_net::look::same_path(&c, wt)) {
            return false;
        }
        let want = super::panes::PaneTab::Term(tab.to_string());
        self.main_layouts.get(wt).is_some_and(|l| l.leaves().iter().any(|(id, g)| l.visible(*id) && g.active_tab() == Some(&want)))
    }

    /// 那个终端不在眼前(别的线 / 没有终端):卡片浮在右下角(同委派卡片的位置)。
    pub(crate) fn render_handoff_floating(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = cx.try_global::<HandoffUi>()?.card.as_ref()?;
        if self.anchor_visible(&card.worktree, &card.anchor, cx) {
            return None;
        }
        let card = self.render_handoff_card(false, cx)?;
        Some(div().absolute().bottom(px(40.)).right(px(16.)).w(px(420.)).child(card).into_any_element())
    }

    /// 卡片本身。`inline`:画在终端下方(否则浮着)。
    pub(crate) fn render_handoff_card(&mut self, inline: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (rows, sel, rec_ix, rec_why, from, sub, interruption, facts, goal, loading, owner_busy, remember, focus) = {
            let ui = cx.try_global::<HandoffUi>()?;
            let card = ui.card.as_ref()?;
            let focus = ui.focus.clone()?;
            let rows = card.rows();
            let sel = card.selected_ix(&rows);
            let (rec_ix, rec_why) = card.recommended(&rows);
            let from: &'static str = crate::agent_providers::init_registry()
                .get(if card.info.from_agent.is_empty() { "claude" } else { card.info.from_agent.as_str() })
                .map(|p| p.id())
                .unwrap_or("claude");
            let sub = self.card_subtitle(&card.info, card.requested.as_deref());
            (
                rows,
                sel,
                rec_ix,
                rec_why,
                from,
                sub,
                card.info.interruption.clone(),
                facts_line(&card.info),
                super::common::one_line(&card.info.goal),
                !card.ready || card.cands.is_none(),
                card.info.owner_busy,
                card.remember,
                focus,
            )
        };
        let h = &t().handoff;
        let theme = cx.theme();
        let (fg, muted, border, primary, bg, hover_bg, primary_fg) = (theme.foreground, theme.muted_foreground, theme.border, theme.primary, theme.popover, theme.secondary, theme.primary_foreground);
        let sub_color = interruption.as_ref().map(|i| super::stopped::color(i, super::stopped::now())).unwrap_or(muted);
        let sel_agent = match rows.get(sel) {
            Some(Row::Agent(a, _)) => Some(*a),
            _ => None,
        };
        let confirm = match sel_agent {
            Some(a) if owner_busy => (h.confirm_stop)(agent_display(from), agent_display(a)),
            Some(a) => (h.confirm)(agent_display(a)),
            None => (h.confirm)(agent_display(from)),
        };
        let n_rows = rows.len();

        let row_el = |ix: usize, row: &Row, cx: &mut Context<Self>| -> AnyElement {
            let selected = ix == sel;
            let (icon_agent, name, status, amber) = match row {
                Row::Agent(id, a) => {
                    let (s, amber) = status_text(a);
                    (*id, agent_display(id), s, amber)
                }
                Row::Orig => (from, agent_display(from), orig_text(interruption.as_ref()), false),
            };
            let why = (ix == rec_ix).then_some(rec_why).flatten();
            let is_orig = matches!(row, Row::Orig);
            h_flex()
                .id(("handoff-row", ix))
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(if selected { primary } else { gpui::transparent_black() })
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .child(div().flex_none().w(px(12.)).text_xs().text_color(muted).child(format!("{}", ix + 1)))
                .child(licon(super::common::agent_logo_icon(Some(icon_agent))).size_3p5().flex_none().text_color(super::common::agent_brand_color(Some(icon_agent), muted)))
                .child(div().flex_none().text_sm().text_color(fg).child(name))
                .child(div().flex_none().text_sm().text_color(muted).child(h.sep))
                .child(div().flex_1().min_w_0().truncate().text_sm().text_color(if amber { super::tokens::warn() } else { muted }).child(status))
                .when_some(why, |d, w| d.child(div().flex_none().text_xs().text_color(muted).child(w)))
                .on_click(cx.listener(move |v, _, w, cx| {
                    if is_orig {
                        v.handoff_cancel(w, cx);
                    } else {
                        v.handoff_select(ix, cx);
                    }
                }))
                .into_any_element()
        };
        let row_els: Vec<AnyElement> = rows.iter().enumerate().map(|(i, r)| row_el(i, r, cx)).collect();
        let empty = !loading && !rows.iter().any(|r| matches!(r, Row::Agent(..)));

        let el = v_flex()
            .id("handoff-card")
            .track_focus(&focus)
            .key_context("HandoffCard")
            .occlude()
            .on_key_down(cx.listener(move |v, ev: &KeyDownEvent, w, cx| {
                let k = ev.keystroke.key.as_str();
                tracing::debug!(key = k, "handoff-card key");
                match k {
                    "escape" => v.handoff_cancel(w, cx),
                    "enter" => v.handoff_confirm(w, cx),
                    "up" | "down" => {
                        if let Some(c) = cx.default_global::<HandoffUi>().card.as_mut() {
                            let rows = c.rows();
                            let cur = c.selected_ix(&rows);
                            let n = rows.len().max(1);
                            c.selected = Some(if k == "up" { (cur + n - 1) % n } else { (cur + 1) % n });
                        }
                        cx.notify();
                    }
                    d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && d != "0" => {
                        let ix = (d.as_bytes()[0] - b'1') as usize;
                        if ix < n_rows {
                            v.handoff_select(ix, cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .w_full()
            .p_3()
            .gap_2()
            .bg(bg)
            .when(inline, |d| d.border_t_1().border_color(border))
            .when(!inline, |d| d.rounded_lg().border_1().border_color(border).shadow_lg())
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(licon("arrow-left-right").size_4().flex_none().text_color(super::tokens::ai()))
                    .child(div().flex_none().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(fg).child(h.title))
                    .when(!sub.is_empty(), |d| d.child(div().flex_1().min_w_0().truncate().text_xs().text_color(sub_color).child(sub))),
            )
            .when(!goal.is_empty(), |d| d.child(div().text_sm().text_color(fg).truncate().child(goal)))
            .when(!facts.is_empty(), |d| d.child(div().text_xs().text_color(muted).truncate().child(facts)))
            .when(loading, |d| d.child(div().text_xs().text_color(muted).child(h.loading)))
            .when(empty, |d| d.child(div().text_xs().text_color(muted).child(h.nobody)))
            .when(!loading, |d| d.child(v_flex().gap_0p5().children(row_els)))
            .when_some(sel_agent.filter(|_| !loading), |d, a| {
                d.child(
                    h_flex()
                        .id("handoff-remember")
                        .gap_1p5()
                        .items_center()
                        .cursor_pointer()
                        .child(
                            div()
                                .flex_none()
                                .size(px(13.))
                                .rounded_sm()
                                .border_1()
                                .border_color(if remember { primary } else { muted })
                                .when(remember, |d| d.bg(primary))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(remember, |d| d.child(licon("check").size_2p5().text_color(primary_fg))),
                        )
                        .child(div().text_xs().text_color(muted).child((h.remember)(agent_display(a))))
                        .on_click(cx.listener(|_, _, _w, cx| {
                            if let Some(c) = cx.default_global::<HandoffUi>().card.as_mut() {
                                c.remember = !c.remember;
                            }
                            cx.notify();
                        })),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child((h.keys)(n_rows)))
                    .child(
                        Button::new("handoff-confirm")
                            .small()
                            .primary()
                            .label(confirm)
                            .disabled(loading || sel_agent.is_none())
                            .on_click(cx.listener(|v, _, w, cx| v.handoff_confirm(w, cx))),
                    ),
            );
        Some(el.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{status_text, Availability};
    use gtree_core::quota::Quota;

    #[test]
    fn 候选状态_70_以下不写百分比_90_以上琥珀() {
        let a = |u: f64| Availability { installed: true, signed_in: Some(true), quota: Some(Quota { used_percent: Some(u), resets_at: None, exhausted: false }) };
        assert!(!status_text(&a(40.0)).0.contains('%'));
        let (s, amber) = status_text(&a(85.0));
        assert!(s.contains("85") && !amber);
        assert!(status_text(&a(92.0)).1);
        let out = Availability { installed: true, signed_in: Some(false), quota: None };
        assert!(!status_text(&out).0.contains('%'));
    }
}
