//! AI tab 的实时会话:每个 worktree 一个内嵌终端,里面跑真正的 `claude`。
//!
//! 为什么是终端而不是自己画对话(stream-json):要和终端里一模一样的体验 —— plan mode、
//! 选项提问、`@文件`、粘贴图片、各种 `/` 命令的选择界面…… stream-json 每一样都得
//! 自己重做,而 Claude Code 每周都在加。内嵌终端是一次性投入,它更新什么这里自动就有。
//! 终端本身在独立的 `gpui-term` 包里;这里只管「哪个 worktree 一个、怎么起、配色」。

use std::path::Path;

use gpui::prelude::*;
use gpui::*;
use gpui_component::{h_flex, v_flex, ActiveTheme};
use gpui_term::{Terminal, TerminalOptions, TerminalTheme, TerminalView};

use std::collections::HashSet;

use super::common::licon;
use super::root::RootView;

/// 一个终端:起来了,或者起不来(原因显示在面板里)。
pub(crate) enum AiTerminal {
    Running(Entity<TerminalView>, TabGuard),
    /// (标记, 原因):起不来的也占一个标签,分屏布局按标记认它
    Failed(String, String),
}

/// 内嵌终端 tab 的标记(经环境变量交给里面的 claude,hook 上报时带回来)。
/// tab 被丢掉 —— 关掉、被替换、worktree 移走 —— 就删掉它那个会话的 agent 状态:
/// 里面的 claude 是被 SIGHUP 结束的,SessionEnd 不一定来。
pub(crate) struct TabGuard {
    pub(crate) id: String,
    cwd: std::path::PathBuf,
    /// 终端在哪个目录起的(会话恢复按它在原目录续接,见 `session_restore`)
    pub(crate) dir: std::path::PathBuf,
    /// 这个 tab 起的是哪个 agent:`claude` / `codex` / `shell`(只有 shell)。tab 标题、状态兜底用
    pub(crate) agent: &'static str,
    /// 外层界面(标签名、侧栏、开始页)要的终端状态,终端变了由观察者更新(见 [`OuterState`])
    pub(crate) outer: std::rc::Rc<std::cell::RefCell<OuterState>>,
    /// 从历史里「继续」起的:续接的是哪个会话。没装 hook(没有状态文件)时,历史靠它认出
    /// 「这个会话已经开在这个标签里了」,不再开第二个 `--resume`
    pub(crate) resumed: Option<String>,
    /// 什么时候起的(unix 毫秒;会话恢复拿它和 agent 自己的提问记录对时间,见 `session_restore`)
    pub(crate) started_ms: i64,
    /// 标题里拿不到话题的 agent(`title_reports_session` 为 false)的标签名:hook 报的最近一句提问,其次续接的会话标题。
    /// 在 hook 状态 / 会话标题刷新时算好(`views/tab_names.rs`),渲染时只读它
    pub(crate) alt_name: String,
    /// 重启前这里开着这个 agent、却拿不到会话 id,只接回成了 shell:终端下方提示「要接回最近的对话吗?」(见 `session_restore`)
    pub(crate) restore_hint: Option<&'static str>,
    /// 重启前这个会话被迫停下(额度、断网……),接回后终端下方问「要接着做吗?」(点了才发「继续」;用户自己发过话、点了「不用了」就清掉)。
    /// 在干活的不问,照旧自动接着做
    pub(crate) resume_offer: Option<super::session_restore::Was>,
}

/// 委派开出来的帮手要带的环境变量:发起方属于任务 `task`(非 0)时,`GTREE_TASK` + 帮手身份;否则什么都不带。
pub(crate) fn helper_env(task: i64) -> Vec<(String, String)> {
    if task <= 0 {
        return Vec::new();
    }
    vec![
        (gtree_core::task::TASK_ENV.to_string(), task.to_string()),
        (gtree_core::task::TASK_ROLE_ENV.to_string(), gtree_core::task::ROLE_ASSIST.to_string()),
    ]
}

/// 这个 agent 的「在不在、聊什么」不写在终端标题里(Codex、Antigravity):拿不到状态时按「开着、空闲」算。
/// Claude Code 的标题能看出它在不在(✳ / 转圈),认不出就是退回 shell 了,照旧不算。
pub(crate) fn presumes_agent(agent: &str) -> bool {
    crate::agent_providers::init_registry().get(agent).is_some_and(|p| !p.title_reports_session())
}

/// 终端里外层界面用得到的那几样:标题认出的状态、话题、退没退出、手机在不在操作。
///
/// 为什么单独存一份、而不是渲染时去读终端:GPUI 会记下每一帧渲染时读过哪些 Entity,其中任何一个 notify 都让窗口
/// 再出一帧。终端每输出一次就 notify 一次 —— 侧栏、标签名要是直接读终端,**看不见的标签**(别的标签页、别的 worktree)
/// 里 Claude Code 干活时也会让整个窗口一秒出十几帧(B14)。存在这里,渲染时就碰不到终端 Entity;
/// 只有这几样真的变了,观察者才 notify RootView。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct OuterState {
    /// 只按标题认的状态(Claude Code 空闲 ✳ / 干活转圈);认不出为 None
    pub phase: Option<gtree_core::AgentPhase>,
    /// 标题里 claude 写的话题(去掉开头的状态图标);不是 claude 时为空
    pub topic: String,
    pub exited: Option<Option<i32>>,
    pub remote: bool,
}

impl OuterState {
    fn of(t: &Terminal, agent: &str) -> Self {
        let title = t.title();
        let (phase, topic) = parse_title_for(agent, title);
        Self { phase, topic, exited: t.exited(), remote: t.remote_active() }
    }
}

/// 按标签的 agent 类型解析终端标题(状态 + 话题);纯 shell 标签也试着扫一遍已注册 provider
/// (用户在 shell 里手动敲 `claude` / `agy` 时照样能认出)。
fn parse_title_for(agent: &str, title: &str) -> (Option<gtree_core::AgentPhase>, String) {
    let reg = crate::agent_providers::init_registry();
    if let Some(p) = reg.get(agent) {
        if let Some(phase) = p.parse_title_phase(title) {
            return (Some(phase), p.parse_title_topic(title).unwrap_or_default());
        }
    }
    for p in reg.all() {
        if p.id() == agent {
            continue;
        }
        if let Some(phase) = p.parse_title_phase(title) {
            return (Some(phase), p.parse_title_topic(title).unwrap_or_default());
        }
    }
    (None, String::new())
}

impl Drop for TabGuard {
    fn drop(&mut self) {
        gtree_core::agent::forget_tab(&self.cwd, &self.id);
        // claude 收到 SIGHUP 后还可能跑最后一次 hook,把状态又写回来:过一会儿再清一次
        let (cwd, id) = (self.cwd.clone(), std::mem::take(&mut self.id));
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            gtree_core::agent::forget_tab(&cwd, &id);
        });
    }
}

/// 一个 worktree 的终端们:同一个 worktree 里可以开几个 claude(一个在改代码、一个在查问题)。
/// 这里只**持有**终端;放在哪一块、标签顺序由分屏布局(`views/panes.rs`)按 id 记。全关掉后 `tabs` 为空,块里是开始页。
#[derive(Default)]
pub(crate) struct WtTerminals {
    pub tabs: Vec<AiTerminal>,
    /// 「当前终端」:⌘W、重启、侧栏的话题按它。分屏后跟着焦点块的当前标签走(见 `panes::sync_panes`)
    pub active: usize,
}

impl AiTerminal {
    /// 只按终端标题认的状态(Claude Code 空闲 ✳ / 干活转圈);认不出、已结束为 None。
    pub(crate) fn title_phase(&self, _cx: &App) -> Option<gtree_core::AgentPhase> {
        match self {
            AiTerminal::Running(_, g) => g.outer.borrow().phase,
            AiTerminal::Failed(..) => None,
        }
    }

    /// 外层要的终端状态(缓存的,不碰终端 Entity,见 [`OuterState`])。
    pub(crate) fn outer(&self) -> Option<OuterState> {
        match self {
            AiTerminal::Running(_, g) => Some(g.outer.borrow().clone()),
            AiTerminal::Failed(..) => None,
        }
    }

    /// 标签里跑的是什么:`claude` / `codex` / `shell`(起不来的为 `failed`)。
    pub(crate) fn agent_kind(&self) -> &'static str {
        match self {
            AiTerminal::Running(_, g) => g.agent,
            AiTerminal::Failed(..) => "failed",
        }
    }

    /// 标签的标记(分屏布局里只记它)。
    pub(crate) fn id(&self) -> &str {
        match self {
            AiTerminal::Running(_, g) => &g.id,
            AiTerminal::Failed(id, _) => id,
        }
    }

    /// 这个 tab 起的是哪个 agent(见 [`TabGuard::agent`])。
    fn agent(&self) -> &'static str {
        match self {
            AiTerminal::Running(_, g) => g.agent,
            AiTerminal::Failed(..) => "",
        }
    }

    /// (claude 状态, 终端是否活着)。状态从标题认(见 `claude_phase`);退到 shell 了是 None。
    fn status(&self, _cx: &App) -> (Option<gtree_core::AgentPhase>, bool) {
        match self {
            AiTerminal::Running(_, g) => {
                let o = g.outer.borrow();
                if o.exited.is_some() {
                    return (None, false);
                }
                (o.phase, true)
            }
            AiTerminal::Failed(..) => (None, false),
        }
    }

    /// 活着、是 agent 标签、标题里又看不出它在不在的(见 [`presumes_agent`]):当它开着、空闲。其余 None。
    pub(crate) fn presumed_phase(&self) -> Option<gtree_core::AgentPhase> {
        match self {
            AiTerminal::Running(_, g) if g.outer.borrow().exited.is_none() && presumes_agent(g.agent) => Some(gtree_core::AgentPhase::Idle),
            _ => None,
        }
    }

    /// 标题里 claude 写的当前话题(去掉开头的状态图标);还没起话题 / 不是 claude 时为空。
    fn topic(&self, _cx: &App) -> String {
        let AiTerminal::Running(_, g) = self else { return String::new() };
        let topic = g.outer.borrow().topic.clone();
        // 还没起话题时是默认的「Claude Code」,不算
        if topic == "Claude Code" { String::new() } else { topic }
    }
}

