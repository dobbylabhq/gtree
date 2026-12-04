//! 重启后把 AI 标签原位接回来。
//!
//! 退出 / 自更新重启 / 崩溃时,内嵌终端里的 claude 跟着进程一起没了;以前重启后只剩开始页,要用户去「历史对话」一个个接。
//! 现在每 2 秒(随 `agent_watch` 的轮询)把各 worktree 开着的终端标签记进 `~/.gtree/sessions.json`:
//! 标签标记、跑的是什么、在哪个目录起的、续接哪个会话、那会儿是不是在干活。持续记而不是退出时才记,崩溃 / 被 kill 也接得回来
//! (退出时 hook 状态会被清掉,不能指望重启后再去读)。
//!
//! 启动时按记录在原来那一块原位起:claude 走和「历史对话」续接同一条路(`claude <设置里的启动参数> --resume <id>`,
//! 在会话开的目录里跑);只有 shell 的在原目录开个 shell。退出时还在干活 / 等授权的,接回后替用户发一句「接着做」
//! (用户定过的行为,d6fbb9c)。退出时已经被迫停下(P1 的中断:额度、断网……)的不自动发 —— 额度没恢复、网没好时发了也白发 ——
//! 在终端下方问「重启前做到一半,要接着做吗?」,**用户点了「接着做」才**发(交接 P3)。两样都受同一个设置项管,关掉就只接回。只有正式版(或显式 `GTREE_RESTORE_SESSIONS=1`)做这件事:调试 / 截图实例要是也读真 HOME 的记录,
//! 会把用户的会话再起一份。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::*;
use serde::{Deserialize, Serialize};

use super::ai_terminal::{combine_phase, AiTerminal};
use super::root::RootView;

/// 记下的一个标签。
///
/// `agent` 不是 `shell` 而 `session` 是空的:里面开着这个 agent,但 hook 没报过会话 id(装 hook 之前就开着、agent 没装 hook)。
/// 启动读记录时先用 agent 自己的提问记录补 id(`fill_sessions`),补不出来就开回 shell + 一条「要接回最近的对话吗?」的提示,
/// 别静默记成 shell —— 用户以为对话丢了(2026-11 用户报过:两个 agy 标签重启后成了两个空终端)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedTab {
    /// 上次的标签标记(分屏布局里按它记位置,接回后换成新的)
    pub tab: String,
    /// `claude` / `codex` / `shell`
    pub agent: String,
    /// 在哪个目录起的(`--resume` 要在会话开的目录里跑)
    pub dir: PathBuf,
    /// 续接哪个会话;空 = 里面没有在跑的 agent,只开 shell
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session: String,
    /// 记的时候在干活 / 等授权:接回后问「要接着做吗?」
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub busy: bool,
    /// 记的时候被迫停下(额度、断网……,hook 状态里有 P1 认出的中断):接回后同样问。老版本的记录没有这个字段,按没停下读
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
    /// 标签起的时间(unix 毫秒)。只在 agent 开着、会话 id 不知道时记(补 id 用)
    #[serde(default, skip_serializing_if = "is_zero")]
    pub started: i64,
    /// 用户在这个标签里最近几次按回车的时间(unix 毫秒)。同上,和 agent 的提问记录对时间认出是哪段对话
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub submits: Vec<i64>,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// 重启前那个会话在做什么(接回后自动接着做还是先问、替用户说哪句话)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Was {
    /// 在干活 / 等授权,被重启打断
    Working,
    /// 已经被迫停下(额度用完、断网……)
    Interrupted,
}

/// 这个标签重启前在做什么(只看**接得回会话**的,有会话 id):在干活 → 接回后自动接着做;被迫停下 → 问用户;
/// 空闲 → 什么都不做。拿不到状态的 agent(agy 没报过 hook)记的时候就按空闲记了,这里不会猜它在干活。
pub(crate) fn offer_of(t: &SavedTab) -> Option<Was> {
    if t.session.is_empty() || t.agent == "shell" {
        return None;
    }
    if t.interrupted {
        Some(Was::Interrupted)
    } else if t.busy {
        Some(Was::Working)
    } else {
        None
    }
}

/// worktree 路径 → 标签(按标签顺序)。
pub(crate) type Saved = BTreeMap<String, Vec<SavedTab>>;

const FILE_KEY: &str = "tabs";
/// 偏好里的键:接回后让退出时在干活的接着做(默认开)。
const CONTINUE_KEY: &str = "restore_continue_busy";

pub(crate) fn continue_busy() -> bool {
    crate::prefs::get_i64(CONTINUE_KEY) != Some(0)
}

pub(crate) fn set_continue_busy(on: bool) {
    crate::prefs::set_i64(CONTINUE_KEY, on as i64);
}

/// 这个实例管不管会话恢复(读记录、写记录都看它)。
pub(crate) fn enabled() -> bool {
    if !crate::open_projects::enabled() {
        return false;
    }
    match std::env::var("GTREE_RESTORE_SESSIONS").ok().as_deref() {
        Some("1") => true,
        Some(_) => false,
        None => !cfg!(debug_assertions) && !crate::background::enabled(),
    }
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".gtree").join("sessions.json"))
}

