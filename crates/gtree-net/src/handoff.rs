//! 交接(handoff.md):任务不绑在某一个 agent 上 —— 会话挂任务、拼交接包、「换谁接着做」的编排。
//!
//! 三个入口最后都走这里:MCP 工具 `handoff`、命令 `gtree handoff <agent>`、界面的决策卡。
//! 这里只做**不需要界面**的部分:认出任务、看原 agent 还在不在干活、拼交接包、批准后记账本;
//! 开标签(界面)或就地 exec(命令行)由调用方做。
//!
//! 性能:hook 那一次进程里([`on_hook`])只有一次按会话查索引 + 一两条小写入,高频的 PreToolUse 什么都不做;
//! 交接包现拼现用(读会话记录末尾 ≤512KB + 一次 `git diff --stat`),不常驻、不轮询。

use crate::ledger::Ledger;
use gtree_core::agent::{AgentState, HookEvent};
use gtree_core::task::{self, BriefInput, Reason, Task, TaskStatus};
use gtree_core::{InterruptKind, Interruption};
use std::path::{Path, PathBuf};

/// 显示名(gtree-net 不认识界面里的 AgentProvider,这几个够用)。
pub fn agent_name(id: &str) -> String {
    match id {
        "" | "claude" => "Claude Code".into(),
        "codex" => "Codex".into(),
        "antigravity" => "Antigravity".into(),
        other => other.to_string(),
    }
}

/// 会话启动时环境里带的任务:交接开出来的(接手方)、委派开出来的(帮手,`GTREE_TASK_ROLE=assist`)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvTask {
    pub id: i64,
    /// 帮手:挂到任务上,但不成为「现在谁在做」
    pub assist: bool,
}

impl EnvTask {
    /// 接手方(交接开出来的)
    pub fn owner(id: i64) -> Self {
        Self { id, assist: false }
    }
    /// 帮手(委派开出来的)
    pub fn helper(id: i64) -> Self {
        Self { id, assist: true }
    }
}

/// 读 `GTREE_TASK` / `GTREE_TASK_ROLE`(交接、委派开出来的会话带着它)。
pub fn env_task() -> Option<EnvTask> {
    let id = std::env::var(task::TASK_ENV).ok().and_then(|v| v.trim().parse().ok()).filter(|v: &i64| *v > 0)?;
    let assist = std::env::var(task::TASK_ROLE_ENV).is_ok_and(|v| v.trim() == task::ROLE_ASSIST);
    Some(EnvTask { id, assist })
}

/// 像真人提问的才拿来当目标:空的、斜杠命令(`/compact`)、gtree 自己代发的「[自动]」通知不算。
fn is_human_prompt(p: &str) -> bool {
    let p = p.trim();
    !p.is_empty()
        && !p.starts_with('/')
        && !p.starts_with(crate::guard::AUTO_PREFIX)
        && !p.starts_with(crate::guard::AUTO_PREFIX_EN)
        && !p.starts_with("<command-")
}

/// hook 那一次 `gtree agent-event` 里调:把会话挂到任务上、记中断 / 接着做。尽力而为,出错只记日志。
///
/// - 带 `GTREE_TASK` 起的会话(`env_task`):第一次见到就挂到那个任务上(SessionStart 最先到;没有 SessionStart 的 agent 下一个事件补上);
///   委派的帮手(`GTREE_TASK_ROLE=assist`)记成 assist:它的每一轮进时间线,但说话 / 被迫停下都不改任务的「现在谁在做」和状态;
/// - 还不属于任何任务的会话:第一句真人提问时新建任务(目标 = 这句话);
/// - `--resume` 接回:会话 id 不变,时间线上本来就有它,沿用;
/// - 已属于某任务的会话又说话了:它成为现在做这件事的人;停着的任务记一条 resume;
/// - `StopFailure` 认出的中断(`state.interruption`,P1)记成 interrupt。
pub fn on_hook(ledger: &Ledger, ev: &HookEvent, workdir: &Path, state: Option<&AgentState>, env_task: Option<EnvTask>, now: i64) {
    if let Err(e) = on_hook_inner(ledger, ev, workdir, state, env_task, now) {
        tracing::debug!("task hook: {e:#}");
    }
}