/// 一个终端标签的名字,按顺序取第一个拿得到的:①agent 写进终端标题的话题(Claude Code);②标题里没有话题的 agent
/// (Codex、Antigravity)用 hook 报的最近一句提问,其次续接的那段会话的标题(都预先算好在 `alt_name` 里);
/// ③`<provider id> N`(如 `claude 2` / `antigravity 1`);只是 shell 的叫「终端」。
fn tab_label(i: usize, t: &AiTerminal, title: Option<gtree_core::AgentPhase>, phase: Option<gtree_core::AgentPhase>, alive: bool, cx: &App) -> String {
    let alt = match t {
        AiTerminal::Running(_, g) => g.alt_name.as_str(),
        _ => "",
    };
    label_from(i, t.agent(), &t.topic(cx), alt, title.is_some() || phase.is_some() || alive, title.is_some())
}

/// [`tab_label`] 的取名顺序(纯函数,好测)。`agent_on`:标题 / 状态认得出、或者终端活着;`titled`:标题认出了状态。
pub(crate) fn label_from(i: usize, agent: &str, topic: &str, alt: &str, agent_on: bool, titled: bool) -> String {
    if !topic.is_empty() {
        topic.to_string()
    } else if !alt.is_empty() && presumes_agent(agent) {
        alt.to_string()
    } else if let Some(p) = crate::agent_providers::init_registry().get(agent) {
        if agent_on {
            format!("{} {}", p.id(), i + 1)
        } else {
            crate::i18n::t().ai.terminal.to_string()
        }
    } else if titled {
        format!("claude {}", i + 1)
    } else {
        crate::i18n::t().ai.terminal.to_string()
    }
}

/// 一个标签的状态:hook + 标题合起来(见 [`combine_phase`]);都没有、而它是标题里看不出在不在的 agent(见 [`presumes_agent`])
/// 时按「开着、空闲」算。调用方保证终端活着。侧栏子行、标签小图标共用。
pub(crate) fn tab_phase(agent: &str, hook: Option<gtree_core::AgentPhase>, title: Option<gtree_core::AgentPhase>) -> Option<gtree_core::AgentPhase> {
    combine_phase(hook, title).or_else(|| presumes_agent(agent).then_some(gtree_core::AgentPhase::Idle))
}

/// 一个终端标签里跑着的 agent(侧栏子行用):标签标记、agent 类型、状态、标签名、是不是这条线的当前终端。
#[derive(Clone, Debug)]
pub(crate) struct TabAgent {
    pub id: String,
    pub agent: &'static str,
    pub phase: gtree_core::AgentPhase,
    pub label: String,
    pub current: bool,
    /// 被迫停下的原因(见 `views/stopped.rs`)
    pub stop: Option<gtree_core::Interruption>,
}

/// 几个 tab 合起来报一个状态:在跑的优先,其次开着的。
fn merge_phase(a: Option<gtree_core::AgentPhase>, b: Option<gtree_core::AgentPhase>) -> Option<gtree_core::AgentPhase> {
    let rank = |p: &Option<gtree_core::AgentPhase>| match p {
        Some(p) if p.needs_attention() => 3,
        Some(p) if p.is_busy() => 2,
        Some(_) => 1,
        None => 0,
    };
    if rank(&b) > rank(&a) { b } else { a }
}

/// 一个 claude 的状态,两路来源合起来:hook 报的(只有它知道「等你授权」)和终端标题认的(不装 hook 也有)。
/// hook 说「在跑 / 等你」以它为准;否则看标题;都没有就退回 hook 的(空闲)。整条线(`wt_agent_in`)和单个标签共用。
pub(crate) fn combine_phase(hook: Option<gtree_core::AgentPhase>, title: Option<gtree_core::AgentPhase>) -> Option<gtree_core::AgentPhase> {
    match (hook, title) {
        (Some(h), _) if h.needs_attention() || h.is_busy() => Some(h),
        (_, Some(t)) => Some(t),
        (h, None) => h,
    }
}

/// 某个终端标签里那个会话 hook 报的状态:按 tab 标记(`GTREE_TAB`)对上。`--resume` 换过会话的话同一个 tab
/// 可能留着两份,取最近更新的那份。失联的「进行中」降级为空闲(同 [`gtree_core::AgentState::effective_phase`])。
pub(crate) fn hook_phase_of_tab(sessions: &[gtree_core::AgentState], tab: &str, now: i64) -> Option<gtree_core::AgentPhase> {
    if tab.is_empty() {
        return None;
    }
    sessions.iter().filter(|s| s.tab == tab).max_by_key(|s| s.updated_at).map(|s| s.effective_phase(now))
}

/// 某个终端标签里那个会话被迫停下的原因(额度用完、断网……):按 tab 标记对上,取最近更新的那份。
/// 用户又发话后 hook 会清掉;只看活着的终端(调用方保证)。
pub(crate) fn stop_of_tab<'a>(sessions: &'a [gtree_core::AgentState], tab: &str) -> Option<&'a gtree_core::Interruption> {
    if tab.is_empty() {
        return None;
    }
    sessions.iter().filter(|s| s.tab == tab).max_by_key(|s| s.updated_at)?.interruption.as_ref()
}

/// 一条线的几个标签里挑最该看的:等你 / 出错 > 在干活 > 开着 claude 的。一个都没有返回 None。
pub(crate) fn pick_tab(phases: &[Option<gtree_core::AgentPhase>]) -> Option<usize> {
    phases
        .iter()
        .position(|p| p.is_some_and(|p| p.needs_attention()))
        .or_else(|| phases.iter().position(|p| p.is_some_and(|p| p.is_busy())))
        .or_else(|| phases.iter().position(|p| p.is_some()))
}