/// 启动时读记录:目录已经不在的 worktree / 标签丢掉。
pub(crate) fn load() -> Saved {
    if !enabled() {
        return Saved::new();
    }
    let Some(v) = file().and_then(|p| crate::prefs::get_at(&p, FILE_KEY)) else { return Saved::new() };
    let mut saved: Saved = serde_json::from_value(v).unwrap_or_default();
    saved.retain(|wt, tabs| {
        tabs.retain(|t| t.dir.is_dir());
        Path::new(wt).is_dir() && !tabs.is_empty()
    });
    // 启动时读一次 agent 自己的提问记录(几十 KB 的 jsonl,和上面读 sessions.json 同一类启动 IO)
    fill_sessions(&mut saved, |agent, dir| {
        crate::agent_providers::init_registry().get(agent).map(|p| p.prompt_log(dir)).unwrap_or_default()
    });
    saved
}

/// 提问记录里一句和一次回车算「同一下」的最大时间差(毫秒)
const SUBMIT_TOL_MS: i64 = 5_000;

/// 给开着 agent、却不知道会话 id 的标签补 id:按 (agent, 目录) 分组,拿那个 agent 自己的提问记录(`log(agent, 目录)`,
/// (时间, 会话 id))和各标签按回车的时间对。同组里已经知道 id 的标签占着的会话不再分给别人。
pub(crate) fn fill_sessions(saved: &mut Saved, log: impl Fn(&str, &Path) -> Vec<(i64, String)>) {
    let mut groups: BTreeMap<(String, PathBuf), Vec<(String, usize)>> = BTreeMap::new();
    for (wt, tabs) in saved.iter() {
        for (i, t) in tabs.iter().enumerate() {
            if t.agent != "shell" && t.session.is_empty() {
                groups.entry((t.agent.clone(), t.dir.clone())).or_default().push((wt.clone(), i));
            }
        }
    }
    for ((agent, dir), members) in groups {
        let entries = log(&agent, &dir);
        if entries.is_empty() {
            continue;
        }
        let taken: HashSet<String> = saved
            .values()
            .flatten()
            .filter(|t| t.agent == agent && t.dir == dir && !t.session.is_empty())
            .map(|t| t.session.clone())
            .collect();
        let entries: Vec<(i64, String)> = entries.into_iter().filter(|(_, id)| !taken.contains(id)).collect();
        let tabs: Vec<(i64, Vec<i64>)> = members.iter().map(|(wt, i)| (saved[wt][*i].started, saved[wt][*i].submits.clone())).collect();
        let ids = match_sessions(&tabs, &entries);
        for ((wt, i), id) in members.into_iter().zip(ids) {
            if let (Some(id), Some(t)) = (id, saved.get_mut(&wt).and_then(|v| v.get_mut(i))) {
                tracing::info!(tab = t.tab, agent = t.agent, session = id, "restore: session id from the agent's own prompt log");
                t.session = id;
            }
        }
    }
}

/// 同一个 agent、同一个目录的几个标签(各自 (起的时间, 按回车的时间们))× 这个 agent 在这个目录的提问记录((时间, 会话 id),
/// 按时间先后)→ 每个标签聊的是哪段对话。宁可不猜,也不猜错:
/// - 每句提问找「在它前后 5 秒内按过回车」的标签,**只有一个**标签对得上才算它的(两个标签几乎同时按回车的那句不算);
///   一个标签取它对上的最后一句所在的会话(换过对话的以最新的为准);
/// - 同一段对话被认到两个标签上:两个都不要(不能把两个标签接回成同一段);
/// - 一句都对不上、而且这一组只有这一个标签、它也没按过回车(比如带着首句起的):取它起了之后最近的一段。
pub(crate) fn match_sessions(tabs: &[(i64, Vec<i64>)], log: &[(i64, String)]) -> Vec<Option<String>> {
    let mut best: Vec<Option<(i64, &str)>> = vec![None; tabs.len()];
    for (ts, id) in log {
        let near: Vec<usize> = tabs
            .iter()
            .enumerate()
            .filter(|(_, (_, subs))| subs.iter().any(|s| (s - ts).abs() <= SUBMIT_TOL_MS))
            .map(|(i, _)| i)
            .collect();
        if let [only] = near[..] {
            if best[only].is_none_or(|(t, _)| t <= *ts) {
                best[only] = Some((*ts, id.as_str()));
            }
        }
    }
    let mut out: Vec<Option<String>> = best.iter().map(|b| b.map(|(_, id)| id.to_string())).collect();
    if tabs.len() == 1 && out[0].is_none() && tabs[0].1.is_empty() {
        let started = tabs[0].0;
        out[0] = log.iter().rev().find(|(ts, _)| started > 0 && *ts >= started - SUBMIT_TOL_MS).map(|(_, id)| id.clone());
    }
    // 同一段认到两个标签上:都不要
    let mut seen: HashMap<String, usize> = HashMap::new();
    for id in out.iter().flatten() {
        *seen.entry(id.clone()).or_default() += 1;
    }
    for o in &mut out {
        if o.as_ref().is_some_and(|id| seen[id] > 1) {
            *o = None;
        }
    }
    out
}

fn store(saved: &Saved) {
    if let (Some(p), Ok(v)) = (file(), serde_json::to_value(saved)) {
        crate::prefs::set_at(&p, FILE_KEY, v);
    }
}

/// 记录里所有标签的标记(读布局时这些终端标签留着位置,见 `PaneLayout::restored`)。
pub(crate) fn tab_ids(saved: &Saved) -> HashSet<String> {
    saved.values().flatten().map(|t| t.tab.clone()).collect()
}