fn on_hook_inner(ledger: &Ledger, ev: &HookEvent, workdir: &Path, state: Option<&AgentState>, env_task: Option<EnvTask>, now: i64) -> anyhow::Result<()> {
    if ev.session_id.is_empty() || !matches!(ev.event.as_str(), "SessionStart" | "UserPromptSubmit" | "StopFailure" | "Stop") {
        return Ok(());
    }
    let agent = if ev.agent.is_empty() { "claude" } else { ev.agent.as_str() };
    let mut current = ledger.task_of_session(&ev.session_id)?;
    if current.is_none() {
        if let Some(e) = env_task.filter(|e| ledger.task(e.id).ok().flatten().is_some()) {
            if e.assist {
                ledger.attach_helper(e.id, agent, &ev.session_id, workdir, now)?;
            } else {
                ledger.attach_session(e.id, agent, &ev.session_id, &ev.transcript, now)?;
            }
            current = Some(e.id);
        }
    }
    // 帮手:每一轮照常由 record_turn 挂到任务上(按会话认),这里什么都不改
    // (只在用得到的两种事件上查一次,走索引)
    if let Some(t) = current.filter(|_| matches!(ev.event.as_str(), "UserPromptSubmit" | "StopFailure")) {
        if ledger.is_helper(t, &ev.session_id)? {
            return Ok(());
        }
    }
    match ev.event.as_str() {
        "UserPromptSubmit" => match current {
            Some(t) => {
                ledger.task_resumed(t, agent, &ev.session_id, now)?;
                ledger.set_task_owner(t, agent, &ev.session_id, &ev.transcript)?;
            }
            None if is_human_prompt(&ev.prompt) => {
                ledger.create_task(workdir, ev.prompt.trim(), agent, &ev.session_id, &ev.transcript, now)?;
            }
            None => {}
        },
        "StopFailure" => {
            if let (Some(t), Some(i)) = (current, state.and_then(|s| s.interruption.as_ref())) {
                ledger.task_interrupted(t, agent, &ev.session_id, i)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// 决策卡上「手上的事」那两行要的数据(和交接包同一次收集)。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub goal: String,
    /// TODO 还剩几步(读不到 TODO 为 None)
    pub todo_left: Option<usize>,
    /// 没提交的文件数
    pub dirty: usize,
    /// 停在哪(进行中的那步 TODO;没有就是最后一句提问)
    pub stopped_at: String,
}

/// 收集好的交接数据。
#[derive(Debug, Clone)]
pub struct Gathered {
    pub input: BriefInput,
    pub facts: Facts,
}

/// 最近几轮的结论放进交接包;更早的只写条数。
const RECENT_TURNS: usize = 4;
/// 后来的提问最多取多少条。
const PROMPTS: usize = 30;

/// 从账本 / 会话记录末尾 / git 收集交接包要的东西(不含原因、附言、语言,见 [`brief_for`])。
pub fn gather(ledger: &Ledger, t: &Task, with_git: bool) -> Gathered {
    let (turns, total) = ledger.task_turns(t.id, RECENT_TURNS).unwrap_or_default();
    // 委派的帮手做的那几轮也在里面(按会话挂到任务上):提问前标明是哪个 agent、在哪个 worktree
    let helpers = ledger.task_helpers(t.id).unwrap_or_default();
    let mut recent: Vec<(String, String)> = turns
        .iter()
        .map(|x| {
            let prompt = match helpers.iter().find(|(_, s, _)| *s == x.session) {
                Some((agent, _, wd)) => format!("{} {}", helper_tag(agent, if x.workdir.as_os_str().is_empty() { wd } else { &x.workdir }, true), x.prompt),
                None => x.prompt.clone(),
            };
            (prompt, x.summary.clone())
        })
        .collect();
    recent.reverse();
    let sessions: Vec<String> = ledger.task_sessions(t.id).unwrap_or_default().into_iter().map(|(_, s)| s).collect();
    let mut prompts = ledger.prompts_of_sessions(&sessions, PROMPTS).unwrap_or_default();
    // 目标那句不重复
    let goal = t.goal.trim().to_string();
    if let Some(ix) = prompts.iter().position(|p| p.trim() == goal) {
        prompts.drain(..=ix);
    }
    prompts.dedup();
    let tail = task::scan_transcript(Path::new(&t.transcript));
    // 最后在做:中断那一轮没有 Stop、turns 里缺它 —— 会话记录末尾最后一段正常回复最准;读不到用最后一轮的结论
    let last_doing = tail.last_reply.clone().or_else(|| turns.first().map(|x| x.summary.clone())).unwrap_or_default();
    let (diff_stat, dirty) = if with_git { git_scene(&t.workdir) } else { (String::new(), 0) };
    let checkpoint = ledger.task_checkpoint(t.id).ok().flatten().unwrap_or_default();
    let todo_left = tail.todos.as_ref().map(|v| v.iter().filter(|i| !i.done).count());
    let stopped_at = tail
        .todos
        .as_ref()
        .and_then(|v| v.iter().find(|i| i.in_progress).map(|i| i.text.clone()))
        .or_else(|| prompts.last().cloned())
        .unwrap_or_default();
    let facts = Facts { goal: goal.clone(), todo_left, dirty, stopped_at: one_line(&stopped_at, 80) };
    let input = BriefInput {
        task_id: t.id,
        from_agent: agent_name(&t.owner_agent),
        reason: None,
        goal,
        later_prompts: prompts,
        earlier_turns: (total as usize).saturating_sub(recent.len()),
        recent_turns: recent,
        todos: tail.todos,
        diff_stat,
        dirty_files: dirty,
        checkpoint,
        last_doing: task::clip_bytes(last_doing.trim(), 2000),
        note: String::new(),
        en: crate::en(),
    };
    Gathered { input, facts }
}

/// 帮手那一轮的标记:「[帮手 Codex @ feat-x]」。`short` = 只写 worktree 的目录名(交接包里省地方),否则写全路径。
pub fn helper_tag(agent: &str, workdir: &Path, short: bool) -> String {
    let wd = if short {
        workdir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| workdir.display().to_string())
    } else {
        workdir.display().to_string()
    };
    if crate::en() {
        format!("[helper {} @ {wd}]", agent_name(agent))
    } else {
        format!("[帮手 {} @ {wd}]", agent_name(agent))
    }
}

fn one_line(s: &str, n: usize) -> String {
    let f = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if f.chars().count() <= n { f } else { format!("{}…", f.chars().take(n).collect::<String>()) }
}

/// `git diff --stat HEAD`(截到 25 行)和没提交的文件数(`git status --porcelain`)。
pub fn git_scene(workdir: &Path) -> (String, usize) {
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(workdir)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    };
    let dirty = run(&["status", "--porcelain"]).lines().filter(|l| !l.trim().is_empty()).count();
    let stat = run(&["diff", "--stat=100", "HEAD"]);
    let lines: Vec<&str> = stat.lines().collect();
    let stat = if lines.len() > 25 {
        let mut v: Vec<&str> = lines[..23].to_vec();
        v.push(" …");
        v.push(lines[lines.len() - 1]);
        v.join("\n")
    } else {
        lines.join("\n")
    };
    (stat, dirty)
}

/// 任务停下的原因(时间线最后一条 interrupt 的原文 + 任务上的种类 / 恢复时间)。没停着为 None。
pub fn interruption_of(ledger: &Ledger, t: &Task) -> Option<Interruption> {
    if t.status != TaskStatus::Interrupted {
        return None;
    }
    let kind = t.interrupt_kind.unwrap_or(InterruptKind::Other);
    let ev = ledger
        .task_events(t.id, 0, 20)
        .ok()?
        .into_iter()
        .find(|e| e.kind == task::EventKind::Interrupt);
    Some(Interruption {
        kind,
        message: ev.as_ref().map(|e| e.detail.clone()).unwrap_or_default(),
        resets_at: (t.resume_at > 0).then_some(t.resume_at),
        at: ev.map(|e| e.ts).unwrap_or(t.updated),
    })
}

/// 拼交接包:收集 + 原因 + 附言。`requested` = 上一位自己要交出去(MCP 从它那里调的)。
pub fn brief_for(ledger: &Ledger, t: &Task, note: &str, requested: bool, now: i64) -> (String, Facts) {
    let mut g = gather(ledger, t, true);
    g.input.reason = Some(match interruption_of(ledger, t) {
        Some(i) => Reason::Interrupted(i),
        None if requested => Reason::Requested,
        None => Reason::User,
    });
    g.input.note = note.trim().to_string();
    (task::brief(&g.input, now), g.facts)
}

/// 现在做这件事的那个会话还在干活吗:状态文件说在忙、没失联、进程还在。返回它的状态(带标签)。
pub fn owner_busy(t: &Task, now: i64) -> Option<AgentState> {
    if t.owner_session.is_empty() {
        return None;
    }
    gtree_core::agent::sessions_for(&t.workdir).into_iter().find(|s| {
        s.session == t.owner_session
            && s.phase.is_busy()
            && !s.is_stale(now)
            && (s.pid == 0 || gtree_core::agent::pid_alive(s.pid as i32))
    })
}

/// 找要交接的任务:显式给的 id > 调用方会话所在的任务 > 这条线上最近动过的任务。
pub fn resolve_task(ledger: &Ledger, explicit: Option<i64>, session: &str, workdir: Option<&Path>) -> anyhow::Result<Option<Task>> {
    if let Some(id) = explicit {
        return match ledger.task(id)? {
            Some(t) => Ok(Some(t)),
            None => anyhow::bail!("{}", if crate::en() { format!("No task #{id}.") } else { format!("没有任务 #{id}。") }),
        };
    }
    if let Some(id) = ledger.task_of_session(session)? {
        if let Some(t) = ledger.task(id)? {
            return Ok(Some(t));
        }
    }
    match workdir {
        Some(w) => Ok(ledger.latest_task_for_workdir(w)?),
        None => Ok(None),
    }
}

/// [`prepare`] 的结果。
#[derive(Debug, Clone)]
pub enum Prep {
    /// 原 agent 还在干活:先停下它(界面问用户;MCP 调用方收到说明)
    NeedsStop { owner: AgentState, task: Task },
    Ready(Ready),
}

#[derive(Debug, Clone)]
pub struct Ready {
    pub task: Task,
    pub to_agent: String,
    pub brief: String,
    pub facts: Facts,
    /// 上一位(显示名)
    pub from_agent: String,
    /// 上一位停下的原因(有的话)
    pub interruption: Option<Interruption>,
    /// 上一位自己要交出去
    pub requested: bool,
    /// 上一位还在干活(`force` 时才会走到 Ready);界面主按钮写「停下 X,交给 Y」
    pub owner_busy: Option<AgentState>,
}

/// 准备一次接手(takeover):`caller_session` 是发起方会话(MCP 里是调用的 agent;命令行可能为空)。
/// 发起方就是现在做这件事的那个会话 = 它自己要交出去,不算「还在干活」。`force` = 原 agent 在干活也照样准备(界面会在主按钮上写清楚)。
pub fn prepare(ledger: &Ledger, t: &Task, to_agent: &str, note: &str, caller_session: &str, force: bool, now: i64) -> Prep {
    let requested = !caller_session.is_empty() && caller_session == t.owner_session;
    let busy = if requested { None } else { owner_busy(t, now) };
    if let (Some(owner), false) = (&busy, force) {
        return Prep::NeedsStop { owner: owner.clone(), task: t.clone() };
    }
    let (brief, facts) = brief_for(ledger, t, note, requested, now);
    Prep::Ready(Ready {
        task: t.clone(),
        to_agent: to_agent.to_string(),
        brief,
        facts,
        from_agent: agent_name(&t.owner_agent),
        interruption: interruption_of(ledger, t),
        requested,
        owner_busy: busy,
    })
}

/// 批准了、新的 agent 已经起来(或马上 exec):记 handoff,任务的人换成接手方。
pub fn commit(ledger: &Ledger, t: &Task, to_agent: &str, note: &str, now: i64) -> anyhow::Result<()> {
    ledger.task_handed_off(t.id, to_agent, &t.owner_session, note, now)
}

/// 决策卡要的东西(从 [`Ready`] 里拿)。
pub fn card(r: &Ready) -> crate::gui_rpc::HandoffCard {
    crate::gui_rpc::HandoffCard {
        goal: r.facts.goal.clone(),
        todo_left: r.facts.todo_left,
        dirty: r.facts.dirty,
        stopped_at: r.facts.stopped_at.clone(),
        from_agent: r.task.owner_agent.clone(),
        from_session: r.task.owner_session.clone(),
        reason: if r.interruption.is_some() {
            "interrupted"
        } else if r.requested {
            "requested"
        } else {
            "user"
        }
        .into(),
        interruption: r.interruption.clone(),
        owner_busy: r.owner_busy.is_some(),
    }
}

/// 用户点批准最多等多久(同委派)。
pub const APPROVAL_WAIT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// 交给界面:弹决策卡,用户点了就在同一个 worktree 开标签。返回 (标签, 实际接手的 agent);拒绝 / 超时 / 界面没开返回 Err。
/// 成功后记账本([`commit`])。
pub fn run_via_gui(r: &Ready, note: &str, from: crate::gui_rpc::Origin, cancel: &std::sync::atomic::AtomicBool) -> anyhow::Result<(String, String)> {
    let cmd = crate::gui_rpc::Cmd::Handoff {
        worktree: r.task.workdir.clone(),
        agent: r.to_agent.clone(),
        task: r.task.id,
        prompt: r.brief.clone(),
        card: card(r),
        from,
    };
    let data = crate::gui_rpc::call_and_wait(&cmd, APPROVAL_WAIT, cancel)?;
    let tab = data.get("tab").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let agent = data.get("agent").and_then(|v| v.as_str()).filter(|a| !a.is_empty()).unwrap_or(&r.to_agent).to_string();
    if let Ok(l) = Ledger::open_default() {
        let _ = commit(&l, &r.task, &agent, note, crate::ledger::now_secs());
    }
    Ok((tab, agent))
}

/// 给人看的一行原因:「额度用完 · 17:00 恢复」(命令行第一行用;界面用 P1 自己的文案)。
pub fn reason_short(i: &Interruption, now: i64) -> String {
    let at = i.resets_at.map(|t| task::clock(t, now)).filter(|s| !s.is_empty());
    let en = crate::en();
    let base = match (i.kind, en) {
        (InterruptKind::UsageLimit, false) => "额度用完",
        (InterruptKind::UsageLimit, true) => "out of usage",
        (InterruptKind::Network, false) => "断网",
        (InterruptKind::Network, true) => "offline",
        (InterruptKind::AuthExpired, false) => "要重新登录",
        (InterruptKind::AuthExpired, true) => "sign-in expired",
        (InterruptKind::AccountUnavailable, false) => "账号用不了",
        (InterruptKind::AccountUnavailable, true) => "account unavailable",
        (InterruptKind::ContextTooLong, false) => "对话太长",
        (InterruptKind::ContextTooLong, true) => "conversation too long",
        (_, false) => "中途停了",
        (_, true) => "stopped",
    };
    match (at, en) {
        (Some(t), false) => format!("{base} · {t} 恢复"),
        (Some(t), true) => format!("{base} · resets {t}"),
        (None, _) => base.to_string(),
    }
}

/// MCP `task` 工具:任务的时间线一页(新的在前)。`before` 翻页,`limit` 最多 100。
pub fn timeline_text(ledger: &Ledger, t: &Task, before: i64, limit: usize, now: i64) -> String {
    let en = crate::en();
    let limit = limit.clamp(1, 100);
    let events = ledger.task_events(t.id, before, limit).unwrap_or_default();
    let total = ledger.task_event_count(t.id).unwrap_or(0);
    let helpers = ledger.task_helpers(t.id).unwrap_or_default();
    let status = match (t.status, en) {
        (TaskStatus::Active, false) => "进行中",
        (TaskStatus::Active, true) => "active",
        (TaskStatus::Interrupted, false) => "停下了",
        (TaskStatus::Interrupted, true) => "interrupted",
        (TaskStatus::Done, false) => "做完了",
        (TaskStatus::Done, true) => "done",
    };
    let mut s = if en {
        format!(
            "gtree task #{} · {status} · now with {} · on {}\nGoal: {}\nTimeline ({total} events, newest first):\n",
            t.id,
            agent_name(&t.owner_agent),
            t.workdir.display(),
            one_line(&t.goal, 300)
        )
    } else {
        format!(
            "gtree 任务 #{} · {status} · 现在由 {} 在做 · 在 {}\n目标:{}\n时间线(共 {total} 条,新的在前):\n",
            t.id,
            agent_name(&t.owner_agent),
            t.workdir.display(),
            one_line(&t.goal, 300)
        )
    };
    for e in &events {
        let kind = match (e.kind, en) {
            (task::EventKind::Start, false) => "开始",
            (task::EventKind::Start, true) => "start",
            (task::EventKind::Turn, false) => "一轮",
            (task::EventKind::Turn, true) => "turn",
            (task::EventKind::Handoff, false) => "交给",
            (task::EventKind::Handoff, true) => "handed to",
            (task::EventKind::Interrupt, false) => "停下",
            (task::EventKind::Interrupt, true) => "interrupted",
            (task::EventKind::Resume, false) => "接着做",
            (task::EventKind::Resume, true) => "resumed",
            (task::EventKind::Done, false) => "做完",
            (task::EventKind::Done, true) => "done",
            (task::EventKind::Delegate, false) => "委派给",
            (task::EventKind::Delegate, true) => "delegated to",
            (task::EventKind::Assist, false) => "帮手加入",
            (task::EventKind::Assist, true) => "helper joined",
        };
        // 帮手做的那一轮标明是帮手、在哪个 worktree(agent 名字已经在 who 里)
        let helper = match e.kind {
            task::EventKind::Turn => helpers.iter().find(|(_, s, _)| *s == e.session).map(|(_, _, wd)| {
                if en { format!(" (helper @ {})", wd.display()) } else { format!("(帮手 @ {})", wd.display()) }
            }),
            _ => None,
        }
        .unwrap_or_default();
        let who = if e.agent.is_empty() { String::new() } else { format!(" {}", agent_name(&e.agent)) };
        let sess = if e.session.is_empty() { String::new() } else { format!(" [{}]", crate::guard::short(&e.session)) };
        let ck = if e.checkpoint.is_empty() { String::new() } else { format!(" ({} {})", crate::tr("检查点", "checkpoint"), &e.checkpoint[..e.checkpoint.len().min(8)]) };
        let detail = if e.detail.is_empty() { String::new() } else { format!(": {}", one_line(&e.detail, 300)) };
        s.push_str(&format!("- #{} {} · {kind}{who}{helper}{sess}{ck}{detail}\n", e.id, crate::look::ago(now, e.ts)));
    }
    if let Some(last) = events.last().filter(|_| events.len() == limit) {
        s.push_str(&if en {
            format!("Older: task(id={}, before={})\n", t.id, last.id)
        } else {
            format!("更早的:task(id={}, before={})\n", t.id, last.id)
        });
    }
    s.push_str(crate::tr(
        "每一轮的完整提问和结论用 history 看;检查点可以 git diff。",
        "Use history for each turn's full prompt and conclusion; checkpoints can be git diffed.",
    ));
    s
}

/// 把会话记录路径存进任务时用的:hook 给的可能是相对路径(不会),统一成 PathBuf。
pub fn transcript_path(t: &Task) -> PathBuf {
    PathBuf::from(&t.transcript)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtree_core::task::EventKind;

    fn temp(tag: &str) -> (Ledger, PathBuf) {
        let dir = std::env::temp_dir().join(format!("gtree-handoff-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (Ledger::open(&dir.join("gtree.db")).unwrap(), dir)
    }

    fn ev(event: &str, session: &str, prompt: &str) -> HookEvent {
        HookEvent { event: event.into(), session_id: session.into(), prompt: prompt.into(), agent: "claude".into(), ..Default::default() }
    }

    #[test]
    fn 会话挂任务_新建_环境变量_resume() {
        let (l, dir) = temp("attach");
        let wd = Path::new("/w/app");
        // 第一句真人提问 → 新建任务;斜杠命令不算
        on_hook(&l, &ev("UserPromptSubmit", "s1", "/compact"), wd, None, None, 100);
        assert!(l.task_of_session("s1").unwrap().is_none());
        on_hook(&l, &ev("UserPromptSubmit", "s1", "把登录改成 OAuth"), wd, None, None, 101);
        let t = l.task_of_session("s1").unwrap().unwrap();
        let task = l.task(t).unwrap().unwrap();
        assert_eq!((task.goal.as_str(), task.owner_session.as_str(), task.owner_agent.as_str()), ("把登录改成 OAuth", "s1", "claude"));
        // 同一会话再说话:不新建
        on_hook(&l, &ev("UserPromptSubmit", "s1", "顺便补测试"), wd, None, None, 102);
        assert_eq!(l.recent_tasks(10).unwrap().len(), 1);
        // --resume:同一会话 id 的 SessionStart,沿用
        on_hook(&l, &ev("SessionStart", "s1", ""), wd, None, None, 103);
        assert_eq!(l.task_of_session("s1").unwrap(), Some(t));
        // 交接开出来的会话带 GTREE_TASK:SessionStart 就挂上,成为现在的人
        let mut e = ev("SessionStart", "c1", "");
        e.agent = "codex".into();
        e.transcript = "/x/rollout.jsonl".into();
        on_hook(&l, &e, wd, None, Some(EnvTask::owner(t)), 104);
        assert_eq!(l.task_of_session("c1").unwrap(), Some(t));
        let task = l.task(t).unwrap().unwrap();
        assert_eq!((task.owner_agent.as_str(), task.owner_session.as_str(), task.transcript.as_str()), ("codex", "c1", "/x/rollout.jsonl"));
        // 不存在的任务 id:当没给,第一句提问照常新建
        on_hook(&l, &ev("UserPromptSubmit", "s9", "别的事"), wd, None, Some(EnvTask::owner(9999)), 105);
        assert_ne!(l.task_of_session("s9").unwrap(), Some(9999));
        // 高频事件什么都不做
        on_hook(&l, &ev("PreToolUse", "zz", ""), wd, None, Some(EnvTask::owner(t)), 106);
        assert!(l.task_of_session("zz").unwrap().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 交接 P3:Claude 委派 Codex 帮忙写测试。帮手带 GTREE_TASK + assist 起来,它的每一轮挂到同一任务下;
    /// 它说话 / 被迫停下都不改「现在谁在做」;task 工具和交接包里看得到它那几轮(标明 agent 和 worktree)。
    #[test]
    fn 委派的帮手挂到发起方的任务上() {
        let (l, dir) = temp("assist");
        crate::set_english(false);
        let wd = Path::new("/w/app");
        let helper_wd = Path::new("/w/app-tests");
        on_hook(&l, &ev("UserPromptSubmit", "s1", "把登录改成 OAuth"), wd, None, None, 100);
        let t = l.task_of_session("s1").unwrap().unwrap();
        // 发起方(MCP open_agent_tab 批准后)记 delegate
        l.task_delegated(t, "s1", "codex", helper_wd, "给 auth 写测试\n要覆盖刷新 token", 110).unwrap();
        // 帮手起来:SessionStart 带着 GTREE_TASK + assist
        let mut e = ev("SessionStart", "c1", "");
        e.agent = "codex".into();
        on_hook(&l, &e, helper_wd, None, Some(EnvTask::helper(t)), 111);
        assert_eq!(l.task_of_session("c1").unwrap(), Some(t));
        assert!(l.is_helper(t, "c1").unwrap() && !l.is_helper(t, "s1").unwrap());
        // 帮手的第一句(委派的任务原文):不成为「现在谁在做」、不新建任务
        let mut p = ev("UserPromptSubmit", "c1", "给 auth 写测试");
        p.agent = "codex".into();
        on_hook(&l, &p, helper_wd, None, Some(EnvTask::helper(t)), 112);
        let task = l.task(t).unwrap().unwrap();
        assert_eq!((task.owner_agent.as_str(), task.owner_session.as_str()), ("claude", "s1"));
        assert_eq!(l.recent_tasks(10).unwrap().len(), 1);
        // 帮手被迫停下:任务的状态不跟着变(停的是帮手,原 agent 还在做)
        let st = AgentState {
            agent: "codex".into(),
            session: "c1".into(),
            workdir: helper_wd.into(),
            phase: gtree_core::AgentPhase::Error,
            detail: String::new(),
            prompt: String::new(),
            turns: 1,
            started_at: 0,
            updated_at: 0,
            tab: String::new(),
            pid: 0,
            host: String::new(),
            transcript: String::new(),
            interruption: Some(Interruption { kind: InterruptKind::Network, message: "offline".into(), resets_at: None, at: 113 }),
        };
        let mut sf = ev("StopFailure", "c1", "");
        sf.agent = "codex".into();
        on_hook(&l, &sf, helper_wd, Some(&st), None, 113);
        assert_eq!(l.task(t).unwrap().unwrap().status, TaskStatus::Active);
        // 帮手做完一轮(Stop 时 record_turn):按会话挂到任务上,agent 记成 codex
        let turn = |session: &str, ts: i64, wd: &Path, prompt: &str, summary: &str| crate::memory::Turn {
            id: 0,
            ts,
            session: session.into(),
            workdir: wd.into(),
            branch: "b".into(),
            head: "h".into(),
            prompt: prompt.into(),
            summary: summary.into(),
            checkpoint: String::new(),
            files: vec![],
        };
        l.record_turn(&turn("c1", 120, helper_wd, "给 auth 写测试", "加了 12 条测试,刷新 token 那条过了")).unwrap();
        l.record_turn(&turn("s1", 130, wd, "把登录改成 OAuth", "auth.rs 改好了")).unwrap();
        assert_eq!(l.task_turns(t, 10).unwrap().1, 2);
        let ev_turn = l.task_events(t, 0, 10).unwrap().into_iter().find(|e| e.kind == EventKind::Turn && e.session == "c1").unwrap();
        assert_eq!(ev_turn.agent, "codex");
        // task 工具:委派、帮手加入、帮手那一轮(标明帮手 + worktree)
        let text = timeline_text(&l, &l.task(t).unwrap().unwrap(), 0, 50, 200);
        for s in ["委派给 Codex", "/w/app-tests: 给 auth 写测试 要覆盖刷新 token", "帮手加入 Codex", "一轮 Codex(帮手 @ /w/app-tests)", "加了 12 条测试"] {
            assert!(text.contains(s), "缺 {s}:\n{text}");
        }
        // 交接包:帮手那一轮的提问前标明 agent 和 worktree;帮手的提问不算「后来的要求」
        let g = gather(&l, &l.task(t).unwrap().unwrap(), false);
        assert!(g.input.recent_turns.iter().any(|(p, s)| p == "[帮手 Codex @ app-tests] 给 auth 写测试" && s.contains("12 条测试")), "{:?}", g.input.recent_turns);
        assert!(g.input.recent_turns.iter().any(|(p, _)| p == "把登录改成 OAuth"));
        let b = task::brief(&g.input, 200);
        assert!(b.contains("[帮手 Codex @ app-tests]"), "{b}");
        // 发起方不属于任何任务:task_of_session 为空 → open_agent_tab 不带任务(行为不变)
        assert!(l.task_of_session("没有任务的会话").unwrap().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn 中断记成_interrupt_再说话记_resume() {
        let (l, dir) = temp("interrupt");
        let wd = Path::new("/w/app");
        on_hook(&l, &ev("UserPromptSubmit", "s1", "做一件事"), wd, None, None, 100);
        let t = l.task_of_session("s1").unwrap().unwrap();
        let i = Interruption { kind: InterruptKind::UsageLimit, message: "You've hit your limit · resets 5am".into(), resets_at: Some(5000), at: 200 };
        let st = AgentState {
            agent: "claude".into(),
            session: "s1".into(),
            workdir: wd.into(),
            phase: gtree_core::AgentPhase::Error,
            detail: String::new(),
            prompt: String::new(),
            turns: 1,
            started_at: 0,
            updated_at: 0,
            tab: String::new(),
            pid: 0,
            host: String::new(),
            transcript: String::new(),
            interruption: Some(i.clone()),
        };
        on_hook(&l, &ev("StopFailure", "s1", ""), wd, Some(&st), None, 200);
        let task = l.task(t).unwrap().unwrap();
        assert_eq!((task.status, task.interrupt_kind, task.resume_at), (TaskStatus::Interrupted, Some(InterruptKind::UsageLimit), 5000));
        assert_eq!(interruption_of(&l, &task).unwrap().message, i.message);
        on_hook(&l, &ev("UserPromptSubmit", "s1", "继续"), wd, None, None, 300);
        let task = l.task(t).unwrap().unwrap();
        assert_eq!(task.status, TaskStatus::Active);
        let kinds: Vec<EventKind> = l.task_events(t, 0, 10).unwrap().iter().map(|e| e.kind).collect();
        assert_eq!(kinds, [EventKind::Resume, EventKind::Interrupt, EventKind::Start]);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_DATE", "@1000 +0000")
            .env("GIT_COMMITTER_DATE", "@1000 +0000")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    /// 被额度打断的 Claude 任务:交接包里有中断那一轮的最后回复(turns 里没有它)、TODO、改动、附言;
    /// 交接后任务的人换成 codex,时间线有 handoff。
    #[test]
    fn 交接编排_中断那一轮_和_原_agent_还在干活() {
        let (l, dir) = temp("prep");
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("auth.rs"), "1\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "init"]);
        std::fs::write(repo.join("auth.rs"), "2\n").unwrap();
        let transcript = dir.join("s1.jsonl");
        std::fs::write(
            &transcript,
            [
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"TodoWrite","input":{"todos":[{"content":"改 auth","status":"completed"},{"content":"写刷新 token 的测试","status":"in_progress"}]}}]}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"测试写到一半:refresh_token 过期那条还没断言"}]}}"#,
                r#"{"type":"assistant","isApiErrorMessage":true,"error":"rate_limit","message":{"content":[{"type":"text","text":"You've hit your limit · resets 5am"}]}}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        let mut e = ev("UserPromptSubmit", "s1", "把登录改成 OAuth");
        e.transcript = transcript.to_string_lossy().into();
        on_hook(&l, &e, &repo, None, None, 100);
        let id = l.task_of_session("s1").unwrap().unwrap();
        l.task_interrupted(id, "claude", "s1", &Interruption { kind: InterruptKind::UsageLimit, message: "You've hit your limit".into(), resets_at: None, at: 150 }).unwrap();
        let t = l.task(id).unwrap().unwrap();
        crate::set_english(false);
        let Prep::Ready(r) = prepare(&l, &t, "codex", "别动 db 层", "", false, 200) else { panic!("没在干活,应当 Ready") };
        for s in ["【gtree 转交】", "Claude Code", "额度用完", "把登录改成 OAuth", "[~] 写刷新 token 的测试", "auth.rs", "最后在做:测试写到一半", "task(id=", "附言:别动 db 层"] {
            assert!(r.brief.contains(s), "缺 {s}:\n{}", r.brief);
        }
        assert!(!r.brief.contains("You've hit your limit · resets 5am\n"), "错误原文不当成「最后在做」");
        assert_eq!(r.facts.todo_left, Some(1));
        assert_eq!(r.facts.dirty, 1);
        assert_eq!(r.facts.stopped_at, "写刷新 token 的测试");
        commit(&l, &r.task, "codex", "别动 db 层", 210).unwrap();
        let t2 = l.task(id).unwrap().unwrap();
        assert_eq!((t2.owner_agent.as_str(), t2.owner_session.as_str(), t2.status), ("codex", "", TaskStatus::Active));
        assert_eq!(l.task_events(id, 0, 1).unwrap()[0].kind, EventKind::Handoff);

        // 原 agent 还在干活(状态文件:在跑工具、刚更新):先要停下它;它自己交出去不算;force 照样准备
        let mut busy = ev("UserPromptSubmit", "s2", "另一件事");
        busy.cwd = repo.clone();
        let now = crate::ledger::now_secs();
        gtree_core::agent::apply_event(&busy, now).unwrap();
        on_hook(&l, &busy, &repo, None, None, now);
        let t3 = l.task(l.task_of_session("s2").unwrap().unwrap()).unwrap().unwrap();
        assert!(matches!(prepare(&l, &t3, "codex", "", "", false, now), Prep::NeedsStop { .. }));
        assert!(matches!(prepare(&l, &t3, "codex", "", "s2", false, now), Prep::Ready(Ready { requested: true, .. })));
        assert!(matches!(prepare(&l, &t3, "codex", "", "", true, now), Prep::Ready(Ready { owner_busy: Some(_), .. })));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 1 万条时间线 + 10MB 会话记录:收集(不含 git)+ 拼包要 < 20ms。
    #[test]
    fn 交接包耗时_一万条事件_十兆记录() {
        let (l, dir) = temp("perf");
        let wd = Path::new("/w/app");
        let transcript = dir.join("big.jsonl");
        let filler = format!(r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","content":"{}"}}]}}}}"#, "x".repeat(2000));
        let mut body = String::with_capacity(11 << 20);
        body.push_str(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"TodoWrite","input":{"todos":[{"content":"a","status":"in_progress"}]}}]}}"#);
        body.push('\n');
        while body.len() < 10 << 20 {
            body.push_str(&filler);
            body.push('\n');
        }
        body.push_str(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"最后一段"}]}}"#);
        std::fs::write(&transcript, &body).unwrap();
        let id = l.create_task(wd, "目标", "claude", "s1", &transcript.to_string_lossy(), 1).unwrap();
        l.conn_for_test().execute_batch("BEGIN").unwrap();
        for i in 0..10_000 {
            l.add_task_event(id, 10 + i, EventKind::Turn, "claude", "s1", &"结论".repeat(50), "abc").unwrap();
        }
        for i in 0..300 {
            l.record_turn(&crate::memory::Turn {
                id: 0,
                ts: 20_000 + i,
                session: "s1".into(),
                workdir: wd.into(),
                branch: "main".into(),
                head: "h".into(),
                prompt: format!("提问 {i}"),
                summary: "结论".repeat(200),
                checkpoint: "ck".into(),
                files: vec![],
            })
            .unwrap();
        }
        l.conn_for_test().execute_batch("COMMIT").unwrap();
        let t = l.task(id).unwrap().unwrap();
        let begin = std::time::Instant::now();
        let runs = 20;
        let mut len = 0;
        for _ in 0..runs {
            let mut g = gather(&l, &t, false);
            g.input.reason = Some(Reason::User);
            len = task::brief(&g.input, 0).len();
        }
        let per = begin.elapsed() / runs;
        eprintln!("brief(gather 不含 git + 拼包):{per:?}/次,{len} 字节");
        assert!(len <= task::BRIEF_MAX);
        // debug 构建的上限放宽(release 实测见 todo B20);仍要远小于「能感觉到」
        assert!(per < std::time::Duration::from_millis(if cfg!(debug_assertions) { 60 } else { 20 }), "{per:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn 账本_v4_升到_v5_无损() {
        let dir = std::env::temp_dir().join(format!("gtree-handoff-mig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gtree.db");
        {
            // 手搓一个 v4 的库(老版本 gtree 写的)
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE turns (id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, session TEXT NOT NULL, workdir TEXT NOT NULL,
                    branch TEXT NOT NULL, head TEXT NOT NULL, prompt TEXT NOT NULL, summary TEXT NOT NULL, checkpoint TEXT NOT NULL, files TEXT NOT NULL);
                 CREATE TABLE meta (key TEXT PRIMARY KEY, val INTEGER NOT NULL);
                 CREATE TABLE deps (from_root TEXT NOT NULL, to_root TEXT NOT NULL, kind TEXT NOT NULL, via TEXT NOT NULL);
                 CREATE TABLE events (id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, session TEXT NOT NULL, workdir TEXT NOT NULL, kind TEXT NOT NULL, detail TEXT NOT NULL, prompt TEXT NOT NULL);
                 CREATE TABLE edits (ts INTEGER NOT NULL, session TEXT NOT NULL, workdir TEXT NOT NULL, path TEXT NOT NULL);
                 CREATE TABLE links (id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, from_session TEXT NOT NULL, from_workdir TEXT NOT NULL, action TEXT NOT NULL,
                    to_session TEXT NOT NULL, to_workdir TEXT NOT NULL, question TEXT NOT NULL, answer TEXT NOT NULL DEFAULT '', status TEXT NOT NULL,
                    duration_ms INTEGER NOT NULL DEFAULT 0, cost_usd REAL NOT NULL DEFAULT 0, fork_session TEXT NOT NULL DEFAULT '');
                 INSERT INTO meta VALUES ('links_rev', 7);
                 INSERT INTO turns (ts, session, workdir, branch, head, prompt, summary, checkpoint, files)
                    VALUES (1, 's', '/w', 'main', 'h', '老提问', '老结论', '', '[]');
                 PRAGMA user_version = 4;",
            )
            .unwrap();
        }
        let l = Ledger::open(&path).unwrap();
        let old = l.turns_for_session("s").unwrap();
        assert_eq!((old.len(), old[0].prompt.as_str(), old[0].summary.as_str()), (1, "老提问", "老结论"));
        assert_eq!(l.signature().unwrap().0, 7, "往来修订号不动");
        let r0 = l.tasks_rev().unwrap();
        let id = l.create_task(Path::new("/w"), "g", "claude", "s", "", 5).unwrap();
        assert!(l.tasks_rev().unwrap() > r0, "修订号跟着变");
        // 老会话的新一轮归到它的任务
        l.record_turn(&crate::memory::Turn { id: 0, ts: 6, session: "s".into(), workdir: "/w".into(), branch: "m".into(), head: "h".into(), prompt: "p".into(), summary: "新结论".into(), checkpoint: "ck1".into(), files: vec![] }).unwrap();
        assert_eq!(l.task_turns(id, 10).unwrap().1, 1, "老的那轮 task=0,不算");
        assert_eq!(l.task_checkpoint(id).unwrap().as_deref(), Some("ck1"));
        drop(l);
        // 再开一次(已是 v5):不重复迁移
        let l = Ledger::open(&path).unwrap();
        assert_eq!(l.task(id).unwrap().unwrap().goal, "g");
        // 90 天没动静的任务连时间线一起清
        let st = l.prune_old(5 + crate::ledger::KEEP_TASKS_DAYS * 86_400 + 10).unwrap();
        assert_eq!(st.tasks, 1);
        assert!(l.task(id).unwrap().is_none());
        assert_eq!(l.task_event_count(id).unwrap(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