/// 会话 id 开在这几个标签里的哪一个(`tab_ids` 按标签顺序):hook 带回来的 tab 标记精确对上。
/// 会话不在 gtree 里(开在 iTerm 等别处)、或者是老 hook 没带标记的,返回 None。
pub(crate) fn tab_of_session(sessions: &[gtree_core::AgentState], session: &str, tab_ids: &[&str]) -> Option<usize> {
    if session.is_empty() {
        return None;
    }
    let st = sessions.iter().filter(|s| s.session == session && !s.tab.is_empty()).max_by_key(|s| s.updated_at)?;
    tab_ids.iter().position(|t| *t == st.tab)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 从终端标题认出 claude 的状态。转发给 [`crate::agent_providers::ClaudeProvider`]。
pub(crate) fn claude_phase(title: &str) -> Option<gtree_core::AgentPhase> {
    use crate::agent_providers::AgentProvider;
    crate::agent_providers::ClaudeProvider.parse_title_phase(title)
}

impl RootView {
    /// 终端配色跟随 gtree:背景、前景取当前主题的,ANSI 色按深浅取对应的一套。
    fn ai_terminal_theme(cx: &App) -> TerminalTheme {
        let theme = cx.theme();
        let mut t = if theme.is_dark() { TerminalTheme::dark() } else { TerminalTheme::light() };
        let rgb = |c: Hsla| {
            let c: Rgba = c.into();
            gpui_term::theme::Rgb { r: (c.r * 255.) as u8, g: (c.g * 255.) as u8, b: (c.b * 255.) as u8 }
        };
        t.background = rgb(theme.background);
        t.foreground = rgb(theme.foreground);
        t.cursor = rgb(theme.foreground);
        // 程序按自己的深浅主题写死颜色时(Claude Code 设成深色主题、而 gtree 是浅色:问题正文用纯白写,白字白底整行看不见,用户报过),
        // 对比度不到 3:1 的字自动调深 / 调浅(正常的浅灰说明文字约 2.85:1,只会深一丁点)
        t.min_contrast = 3.;
        t
    }

    /// 统一通过 `AgentRegistry` 在 `cwd` 启动指定 agent(`"claude"` / `"codex"` / `"antigravity"` / …)。
    /// `new_tab`:另开一个 tab;否则替换当前 tab。返回新标签的标记。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_agent_terminal(
        &mut self,
        cwd: &Path,
        agent_id: &str,
        resume: Option<&str>,
        prompt: Option<&str>,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let reg = crate::agent_providers::init_registry();
        let Some(provider) = reg.get(agent_id).or_else(|| reg.get("claude")) else {
            return self.spawn_shell_terminal(cwd, cwd, window, cx);
        };
        provider.before_spawn(cwd);
        let mut ctx = crate::agent_providers::SpawnContext::new(cwd).with_extra(crate::agent_args::get(provider.id()));
        if let Some(id) = resume {
            ctx = ctx.with_resume(id);
        }
        if let Some(p) = prompt {
            ctx = ctx.with_prompt(p);
        }
        let Some((program, args)) = provider.spawn_command(ctx) else {
            return self.spawn_shell_terminal(cwd, cwd, window, cx);
        };
        crate::agent_providers::set_default_agent(provider.id());
        self.push_terminal(cwd, cwd, program, args, new_tab, provider.id(), window, cx)
    }

    /// 在这个 worktree 起一个终端跑 claude。`new_tab`:另开一个 tab;否则替换当前 tab
    /// (旧的被 drop:PTY 关闭,子进程收到 SIGHUP;会话记录还在,历史里能接回来)。
    /// `resume` = 续接哪个会话。
    #[allow(dead_code)]
    pub(crate) fn spawn_ai_terminal(
        &mut self,
        cwd: &Path,
        resume: Option<&str>,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.spawn_ai_terminal_with(cwd, resume, None, new_tab, window, cx);
    }

    /// 同 [`Self::spawn_ai_terminal`],可带首条消息(`prompt`)。
    pub(crate) fn spawn_ai_terminal_with(
        &mut self,
        cwd: &Path,
        resume: Option<&str>,
        prompt: Option<&str>,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.spawn_agent_terminal(cwd, "claude", resume, prompt, new_tab, window, cx)
    }

    /// 在这个 worktree 另开一个 tab 跑 Codex(B3 第 2 期)。
    #[allow(dead_code)]
    pub(crate) fn spawn_codex_terminal(&mut self, cwd: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.spawn_codex_terminal_with(cwd, None, window, cx);
    }

    /// 同上,可带首条消息。返回新标签的标记。
    #[allow(dead_code)]
    pub(crate) fn spawn_codex_terminal_with(&mut self, cwd: &Path, prompt: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> String {
        self.spawn_agent_terminal(cwd, "codex", None, prompt, true, window, cx)
    }

    /// 从历史「继续」:在 worktree `wt` 的终端组里另开一个标签,在会话开的目录 `dir` 里续接 `id`。
    pub(crate) fn spawn_resume(
        &mut self,
        wt: &Path,
        dir: &Path,
        agent: gtree_core::claude_sessions::Agent,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let agent_id = match agent {
            gtree_core::claude_sessions::Agent::Claude => "claude",
            gtree_core::claude_sessions::Agent::Codex => "codex",
            gtree_core::claude_sessions::Agent::Antigravity => "antigravity",
        };
        self.spawn_resume_by_id(wt, dir, agent_id, id, window, cx)
    }

    /// 按 provider id 在 `dir` 里续接指定会话(历史对话 / 会话恢复共用)。
    pub(crate) fn spawn_resume_by_id(
        &mut self,
        wt: &Path,
        dir: &Path,
        agent_id: &str,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let reg = crate::agent_providers::init_registry();
        let Some(provider) = reg.get(agent_id) else {
            return self.spawn_shell_terminal(wt, dir, window, cx);
        };
        let extra = crate::agent_args::get(provider.id());
        let Some((program, args)) = provider.resume_command(id, &extra) else {
            return self.spawn_shell_terminal(wt, dir, window, cx);
        };
        let tab = self.push_terminal(wt, dir, program, args, true, provider.id(), window, cx);
        self.mark_resumed(&tab, id);
        tab
    }

    /// 在 worktree `wt` 的终端组里另开一个 tab,只起 shell、停在 `dir`(文件树右键「在终端中打开」)。
    /// 不起 claude:想敲两条命令的人不需要它;要的话在里面自己敲 `claude`。
    pub(crate) fn spawn_shell_terminal(&mut self, wt: &Path, dir: &Path, window: &mut Window, cx: &mut Context<Self>) -> String {
        let shell = crate::agent_providers::login_shell();
        self.push_terminal(wt, dir, shell, vec!["-l".into()], true, "shell", window, cx)
    }

    /// 在当前 worktree 开一个终端执行某个 Agent 的官方安装命令(设置页「下载安装」按钮用):
    /// 过程完全透明可见,装完后回到交互 shell 方便继续登录认证。
    pub(crate) fn spawn_install_terminal(
        &mut self,
        cwd: &Path,
        agent_name: &str,
        install_cmd: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let shell = crate::agent_providers::login_shell();
        let banner = crate::agent_providers::shell_quote(&format!("==> Installing {agent_name} ..."));
        let cmd = format!("printf '%s\\n\\n' {banner}; {install_cmd}; exec {shell} -l");
        self.active_tab = super::root::ActiveTab::Chat;
        self.push_terminal(cwd, cwd, shell, vec!["-lic".into(), cmd], true, "shell", window, cx)
    }

    /// 委派:在 `cwd` 另开一个标签跑指定 agent(`claude` / `codex` / `antigravity` / …),首条消息是 `prompt`,
    /// 并带上「第几层委派」的环境变量(`gtree_net::gui_rpc::DEPTH_ENV`)。`task` 非 0:发起方属于这个任务,
    /// 另带 `GTREE_TASK` + `GTREE_TASK_ROLE=assist`(帮手的 hook 据此把它的每一轮挂到同一任务下)。返回新标签的标记。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn spawn_delegated(&mut self, cwd: &Path, agent: &str, prompt: &str, depth: u32, task: i64, window: &mut Window, cx: &mut Context<Self>) -> String {
        let reg = crate::agent_providers::init_registry();
        let Some(provider) = reg.get(agent).or_else(|| reg.get("claude")) else {
            return self.spawn_shell_terminal(cwd, cwd, window, cx);
        };
        provider.before_spawn(cwd);
        let Some((program, args)) = provider.delegated_command(prompt, depth) else {
            return self.spawn_shell_terminal(cwd, cwd, window, cx);
        };
        self.push_terminal_env(cwd, cwd, program, args, true, provider.id(), helper_env(task), window, cx)
    }

    /// 换个 agent 接着做(交接 · 接手):在**同一个** worktree 另开一个标签跑 `agent`,首句是交接包,
    /// 环境带 `GTREE_TASK`(它的 hook 据此把会话挂到这件事上)。返回新标签的标记。
    pub(crate) fn spawn_handoff(&mut self, cwd: &Path, agent: &str, prompt: Option<&str>, task: i64, window: &mut Window, cx: &mut Context<Self>) -> String {
        let reg = crate::agent_providers::init_registry();
        let Some(provider) = reg.get(agent).or_else(|| reg.get("claude")) else {
            return self.spawn_shell_terminal(cwd, cwd, window, cx);
        };
        provider.before_spawn(cwd);
        let mut ctx = crate::agent_providers::SpawnContext::new(cwd).with_extra(crate::agent_args::get(provider.id()));
        if let Some(p) = prompt {
            ctx = ctx.with_prompt(p);
        }
        let Some((program, args)) = provider.spawn_command(ctx) else {
            return self.spawn_shell_terminal(cwd, cwd, window, cx);
        };
        let env: Vec<(String, String)> = if task > 0 { vec![(gtree_core::task::TASK_ENV.to_string(), task.to_string())] } else { Vec::new() };
        self.push_terminal_env(cwd, cwd, program, args, true, provider.id(), env, window, cx)
    }

    /// 在 worktree `wt` 的终端组里另开一个标签,在 `dir` 里起 claude,首条消息是 `prompt`
    /// (设置里「让 AI 帮我写一个插件」:目录是插件文件夹,不是仓库)。
    pub(crate) fn spawn_claude_in(&mut self, wt: &Path, dir: &Path, prompt: &str, window: &mut Window, cx: &mut Context<Self>) -> String {
        let reg = crate::agent_providers::init_registry();
        let Some(provider) = reg.get("claude") else {
            return self.spawn_shell_terminal(wt, dir, window, cx);
        };
        let ctx = crate::agent_providers::SpawnContext::new(dir)
            .with_prompt(prompt)
            .with_extra(crate::agent_args::get("claude"));
        let Some((program, args)) = provider.spawn_command(ctx) else {
            return self.spawn_shell_terminal(wt, dir, window, cx);
        };
        self.push_terminal(wt, dir, program, args, true, "claude", window, cx)
    }

    /// 按标签标记找终端(委派往标签里打字、手机远程都用它)。
    pub(crate) fn find_terminal(&self, tab: &str, cx: &App) -> Option<Entity<Terminal>> {
        self.ai_terminals.values().flat_map(|w| w.tabs.iter()).find_map(|t| match t {
            AiTerminal::Running(v, _) if t.id() == tab => Some(v.read(cx).terminal().clone()),
            _ => None,
        })
    }

    /// 起一个终端放进 `wt` 那一组 tab:`new_tab` 另开,否则替换当前 tab。返回新标签的标记。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_terminal(
        &mut self,
        wt: &Path,
        cwd: &Path,
        program: String,
        args: Vec<String>,
        new_tab: bool,
        agent: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.push_terminal_env(wt, cwd, program, args, new_tab, agent, Vec::new(), window, cx)
    }

    /// 同 [`Self::push_terminal`],另带几个环境变量(交接的 `GTREE_TASK`)。
    #[allow(clippy::too_many_arguments)]
    fn push_terminal_env(
        &mut self,
        wt: &Path,
        cwd: &Path,
        program: String,
        args: Vec<String>,
        new_tab: bool,
        agent: &'static str,
        extra_env: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let tab = gtree_core::agent::new_tab_id();
        tracing::info!("terminal tab opened: {tab}");
        let mut env: std::collections::HashMap<String, String> = [(gtree_core::agent::TAB_ENV.to_string(), tab.clone())].into();
        env.extend(extra_env);
        // 不注入 `CLAUDE_CODE_NO_FLICKER=0`:桌面上 Claude Code 一律按用户的设置(默认全屏)跑 —— 顶上钉住当前问题、
        // 改尺寸整屏重画。以前开着远程访问时注入经典渲染,好让手机终端时间线翻到历史,可经典渲染的旧输出是 Claude Code
        // 按当时宽度硬切的,拉宽窗口不重排(2026-11-10 用户定:电脑保持全屏,手机另找更原生的渲染方式)。
        // 终端里直接能敲 `gtree <路径>`(像 VS Code 终端里的 `code`):固定入口的目录放 PATH 最前,
        // 并告诉它开在这个实例里(见 open_request.rs)。登录 shell 的 path_helper 会把系统目录挪到前面,
        // 但 `~/.gtree/bin` 还在,系统目录里没有 gtree,不冲突
        if let Some(home) = std::env::var_os("HOME") {
            let bin = std::path::PathBuf::from(home).join(".gtree").join("bin");
            let path = std::env::var("PATH").unwrap_or_default();
            env.insert("PATH".into(), if path.is_empty() { bin.display().to_string() } else { format!("{}:{path}", bin.display()) });
        }
        if let Some(sock) = crate::open_request::listening() {
            env.insert(crate::open_request::SOCK_ENV.into(), sock.display().to_string());
        }
        let options = TerminalOptions { program: Some(program), args, cwd: Some(cwd.to_path_buf()), env, ..Default::default() };
        let entry = match Terminal::spawn(options, Self::ai_terminal_theme(cx), cx) {
            Ok(terminal) => {
                // 进程退出要换成「已结束」的提示、标题变了 tab 和侧栏要跟着变:观察它重绘外层。
                // 只在外层用得到的那几样(标题认出的状态、话题、退没退出)变了时才重绘 —— 终端每次输出都会
                // 通知,Claude Code 干活时一秒十几次,以前每次都把整个窗口(侧栏、文件树、所有块)重建重排(B14)。
                // 终端自己的内容由 `TerminalView` 订阅着重画,不靠这里。查找条开着时「第几处 / 共几处」跟着内容变,照旧每次都画
                // 渲染时只读这份缓存、不碰终端 Entity,看不见的标签输出时窗口才不会跟着出帧(见 `OuterState`)
                let outer = std::rc::Rc::new(std::cell::RefCell::new(OuterState::of(terminal.read(cx), agent)));
                let cell = outer.clone();
                cx.observe(&terminal, move |this, t, cx| {
                    let k = OuterState::of(t.read(cx), agent);
                    let changed = *cell.borrow() != k;
                    if changed {
                        *cell.borrow_mut() = k;
                    }
                    if changed || this.term_find.is_some() {
                        cx.notify();
                    }
                })
                .detach();
                let view = cx.new(|cx| {
                    let mut v = TerminalView::new(terminal.clone(), window, cx);
                    // 手机占着尺寸时顶上那条「手机正在用 · 点这里收回」的位置(见 `render_term_body`)
                    v.remote_inset = px(PHONE_BAR_H + 4.);
                    v
                });
                // 终端里的图片路径 /「[Image #N]」能 ⌘ 点开预览(`views/image_preview.rs`)
                let of = super::image_preview::SessionOf::Tab { tab: tab.clone(), repo_root: self.workspace.read(cx).root.clone() };
                super::image_preview::attach(&terminal, &view, cwd.to_path_buf(), of, cx.weak_entity(), cx);
                let started_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
                let guard = TabGuard {
                    id: tab,
                    cwd: wt.to_path_buf(),
                    dir: cwd.to_path_buf(),
                    agent,
                    outer,
                    resumed: None,
                    started_ms,
                    alt_name: String::new(),
                    restore_hint: None,
                    resume_offer: None,
                };
                AiTerminal::Running(view, guard)
            }
            Err(e) => AiTerminal::Failed(tab, (crate::i18n::t().ai.term_failed)(&e.to_string())),
        };
        let new_id = entry.id().to_string();
        let wt_path = wt.to_path_buf();
        let wt = self.ai_terminals.entry(wt_path.clone()).or_default();
        if new_tab || wt.tabs.is_empty() {
            wt.tabs.push(entry);
            wt.active = wt.tabs.len() - 1;
        } else {
            // 「重启当前」:新终端顶替旧的,在分屏里也留在原来的位置
            let ix = wt.active.min(wt.tabs.len() - 1);
            let old = std::mem::replace(&mut wt.tabs[ix], entry);
            if let Some(l) = self.main_layouts.get_mut(&wt_path) {
                l.replace_term(old.id(), &new_id);
            }
        }
        self.ai_focus_pending = true;
        cx.notify();
        new_id
    }

    /// 关掉一个 tab(里面的 claude 跟着结束,记录还在)。
    /// 分屏布局里它所在的那块翻到相邻的标签(下一帧 `reconcile`),焦点不跳到别的块去。
    pub(crate) fn close_ai_tab(&mut self, cwd: &Path, ix: usize, cx: &mut Context<Self>) {
        let Some(wt) = self.ai_terminals.get_mut(cwd) else { return };
        if ix >= wt.tabs.len() {
            return;
        }
        let gone = wt.tabs.remove(ix);
        if wt.active > ix || wt.active >= wt.tabs.len() {
            wt.active = wt.active.saturating_sub(1);
        }
        let cur = wt.tabs.get(wt.active).map(|t| t.id().to_string());
        if let Some(l) = self.main_layouts.get_mut(cwd) {
            let ids: Vec<String> = self.ai_terminals.get(cwd).map(|w| w.tabs.iter().map(|t| t.id().to_string()).collect()).unwrap_or_default();
            l.reconcile(&ids);
            // 「当前终端」换了是因为关掉了一个,不是外面要翻到它:别把焦点拽过去
            l.synced_term = cur;
        }
        drop(gone);
        self.ai_focus_pending = true;
        cx.notify();
    }

    /// ⌘W 在 AI 视图里:关当前 worktree 的当前 tab。里面有 claude 先确认 —— 顺手一个 ⌘W
    /// 就断掉一段正在进行的会话代价太大;只剩 shell 的直接关。确认框里勾了「不再询问」的,
    /// 之后直接关(设置面板「关闭 claude 前先确认」可以改回来)。没有 tab 可关返回 false
    /// (调用方接着关窗口)。
    pub(crate) fn close_current_ai_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(cwd) = self.workspace.read(cx).active_worktree_info().map(|w| w.path.clone()) else {
            return false;
        };
        let Some((ix, phase)) = self
            .ai_terminals
            .get(&cwd)
            .and_then(|w| w.tabs.get(w.active).map(|t| (w.active, t.status(cx).0)))
        else {
            return false;
        };
        if phase.is_none() || !confirm_close_claude() {
            self.close_ai_tab(&cwd, ix, cx);
            return true;
        }
        let t = &crate::i18n::t().ai;
        // 带「不再询问」的系统确认框;拿不到窗口时退回普通的
        if let Some(answer) =
            crate::alert::confirm_suppressible(t.close_claude, t.close_claude_detail, t.close, crate::i18n::t().common.cancel, t.dont_ask_again)
        {
            cx.spawn(async move |this, cx| {
                let Ok(a) = answer.await else { return };
                if a.ok {
                    if a.suppress {
                        set_confirm_close_claude(false);
                    }
                    let _ = this.update(cx, |this, cx| this.close_ai_tab(&cwd, ix, cx));
                }
            })
            .detach();
            return true;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            t.close_claude,
            Some(t.close_claude_detail),
            &[t.close, crate::i18n::t().common.cancel],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| this.close_ai_tab(&cwd, ix, cx));
            }
        })
        .detach();
        true
    }

    /// 这个 worktree 的内嵌终端们里 claude 在干嘛(各 tab 合起来,见 `merge_phase`)。
    /// 返回 (claude 状态, 有没有活着的终端)。
    pub(crate) fn ai_terminal_status(&self, cwd: &Path, cx: &App) -> (Option<gtree_core::AgentPhase>, bool) {
        let Some(wt) = self.ai_terminals.get(cwd) else { return (None, false) };
        wt.tabs.iter().fold((None, false), |(p, alive), t| {
            let (tp, ta) = t.status(cx);
            (merge_phase(p, tp), alive || ta)
        })
    }

    /// 这个 worktree 上 claude 的状态,合并两路来源:hook 上报的(知道「等你授权」,
    /// 也覆盖用户自己终端里开的)和内嵌终端标题的(不装 hook 也有)。
    /// hook 说「在跑 / 等你」以它为准;否则看标题;都没有就退回 hook 的空闲。
    /// 返回 (状态, 内嵌终端是否活着)。
    pub(crate) fn wt_agent(&self, cwd: &Path, cx: &App) -> (Option<gtree_core::AgentPhase>, bool) {
        self.wt_agent_in(self.workspace.read(cx), cwd, cx)
    }

    /// 同 [`wt_agent`](Self::wt_agent),但 hook 状态从指定的项目里取(侧栏里别的项目露出来的在用的线)。
    pub(crate) fn wt_agent_in(
        &self,
        ws: &crate::state::workspace::WorkspaceState,
        cwd: &Path,
        cx: &App,
    ) -> (Option<gtree_core::AgentPhase>, bool) {
        let hook = ws.agent_of(cwd).map(|(p, _)| p);
        let (title, alive) = self.ai_terminal_status(cwd, cx);
        // 标题里看不出在不在的 agent(Antigravity / Codex)还没报过 hook:当它开着、空闲(灰),别让这条线看起来什么都没开
        let presumed = || self.ai_terminals.get(cwd).and_then(|w| w.tabs.iter().find_map(|t| t.presumed_phase()));
        (combine_phase(hook, title).or_else(presumed), alive)
    }

    /// 这个 worktree 的 claude 在聊什么:优先在跑的那个 tab,否则当前 tab。没有就是空串。
    pub(crate) fn ai_terminal_topic(&self, cwd: &Path, cx: &App) -> String {
        let Some(wt) = self.ai_terminals.get(cwd) else { return String::new() };
        let busy = wt.tabs.iter().find(|t| t.status(cx).0.is_some_and(|p| p.is_busy()));
        busy.or_else(|| wt.tabs.get(wt.active)).map(|t| t.topic(cx)).unwrap_or_default()
    }

    /// 侧栏点 worktree 时:它有任务在跑或在等你(侧栏上转圈 / 铃铛),就直接打开那个对话 ——
    /// 侧栏图标代表的那个会话(等你的优先)开在 gtree 哪个终端标签里就切到哪个,开在别的终端里的打开回放。没有任务返回 false。
    pub(crate) fn open_worktree_task(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(wd) = self.workspace.read(cx).worktrees.get(ix).map(|w| w.path.clone()) else { return false };
        let (phase, _) = self.wt_agent(&wd, cx);
        if !phase.is_some_and(|p| p.is_busy() || p.needs_attention()) {
            return false;
        }
        let session = self.workspace.read(cx).agent_of(&wd).map(|(_, st)| st.session.clone());
        self.jump_to_session(wd, None, session, window, cx);
        true
    }

    /// 每个终端标签上 claude 的状态(hook + 标题合起来,见 [`combine_phase`]),按标签顺序。
    /// `sessions`:这条线所在项目的会话状态(hook 报的)。
    pub(crate) fn tab_phases(&self, cwd: &Path, sessions: &[gtree_core::AgentState], cx: &App) -> Vec<Option<gtree_core::AgentPhase>> {
        let Some(wt) = self.ai_terminals.get(cwd) else { return Vec::new() };
        let now = now_secs();
        wt.tabs
            .iter()
            .map(|t| {
                let (title, alive) = t.status(cx);
                if !alive {
                    return None;
                }
                combine_phase(hook_phase_of_tab(sessions, t.id(), now), title)
            })
            .collect()
    }

    /// 把这条线的第 `ix` 个终端翻到眼前:设成当前终端,并让分屏布局把它所在的块设为焦点、选中它、给它键盘
    /// —— 哪怕「当前终端」本来就是它(焦点在别的块的文件上时,只改 `active` 分屏那边看不出变化)。
    pub(crate) fn reveal_term(&mut self, cwd: &Path, ix: usize) {
        let Some(wt) = self.ai_terminals.get_mut(cwd) else { return };
        if ix >= wt.tabs.len() {
            return;
        }
        wt.active = ix;
        if let Some(l) = self.main_layouts.get_mut(cwd) {
            l.synced_term = None;
        }
        self.ai_focus_pending = true;
    }

    /// 把这个 worktree 的当前 tab 切到跑着 claude 的那个(等你的优先,其次在干活的,
    /// 再次任何还开着 claude 的;「等你」要看 hook,标题里看不出)。一个都没有返回 false。
    pub(crate) fn focus_claude_tab(&mut self, cwd: &Path, cx: &App) -> bool {
        let sessions = gtree_core::agent::sessions_for(cwd);
        let Some(ix) = pick_tab(&self.tab_phases(cwd, &sessions, cx)) else { return false };
        self.reveal_term(cwd, ix);
        true
    }

    /// 这个会话开在这条线 gtree 的第几个终端标签里(按 hook 带回来的 tab 标记);不在 gtree 里返回 None。
    /// 直接读这条线所在仓库的状态文件 —— 别的项目里的线,界面上那个项目的轮询可能还没读过。
    pub(crate) fn session_tab_at(&self, cwd: &Path, session: &str) -> Option<usize> {
        let wt = self.ai_terminals.get(cwd)?;
        let ids: Vec<&str> = wt.tabs.iter().map(|t| t.id()).collect();
        tab_of_session(&gtree_core::agent::sessions_for(cwd), session, &ids)
    }

    /// 有几个内嵌终端里正跑着 claude(退出前提醒用:退出会把它们一起结束)。
    pub(crate) fn running_claude_count(&self, cx: &App) -> usize {
        self.ai_terminals
            .values()
            .flat_map(|wt| wt.tabs.iter())
            .filter(|t| t.status(cx).0.is_some())
            .count()
    }

    /// 往这个 worktree 里一个停着(空闲)的 claude 送一条提问:粘贴 + 回车。停着的 AI 自己不会醒,
    /// 我们握着它的终端,就替用户打进去。没有停着的 claude 返回 false(由调用方换别的送法)。
    pub(crate) fn paste_into_claude(&mut self, cwd: &Path, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(wt) = self.ai_terminals.get(cwd) else { return false };
        let idle = wt.tabs.iter().find_map(|t| match t {
            AiTerminal::Running(..) if t.status(cx).0 == Some(gtree_core::AgentPhase::Idle) => Some(t.id().to_string()),
            _ => None,
        });
        let Some(tab) = idle else { return false };
        // 有草稿、在等授权、没开括号粘贴都不打字,换别的送法(用户下次发话时一起送到),规则见 `say.rs`
        self.say_to_tab(&tab, text, super::say::SayPolicy::Delegate, cx).is_ok()
    }

    /// 历史里的会话「开在哪」:(开在 gtree 某个终端标签里的, 开在别处的)。前者 ↩ 切过去,后者只能只看。
    /// 判据是 hook 写的状态文件(按会话一份,带标签标记;进程没了的 `load_sessions` 会清掉):
    /// - 标签标记对得上本进程一个开着的标签 → 开着;
    /// - 标签标记是本进程的、标签却已经没了 → 残留(关标签时还没清掉),不算开着;
    /// - 其余(别的终端、`claude -p`、别的 gtree 实例里)→ 别处开着。
    /// 另外,没装 hook 时从历史「继续」起的标签自己记着续的是哪个会话,也算开着。
    pub(crate) fn session_places(&self, cx: &App) -> (HashSet<String>, HashSet<String>) {
        let tabs: HashSet<&str> = self.running_tabs().map(|g| g.id.as_str()).collect();
        let mut open: HashSet<String> = HashSet::new();
        let mut elsewhere: HashSet<String> = HashSet::new();
        // 状态取 workspace 里那份(agent_watch 在后台扫好分发的)—— ⌘Y 浮层每次重画都调这里,别在主线程读文件
        let states = &self.workspace.read(cx).agent_sessions;
        let hooked: HashSet<&str> = states.iter().map(|a| a.tab.as_str()).collect();
        open.extend(self.resumed_tabs(&hooked).map(|(_, _, id)| id.to_string()));
        for a in states {
            if !a.tab.is_empty() && tabs.contains(a.tab.as_str()) {
                open.insert(a.session.clone());
            } else if !gtree_core::agent::in_this_process(a) {
                elsewhere.insert(a.session.clone());
            }
        }
        elsewhere.retain(|id| !open.contains(id));
        (open, elsewhere)
    }

    /// 本进程里开着的终端标签。
    pub(crate) fn running_tabs(&self) -> impl Iterator<Item = &TabGuard> {
        self.ai_terminals.values().flat_map(|t| t.tabs.iter()).filter_map(|t| match t {
            AiTerminal::Running(_, g) => Some(g),
            _ => None,
        })
    }

    /// 从历史「继续」起、里面 claude 还开着(标题认得出)、又没有 hook 状态的标签:(worktree, 下标, 会话 id)。
    /// 有 hook 状态的以状态为准(用户可能退出后在同一个标签里又开了别的会话)。
    fn resumed_tabs<'a>(&'a self, hooked: &'a HashSet<&'a str>) -> impl Iterator<Item = (&'a std::path::PathBuf, usize, &'a str)> {
        self.ai_terminals.iter().flat_map(move |(wt, terms)| {
            terms.tabs.iter().enumerate().filter_map(move |(ix, t)| match t {
                AiTerminal::Running(_, g) if g.outer.borrow().phase.is_some() && !hooked.contains(g.id.as_str()) => {
                    g.resumed.as_deref().map(|id| (wt, ix, id))
                }
                _ => None,
            })
        })
    }

    /// 记下这个标签续接的是哪个会话(见 [`TabGuard::resumed`])。
    pub(crate) fn mark_resumed(&mut self, tab: &str, session: &str) {
        for t in self.ai_terminals.values_mut().flat_map(|w| w.tabs.iter_mut()) {
            if let AiTerminal::Running(_, g) = t {
                if g.id == tab {
                    g.resumed = Some(session.to_string());
                }
            }
        }
    }

    /// 这个会话开在 gtree 的哪个终端 tab 里:(worktree 目录, tab 下标)。按 hook 上报带回来的 tab 标记
    /// 精确对上 —— 不能只看「这个 worktree 有没有活着的终端」:会话可能开在 iTerm 里,
    /// 而这个 worktree 恰好也开着一个 gtree 终端。没有状态文件时(没装 hook)看标签自己记的续接会话。
    pub(crate) fn session_tab(&self, session: &str, cx: &App) -> Option<(std::path::PathBuf, usize)> {
        let states = &self.workspace.read(cx).agent_sessions;
        let hooked: HashSet<&str> = states.iter().map(|a| a.tab.as_str()).collect();
        let by_hook = states
            .iter()
            .find(|a| a.session == session && !a.tab.is_empty())
            .and_then(|st| {
                self.ai_terminals.iter().find_map(|(wt, terms)| {
                    let ix = terms.tabs.iter().position(|t| matches!(t, AiTerminal::Running(_, g) if g.id == st.tab))?;
                    Some((wt.clone(), ix))
                })
            });
        by_hook.or_else(|| self.resumed_tabs(&hooked).find(|(_, _, id)| *id == session).map(|(wt, ix, _)| (wt.clone(), ix)))
    }

    /// 回放历史用的只显示终端:会话记录读完后排成和 Claude Code 一样的终端文本喂进去;
    /// 从搜索结果点进来的,再搜同样的词、定位到第一处。
    /// 返回 None = 还在读 / 读失败 / 没内容(由回放区显示提示)。
    pub(crate) fn ensure_replay_term(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<TerminalView>> {
        let (id, entries, query) = {
            let t = self.history.read(cx).transcript.as_ref()?;
            if t.loading || t.error.is_some() || t.entries.is_empty() {
                return None;
            }
            (t.summary.session_id.clone(), t.entries.clone(), t.query.clone())
        };
        let theme = Self::ai_terminal_theme(cx);
        if let Some((sid, view)) = &self.replay_term {
            if *sid == id {
                let terminal = view.read(cx).terminal().clone();
                terminal.update(cx, |t, cx| t.set_theme(theme, cx));
                return Some(view.clone());
            }
        }
        // 工具调用的标题(「编辑 src/x.ts」)是 gtree-core 用中文写的,按界面语言翻;命令原文(`$ …`)照原样显示
        let mut entries: Vec<_> = entries.as_ref().clone();
        for e in &mut entries {
            if let gtree_core::transcript::ChatEntry::Tool(t) = e {
                if !t.summary.starts_with("$ ") {
                    t.summary = crate::i18n::agent_detail(&t.summary);
                }
            }
        }
        let text = gtree_core::transcript::to_ansi(&entries);
        // 回滚上限要装得下整段对话:长会话排出来几万行
        let terminal = Terminal::display(theme, 100_000, cx);
        terminal.update(cx, |t, cx| {
            t.feed(text.as_bytes(), cx);
            let terms: Vec<&str> = query.split_whitespace().collect();
            if t.find(&terms, cx) > 0 {
                t.select_match(0, cx);
            }
        });
        // 查找栏的「第几处 / 共几处」要跟着终端变
        cx.observe(&terminal, |_, _, cx| cx.notify()).detach();
        let view = cx.new(|cx| TerminalView::new(terminal.clone(), window, cx));
        // 回放里的「[Image #N]」:会话 id 直接知道;路径按会话最后所在的目录展开
        let replay_cwd = self.history.read(cx).transcript.as_ref().and_then(|t| t.summary.last_cwd.clone()).unwrap_or_else(|| self.workspace.read(cx).root.clone());
        super::image_preview::attach(&terminal, &view, replay_cwd, super::image_preview::SessionOf::Session(id.clone()), cx.weak_entity(), cx);
        self.replay_term = Some((id, view.clone()));
        Some(view)
    }

    /// 查找栏的上一处 / 下一处(首尾循环)。
    pub(crate) fn replay_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some((_, view)) = &self.replay_term else { return };
        let terminal = view.read(cx).terminal().clone();
        terminal.update(cx, |t, cx| {
            let cur = t.active_match().unwrap_or(0) as isize;
            t.select_match(cur + delta, cx);
        });
    }

    /// 一个终端标签显示什么:(claude 状态, 终端活着没有, 标题)。标题优先用 claude 写的话题。
    pub(crate) fn term_tab_info(&self, cwd: &Path, id: &str, cx: &App) -> Option<(Option<gtree_core::AgentPhase>, bool, String)> {
        let wt = self.ai_terminals.get(cwd)?;
        let (i, t) = wt.tabs.iter().enumerate().find(|(_, t)| t.id() == id)?;
        let (title, alive) = t.status(cx);
        // 标签上的小图标也要看得出「在等你」:标题里看不出,按 tab 标记取 hook 报的
        let phase = if alive {
            tab_phase(t.agent(), hook_phase_of_tab(&self.workspace.read(cx).agent_sessions, id, now_secs()), title)
        } else {
            None
        };
        let mut label = tab_label(i, t, title, phase, alive, cx);
        // 被迫停下:标签名旁带短标记「· 额度用完」(图标另由 `term_tab_stop` 给)
        if alive {
            if let Some(i) = stop_of_tab(&self.workspace.read(cx).agent_sessions, id) {
                label = format!("{label} · {}", super::stopped::tag(i));
            }
        }
        // 交接:新标签「· 接手」;原标签「· 已交给 Codex」、图标灰掉
        let mut phase = phase;
        if let Some((suffix, grey)) = self.handoff_suffix(cwd, id, cx) {
            label = format!("{label} · {suffix}");
            if grey {
                phase = None;
            }
        }
        // 手机正在操作这个终端(尺寸按手机的):标签上标出来,回桌面一碰就恢复
        if let Some(o) = t.outer() {
            if o.remote {
                label = format!("{label} · {}", crate::i18n::t().ai.phone_driving);
            }
        }
        Some((phase, alive, label))
    }

    /// 这个终端标签的会话被迫停下的原因(终端没活着就不算)。
    pub(crate) fn term_tab_stop(&self, cwd: &Path, id: &str, cx: &App) -> Option<gtree_core::Interruption> {
        let t = self.ai_terminals.get(cwd)?.tabs.iter().find(|t| t.id() == id)?;
        if !t.status(cx).1 {
            return None;
        }
        stop_of_tab(&self.workspace.read(cx).agent_sessions, id).cloned()
    }

    /// 这条线上每个跑着 agent(Claude Code / Codex)的终端标签,按标签顺序 —— 侧栏一条线里有两个以上时
    /// 下面逐个列出来(`views/agent_rows.rs`)。状态同标签上的小图标(hook + 标题),名字同标签名。
    /// `sessions`:这条线所在项目的会话状态(`WorkspaceState::agent_sessions`,界面那份轮询,别另读)。
    pub(crate) fn tab_agents(&self, cwd: &Path, sessions: &[gtree_core::AgentState], cx: &App) -> Vec<TabAgent> {
        let Some(wt) = self.ai_terminals.get(cwd) else { return Vec::new() };
        let now = now_secs();
        wt.tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let (title, alive) = t.status(cx);
                if !alive {
                    return None;
                }
                // 标题里看不出在不在的 agent(刚接回、还没发过话的 Antigravity)也出子行,按空闲(灰)显示
                let phase = tab_phase(t.agent(), hook_phase_of_tab(sessions, t.id(), now), title)?;
                let stop = stop_of_tab(sessions, t.id()).cloned();
                let mut label = tab_label(i, t, title, Some(phase), alive, cx);
                let mut phase = phase;
                let mut stop = stop;
                // 交接:原标签的子行灰掉、写「已交给 Codex」;新标签照常
                if let Some((suffix, grey)) = self.handoff_suffix(cwd, t.id(), cx) {
                    label = format!("{label} · {suffix}");
                    if grey {
                        phase = gtree_core::AgentPhase::Idle;
                        stop = None;
                    }
                }
                Some(TabAgent { id: t.id().to_string(), agent: t.agent(), phase, label, current: i == wt.active, stop })
            })
            .collect()
    }

    /// 这个终端里跑的是哪个 agent(`"claude"` / `"codex"` / `"antigravity"` / `"shell"`)。
    pub(crate) fn term_agent_kind(&self, cwd: &Path, id: &str) -> Option<&'static str> {
        self.ai_terminals.get(cwd)?.tabs.iter().find(|t| t.id() == id).map(|t| t.agent_kind())
    }

    /// 这个终端在 `WtTerminals` 里是第几个。
    pub(crate) fn term_index(&self, cwd: &Path, id: &str) -> Option<usize> {
        self.ai_terminals.get(cwd)?.tabs.iter().position(|t| t.id() == id)
    }

    /// 标签条后面的「+」:弹小菜单选开哪个 —— 按注册表列出可用 Agent(Claude Code / Codex / Antigravity / …)和终端,和 ⌘T 的选择框同一份列表。
    /// 开在这一块里(先把焦点给它)。`anchor`:⌘T 的选择框从焦点块的「+」下沿弹出,只有焦点块记位置。
    pub(crate) fn new_tab_button(&self, cwd: &Path, pane: super::panes::PaneId, anchor: bool, cx: &mut Context<Self>) -> AnyElement {
        use gpui_component::button::{Button, ButtonVariants};
        use gpui_component::menu::{DropdownMenu, PopupMenuItem};
        use gpui_component::Sizable;
        let view = cx.entity();
        let entries = NewEntry::list(cx);
        let manage_label = crate::i18n::t().ai.manage_agents;
        let cwd_new = cwd.to_path_buf();
        let btn = Button::new(("ai-tab-new", pane as usize))
            .ghost()
            .xsmall()
            .icon(licon("plus"))
            .tooltip(crate::i18n::t().ai.new_agent_tip)
            .dropdown_menu(move |menu, _w, cx| {
                let muted = cx.theme().muted_foreground;
                let menu = entries.iter().fold(menu, |menu, &e| {
                    let (v, c) = (view.clone(), cwd_new.clone());
                    menu.item(PopupMenuItem::new(e.label()).icon(licon(e.icon()).text_color(e.icon_color(muted))).on_click(move |_, window, cx| {
                        v.update(cx, |this, cx| {
                            this.focus_pane(pane, cx);
                            match e {
                                NewEntry::Agent(id) => {
                                    this.spawn_agent_terminal(&c, id, None, None, true, window, cx);
                                }
                                NewEntry::Shell => {
                                    this.spawn_shell_terminal(&c, &c, window, cx);
                                }
                                NewEntry::Manage => {
                                    super::settings::open_at(super::settings::Section::Agent, cx);
                                }
                            }
                        });
                    }))
                });
                menu.separator().item(PopupMenuItem::new(manage_label).icon(licon("sliders-horizontal")).on_click(|_, _, cx| {
                    super::settings::open_at(super::settings::Section::Agent, cx);
                }))
            });
        let slot = self.new_btn_bounds.clone();
        div()
            .relative()
            .flex_none()
            // 挡住鼠标:别让点「+」冒泡到顶栏(双击放大窗口)
            .occlude()
            .child(btn)
            .when(anchor, |d| d.child(canvas(move |b, _, _| slot.set(Some(b)), |_, _, _, _| {}).absolute().top_0().left_0().size_full()))
            .into_any_element()
    }

    /// 「重启当前」:按这个标签原本的 agent(或 shell)重新打开(旧的结束,记录还在,历史里能接回来)。
    pub(crate) fn restart_term(&mut self, cwd: &Path, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.term_index(cwd, id) else { return };
        let kind = self
            .ai_terminals
            .get(cwd)
            .and_then(|w| w.tabs.get(ix))
            .map(|t| t.agent())
            .unwrap_or("claude");
        if let Some(wt) = self.ai_terminals.get_mut(cwd) {
            wt.active = ix;
        }
        if kind == "shell" {
            let shell = crate::agent_providers::login_shell();
            self.push_terminal(cwd, cwd, shell, vec!["-l".into()], false, "shell", window, cx);
        } else {
            let agent_id = if kind.is_empty() { "claude" } else { kind };
            self.spawn_agent_terminal(cwd, agent_id, None, None, false, window, cx);
        }
    }

    /// 一块里的一个终端:实时的终端本身 + 退出后的「重新打开」。`focus`:这一帧把键盘交给它。
    pub(crate) fn render_term_body(&mut self, cwd: &Path, id: &str, focus: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, bg) = (theme.muted_foreground, theme.background);
        // 被迫停下:终端下方一条提示「额度用完 · 5:00 恢复 —— 恢复后对它说『继续』」(不加按钮;一行、截断)
        let (cwd_h, id_h) = (cwd.to_path_buf(), id.to_string());
        let handed = self.render_handed_bar(cwd, id, cx);
        let hint = if self.handoff_card_on(id, cx) {
            // 「换谁接着做?」:提示条展开成决策卡
            self.render_handoff_card(true, cx)
        } else if handed.is_some() {
            handed
        } else if let Some(back) = self.render_back_bar(cwd, id, cx) {
            Some(back)
        } else if let Some(h) = self.render_restore_hint(cwd, id, cx) {
            // 重启前开着 agent、却拿不到会话 id:「要接回最近的对话吗?」
            Some(h)
        } else if let Some(h) = self.render_resume_offer(cwd, id, cx) {
            // 重启前做到一半(在干活 / 被迫停下):「要接着做吗?」
            Some(h)
        } else {
            self.term_tab_stop(cwd, id, cx).map(|i| {
            let now = super::stopped::now();
            let c = super::stopped::color(&i, now);
            let theme = cx.theme();
            let (muted, border, fg) = (theme.muted_foreground, theme.border, theme.foreground);
            let (cwd_h, id_h) = (cwd_h.clone(), id_h.clone());
            h_flex()
                .flex_none()
                .h(px(STOP_HINT_H))
                .pr_3()
                .gap_2()
                .items_center()
                .border_t_1()
                .border_color(border)
                .text_xs()
                .child(licon(super::stopped::icon(&i)).size_3().flex_none().text_color(c))
                .child(div().flex_none().max_w(px(280.)).truncate().text_color(c).child(super::stopped::subtitle(&i, now)))
                .child(div().flex_1().min_w_0().truncate().text_color(muted).child(super::stopped::advice(&i)))
                // 等不了:换个 agent 接着做(展开成决策卡)
                .child(
                    div()
                        .id(SharedString::from(format!("handoff-open-{id_h}")))
                        .flex_none()
                        .cursor_pointer()
                        .text_color(fg)
                        .hover(|s| s.underline())
                        .child(crate::i18n::t().handoff.open)
                        .on_click(cx.listener(move |v, _, w, cx| v.open_handoff(&cwd_h, &id_h, w, cx))),
                )
                .into_any_element()
        })
        };
        let tab = self.ai_terminals.get(cwd).and_then(|w| w.tabs.iter().find(|t| t.id() == id));
        let phone_bar = tab.and_then(|t| t.outer()).is_some_and(|o| o.remote);
        let (body, exited) = match tab {
            Some(AiTerminal::Running(view, g)) => {
                let (view, gid) = (view.clone(), g.id.clone());
                if focus {
                    window.focus(&view.focus_handle(cx), cx);
                }
                // 你正看着这个 tab:它「答完了,等你回复」的铃铛就算看过了(见 `agent::mark_seen`)。
                // 历史弹窗盖着、gtree 不在前台都不算看着;同一个 tab 每 2 秒最多查一次
                if !self.history_modal && crate::notify::app_is_frontmost() {
                    let now = std::time::Instant::now();
                    let due = self.seen_checked.get(&gid).is_none_or(|t| now.duration_since(*t).as_secs_f32() >= 2.0);
                    if due {
                        self.seen_checked.insert(gid.clone(), now);
                        let wd = cwd.to_path_buf();
                        cx.background_executor().spawn(async move { gtree_core::agent::mark_seen(&wd, &gid) }).detach();
                    }
                }
                // 深浅色切换时跟着换(没变化时 set_theme 什么都不做)
                let term_theme = Self::ai_terminal_theme(cx);
                let terminal = view.read(cx).terminal().clone();
                terminal.update(cx, |t, cx| t.set_theme(term_theme, cx));
                let exited = terminal.read(cx).exited();
                // 缓存视图:终端只在自己有输出 / 被通知时重建(`TerminalView` 订阅了终端),
                // 侧栏转圈之类别处的重画直接复用上一帧(见 views/section.rs)
                (AnyView::from(view).cached(StyleRefinement::default().size_full()).into_any_element(), exited)
            }
            Some(AiTerminal::Failed(_, msg)) => (div().p_4().text_sm().text_color(muted).child(msg.clone()).into_any_element(), Some(None)),
            None => (div().into_any_element(), None),
        };
        let (cwd_reopen, id_reopen) = (cwd.to_path_buf(), id.to_string());
        let find_bar = self.render_term_find(cwd, id, cx);
        div()
            .size_full()
            .bg(bg)
            .relative()
            // 留一点边:字贴着边框不好读
            .pl_3()
            .pt_2()
            .map(|d| match hint {
                // 终端占提示条上面的部分:内容在尺寸确定后再排(relative 占位 + absolute 铺满)
                Some(hint) => d.child(
                    v_flex()
                        .size_full()
                        .child(div().flex_1().min_h_0().relative().child(div().absolute().inset_0().child(body)))
                        .child(hint),
                ),
                None => d.child(body),
            })
            .when(phone_bar, |d| d.child(self.render_phone_bar(cwd, id, cx)))
            .children(find_bar)
            .when_some(exited, |d, code| {
                let what = match code {
                    Some(c) => (crate::i18n::t().ai.exited_code)(c as i32),
                    None => crate::i18n::t().ai.exited.to_string(),
                };
                d.child(
                    h_flex()
                        .absolute()
                        .bottom_4()
                        .left_0()
                        .right_0()
                        .justify_center()
                        .gap_3()
                        .child(div().text_sm().text_color(muted).child(what))
                        .child(primary_btn("ai-term-reopen", crate::i18n::t().ai.reopen, cx).on_click(cx.listener(
                            move |this, _, window, cx| this.restart_term(&cwd_reopen, &id_reopen, window, cx),
                        ))),
                )
            })
            .into_any_element()
    }
}