/// 一个标签此刻的样子。
pub(crate) struct TabNow {
    wt: PathBuf,
    tab: String,
    agent: &'static str,
    dir: PathBuf,
    resumed: Option<String>,
    title: Option<gtree_core::AgentPhase>,
    started: i64,
    submits: Vec<i64>,
    /// 接回后还在问「要接着做吗」(被迫停下的)、用户还没理的:照旧记下,再重启一次也不丢
    offer: Option<Was>,
}

/// 配上 hook 状态(`agent_watch` 刚按标签读好的那份),算出要记的样子。纯内存,不读文件。
pub(crate) fn build(tabs: Vec<TabNow>, by_tab: &HashMap<String, gtree_core::AgentState>, now: i64) -> Saved {
    let mut out = Saved::new();
    for t in tabs {
        let st = by_tab.get(&t.tab);
        let phase = combine_phase(st.map(|s| s.effective_phase(now)), t.title);
        out.entry(t.wt.to_string_lossy().into_owned()).or_default().push(saved_tab(t, st, phase));
    }
    out
}

fn saved_tab(t: TabNow, st: Option<&gtree_core::AgentState>, phase: Option<gtree_core::AgentPhase>) -> SavedTab {
    // 里面的 agent 还开着才续接:有 hook 状态的以它为准,没装 hook 的看标签自己记着续的是哪个
    // 能续接的 agent 都记(注册表里 `supports_resume` 的),新接的 agent 不用再来这里加名字
    let resumable = crate::agent_providers::init_registry().get(t.agent).is_some_and(|p| p.supports_resume());
    // 标题里看不出在不在的 agent(Antigravity / Codex)没报过 hook:当它还开着(终端活着才会走到这里)
    let presumed = super::ai_terminal::presumes_agent(t.agent);
    let phase = phase.or(presumed.then_some(gtree_core::AgentPhase::Idle));
    let session = match phase {
        Some(_) if resumable => st.map(|s| s.session.clone()).filter(|s| !s.is_empty()).or(t.resumed).unwrap_or_default(),
        _ => String::new(),
    };
    let busy = !session.is_empty() && (phase.is_some_and(|p| p.is_busy() || p == gtree_core::AgentPhase::Waiting) || t.offer == Some(Was::Working));
    // 被迫停下:hook 状态里有 P1 认出的中断(下一句提问时才清,和标签 / 侧栏上的标记同一口径)
    let interrupted = !session.is_empty() && (st.is_some_and(|s| s.interruption.is_some()) || t.offer == Some(Was::Interrupted));
    let dir = st.and_then(|s| start_dir(s, &t.dir)).unwrap_or(t.dir);
    // 拿不到 id 的 agent 标签照样记成 agent(启动时补 id / 提示接回);Claude 拿不到 id = 已经退回 shell,照旧
    let keep_agent = !session.is_empty() || (presumed && phase.is_some());
    let agent = if keep_agent { t.agent } else { "shell" };
    let unknown = keep_agent && session.is_empty();
    let (started, submits) = if unknown { (t.started, t.submits) } else { (0, Vec::new()) };
    SavedTab { tab: t.tab, agent: agent.to_string(), dir, session, busy, interrupted, started, submits }
}

/// 会话开在哪个目录:Claude Code 的记录在 `~/.claude/projects/<开的目录里非字母数字换成 ->/`。标签起的目录对得上就用它;
/// 对不上(claude 退出后在 shell 里 cd 到别处又起了一个)再看 worktree 根,都不对就 None(用标签目录碰运气)。
fn start_dir(st: &gtree_core::AgentState, tab_dir: &Path) -> Option<PathBuf> {
    if st.agent != "claude" {
        return None;
    }
    let folder = Path::new(&st.transcript).parent()?.file_name()?.to_str()?.to_string();
    [tab_dir, st.workdir.as_path()].into_iter().find(|d| mangle(d) == folder).map(Path::to_path_buf)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn mangle(p: &Path) -> String {
    p.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// 用户点了「接着做」后,发给接回来的 agent 的那句话。
fn continue_prompt(was: Was) -> &'static str {
    match was {
        Was::Working => gtree_net::tr(
            "gtree 刚才重启了,打断了你正在做的事。请接着把刚才没做完的工作做完。",
            "gtree just restarted and interrupted what you were doing. Please pick up and finish the work you were in the middle of.",
        ),
        Was::Interrupted => gtree_net::tr(
            "你上次做到一半被迫停下了(额度、网络之类的问题),之后 gtree 也重启过。请接着把没做完的工作做完。",
            "You were stopped partway through last time (usage limit, network or similar), and gtree has restarted since. Please pick up and finish the work you were in the middle of.",
        ),
    }
}

impl RootView {
    /// 现在各 worktree 开着的终端标签(按标签顺序)。
    fn tabs_now(&self, cx: &App) -> Vec<TabNow> {
        let mut out = Vec::new();
        for (wt, terms) in &self.ai_terminals {
            for t in &terms.tabs {
                let AiTerminal::Running(view, g) = t else { continue };
                let o = g.outer.borrow();
                if o.exited.is_some() {
                    continue;
                }
                // 按回车的时间只给「标题里看不出在不在」的 agent 记(补会话 id 用);Claude 的记录不变
                let submits = if super::ai_terminal::presumes_agent(g.agent) {
                    view.read(cx).terminal().read(cx).submit_times()
                } else {
                    Vec::new()
                };
                out.push(TabNow {
                    wt: wt.clone(),
                    tab: g.id.clone(),
                    // 接回成 shell、还在提示「要接回吗」的:照旧按那个 agent 记,再重启一次也不丢
                    agent: g.restore_hint.unwrap_or(g.agent),
                    dir: g.dir.clone(),
                    resumed: g.resumed.clone(),
                    title: o.phase,
                    started: g.started_ms,
                    submits,
                    offer: g.resume_offer,
                });
            }
        }
        out
    }

    /// `agent_watch` 每轮(2 秒)调:用它刚读好的状态在内存里算一遍(几个标签,微秒级),和上次一样就什么都不做;
    /// 变了(开 / 关标签、换会话、干活 ↔ 空闲)才在后台写盘。不 notify,不会让界面重画。接回之前不写(别把还没用的记录盖掉)。
    pub(crate) fn snapshot_sessions(&mut self, cx: &mut Context<Self>) {
        if !self.sessions_restored || !enabled() {
            return;
        }
        let saved = build(self.tabs_now(cx), &self.tab_sessions, now_secs());
        if self.sessions_saved.as_ref() == Some(&saved) {
            return;
        }
        let copy = saved.clone();
        cx.background_executor().spawn(async move { store(&copy) }).detach();
        self.sessions_saved = Some(saved);
    }

    /// 启动后接回上次的标签(`RootView::new` 之后的第一帧)。
    pub(crate) fn restore_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = std::mem::take(&mut self.sessions_to_restore);
        let (mut continued, mut offered) = (0, 0);
        for (wt, tabs) in &saved {
            let wt = PathBuf::from(wt);
            for t in tabs {
                let new = if !t.session.is_empty()
                    && crate::agent_providers::init_registry()
                        .get(t.agent.as_str())
                        .is_some_and(|p| p.supports_resume())
                {
                    let tab = self.spawn_resume_by_id(&wt, &t.dir, &t.agent, &t.session, window, cx);
                    match offer_of(t).filter(|_| continue_busy()) {
                        // 在干活:照旧替用户说「接着做」(起好、输入框空着时)
                        Some(Was::Working) => {
                            continued += 1;
                            self.continue_when_ready(tab.clone(), Was::Working, window, cx);
                        }
                        // 被迫停下:终端下方问「要接着做吗?」,点了才发(不点不做任何事)
                        Some(Was::Interrupted) => {
                            offered += 1;
                            self.set_resume_offer(&tab, Some(Was::Interrupted));
                        }
                        None => {}
                    }
                    tab
                } else {
                    let tab = self.spawn_shell_terminal(&wt, &t.dir, window, cx);
                    // 重启前这里开着 agent,却不知道是哪段对话:开回 shell,下方提示「要接回最近的对话吗?」
                    if let Some(p) = crate::agent_providers::init_registry().get(t.agent.as_str()) {
                        self.set_restore_hint(&tab, p.id());
                    }
                    tab
                };
                if let Some(l) = self.main_layouts.get_mut(&wt) {
                    l.replace_term(&t.tab, &new);
                }
            }
        }
        if !saved.is_empty() {
            tracing::info!(worktrees = saved.len(), tabs = saved.values().map(Vec::len).sum::<usize>(), continued, offered, "sessions restored");
        }
        self.sessions_saved = Some(saved);
        self.sessions_restored = true;
    }

    /// 接回来的 agent 起好、输入框空着时替用户说「继续」(在干活的接回后自动调;被迫停下的在用户点了「接着做」后调)。
    /// 起得慢(claude 要读完记录)就多等一会儿,90 秒还没好就算了。不常驻。
    fn continue_when_ready(&mut self, tab: String, was: Was, window: &mut Window, cx: &mut Context<Self>) {
        let started = std::time::Instant::now();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                if started.elapsed() > std::time::Duration::from_secs(90) {
                    tracing::warn!(tab, "restored session never became ready; not continuing");
                    return;
                }
                let done = this.update(cx, |this, cx| this.send_continue(&tab, was, started, cx));
                match done {
                    Ok(Some(true)) => return,
                    Ok(Some(false)) => continue,
                    _ => return,
                }
            }
        })
        .detach();
    }

    /// 发一次「接着做」。Some(true) = 发了;Some(false) = 还没准备好;None = 标签没了。
    fn send_continue(&mut self, tab: &str, was: Was, started: std::time::Instant, cx: &mut Context<Self>) -> Option<bool> {
        let (wt, ix) = self
            .ai_terminals
            .iter()
            .find_map(|(wt, w)| w.tabs.iter().position(|t| t.id() == tab).map(|ix| (wt.clone(), ix)))?;
        let t = &self.ai_terminals.get(&wt)?.tabs[ix];
        let AiTerminal::Running(_, g) = t else { return None };
        if g.outer.borrow().exited.is_some() {
            return None;
        }
        // 起好了:标题是空闲(✳),或者 hook 报了这个标签在接回之后是空闲(Codex 的标题认不出,只能靠它;
        // 查的是 `agent_watch` 读好的那份,不在主线程上读文件)
        // 标题里看不出在不在的 agent(Codex / Antigravity)接回后不一定再报 hook:交给 say_to_tab 自己判断
        // (它要求程序开了括号粘贴 = 界面起来了,还在忙就不发),没起来就下一拍再试
        let title_idle = g.outer.borrow().phase == Some(gtree_core::AgentPhase::Idle);
        // 「接回之后」从标签起的时候算(用户可能过了好一阵才点「接着做」,那之前的 hook 状态也算数)
        let since = (g.started_ms / 1000).min(now_secs() - started.elapsed().as_secs() as i64);
        let hook_idle = self.tab_sessions.get(tab).is_some_and(|s| s.updated_at >= since && s.phase == gtree_core::AgentPhase::Idle);
        if !title_idle && !hook_idle && !super::ai_terminal::presumes_agent(g.agent) {
            return Some(false);
        }
        if self.say_to_tab(tab, continue_prompt(was), super::say::SayPolicy::Restore, cx).is_err() {
            return Some(false);
        }
        tracing::info!(tab, "asked restored session to continue");
        Some(true)
    }
}