/// 被迫停下时终端下方那条提示的高度(一行)
pub(super) const STOP_HINT_H: f32 = 26.;

/// 手机占着尺寸时终端顶上那条提示的高度(终端按手机的行列居中画在它下面)。
const PHONE_BAR_H: f32 = 22.;

impl RootView {
    /// 手机占着这个终端的尺寸:顶上一条细提示「手机正在用这个终端 · 点这里收回」。
    /// 灰色、不抢眼(不是要你处理的事);点了换回电脑的尺寸,手机那头改成横向滚动看、输入一下又能接回去。
    fn render_phone_bar(&self, cwd: &Path, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, fg, bg) = (theme.muted_foreground, theme.foreground, theme.muted);
        let view = match self.ai_terminals.get(cwd).and_then(|w| w.tabs.iter().find(|t| t.id() == id)) {
            Some(AiTerminal::Running(v, _)) => v.clone(),
            _ => return div().into_any_element(),
        };
        let tr = crate::i18n::t();
        h_flex()
            .id("phone-bar")
            .absolute()
            .top_2()
            .left_3()
            .right_3()
            .h(px(PHONE_BAR_H))
            .justify_center()
            .gap_1()
            .rounded_md()
            .bg(bg)
            .text_xs()
            .text_color(muted)
            .cursor_pointer()
            // 挡住下面的终端:点提示条只算「收回」,不在终端里开始选区
            .occlude()
            .hover(move |s| s.text_color(fg))
            .child(licon("smartphone").size_3())
            .child(tr.ai.phone_holds_size)
            .child("·")
            .child(tr.ai.phone_take_back)
            .on_click(move |_, window, cx| {
                let terminal = view.read(cx).terminal().clone();
                terminal.update(cx, |t, cx| t.desktop_claim(cx));
                window.focus(&view.focus_handle(cx), cx);
            })
            .into_any_element()
    }
}