impl RootView {
    /// 标签上的「重启前做到一半,要接着做吗?」(只给重启前被迫停下的,见 [`super::ai_terminal::TabGuard::resume_offer`])。
    pub(crate) fn set_resume_offer(&mut self, tab: &str, was: Option<Was>) {
        for t in self.ai_terminals.values_mut().flat_map(|w| w.tabs.iter_mut()) {
            if let AiTerminal::Running(_, g) = t {
                if g.id == tab {
                    g.resume_offer = was;
                }
            }
        }
    }

    /// 终端下方那条「重启前做到一半,要接着做吗? 接着做 · 不用了」。只读标签上记好的标志,不读文件、不查状态。
    pub(crate) fn render_resume_offer(&mut self, cwd: &Path, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        use gpui_component::{h_flex, ActiveTheme};
        let t = self.ai_terminals.get(cwd)?.tabs.iter().find(|t| t.id() == id)?;
        let AiTerminal::Running(_, g) = t else { return None };
        let was = g.resume_offer?;
        if g.outer.borrow().exited.is_some() {
            return None;
        }
        let tr = &crate::i18n::t().ai;
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let ai = super::tokens::ai();
        let (wt, tab) = (cwd.to_path_buf(), id.to_string());
        let (wt2, tab2) = (wt.clone(), tab.clone());
        Some(
            h_flex()
                .flex_none()
                .h(px(super::ai_terminal::STOP_HINT_H))
                .pr_3()
                .gap_2()
                .items_center()
                .border_t_1()
                .border_color(border)
                .text_xs()
                .child(super::common::licon("history").size_3().flex_none().text_color(ai))
                .child(div().flex_1().min_w_0().truncate().text_color(muted).child(tr.resume_offer))
                .child(
                    div()
                        .id(SharedString::from(format!("resume-offer-go-{id}")))
                        .flex_none()
                        .cursor_pointer()
                        .text_color(ai)
                        .hover(|s| s.underline())
                        .child(tr.resume_offer_go)
                        .on_click(cx.listener(move |v, _, w, cx| v.accept_resume_offer(&wt, &tab, was, w, cx))),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("resume-offer-no-{id}")))
                        .flex_none()
                        .cursor_pointer()
                        .text_color(muted)
                        .hover(|s| s.underline())
                        .child(tr.resume_offer_dismiss)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.set_resume_offer(&tab2, None);
                            v.refocus_term(&wt2, &tab2);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// 点了「接着做」:收起提示条,等 agent 起好、输入框空着时替用户说「继续」(走 `say_to_tab`)。
    pub(crate) fn accept_resume_offer(&mut self, cwd: &Path, tab: &str, was: Was, window: &mut Window, cx: &mut Context<Self>) {
        tracing::info!(tab, ?was, "restore: user chose to continue");
        self.set_resume_offer(tab, None);
        self.refocus_term(cwd, tab);
        self.continue_when_ready(tab.to_string(), was, window, cx);
        cx.notify();
    }

    /// 记下这个(接回成 shell 的)标签重启前开着的是哪个 agent(见 [`super::ai_terminal::TabGuard::restore_hint`])。
    pub(crate) fn set_restore_hint(&mut self, tab: &str, agent: &'static str) {
        for t in self.ai_terminals.values_mut().flat_map(|w| w.tabs.iter_mut()) {
            if let AiTerminal::Running(_, g) = t {
                if g.id == tab {
                    g.restore_hint = Some(agent);
                }
            }
        }
    }

    /// 终端下方那条「这里重启前开着 Antigravity,要接回最近的对话吗?」。agent 有「继续最近」的参数才带「接回」按钮。
    /// 用户在这个 shell 里自己敲过命令后就不再显示(`refresh_tab_names` 清掉)。
    pub(crate) fn render_restore_hint(&mut self, cwd: &Path, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        use gpui_component::button::{Button, ButtonVariants};
        use gpui_component::{h_flex, ActiveTheme, Sizable};
        let t = self.ai_terminals.get(cwd)?.tabs.iter().find(|t| t.id() == id)?;
        let AiTerminal::Running(_, g) = t else { return None };
        if g.outer.borrow().exited.is_some() {
            return None;
        }
        let provider = crate::agent_providers::init_registry().get(g.restore_hint?)?;
        let can_continue = provider.continue_command("").is_some();
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let (wt, tab) = (cwd.to_path_buf(), id.to_string());
        Some(
            h_flex()
                .flex_none()
                .h(px(super::ai_terminal::STOP_HINT_H))
                .pr_3()
                .gap_2()
                .items_center()
                .border_t_1()
                .border_color(border)
                .text_xs()
                .child(super::common::licon("history").size_3().flex_none().text_color(muted))
                .child(div().flex_1().min_w_0().truncate().text_color(muted).child((crate::i18n::t().ai.restore_hint)(provider.name())))
                .when(can_continue, |d| {
                    d.child(
                        Button::new(SharedString::from(format!("restore-continue-{id}")))
                            .xsmall()
                            .ghost()
                            .label(crate::i18n::t().ai.restore_continue)
                            .on_click(cx.listener(move |v, _, w, cx| v.continue_restored(&wt, &tab, w, cx))),
                    )
                })
                .into_any_element(),
        )
    }

    /// 点了「接回」:把这个 shell 标签原位换成「agent 继续这个目录里最近的对话」(`agy --continue` 之类)。
    fn continue_restored(&mut self, cwd: &Path, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.term_index(cwd, id) else { return };
        let Some(AiTerminal::Running(_, g)) = self.ai_terminals.get(cwd).and_then(|w| w.tabs.get(ix)) else { return };
        let (Some(agent), dir) = (g.restore_hint, g.dir.clone()) else { return };
        let Some(provider) = crate::agent_providers::init_registry().get(agent) else { return };
        let Some((program, args)) = provider.continue_command(&crate::agent_args::get(provider.id())) else { return };
        if let Some(wt) = self.ai_terminals.get_mut(cwd) {
            wt.active = ix;
        }
        tracing::info!(tab = id, agent, "restore: continue latest conversation");
        self.push_terminal(cwd, &dir, program, args, false, provider.id(), window, cx);
    }

    /// 标题里拿不到话题的 agent 标签(见 `presumes_agent`)的名字:hook 报的最近一句提问,其次续接的那段会话的标题。
    /// `agent_watch` 每轮(2 秒,hook 状态刚读好)调;算好存在标签上(`alt_name`),渲染时只读,变了才 notify。
    /// 续接会话的标题要读会话索引 / 记录:缺的在后台查,查到再回来算一遍。顺带:接回成 shell 的标签里用户自己按过回车,
    /// 就不再提示「要接回吗」。
    pub(crate) fn refresh_tab_names(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let mut missing: Vec<(String, &'static str)> = Vec::new();
        for terms in self.ai_terminals.values_mut() {
            for t in &mut terms.tabs {
                let AiTerminal::Running(view, g) = t else { continue };
                if (g.restore_hint.is_some() || g.resume_offer.is_some()) && !view.read(cx).terminal().read(cx).submit_times().is_empty() {
                    // 用户自己在这个标签里发过话了:「要接回吗」「要接着做吗」都不用再问
                    g.restore_hint = None;
                    g.resume_offer = None;
                    changed = true;
                }
                if !super::ai_terminal::presumes_agent(g.agent) {
                    continue;
                }
                let asked = self.tab_sessions.get(&g.id).map(|s| s.prompt.as_str()).unwrap_or("");
                let title = g.resumed.as_ref().and_then(|id| self.resumed_titles.get(id)).map(|s| s.as_str()).unwrap_or("");
                if asked.trim().is_empty() && title.is_empty() {
                    if let Some(id) = g.resumed.as_ref().filter(|id| !self.resumed_titles.contains_key(*id)) {
                        missing.push((id.clone(), g.agent));
                    }
                }
                let name = tab_alt_name(asked, title);
                if g.alt_name != name {
                    g.alt_name = name;
                    changed = true;
                }
            }
        }
        if changed {
            cx.notify();
        }
        if missing.is_empty() || self.resumed_titles_busy {
            return;
        }
        self.resumed_titles_busy = true;
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { session_titles(&missing) }).await;
            let _ = this.update(cx, |this, cx| {
                this.resumed_titles_busy = false;
                if found.is_empty() {
                    return;
                }
                this.resumed_titles.extend(found);
                this.refresh_tab_names(cx);
            });
        })
        .detach();
    }
}