/// 主按钮:组件库的主色(按钮底色不用状态色,见 tokens.rs)。
fn primary_btn(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .bg(theme.primary)
        .text_sm()
        .text_color(theme.primary_foreground)
        .cursor_pointer()
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::{claude_phase, combine_phase, hook_phase_of_tab, label_from, merge_phase, pick_tab, tab_of_session, tab_phase};
    use gtree_core::AgentPhase as P;

    #[test]
    fn 标签名按顺序取_话题_提问或会话标题_编号() {
        // ① 标题里的话题最优先
        assert_eq!(label_from(0, "antigravity", "修登录", "别的", true, true), "修登录");
        // ② agy 标题里没话题:用算好的提问 / 会话标题
        assert_eq!(label_from(1, "antigravity", "", "把按钮改圆", true, false), "把按钮改圆");
        assert_eq!(label_from(1, "codex", "", "跑测试", true, false), "跑测试");
        // ③ 都没有:编号
        assert_eq!(label_from(1, "antigravity", "", "", true, false), "antigravity 2");
        // Claude 不变:标题里没话题时照旧编号,不用 hook 的提问
        assert_eq!(label_from(2, "claude", "", "hook 里的提问", true, true), "claude 3");
        assert_eq!(label_from(0, "claude", "话题", "x", true, true), "话题");
    }

    #[test]
    fn 拿不到状态的_agent_标签也算开着_shell_和_claude_不算() {
        // 刚接回、还没发过话的 agy:没有 hook、标题认不出 —— 空闲(侧栏出灰色子行)
        assert_eq!(tab_phase("antigravity", None, None), Some(P::Idle));
        assert_eq!(tab_phase("codex", None, None), Some(P::Idle));
        // hook 来了照常更新
        assert_eq!(tab_phase("antigravity", Some(P::Tool), None), Some(P::Tool));
        assert_eq!(tab_phase("antigravity", Some(P::Waiting), None), Some(P::Waiting));
        // shell 不出子行;Claude 标题认不出 = 已经退回 shell,照旧不出
        assert_eq!(tab_phase("shell", None, None), None);
        assert_eq!(tab_phase("claude", None, None), None);
        assert_eq!(tab_phase("claude", None, Some(P::Idle)), Some(P::Idle));
    }

    fn st(session: &str, tab: &str, phase: P, updated_at: i64) -> gtree_core::AgentState {
        gtree_core::AgentState {
            agent: "claude".into(),
            session: session.into(),
            workdir: "/w".into(),
            phase,
            detail: String::new(),
            prompt: String::new(),
            turns: 0,
            started_at: 0,
            updated_at,
            tab: tab.into(),
            pid: 0,
            host: String::new(),
            transcript: String::new(),
            interruption: None,
        }
    }

    #[test]
    fn 会话_id_对到具体终端标签() {
        let sessions = vec![st("s1", "9-0", P::Idle, 10), st("s2", "9-1", P::Waiting, 20), st("s3", "", P::Working, 30)];
        let tabs = ["9-0", "9-1"];
        assert_eq!(tab_of_session(&sessions, "s2", &tabs), Some(1));
        assert_eq!(tab_of_session(&sessions, "s1", &tabs), Some(0));
        // 开在别的终端里(没有 tab 标记)、不认识的会话、空 id:对不上,由调用方退回「切到这条线」
        assert_eq!(tab_of_session(&sessions, "s3", &tabs), None);
        assert_eq!(tab_of_session(&sessions, "nope", &tabs), None);
        assert_eq!(tab_of_session(&sessions, "", &tabs), None);
        // tab 已经关了
        assert_eq!(tab_of_session(&sessions, "s2", &["9-0"]), None);
    }

    #[test]
    fn 标签上的状态取_hook_报的等你() {
        let now = 100;
        let sessions = vec![st("s1", "9-0", P::Idle, 90), st("s2", "9-1", P::Waiting, 95)];
        assert_eq!(hook_phase_of_tab(&sessions, "9-1", now), Some(P::Waiting));
        assert_eq!(hook_phase_of_tab(&sessions, "9-2", now), None);
        assert_eq!(hook_phase_of_tab(&sessions, "", now), None);
        // 同一个 tab 续接过两个会话:取最近的
        let resumed = vec![st("old", "9-0", P::Waiting, 50), st("new", "9-0", P::Working, 60)];
        assert_eq!(hook_phase_of_tab(&resumed, "9-0", now), Some(P::Working));
        // 标题看得出在干活,但 hook 说在等你:等你优先;hook 空闲时听标题
        assert_eq!(combine_phase(Some(P::Waiting), Some(P::Working)), Some(P::Waiting));
        assert_eq!(combine_phase(Some(P::Idle), Some(P::Working)), Some(P::Working));
        assert_eq!(combine_phase(None, Some(P::Idle)), Some(P::Idle));
        assert_eq!(combine_phase(Some(P::Idle), None), Some(P::Idle));
        assert_eq!(combine_phase(None, None), None);
    }

    #[test]
    fn 挑标签_等你优先_其次干活_再次空闲() {
        assert_eq!(pick_tab(&[Some(P::Idle), Some(P::Working), Some(P::Waiting)]), Some(2));
        assert_eq!(pick_tab(&[Some(P::Idle), Some(P::Tool), None]), Some(1));
        assert_eq!(pick_tab(&[None, Some(P::Idle), Some(P::Idle)]), Some(1));
        assert_eq!(pick_tab(&[Some(P::Working), Some(P::Error)]), Some(1));
        assert_eq!(pick_tab(&[None, None]), None);
        assert_eq!(pick_tab(&[]), None);
    }

    #[test]
    fn 从标题认出_claude_状态() {
        assert_eq!(claude_phase("✳ Claude Code"), Some(P::Idle));
        assert_eq!(claude_phase("✳ 关于树的三行诗"), Some(P::Idle));
        assert_eq!(claude_phase("◐ 关于树的三行诗"), Some(P::Working));
        assert_eq!(claude_phase("◑ Claude Code"), Some(P::Working));
        // shell 自己的标题、空标题都不算
        assert_eq!(claude_phase(""), None);
        assert_eq!(claude_phase("zsh"), None);
        assert_eq!(claude_phase("~/code/gtree"), None);
        assert_eq!(claude_phase("✳"), None);
    }

    #[test]
    fn 多个_tab_合起来报最要紧的状态() {
        assert_eq!(merge_phase(None, Some(P::Idle)), Some(P::Idle));
        assert_eq!(merge_phase(Some(P::Idle), Some(P::Working)), Some(P::Working));
        assert_eq!(merge_phase(Some(P::Working), Some(P::Idle)), Some(P::Working));
        assert_eq!(merge_phase(Some(P::Tool), Some(P::Waiting)), Some(P::Waiting));
        assert_eq!(merge_phase(Some(P::Idle), None), Some(P::Idle));
    }
}


/// 偏好里的键:⌘W 关有 claude 的 tab 前要不要确认。没写过 = 要。
const CONFIRM_CLOSE_KEY: &str = "confirm_close_claude";

pub(crate) fn confirm_close_claude() -> bool {
    crate::prefs::get_i64(CONFIRM_CLOSE_KEY) != Some(0)
}

pub(crate) fn set_confirm_close_claude(on: bool) {
    crate::prefs::set_i64(CONFIRM_CLOSE_KEY, on as i64);
}

// ───────────────────────── ⌘T:开哪个 agent ─────────────────────────

/// ⌘T 选择框 / 「+」菜单里的一项。顺序即 ↑↓ 的顺序:注册表里可见的 Agent、终端、管理 Agent。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NewEntry {
    Agent(&'static str),
    Shell,
    Manage,
}

impl NewEntry {
    pub(crate) fn list(cx: &App) -> Vec<NewEntry> {
        let mut v: Vec<NewEntry> = crate::agent_providers::visible_providers(cx)
            .into_iter()
            .map(|p| NewEntry::Agent(p.id()))
            .collect();
        v.push(NewEntry::Shell);
        v
    }

    pub(crate) fn picker_list(cx: &App) -> Vec<NewEntry> {
        let mut v = Self::list(cx);
        v.push(NewEntry::Manage);
        v
    }