/// 标签名最长几个字(再长截断加「…」)
const ALT_NAME_CHARS: usize = 40;

/// 取名顺序里 ② 那一段:hook 报的最近一句提问,其次续接的会话标题;都压成一行、截断。都没有是空串(调用方退回编号)。
pub(crate) fn tab_alt_name(asked: &str, session_title: &str) -> String {
    let src = if !asked.trim().is_empty() { asked } else { session_title };
    let line = super::common::one_line(src);
    if line.chars().count() > ALT_NAME_CHARS {
        format!("{}…", line.chars().take(ALT_NAME_CHARS).collect::<String>())
    } else {
        line
    }
}

/// 后台:按会话 id 找标题(会话索引里的标题 / 第一句提问;Antigravity 不在索引里时直接读它那一段的记录)。
/// 索引被别处占着(⌘Y 正在刷新)就这轮先不查,下一轮再来。
fn session_titles(ids: &[(String, &'static str)]) -> Vec<(String, String)> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let idx = crate::state::history::shared_index();
    let guard = idx.as_ref().and_then(|i| i.try_lock().ok());
    let mut out = Vec::new();
    for (id, agent) in ids {
        let from_index = guard.as_ref().and_then(|g| g.session(id)).and_then(|s| s.title.or(s.first_prompt));
        let title = from_index.or_else(|| {
            if *agent != "antigravity" {
                return None;
            }
            let s = gtree_core::claude_sessions::antigravity_session_summary(id, home.as_deref()?, None)?;
            s.first_prompt.or(s.title)
        });
        if let Some(t) = title.filter(|t| !t.trim().is_empty()) {
            out.push((id.clone(), t));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{fill_sessions, mangle, match_sessions, offer_of, saved_tab, tab_alt_name, Saved, SavedTab, TabNow, Was};
    use gtree_core::{AgentPhase, AgentState};
    use std::path::{Path, PathBuf};

    fn tab(agent: &'static str, title: Option<AgentPhase>) -> TabNow {
        TabNow { wt: "/r/wt".into(), tab: "1-0".into(), agent, dir: "/r/wt".into(), resumed: None, title, started: 1_000, submits: vec![5_000], offer: None }
    }

    fn state(phase: AgentPhase, transcript: &str) -> AgentState {
        AgentState {
            agent: "claude".into(),
            session: "abc".into(),
            workdir: "/r/wt".into(),
            phase,
            detail: String::new(),
            prompt: String::new(),
            turns: 0,
            started_at: 0,
            updated_at: 0,
            tab: "1-0".into(),
            pid: 0,
            host: String::new(),
            transcript: transcript.into(),
            interruption: None,
        }
    }

    #[test]
    fn running_claude_is_resumed_and_busy_one_continues() {
        let st = state(AgentPhase::Tool, "/h/.claude/projects/-r-wt/abc.jsonl");
        let s = saved_tab(tab("claude", Some(AgentPhase::Working)), Some(&st), Some(AgentPhase::Tool));
        assert_eq!((s.agent.as_str(), s.session.as_str(), s.busy), ("claude", "abc", true));
        assert_eq!(s.dir, PathBuf::from("/r/wt"));
        let idle = saved_tab(tab("claude", Some(AgentPhase::Idle)), Some(&st), Some(AgentPhase::Idle));
        assert!(!idle.busy);
    }

    /// 交接 P3:接回后怎么办 —— 在干活(Working)自动接着做,被迫停下(Interrupted)先问,空闲什么都不做
    #[test]
    fn 接回后自动接着做还是先问() {
        use gtree_core::{InterruptKind, Interruption};
        let st = state(AgentPhase::Tool, "/h/.claude/projects/-r-wt/abc.jsonl");
        // 在干活 → 自动接着做(Working)
        let busy = saved_tab(tab("claude", Some(AgentPhase::Working)), Some(&st), Some(AgentPhase::Tool));
        assert_eq!(offer_of(&busy), Some(Was::Working));
        // 等授权也算做到一半
        let wait = saved_tab(tab("claude", Some(AgentPhase::Idle)), Some(&st), Some(AgentPhase::Waiting));
        assert_eq!(offer_of(&wait), Some(Was::Working));
        // 空闲 → 什么都不做
        let idle = saved_tab(tab("claude", Some(AgentPhase::Idle)), Some(&st), Some(AgentPhase::Idle));
        assert_eq!(offer_of(&idle), None);
        // 被迫停下(P1 的中断,phase 是 Error、标题空闲)→ 先问(Interrupted)
        let mut stopped = state(AgentPhase::Error, "/h/.claude/projects/-r-wt/abc.jsonl");
        stopped.interruption = Some(Interruption { kind: InterruptKind::UsageLimit, message: "limit".into(), resets_at: None, at: 1 });
        let s = saved_tab(tab("claude", Some(AgentPhase::Idle)), Some(&stopped), Some(AgentPhase::Idle));
        assert!(s.interrupted && !s.busy);
        assert_eq!(offer_of(&s), Some(Was::Interrupted));
        // 已经退回 shell(没有会话)→ 不问
        assert_eq!(offer_of(&saved_tab(tab("claude", None), None, None)), None);
        // agy / Codex 这类标题里看不出状态的:没有 hook 状态就按空闲记,不猜它在干活
        let agy = saved_tab(tab("antigravity", None), Some(&agy_state("conv-1", AgentPhase::Idle)), None);
        assert_eq!(offer_of(&agy), None);
        let agy_nohook = saved_tab(tab("antigravity", None), None, None);
        assert_eq!(offer_of(&agy_nohook), None);
        // hook 报了 agy 在干活:照 hook 的(拿得到状态才问)
        let agy_busy = saved_tab(tab("antigravity", None), Some(&agy_state("conv-1", AgentPhase::Working)), Some(AgentPhase::Working));
        assert_eq!(offer_of(&agy_busy), Some(Was::Working));
        // 接回后还在问、用户没理:再记一次时照旧记着(再重启一次也不丢),哪怕此刻是空闲
        let mut pending = tab("claude", Some(AgentPhase::Idle));
        pending.offer = Some(Was::Interrupted);
        let again = saved_tab(pending, Some(&state(AgentPhase::Idle, "")), Some(AgentPhase::Idle));
        assert_eq!(offer_of(&again), Some(Was::Interrupted));
    }

    /// 老版本写的恢复记录:没有 interrupted 字段 → 按没停下读;busy 照旧认(升级重启时在干活的照样问)。
    /// 新记录里 interrupted 为 false 时不写,老版本读新记录也不受影响。
    #[test]
    fn 旧版恢复记录兼容() {
        let old: Saved = serde_json::from_str(
            r#"{"/r/wt":[{"tab":"1-0","agent":"claude","dir":"/r/wt","session":"abc","busy":true},
                          {"tab":"1-1","agent":"claude","dir":"/r/wt","session":"def"},
                          {"tab":"1-2","agent":"shell","dir":"/r/wt"}]}"#,
        )
        .unwrap();
        let tabs = &old["/r/wt"];
        assert!(tabs.iter().all(|t| !t.interrupted));
        let offers: Vec<_> = tabs.iter().map(offer_of).collect();
        assert_eq!(offers, vec![Some(Was::Working), None, None]);
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("interrupted"), "{json}");
        let mut new = old.clone();
        new.get_mut("/r/wt").unwrap()[1].interrupted = true;
        let back: Saved = serde_json::from_str(&serde_json::to_string(&new).unwrap()).unwrap();
        assert_eq!(offer_of(&back["/r/wt"][1]), Some(Was::Interrupted));
    }

    #[test]
    fn exited_claude_becomes_a_shell() {
        let s = saved_tab(tab("claude", None), None, None);
        assert_eq!((s.agent.as_str(), s.session.as_str(), s.busy), ("shell", "", false));
    }

    #[test]
    fn no_hook_falls_back_to_resumed_id() {
        let mut t = tab("claude", Some(AgentPhase::Idle));
        t.resumed = Some("xyz".into());
        let s = saved_tab(t, None, Some(AgentPhase::Idle));
        assert_eq!(s.session, "xyz");
    }

    #[test]
    fn start_dir_follows_transcript_folder() {
        let mut t = tab("claude", Some(AgentPhase::Idle));
        t.dir = "/r/wt/sub".into();
        // 记录在 worktree 根那个目录下:用根,不用标签目录
        let st = state(AgentPhase::Idle, "/h/.claude/projects/-r-wt/abc.jsonl");
        assert_eq!(saved_tab(t, Some(&st), Some(AgentPhase::Idle)).dir, PathBuf::from("/r/wt"));
        assert_eq!(mangle(Path::new("/Users/a.b/x_y")), "-Users-a-b-x-y");
    }

    fn agy_state(session: &str, phase: AgentPhase) -> AgentState {
        AgentState { agent: "antigravity".into(), session: session.into(), ..state(phase, "") }
    }

    #[test]
    fn agy_有会话_id_按_id_接回() {
        let st = agy_state("conv-1", AgentPhase::Idle);
        let s = saved_tab(tab("antigravity", None), Some(&st), Some(AgentPhase::Idle));
        assert_eq!((s.agent.as_str(), s.session.as_str()), ("antigravity", "conv-1"));
        // 知道 id 了就不记时间
        assert_eq!((s.started, s.submits.len()), (0, 0));
    }

    #[test]
    fn agy_没有_id_也记成_agent_不当_shell() {
        // 当时 gtree 收不到 agy 的事件(没有 hook 状态)、标题也认不出:以前记成 shell,重启后成了空终端
        let s = saved_tab(tab("antigravity", None), None, None);
        assert_eq!((s.agent.as_str(), s.session.as_str(), s.busy), ("antigravity", "", false));
        assert_eq!((s.started, s.submits.clone()), (1_000, vec![5_000]));
        // Claude 拿不到 id(标题认不出 = 已经退回 shell)照旧是 shell
        let c = saved_tab(tab("claude", None), None, None);
        assert_eq!(c.agent, "shell");
    }

    #[test]
    fn 提问记录按回车时间一一对应() {
        let log = vec![(10_000, "a".to_string()), (20_400, "b".to_string()), (31_000, "a".to_string())];
        // 两个标签各自按过回车:各认各的
        let tabs = vec![(1_000, vec![9_800, 30_900]), (2_000, vec![20_000])];
        assert_eq!(match_sessions(&tabs, &log), vec![Some("a".into()), Some("b".into())]);
        // 同一句两个标签都在 5 秒内按过回车:那句不算;剩下对不上的别猜
        let tabs = vec![(1_000, vec![9_000]), (2_000, vec![11_000])];
        assert_eq!(match_sessions(&tabs, &log[..1]), vec![None, None]);
        // 同一段对话认到两个标签上:都不要
        let tabs = vec![(1_000, vec![10_000]), (2_000, vec![31_000])];
        assert_eq!(match_sessions(&tabs, &log), vec![None, None]);
        // 只有一个标签、没按过回车(带着首句起的):取它起了之后最近的一段
        assert_eq!(match_sessions(&[(15_000, vec![])], &log), vec![Some("a".into())]);
        assert_eq!(match_sessions(&[(40_000, vec![])], &log), vec![None]);
        // 两个标签都没按过回车:不猜
        assert_eq!(match_sessions(&[(1_000, vec![]), (2_000, vec![])], &log), vec![None, None]);
        // 按过回车却一句都对不上:不猜
        assert_eq!(match_sessions(&[(1_000, vec![50_000])], &log), vec![None]);
    }

    #[test]
    fn 补_id_跳过同组已经占着的会话() {
        let t = |tab: &str, session: &str, submits: Vec<i64>| SavedTab {
            tab: tab.into(),
            agent: "antigravity".into(),
            dir: "/r/wt".into(),
            session: session.into(),
            busy: false,
            interrupted: false,
            started: 1,
            submits,
        };
        let mut saved = Saved::new();
        saved.insert("/r/wt".into(), vec![t("t1", "a", vec![]), t("t2", "", vec![10_000, 30_000]), t("t3", "", vec![])]);
        fill_sessions(&mut saved, |agent, dir| {
            assert_eq!((agent, dir), ("antigravity", std::path::Path::new("/r/wt")));
            vec![(10_000, "a".into()), (30_000, "b".into())]
        });
        let got: Vec<&str> = saved["/r/wt"].iter().map(|t| t.session.as_str()).collect();
        // t2 对上的两句里 a 已经是 t1 的,取 b;t3 没按过回车、组里不止一个标签,不猜
        assert_eq!(got, vec!["a", "b", ""]);
    }

    #[test]
    fn 标签名_提问优先_其次会话标题_压成一行截断() {
        assert_eq!(tab_alt_name("  修一下\n按钮  ", "会话标题"), "修一下 按钮");
        assert_eq!(tab_alt_name("", "会话标题"), "会话标题");
        assert_eq!(tab_alt_name(" ", ""), "");
        let long = "字".repeat(50);
        assert_eq!(tab_alt_name(&long, "").chars().count(), 41);
    }
}