    pub(crate) fn icon(self) -> &'static str {
        match self {
            NewEntry::Agent(id) => crate::agent_providers::init_registry().get(id).map(|p| p.icon()).unwrap_or("bot"),
            NewEntry::Shell => "terminal",
            NewEntry::Manage => "sliders-horizontal",
        }
    }

    pub(crate) fn icon_color(self, fallback: Hsla) -> Hsla {
        match self {
            NewEntry::Agent(id) => super::common::agent_brand_color(Some(id), fallback),
            NewEntry::Shell | NewEntry::Manage => fallback,
        }
    }

    pub(crate) fn label(self) -> String {
        let t = &crate::i18n::t().ai;
        match self {
            NewEntry::Agent(id) => {
                let name = crate::agent_providers::init_registry().get(id).map(|p| p.name()).unwrap_or(id);
                (t.new_with_agent)(name)
            }
            NewEntry::Shell => t.st_open_terminal.to_string(),
            NewEntry::Manage => t.manage_agents.to_string(),
        }
    }
}

impl RootView {
    /// ⌘T:在当前 worktree 新开一个会话。**只在 AI 视图里生效** —— 别的视图里按了不该凭空
    /// 切走、起 agent。弹选择框(↑↓ 选、↩ 开、esc / ⌘W 取消):已检测到的 Agent 们 + 终端;
    /// 默认选中第一项,所以 ⌘T ↩ 仍是直接开 Claude Code。
    pub(crate) fn open_agent_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspaces.is_empty() || self.active_tab != super::root::ActiveTab::Chat || self.agent_picker.is_some() {
            return;
        }
        if self.workspace.read(cx).active_worktree_info().is_none() {
            return;
        }
        self.agent_picker = Some(0);
        window.focus(&self.agent_picker_focus, cx);
        cx.notify();
    }

    pub(crate) fn close_agent_picker(&mut self, cx: &mut Context<Self>) {
        if self.agent_picker.take().is_some() {
            // 焦点还给终端
            self.ai_focus_pending = true;
            cx.notify();
        }
    }

    fn agent_picker_confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_picker = None;
        let entries = NewEntry::picker_list(cx);
        let picked = entries.get(ix).copied().unwrap_or(NewEntry::Agent("claude"));
        if picked == NewEntry::Manage {
            super::settings::open_at(super::settings::Section::Agent, cx);
            cx.notify();
            return;
        }
        let Some(cwd) = self.workspace.read(cx).active_worktree_info().map(|w| w.path.clone()) else {
            return;
        };
        match picked {
            NewEntry::Agent(id) => {
                self.spawn_agent_terminal(&cwd, id, None, None, true, window, cx);
            }
            NewEntry::Shell => {
                self.spawn_shell_terminal(&cwd, &cwd, window, cx);
            }
            NewEntry::Manage => {}
        }
        self.ai_focus_pending = true;
        cx.notify();
    }

    pub(crate) fn render_agent_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, bg, accent) =
            (theme.foreground, theme.muted_foreground, theme.border, theme.popover, theme.accent);
        let sel = self.agent_picker.unwrap_or(0);
        let t = &crate::i18n::t().ai;
        let entries = NewEntry::picker_list(cx);
        let n = entries.len();
        let items: Vec<(NewEntry, &'static str, String)> = entries.iter().map(|&e| (e, e.icon(), e.label())).collect();
        let panel = v_flex()
                        .occlude()
                        .w(px(300.))
                        .p_1()
                        .gap_0p5()
                        .rounded_lg()
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .shadow_lg()
                        .children(items.into_iter().enumerate().map(|(i, (entry, icon, label))| {
                            let row = h_flex()
                                .id(("agent-picker-item", i))
                                .flex_none()
                                .h(px(32.))
                                .px_2()
                                .gap_2()
                                .items_center()
                                .rounded_md()
                                .cursor_pointer()
                                .text_sm()
                                .text_color(fg)
                                .when(i == sel, |d| d.bg(accent))
                                .child(licon(icon).size_4().flex_none().text_color(entry.icon_color(muted)))
                                .child(label)
                                // 鼠标真的移动了才改选中(停着的鼠标不抢键盘选中,见 `common::when_pointer_moved`)
                                .on_mouse_move(super::common::when_pointer_moved(cx.listener(move |this, _, _w, cx| {
                                    if this.agent_picker.is_some_and(|s| s != i) {
                                        this.agent_picker = Some(i);
                                        cx.notify();
                                    }
                                })))
                                .on_click(cx.listener(move |this, _, window, cx| this.agent_picker_confirm(i, window, cx)));
                            if entry == NewEntry::Manage {
                                v_flex()
                                    .flex_none()
                                    .pt_0p5()
                                    .mt_0p5()
                                    .border_t_1()
                                    .border_color(border)
                                    .child(row)
                                    .into_any_element()
                            } else {
                                row.into_any_element()
                            }
                        }))
                        .child(
                            div()
                                .flex_none()
                                .px_2()
                                .pt_1()
                                .pb_0p5()
                                .border_t_1()
                                .border_color(border)
                                .text_xs()
                                .text_color(muted)
                                .child(t.picker_hint),
                        );
        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .track_focus(&self.agent_picker_focus)
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    let Some(cur) = this.agent_picker else { return };
                    match ev.keystroke.key.as_str() {
                        "up" => this.agent_picker = Some((cur + n - 1) % n),
                        "down" | "tab" => this.agent_picker = Some((cur + 1) % n),
                        "enter" => this.agent_picker_confirm(cur, window, cx),
                        "escape" => this.close_agent_picker(cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
                // 点空白处取消
                .child(
                    div()
                        .id("agent-picker-scrim")
                        .absolute()
                        .size_full()
                        .on_click(cx.listener(|this, _, _w, cx| this.close_agent_picker(cx))),
                )
                // 贴着「+」的下沿弹出(和点「+」出来的菜单一个位置),靠窗口边时自动收回窗口里;
                // 还没画过「+」的(理论上不会)退回窗口上方居中
                .child(match self.new_btn_bounds.get() {
                    Some(b) => anchored()
                        .position(point(b.left(), b.bottom() + px(4.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(panel)
                        .into_any_element(),
                    None => div().absolute().top(px(80.)).left_1_2().ml(px(-150.)).child(panel).into_any_element(),
                }),
        )
        .with_priority(1)
    }
}
