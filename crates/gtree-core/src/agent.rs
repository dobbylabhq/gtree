//! AI agent(Claude Code 等)的会话状态。
//!
//! 并行开多个 worktree 跑 AI 时,最痛的不是"它改了什么"(快照已经解决),而是
//! **"它现在在干嘛、卡住没有"** —— 尤其是某个终端停在等你按 y 授权,而你正盯着
//! 另一个窗口。本模块让 agent 的生命周期在工作台卡片上可见。
//!
//! 数据来源:agent 的 hook。hook 把事件 JSON 从 stdin 喂给 `gtree agent-event`,
//! 本模块解析后把**当前状态**(不是事件流水)写到磁盘,GUI 在既有的 1.5s 轮询里
//! 顺路读回。选文件而不是本地 HTTP 端口的理由:
//!   - 零新依赖、零端口、零 token —— 不引入可被本机任意进程打的接口;
//!   - GUI 没开时事件照样落盘,开了就能看到;
//!   - 与 [`crate::snapshot`] 同一套存储惯例,worktree 删除时随 `.git` 一起消失。
//!
//! 存储:`<common_dir>/gtree/agent-<worktree>--<会话>.json`,**每个会话一份** —— 同一 worktree
//! 可以开好几个 claude tab,各自的状态不能互相覆盖;对外按 worktree 汇总([`load_all`])。

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 状态多久没更新就认为 agent 已失联(进程被 kill / 机器休眠),不再显示"进行中"。
/// 取 10 分钟:比单次长工具调用(大型 build、测试套件)宽裕,又不至于让残留状态过夜。
pub const STALE_SECS: i64 = 600;

/// agent 当前处于哪个阶段。顺序即"需要用户注意"的程度。
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentPhase {
    /// 会话在,但已答完/未开始,等你发话
    #[default]
    Idle,
    /// 正在思考(收到 prompt,还没开始调工具)
    Working,
    /// 正在执行某个工具(编辑文件 / 跑命令)
    Tool,
    /// **卡住了,等你**:权限授权、澄清提问、闲置提醒
    Waiting,
    /// 上一轮以错误收尾
    Error,
}

impl AgentPhase {
    /// 是否需要用户主动干预 —— 决定卡片上是否用醒目色 + 是否值得推通知。
    pub fn needs_attention(self) -> bool {
        matches!(self, AgentPhase::Waiting | AgentPhase::Error)
    }

    /// 是否处于"agent 正在跑"的状态(用于判断陈旧、决定是否显示动效)。
    pub fn is_busy(self) -> bool {
        matches!(self, AgentPhase::Working | AgentPhase::Tool)
    }

    pub fn label(self) -> &'static str {
        match self {
            AgentPhase::Idle => "空闲",
            AgentPhase::Working => "思考中",
            AgentPhase::Tool => "执行中",
            AgentPhase::Waiting => "等待你",
            AgentPhase::Error => "出错",
        }
    }
}

/// 某个 worktree 上 agent 的当前状态(**快照式**,不是事件流水)。
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AgentState {
    /// 哪个 agent。目前只有 `claude`,留字段是为了以后接 codex 等不用改存储格式。
    pub agent: String,
    /// agent 侧的会话 id;换会话即换 id,可用来判断"是不是同一段对话"
    pub session: String,
    /// 该状态属于哪个 worktree 工作目录。文件名是 sanitize 过的,反解不回来,
    /// 所以把原路径存进内容里,GUI 批量读取后据此归属到卡片。
    pub workdir: PathBuf,
    pub phase: AgentPhase,
    /// 当前在做什么:「编辑 src/foo.rs」「执行 cargo test」「等待授权」
    pub detail: String,
    /// 最近一次用户输入的摘要。既是卡片副标题,也是 Stop 时快照的 label 来源
    /// —— 用户自己的话就是最准的一句话描述,不必再花钱让模型生成。
    pub prompt: String,
    /// 本会话已进行的对话轮数
    pub turns: u32,
    pub started_at: i64,
    pub updated_at: i64,
    /// 跑在 gtree 内嵌终端的哪个 tab 里(见 [`TAB_ENV`]);用户自己终端里开的为空。
    /// 关 tab 时 claude 被 SIGHUP 结束,SessionEnd 不一定来,gtree 凭它清掉这份状态
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tab: String,
    /// claude 进程号(0 = 不知道)。用户自己的终端被直接关掉时 SessionEnd 不一定来,
    /// 凭它认出进程已经没了、清掉这份状态 —— 否则卡片上的机器人一直挂着
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pid: u32,
    /// 开在哪个程序里:`.app` 包的路径(`/Applications/iTerm.app`),认不出 .app 时是
    /// 进程名(`tmux`);开在 gtree 内嵌终端里的是 `gtree` 或 gtree.app 的路径。见 [`host_name`]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    /// 会话记录文件(hook 的 `transcript_path`)。Codex 这一轮出错时不发 Stop,靠读它末尾认出「这一轮其实结束了」
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub transcript: String,
    /// agent 被迫停下的原因(额度用完 · 几点恢复、断网、要重新登录……),来自 `StopFailure` hook(见 [`crate::interrupt`])。
    /// 只有用户再说话(下一次 UserPromptSubmit)才清;SessionStart(含重启后 `--resume` 接回)、Stop、到点都不清。
    /// 会话结束 / 关标签时整份状态文件删掉,跟着没了
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interruption: Option<crate::interrupt::Interruption>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl AgentState {
    /// 距上次更新过久 → 视为失联。仅对"进行中"的状态有意义:Idle 停多久都正常。
    pub fn is_stale(&self, now: i64) -> bool {
        self.phase.is_busy() && now - self.updated_at > STALE_SECS
    }

    /// 卡片上显示的有效阶段:失联的"进行中"降级为空闲,避免永远转圈。
    pub fn effective_phase(&self, now: i64) -> AgentPhase {
        if self.is_stale(now) {
            AgentPhase::Idle
        } else {
            self.phase
        }
    }
}

/// 从 agent hook 收到的一次事件(各家 hook 的公共子集)。
#[derive(Debug, Clone, Default)]
pub struct HookEvent {
    /// `hook_event_name`:SessionStart / UserPromptSubmit / PreToolUse / Notification / Stop / SessionEnd
    pub event: String,
    pub session_id: String,
    pub cwd: PathBuf,
    pub tool_name: String,
    /// 工具入参(取 file_path / command 做人话描述)
    pub tool_input: serde_json::Value,
    pub prompt: String,
    /// Notification 事件的正文(权限请求 / 闲置提醒)
    pub message: String,
    /// 来自哪个内嵌终端 tab:不在 payload 里,由 `gtree agent-event` 从环境变量 [`TAB_ENV`] 读
    /// (hook 继承 claude 的环境,claude 继承终端的)
    pub tab: String,
    /// 会话记录文件(`transcript_path`)
    pub transcript: String,
    /// 哪个 agent 发来的(`claude` / `codex`):payload 里没有,由各家 hook 脚本给 `gtree agent-event --agent <名字>`;
    /// 空 = claude(老脚本不带参数)
    pub agent: String,
    /// 这次事件是不是「被迫停下」(由 [`crate::hook_adapter::HookAdapter::interruption`] 从 payload 认出)
    pub interruption: Option<crate::interrupt::Interruption>,
}

/// 解析 hook 从 stdin 送来的 JSON(通过 [`crate::hook_adapter`] 自动识别各家协议)。
/// 字段缺失一律降级为空,不因格式变动而失败 —— hook 解析出错去打断 agent 是本末倒置。
pub fn parse_hook_payload(raw: &str) -> Result<HookEvent> {
    parse_hook_payload_for(raw, None)
}

/// 按指定 agent(可选)对应的 [`crate::hook_adapter::HookAdapter`] 解析 hook payload。
pub fn parse_hook_payload_for(raw: &str, agent: Option<&str>) -> Result<HookEvent> {
    let v: serde_json::Value = serde_json::from_str(raw).context("hook payload 不是合法 JSON")?;
    let adapter = crate::hook_adapter::resolve_adapter(agent, &v);
    let mut ev = adapter.decode(&v);
    ev.interruption = adapter.interruption(&v);
    Ok(ev)
}

/// Codex 的 `apply_patch` 改了哪些文件:补丁全文里 `*** Update File:` / `*** Add File:` / `*** Delete File:` /
/// `*** Move to:` 后面的路径(Codex 给的是绝对路径,也兼容相对路径),按出现顺序去重。
pub fn patch_files(patch: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in patch.lines() {
        let line = line.trim_end();
        let path = ["*** Update File:", "*** Add File:", "*** Delete File:", "*** Move to:"]
            .iter()
            .find_map(|p| line.strip_prefix(p))
            .map(str::trim);
        if let Some(p) = path.filter(|p| !p.is_empty()) {
            if !out.iter().any(|o| o == p) {
                out.push(p.to_string());
            }
        }
    }
    out
}

/// 把一次工具调用说成人话:「编辑 src/auth.rs」「$ cargo test」。
/// 优先委派给各已注册的 [`crate::hook_adapter::HookAdapter`],都不认识时原样显示工具名。
pub fn tool_summary(tool_name: &str, input: &serde_json::Value, cwd: &Path) -> String {
    if tool_name.is_empty() {
        return "执行工具".into();
    }
    for adapter in crate::hook_adapter::ALL_ADAPTERS {
        if let Some(s) = adapter.summarize_tool(tool_name, input, cwd) {
            return s;
        }
    }
    tool_name.to_string()
}

/// 事件 → (阶段, 一句话描述)。纯函数,便于单测。
///
/// 返回 `None` 表示这个事件不改变状态(未知事件类型),调用方应原样保留旧状态。
pub fn phase_of(ev: &HookEvent) -> Option<(AgentPhase, String)> {
    let adapter = crate::hook_adapter::adapter_for(&ev.agent);
    match ev.event.as_str() {
        "SessionStart" => Some((AgentPhase::Idle, String::new())),
        "UserPromptSubmit" => Some((AgentPhase::Working, one_line(&ev.prompt, 60))),
        // 各家「停下来问你问题」的工具由适配器声明(Codex: request_user_input, Antigravity: ask_question)
        "PreToolUse" if adapter.is_user_question_tool(&ev.tool_name) => {
            Some((AgentPhase::Waiting, "在问你".into()))
        }
        // PostToolUse 只有不注册 PreToolUse 的 agent(Antigravity)会送到这里:事后才知道在跑什么工具
        "PreToolUse" | "PostToolUse" => Some((
            AgentPhase::Tool,
            tool_summary(&ev.tool_name, &ev.tool_input, &ev.cwd),
        )),
        // Claude Code 在"需要你看一眼"时发 Notification:权限授权、长时间闲置。
        // 这是并行多 worktree 时最有价值的一个信号。
        "Notification" | "PermissionRequest" => {
            let d = one_line(&ev.message, 60);
            Some((AgentPhase::Waiting, if d.is_empty() { "等待授权".into() } else { d }))
        }
        // Claude Code 这一轮因 API 错误结束(额度用完、断网、要重新登录……)时发 StopFailure,不发 Stop
        "StopFailure" => {
            let d = ev.interruption.as_ref().map(|i| one_line(&i.message, 60)).unwrap_or_default();
            Some((AgentPhase::Error, if d.is_empty() { "出错".into() } else { d }))
        }
        "Stop" if !ev.message.is_empty() => Some((AgentPhase::Error, one_line(&ev.message, 60))),
        "Stop" | "SubagentStop" => Some((AgentPhase::Idle, String::new())),
        _ => None,
    }
}

/// 把一次 hook 事件应用到磁盘状态上,返回应用后的(这个会话的)状态。
///
/// `SessionEnd` 只删**这个会话**的状态文件并返回 `None` —— 同一 worktree 的其他 tab 还开着,
/// 它们的状态不能跟着没了。
pub fn apply_event(ev: &HookEvent, now: i64) -> Result<Option<AgentState>> {
    // hook 带的 cwd 是会话**当前**所在的目录,会话里 `cd` 进子目录后就不是仓库根了:要往上找仓库。
    // 以前用 `gix::open`(只认仓库根),子目录里的事件全被静默丢掉 —— 状态停在 cd 之前,手机、待处理、通知都看不到它
    // (2026-11-09 用户报过:vibe-folder 的会话 cd 进 liftlens 后手机上没了)
    let repo = gix::discover(&ev.cwd).context("cwd 不在 git 仓库里")?;
    let workdir = repo
        .workdir()
        .map(|p| p.to_path_buf())
        .context("仓库没有工作目录")?;
    let path = store_path(&repo, &workdir, &ev.session_id)?;
    // 旧版每个 worktree 一份(`agent-<wt>.json`):是同一个会话的就接着用,不管是不是都删掉
    // —— 别的会话下次来事件时会写出自己那份
    let legacy = legacy_path(&repo, &workdir);
    let legacy_state = load_at(&legacy).filter(|p| p.session == ev.session_id);
    if legacy.exists() {
        std::fs::remove_file(&legacy).ok();
    }

    if ev.event == "SessionEnd" {
        let _ = std::fs::remove_file(&path);
        return Ok(None);
    }

    let Some((phase, mut detail)) = phase_of(ev) else {
        return Ok(load_at(&path).or(legacy_state));
    };
    // 被迫停下:hook 给的信息不够(没有原文 / 没有恢复时间)时,从会话记录**末尾**(≤64KB)补全
    let interruption = if ev.event == "StopFailure" {
        crate::interrupt::enrich(ev.interruption.clone(), Path::new(&ev.transcript), now)
    } else {
        ev.interruption.clone()
    };
    if let Some(i) = &interruption {
        detail = one_line(&i.message, 60);
    }

    let mut st = match load_at(&path).or(legacy_state) {
        Some(p) => p,
        None => AgentState {
            agent: if ev.agent.is_empty() { "claude".into() } else { ev.agent.clone() },
            session: ev.session_id.clone(),
            workdir: workdir.clone(),
            phase,
            detail: String::new(),
            prompt: String::new(),
            turns: 0,
            started_at: now,
            updated_at: now,
            tab: String::new(),
            pid: 0,
            host: String::new(),
            transcript: String::new(),
            interruption: None,
        },
    };
    if !ev.transcript.is_empty() {
        st.transcript = ev.transcript.clone();
    }
    // 记下进程号和所在程序。`--resume` 可能换了个终端接着聊,所以 SessionStart 总是重认;
    // 其余事件只在还不知道时认一次 —— 要扫一遍进程表,PreToolUse 这种高频事件不做
    if !cfg!(test) && (ev.event == "SessionStart" || (st.pid == 0 && ev.event == "UserPromptSubmit")) {
        if let Some((pid, host)) = agent_origin() {
            st.pid = pid;
            st.host = host;
        }
    }
    // 续接(`--resume`)会换到新 tab 里,以最新的为准
    if !ev.tab.is_empty() {
        st.tab = ev.tab.clone();
    }

    st.workdir = workdir;
    st.updated_at = now;
    if interruption.is_some() {
        st.interruption = interruption;
    } else if ev.event == "UserPromptSubmit" {
        // 用户又说话了:中断翻篇
        st.interruption = None;
    } else if st.interruption.is_some() {
        // 停着的会话:SessionStart(重启后接回)、Stop、空闲提醒都不改「停在哪、为什么」,只记下上面的 tab / 进程这些
        save_at(&path, &st)?;
        return Ok(Some(st));
    }
    st.phase = phase;
    match ev.event.as_str() {
        "UserPromptSubmit" => {
            st.turns = st.turns.saturating_add(1);
            st.prompt = detail.clone();
            st.detail = detail;
        }
        // Stop 只是"这轮答完了",prompt 要留着:它是本轮改动的最佳描述,
        // 快照记录时拿它当 label。
        "Stop" | "SubagentStop" | "SessionStart" => st.detail = String::new(),
        _ => st.detail = detail,
    }

    save_at(&path, &st)?;
    Ok(Some(st))
}

/// 读某个 worktree 的 agent 状态:有多个会话(多个 tab)时取最该看的那个(见 [`representative`])。
pub fn load_for(workdir: &Path) -> Option<AgentState> {
    representative(sessions_for(workdir), now_secs())
}

/// 某个 worktree 上的全部会话状态(一个 tab 一份)。
pub fn sessions_for(workdir: &Path) -> Vec<AgentState> {
    let Ok(repo) = gix::open(workdir) else { return Vec::new() };
    let Some(wd) = repo.workdir().map(|p| p.to_path_buf()) else { return Vec::new() };
    load_sessions(repo.common_dir())
        .into_iter()
        .filter(|s| s.workdir == wd)
        .collect()
}

/// 批量读取一个 workspace 下所有 worktree 的 agent 状态,按工作目录索引;
/// 一个 worktree 有多个会话时取最该看的那个(见 [`representative`])。
///
/// GUI 的轮询循环每 1.5s 调一次:扫一个目录 + 读几个小 JSON,开销与快照列表同级。
pub fn load_all(common_dir: &Path) -> HashMap<PathBuf, AgentState> {
    by_worktree(load_sessions(common_dir))
}

/// 一组会话按工作目录归并,每个 worktree 取一个代表(见 [`representative`])。
pub fn by_worktree(sessions: Vec<AgentState>) -> HashMap<PathBuf, AgentState> {
    let now = now_secs();
    let mut by_wt: HashMap<PathBuf, Vec<AgentState>> = HashMap::new();
    for st in sessions {
        by_wt.entry(st.workdir.clone()).or_default().push(st);
    }
    by_wt
        .into_iter()
        .filter_map(|(wd, v)| Some((wd, representative(v, now)?)))
        .collect()
}

/// 一个 workspace 下的全部会话状态(每个会话一份,不合并)。顺手清掉不会再有人来清的文件:
/// - 目录已经没了(子 agent 的临时 worktree 用完即删,不会再有 SessionEnd)。留着的话,
///   它带的会话 id 会让那段对话一直被当成「正开在别的终端里」而不能续接;
/// - 开在 gtree 内嵌终端里、而那个 gtree 已经不在了(崩溃 / 被 kill,tab 跟着全没了,
///   来不及 [`forget_tab`]);
/// - 一天没有任何事件(用户自己终端里的进程被 kill / 窗口直接关掉,SessionEnd 没来)。
///   以前每个 worktree 一份、下个会话一来就覆盖掉;按会话存以后没人覆盖,只能按时间收。
pub fn load_sessions(common_dir: &Path) -> Vec<AgentState> {
    let now = now_secs();
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(common_dir.join("gtree")) else {
        return out;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with("agent-") || !name.ends_with(".json") {
            continue;
        }
        if let Some(mut st) = load_at(&e.path()) {
            if is_orphan(&st, now, (st.pid != 0).then(|| agent_running(st.pid))) {
                std::fs::remove_file(e.path()).ok();
                continue;
            }
            // Codex 这一轮出错(比如模型不支持)时不发 Stop,状态会一直挂在「在干活」:超过一会儿没动静,
            // 就看一眼它的会话记录 —— 最近一轮已经 task_complete / turn_aborted 了就改回空闲
            if st.agent == "codex" && st.phase.is_busy() && st.phase != AgentPhase::Waiting && now - st.updated_at > CODEX_SETTLE_SECS {
                if codex_turn_ended(Path::new(&st.transcript)) {
                    st.phase = AgentPhase::Idle;
                    st.detail = String::new();
                    st.updated_at = now;
                    let _ = save_at(&e.path(), &st);
                }
            }
            out.push(st);
        }
    }
    out
}

/// 内嵌终端起 claude 时注入的环境变量,值是 [`new_tab_id`] 给的 tab 标记。
pub const TAB_ENV: &str = "GTREE_TAB";

/// 给新开的内嵌终端 tab 一个标记:`<gtree 进程号>-<序号>`。带进程号是为了 gtree 不在了
/// 也认得出这份状态没主了(见 [`load_sessions`])。
pub fn new_tab_id() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!("{}-{}", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// 关掉(或替换掉)一个内嵌终端 tab 时调用:删掉里面那个会话的状态。
/// 里面的 claude 是被 SIGHUP 结束的,SessionEnd 不一定会来;不删的话,关 tab 时它要是正
/// 「等你授权」,卡片会一直显示等你,历史里也一直「正开在别的终端里」接不回来。
pub fn forget_tab(workdir: &Path, tab: &str) {
    if tab.is_empty() {
        return;
    }
    let Ok(repo) = gix::open(workdir) else { return };
    let Ok(rd) = std::fs::read_dir(repo.common_dir().join("gtree")) else { return };
    for e in rd.flatten() {
        let is_state = e.file_name().to_str().is_some_and(|n| n.starts_with("agent-") && n.ends_with(".json"));
        if is_state && load_at(&e.path()).is_some_and(|st| st.tab == tab) {
            std::fs::remove_file(e.path()).ok();
        }
    }
}

/// Claude Code 空闲约 60 秒后发的 Notification 原话:答完了、在等你回复。
pub const IDLE_WAIT_MESSAGE: &str = "Claude is waiting for your input";

/// 用户已经切到这个终端 tab 看着它了:tab 里「答完了,等你回复」的会话退回空闲,
/// 侧栏铃铛、「待处理」计数跟着消失 —— 否则要等用户再发一句话(下一个 hook 事件)才清。
/// 只动这一种「在等你」:等授权 / 在问你,看到了也还得你操作,保持不变。`updated_at` 不动
/// (别让它看起来像刚有新事件)。返回有没有改。
pub fn mark_seen(workdir: &Path, tab: &str) -> bool {
    if tab.is_empty() {
        return false;
    }
    let Ok(repo) = gix::open(workdir) else { return false };
    let Ok(rd) = std::fs::read_dir(repo.common_dir().join("gtree")) else { return false };
    let mut changed = false;
    for e in rd.flatten() {
        let is_state = e.file_name().to_str().is_some_and(|n| n.starts_with("agent-") && n.ends_with(".json"));
        if !is_state {
            continue;
        }
        let Some(mut st) = load_at(&e.path()) else { continue };
        if st.tab != tab || st.phase != AgentPhase::Waiting || st.detail != IDLE_WAIT_MESSAGE {
            continue;
        }
        st.phase = AgentPhase::Idle;
        st.detail.clear();
        changed |= save_at(&e.path(), &st).is_ok();
    }
    changed
}

/// tab 标记里的 gtree 进程还在不在。没有标记(不是内嵌终端里开的)、认不出的一律当活着。
fn tab_owner_alive(tab: &str) -> bool {
    let Some(pid) = tab.split('-').next().and_then(|p| p.parse::<i32>().ok()) else { return true };
    pid as u32 == std::process::id() || pid_alive(pid)
}

/// 这个会话是不是开在**本进程**的内嵌终端里(tab 标记带的是本进程号)。
pub fn in_this_process(st: &AgentState) -> bool {
    st.tab.split('-').next().and_then(|p| p.parse::<u32>().ok()) == Some(std::process::id())
}

/// 界面上怎么称呼「开在哪」:.app 取包名(`iTerm`、`Visual Studio Code`),其余原样。
/// 返回 `None` 表示是 gtree 自己(别的 gtree 窗口)或不知道 —— 措辞由界面定。
pub fn host_name(st: &AgentState) -> Option<String> {
    let h = st.host.trim_end_matches('/');
    let name = if h.ends_with(".app") {
        Path::new(h).file_stem()?.to_string_lossy().to_string()
    } else {
        h.to_string()
    };
    (!name.is_empty() && !name.eq_ignore_ascii_case("gtree")).then_some(name)
}

/// 从本进程(hook 里的 `gtree agent-event`,或 agent 拉起的 MCP 服务)往上找:第一个叫 claude / codex 的祖先
/// 是 agent 本体,再往上第一个 gtree 或 `.app` 就是它开在哪个程序里。一次 `ps` 拿全表,在内存里走链。
/// 找不到(平台不支持、不是 agent 拉起的)返回 `None`。
pub fn agent_origin() -> Option<(u32, String)> {
    agent_origin_of(std::process::id())
}

/// 同 [`agent_origin`],但从任意进程 `start` 往上找(界面认「连上 socket 的那个进程是哪个 agent 拉起的」)。
pub fn agent_origin_of(start: u32) -> Option<(u32, String)> {
    let out = std::process::Command::new("ps").args(["-axo", "pid=,ppid=,comm="]).output().ok()?;
    let table: HashMap<u32, (u32, String)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.trim_start().splitn(2, char::is_whitespace);
            let pid = it.next()?.parse().ok()?;
            let rest = it.next()?.trim_start();
            let mut it = rest.splitn(2, char::is_whitespace);
            let ppid = it.next()?.parse().ok()?;
            Some((pid, (ppid, it.next()?.trim().to_string())))
        })
        .collect();
    origin_in(&table, start)
}

/// [`agent_origin`] 的纯逻辑部分:`table` 是 pid → (ppid, 可执行文件路径)。
fn origin_in(table: &HashMap<u32, (u32, String)>, start: u32) -> Option<(u32, String)> {
    let base = |c: &str| c.rsplit('/').next().unwrap_or(c).to_string();
    let mut pid = start;
    let mut claude = None;
    let mut top = String::new();
    for _ in 0..64 {
        let Some((ppid, comm)) = table.get(&pid) else { break };
        match claude {
            None if is_agent_binary(&base(comm)) => claude = Some(pid),
            None => {}
            Some(_) => {
                if let Some(i) = comm.find(".app/") {
                    return Some((claude?, comm[..i + 4].to_string()));
                }
                if base(comm) == "gtree" {
                    return Some((claude?, "gtree".into()));
                }
                top = base(comm);
            }
        }
        if *ppid <= 1 {
            break;
        }
        pid = *ppid;
    }
    // 没有 .app(tmux、ssh 进来的):报最外层那个进程名
    Some((claude?, top))
}

/// 是不是任一已注册 agent 本体的可执行文件名(委派给 `hook_adapter`)。
fn is_agent_binary(name: &str) -> bool {
    crate::hook_adapter::is_known_agent_binary(name)
}

/// 这个进程号的进程还在不在。
pub fn pid_alive(pid: i32) -> bool {
    #[cfg(unix)]
    {
        // 信号 0 只查不发;EPERM = 进程在、只是不归我们管
        unsafe { libc::kill(pid, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// 同一 worktree 的几个会话里挑一个代表它:等你 / 出错 > 在跑 > 空闲,同档取最近更新的。
/// 卡片、侧栏、`ask` 的默认对象都用它 —— 有一个 tab 卡在授权上,这个 worktree 就是「等你」。
pub fn representative(states: Vec<AgentState>, now: i64) -> Option<AgentState> {
    let rank = |p: AgentPhase| match p {
        AgentPhase::Waiting | AgentPhase::Error => 0u8,
        AgentPhase::Working | AgentPhase::Tool => 1,
        AgentPhase::Idle => 2,
    };
    states
        .into_iter()
        .min_by_key(|s| (rank(s.effective_phase(now)), -s.updated_at))
}

/// Codex「在干活」超过这么久没有新事件,就去会话记录里核对这一轮是不是已经结束了(见 [`codex_turn_ended`])
const CODEX_SETTLE_SECS: i64 = 15;

/// Codex 会话记录(rollout jsonl)里最近一轮是否已经结束:末尾往前找第一条 `event_msg` 的
/// task_started / task_complete / turn_aborted。出错的一轮也以 task_complete 结尾(`last_agent_message` 为空)。
/// 只读文件最后 64KB;读不了 / 认不出都算没结束(宁可多转一会儿圈,别把真在干活的标成空闲)。
pub fn codex_turn_ended(transcript: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(transcript) else { return false };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(64 * 1024);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return false;
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return false;
    }
    for line in String::from_utf8_lossy(&buf).lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v.get("type").and_then(|t| t.as_str()) != Some("event_msg") {
            continue;
        }
        match v.pointer("/payload/type").and_then(|t| t.as_str()) {
            Some("task_complete" | "turn_aborted") => return true,
            Some("task_started") => return false,
            _ => {}
        }
    }
    false
}

/// 一天没动静的状态文件视为孤儿(见 [`load_sessions`])。只用于不知道进程号的状态。
const ORPHAN_SECS: i64 = 86_400;

/// 这份状态是不是没人会来清的残留。`running` = 记下的 agent 进程还在不在(`None` = 没记进程号)。
/// - 记了进程号的**只看进程**:还在就留着,哪怕一天多没动静(开着没人理的 claude 照样占着这个会话,
///   历史里要是按时间把它清掉,「继续」会再开一个 `--resume`,两个进程往同一个会话里写);不在就清;
/// - 没记进程号的(老 hook、认不出进程)才按「一天没动静」收。
fn is_orphan(st: &AgentState, now: i64, running: Option<bool>) -> bool {
    if !st.workdir.is_dir() || !tab_owner_alive(&st.tab) {
        return true;
    }
    match running {
        Some(alive) => !alive,
        None => now - st.updated_at > ORPHAN_SECS,
    }
}

/// 记下的 agent 进程是不是还在跑。进程号会被复用(过一夜,别的程序可能拿到同一个号):
/// 进程在、还要可执行文件看得出是 claude / codex 才算;读不到路径(没权限、平台不支持)只看进程在不在。
/// Claude Code 把进程名改成了版本号(`2.1.319`),可执行文件是 `~/.local/share/claude/versions/2.1.319`,
/// 所以看整条路径、不看文件名。
fn agent_running(pid: u32) -> bool {
    if !pid_alive(pid as i32) {
        return false;
    }
    exe_path(pid).map_or(true, |p| exe_looks_like_agent(&p))
}

fn exe_looks_like_agent(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.contains("claude") || p.contains("codex")
}

#[cfg(target_os = "macos")]
fn exe_path(pid: u32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

#[cfg(target_os = "linux")]
fn exe_path(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| p.to_string_lossy().into_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn exe_path(_pid: u32) -> Option<String> {
    None
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 目录内 agent 状态文件的 mtime 签名。GUI 轮询用它短路:没变就不必解析 JSON。
pub fn signature(common_dir: &Path) -> u128 {
    let mut sig = 0u128;
    let Ok(rd) = std::fs::read_dir(common_dir.join("gtree")) else {
        return 0;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        if !name.to_str().is_some_and(|n| n.starts_with("agent-")) {
            continue;
        }
        if let Ok(m) = e.metadata().and_then(|m| m.modified()) {
            if let Ok(d) = m.duration_since(std::time::UNIX_EPOCH) {
                // 逐项累加(而非取最大),这样某个文件回退时间也能被察觉
                sig = sig.wrapping_add(d.as_millis());
            }
        }
    }
    sig
}

// ── 存储 ────────────────────────────────────────────────────────────────

/// `agent-<worktree>--<会话>.json`:每个会话一份,同一 worktree 开几个 tab 就有几份。
/// 归属看文件内容里的 `workdir` / `session`,不反解文件名。
fn store_path(repo: &gix::Repository, workdir: &Path, session: &str) -> Result<PathBuf> {
    let dir = repo.common_dir().join("gtree");
    std::fs::create_dir_all(&dir).ok();
    let key = crate::snapshot::sanitize(&workdir.to_string_lossy());
    let sid = if session.is_empty() { "nosession".to_string() } else { crate::snapshot::sanitize(session) };
    Ok(dir.join(format!("agent-{key}--{sid}.json")))
}

/// 旧版(每个 worktree 一份)的位置,升级后第一次来事件时迁走。
fn legacy_path(repo: &gix::Repository, workdir: &Path) -> PathBuf {
    let key = crate::snapshot::sanitize(&workdir.to_string_lossy());
    repo.common_dir().join("gtree").join(format!("agent-{key}.json"))
}

fn load_at(path: &Path) -> Option<AgentState> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

/// 原子写:先写同目录 tmp 再 rename,避免 GUI 正好读到写了一半的文件。
fn save_at(path: &Path, st: &AgentState) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(st)?).context("写 agent 状态失败")?;
    std::fs::rename(&tmp, path).context("提交 agent 状态失败")?;
    Ok(())
}

// ── 文本处理 ────────────────────────────────────────────────────────────

/// 压成单行并截断(按字符,不切坏 UTF-8)。
pub(crate) fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max).collect();
    format!("{cut}…")
}

/// 绝对路径转成相对 cwd 的短路径;不在 cwd 下就只取文件名。
pub(crate) fn rel_or_base(p: &str, cwd: &Path) -> String {
    if p.is_empty() {
        return String::new();
    }
    let path = Path::new(p);
    path.strip_prefix(cwd)
        .ok()
        .map(|r| r.to_string_lossy().to_string())
        .or_else(|| path.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| p.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(event: &str) -> HookEvent {
        HookEvent {
            event: event.into(),
            cwd: PathBuf::from("/repo"),
            ..Default::default()
        }
    }

    #[test]
    fn 编辑工具显示相对路径() {
        let mut e = ev("PreToolUse");
        e.tool_name = "Edit".into();
        e.tool_input = serde_json::json!({ "file_path": "/repo/src/main.rs" });
        let (phase, detail) = phase_of(&e).unwrap();
        assert_eq!(phase, AgentPhase::Tool);
        assert_eq!(detail, "编辑 src/main.rs");
    }

    #[test]
    fn bash_命令压成单行并截断() {
        let mut e = ev("PreToolUse");
        e.tool_name = "Bash".into();
        e.tool_input = serde_json::json!({ "command": "cargo   test\n  --all" });
        let (_, detail) = phase_of(&e).unwrap();
        assert_eq!(detail, "$ cargo test --all");
    }

    #[test]
    fn notification_归为等待用户() {
        let mut e = ev("Notification");
        e.message = "Claude needs your permission to use Bash".into();
        let (phase, _) = phase_of(&e).unwrap();
        assert!(phase.needs_attention());
    }

    #[test]
    fn 未知事件不改变状态() {
        assert!(phase_of(&ev("PreCompact")).is_none());
    }

    #[test]
    fn 沿进程链认出_claude_和它开在哪() {
        let t = |rows: &[(u32, u32, &str)]| -> HashMap<u32, (u32, String)> {
            rows.iter().map(|(p, pp, c)| (*p, (*pp, c.to_string()))).collect()
        };
        // hook 脚本 → claude → zsh → login → iTerm2
        let iterm = t(&[
            (50, 40, "/Users/u/.gtree/bin/gtree"),
            (40, 30, "/bin/sh"),
            (30, 20, "claude"),
            (20, 10, "-zsh"),
            (10, 5, "login"),
            (5, 1, "/Applications/iTerm.app/Contents/MacOS/iTerm2"),
        ]);
        assert_eq!(origin_in(&iterm, 50), Some((30, "/Applications/iTerm.app".into())));
        // VS Code 的终端挂在 Helper.app 下:取最外层的 .app
        let code = t(&[
            (30, 20, "claude"),
            (20, 10, "/bin/zsh"),
            (10, 1, "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/Code Helper"),
        ]);
        assert_eq!(origin_in(&code, 30), Some((30, "/Applications/Visual Studio Code.app".into())));
        // dev 版 gtree 自己又是从 iTerm 里起的:在 gtree 处就停
        let dev = t(&[(30, 20, "claude"), (20, 10, "/bin/zsh"), (10, 5, "./target/debug/gtree"), (5, 1, "/Applications/iTerm.app/Contents/MacOS/iTerm2")]);
        assert_eq!(origin_in(&dev, 30), Some((30, "gtree".into())));
        // 没有 .app:报最外层进程名
        let tmux = t(&[(30, 20, "claude"), (20, 10, "-zsh"), (10, 1, "tmux")]);
        assert_eq!(origin_in(&tmux, 30), Some((30, "tmux".into())));
        // 祖先里没有 agent:不认
        assert_eq!(origin_in(&t(&[(30, 20, "/bin/sh"), (20, 1, "-zsh")]), 30), None);
    }

    #[test]
    fn 沿进程链认出_codex() {
        let t = |rows: &[(u32, u32, &str)]| -> HashMap<u32, (u32, String)> {
            rows.iter().map(|(p, pp, c)| (*p, (*pp, c.to_string()))).collect()
        };
        // Codex 桌面 app:hook → codex(app 包里的二进制,路径里就有 .app/)→ Codex 主程序
        let app = t(&[
            (50, 40, "/bin/sh"),
            (40, 30, "/Applications/Codex.app/Contents/Resources/codex"),
            (30, 1, "/Applications/Codex.app/Contents/MacOS/Codex"),
        ]);
        assert_eq!(origin_in(&app, 50), Some((40, "/Applications/Codex.app".into())));
        // 终端里的 codex(npm 装的原生二进制带平台后缀)
        let term = t(&[(30, 20, "codex-aarch64-apple-darwin"), (20, 10, "-zsh"), (10, 1, "/Applications/iTerm.app/Contents/MacOS/iTerm2")]);
        assert_eq!(origin_in(&term, 30), Some((30, "/Applications/iTerm.app".into())));
    }

    #[test]
    fn 认出_codex_这一轮已经结束() {
        let dir = std::env::temp_dir().join(format!("gtree-codex-rollout-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("rollout.jsonl");
        let ev = |t: &str| format!("{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"{t}\"}}}}\n");
        let item = "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\"}}\n";
        // 出错的一轮(模型不支持):task_started → user_message → task_complete(没有回复)
        std::fs::write(&f, ev("task_started") + &ev("user_message") + &ev("task_complete")).unwrap();
        assert!(codex_turn_ended(&f));
        // 正在跑:最近一条是 task_started(后面跟着别的记录)
        std::fs::write(&f, ev("task_complete") + &ev("task_started") + &ev("user_message") + item).unwrap();
        assert!(!codex_turn_ended(&f));
        // 用户中断
        std::fs::write(&f, ev("task_started") + &ev("turn_aborted")).unwrap();
        assert!(codex_turn_ended(&f));
        // 文件不在 / 认不出:当没结束
        assert!(!codex_turn_ended(&dir.join("missing.jsonl")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 从_apply_patch_里取出改了哪些文件() {
        let patch = "*** Begin Patch\n*** Update File: /r/x.rs\n@@\n-a\n+b\n*** Add File: src/new.rs\n+x\n\
                     *** Update File: /r/old.rs\n*** Move to: /r/new_name.rs\n*** Delete File: /r/gone.rs\n*** Update File: /r/x.rs\n*** End Patch";
        assert_eq!(patch_files(patch), vec!["/r/x.rs", "src/new.rs", "/r/old.rs", "/r/new_name.rs", "/r/gone.rs"]);
        assert!(patch_files("echo hi").is_empty());
        let input = serde_json::json!({ "command": "*** Begin Patch\n*** Update File: /r/src/auth.rs\n*** End Patch" });
        assert_eq!(tool_summary("apply_patch", &input, Path::new("/r")), "编辑 src/auth.rs");
    }

    #[test]
    fn 所在程序的称呼() {
        let mut st = state("s", PathBuf::from("/repo"), AgentPhase::Idle, 0);
        st.host = "/Applications/iTerm.app".into();
        assert_eq!(host_name(&st).as_deref(), Some("iTerm"));
        st.host = "tmux".into();
        assert_eq!(host_name(&st).as_deref(), Some("tmux"));
        st.host = "/Users/u/Applications/gtree.app".into();
        assert_eq!(host_name(&st), None);
        st.host = String::new();
        assert_eq!(host_name(&st), None);
    }

    #[test]
    fn 忙碌状态超时判定为失联() {
        let st = AgentState {
            agent: "claude".into(),
            session: "s".into(),
            workdir: PathBuf::from("/repo"),
            phase: AgentPhase::Tool,
            detail: String::new(),
            prompt: String::new(),
            turns: 1,
            started_at: 0,
            updated_at: 0,
            tab: String::new(),
            pid: 0,
            host: String::new(),
            transcript: String::new(),
            interruption: None,
        };
        assert_eq!(st.effective_phase(STALE_SECS + 1), AgentPhase::Idle);
        assert_eq!(st.effective_phase(10), AgentPhase::Tool);
    }

    #[test]
    fn 空闲状态不因久置而变化() {
        let st = AgentState {
            agent: "claude".into(),
            session: "s".into(),
            workdir: PathBuf::from("/repo"),
            phase: AgentPhase::Idle,
            detail: String::new(),
            prompt: String::new(),
            turns: 1,
            started_at: 0,
            updated_at: 0,
            tab: String::new(),
            pid: 0,
            host: String::new(),
            transcript: String::new(),
            interruption: None,
        };
        assert!(!st.is_stale(STALE_SECS * 100));
    }

    fn state(session: &str, workdir: PathBuf, phase: AgentPhase, updated_at: i64) -> AgentState {
        AgentState {
            agent: "claude".into(),
            session: session.into(),
            workdir,
            phase,
            detail: String::new(),
            prompt: String::new(),
            turns: 1,
            started_at: 0,
            updated_at,
            tab: String::new(),
            pid: 0,
            host: String::new(),
            transcript: String::new(),
            interruption: None,
        }
    }

    #[test]
    fn 目录已删和一天没动静的状态文件被清掉() {
        let common = std::env::temp_dir().join(format!("gtree-agent-load-{}", std::process::id()));
        let live = common.join("live");
        std::fs::create_dir_all(common.join("gtree")).unwrap();
        std::fs::create_dir_all(&live).unwrap();
        let now = now_secs();
        let gone = common.join("gtree/agent-gone.json");
        let orphan = common.join("gtree/agent-live--old.json");
        save_at(&common.join("gtree/agent-live--s.json"), &state("s", live.clone(), AgentPhase::Idle, now)).unwrap();
        save_at(&gone, &state("g", common.join("deleted-worktree"), AgentPhase::Idle, now)).unwrap();
        save_at(&orphan, &state("old", live.clone(), AgentPhase::Idle, now - ORPHAN_SECS - 1)).unwrap();

        let all = load_all(&common);
        assert_eq!(all.len(), 1);
        assert_eq!(all[&live].session, "s");
        assert!(!gone.exists());
        assert!(!orphan.exists());
        std::fs::remove_dir_all(&common).ok();
    }

    #[test]
    fn 记了进程号的状态只看进程_不按时间清() {
        let dir = std::env::temp_dir();
        let now = 1_000_000;
        let mut st = state("s", dir.clone(), AgentPhase::Idle, now - ORPHAN_SECS * 3);
        assert!(is_orphan(&st, now, None), "没记进程号:一天没动静就清");
        assert!(!is_orphan(&st, now, Some(true)), "进程还在:开着没人理也留着(不然历史里会再开一个 --resume)");
        st.updated_at = now;
        assert!(is_orphan(&st, now, Some(false)), "进程没了:刚更新过也清");
        st.workdir = dir.join("gtree-no-such-dir-xyz");
        assert!(is_orphan(&st, now, Some(true)), "目录没了照样清");
    }

    #[test]
    fn 进程号被别的程序复用不算_agent_还在() {
        assert!(exe_looks_like_agent("/Users/a/.local/share/claude/versions/2.1.319"));
        assert!(exe_looks_like_agent("/opt/homebrew/bin/codex-aarch64-apple-darwin"));
        assert!(!exe_looks_like_agent("/usr/bin/login"));
        // 测试进程自己:活着,但不是 claude(路径里不带 claude / codex 时)
        let me = std::process::id();
        if exe_path(me).is_some_and(|p| !exe_looks_like_agent(&p)) {
            assert!(!agent_running(me));
        }
    }

    #[test]
    fn 代表状态按等你_在跑_空闲取() {
        let wd = PathBuf::from("/repo");
        let now = 10_000;
        let pick = |v: Vec<AgentState>| representative(v, now).unwrap().session;
        assert_eq!(
            pick(vec![
                state("idle", wd.clone(), AgentPhase::Idle, now),
                state("wait", wd.clone(), AgentPhase::Waiting, now - 100),
                state("busy", wd.clone(), AgentPhase::Tool, now),
            ]),
            "wait"
        );
        // 失联的「在跑」按空闲算,同档取最近更新的
        assert_eq!(
            pick(vec![
                state("stale", wd.clone(), AgentPhase::Tool, now - STALE_SECS - 1),
                state("idle", wd.clone(), AgentPhase::Idle, now - 5),
            ]),
            "idle"
        );
    }

    /// 临时 git 仓库(apply_event 要从 cwd 打开仓库)
    fn temp_repo(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gtree-agent-{tag}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let ok = std::process::Command::new("git").args(["init", "-q"]).current_dir(&dir).status().unwrap();
        assert!(ok.success());
        std::fs::canonicalize(&dir).unwrap()
    }

    fn hook(event: &str, session: &str, cwd: &Path) -> HookEvent {
        HookEvent { event: event.into(), session_id: session.into(), cwd: cwd.to_path_buf(), ..Default::default() }
    }

    #[test]
    fn 同一worktree两个会话互不覆盖_结束只删自己() {
        let repo = temp_repo("two-tabs");
        let now = now_secs();
        let mut a = hook("UserPromptSubmit", "a", &repo);
        a.prompt = "改登录".into();
        apply_event(&a, now).unwrap();
        apply_event(&hook("UserPromptSubmit", "b", &repo), now).unwrap();
        let mut wait = hook("Notification", "b", &repo);
        wait.message = "Claude needs your permission to use Bash".into();
        apply_event(&wait, now + 1).unwrap();

        let all = sessions_for(&repo);
        assert_eq!(all.len(), 2);
        let sa = all.iter().find(|s| s.session == "a").unwrap();
        assert_eq!((sa.turns, sa.prompt.as_str()), (1, "改登录"));
        // 有一个 tab 等授权,这个 worktree 就是「等你」
        assert_eq!(load_for(&repo).unwrap().session, "b");

        // b 结束:a 的状态还在
        apply_event(&hook("SessionEnd", "b", &repo), now + 2).unwrap();
        let left = sessions_for(&repo);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].session, "a");
        std::fs::remove_dir_all(&repo).ok();
    }

    #[test]
    fn 会话cd进子目录后_事件照样记在仓库根这条线上() {
        let repo = temp_repo("subdir");
        let sub = repo.join("liftlens").join("src");
        std::fs::create_dir_all(&sub).unwrap();
        let now = now_secs();
        apply_event(&hook("UserPromptSubmit", "a", &repo), now).unwrap();
        // 会话 cd 到子目录后来的事件
        let mut wait = hook("Notification", "a", &sub);
        wait.message = "Claude needs your permission to use Bash".into();
        apply_event(&wait, now + 1).unwrap();
        let all = sessions_for(&repo);
        assert_eq!(all.len(), 1, "还是同一份状态,没有因为子目录另起一份或丢掉");
        assert_eq!(all[0].phase, AgentPhase::Waiting);
        assert!(crate::worktree::canonical(&all[0].workdir) == crate::worktree::canonical(&repo));
        std::fs::remove_dir_all(&repo).ok();
    }

    #[test]
    fn 旧版单文件迁走_同会话接着计轮() {
        let repo = temp_repo("legacy");
        let r = gix::open(&repo).unwrap();
        let legacy = legacy_path(&r, &repo);
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        let now = now_secs();
        let mut old = state("a", repo.clone(), AgentPhase::Idle, now);
        old.turns = 3;
        save_at(&legacy, &old).unwrap();

        apply_event(&hook("UserPromptSubmit", "a", &repo), now).unwrap();
        assert!(!legacy.exists());
        let all = sessions_for(&repo);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].turns, 4);
        std::fs::remove_dir_all(&repo).ok();
    }

    #[test]
    fn 关tab只清它自己的会话() {
        let repo = temp_repo("close-tab");
        let now = now_secs();
        let (t1, t2) = (new_tab_id(), new_tab_id());
        let mut a = hook("UserPromptSubmit", "a", &repo);
        a.tab = t1.clone();
        apply_event(&a, now).unwrap();
        let mut b = hook("UserPromptSubmit", "b", &repo);
        b.tab = t2.clone();
        apply_event(&b, now).unwrap();
        // 用户自己终端里开的(没有 tab 标记)
        apply_event(&hook("UserPromptSubmit", "c", &repo), now).unwrap();

        forget_tab(&repo, &t1);
        let mut left: Vec<String> = sessions_for(&repo).into_iter().map(|s| s.session).collect();
        left.sort();
        assert_eq!(left, ["b", "c"]);
        std::fs::remove_dir_all(&repo).ok();
    }

    #[test]
    fn 看过了的等你回复退回空闲_等授权不动() {
        let repo = temp_repo("seen");
        let now = now_secs();
        let (t1, t2) = (new_tab_id(), new_tab_id());
        let mut idle = hook("Notification", "a", &repo);
        idle.tab = t1.clone();
        idle.message = IDLE_WAIT_MESSAGE.into();
        apply_event(&idle, now).unwrap();
        let mut perm = hook("Notification", "b", &repo);
        perm.tab = t2.clone();
        perm.message = "Claude needs your permission to use Bash".into();
        apply_event(&perm, now).unwrap();

        assert!(mark_seen(&repo, &t1), "看着的 tab 里「等你回复」被清掉");
        assert!(!mark_seen(&repo, &t2), "等授权看到了也还得你点,不动");
        let all = sessions_for(&repo);
        let a = all.iter().find(|s| s.session == "a").unwrap();
        assert_eq!((a.phase, a.updated_at), (AgentPhase::Idle, now), "不改 updated_at");
        assert_eq!(all.iter().find(|s| s.session == "b").unwrap().phase, AgentPhase::Waiting);
        assert!(!mark_seen(&repo, &t1), "已经空闲了不再写");
        std::fs::remove_dir_all(&repo).ok();
    }

    #[test]
    fn stop_failure_记下中断_只有用户再说话才清() {
        let repo = temp_repo("stop-failure");
        let now = now_secs();
        let mut a = hook("UserPromptSubmit", "a", &repo);
        a.prompt = "改登录".into();
        apply_event(&a, now).unwrap();
        // 额度用完:payload 只带类型,原文和恢复时间从会话记录末尾补
        let t = repo.join("s.jsonl");
        let rec = serde_json::json!({
            "type": "assistant", "timestamp": jiff::Timestamp::from_second(now).unwrap().to_string(),
            "isApiErrorMessage": true, "error": "rate_limit",
            "message": { "content": [{ "type": "text", "text": "You've hit your 5-hour limit · resets 5am (UTC)" }] }
        });
        std::fs::write(&t, format!("{rec}\n")).unwrap();
        let raw = serde_json::json!({
            "hook_event_name": "StopFailure", "session_id": "a", "cwd": repo, "transcript_path": t, "error": "rate_limit"
        });
        let ev = parse_hook_payload(&raw.to_string()).unwrap();
        let st = apply_event(&ev, now).unwrap().unwrap();
        assert_eq!(st.phase, AgentPhase::Error);
        let i = st.interruption.clone().unwrap();
        assert_eq!(i.kind, crate::interrupt::InterruptKind::UsageLimit);
        assert!(i.resets_at.is_some_and(|r| r > now && r <= now + 86_400));
        assert!(st.detail.contains("5-hour limit"));
        assert_eq!(st.prompt, "改登录", "prompt 留着");

        // 重启后接回(SessionStart)、Stop、空闲提醒:都不清,还是停着
        for e in ["SessionStart", "Stop"] {
            let st = apply_event(&hook(e, "a", &repo), now + 5).unwrap().unwrap();
            assert_eq!((st.phase, st.interruption.is_some()), (AgentPhase::Error, true), "{e}");
        }
        let mut idle = hook("Notification", "a", &repo);
        idle.message = IDLE_WAIT_MESSAGE.into();
        let st = apply_event(&idle, now + 60).unwrap().unwrap();
        assert_eq!((st.phase, st.interruption.is_some()), (AgentPhase::Error, true));
        assert!(sessions_for(&repo)[0].interruption.is_some(), "状态文件里带着");

        // 用户又说话了:清掉
        let st = apply_event(&hook("UserPromptSubmit", "a", &repo), now + 100).unwrap().unwrap();
        assert_eq!((st.phase, st.interruption.is_none()), (AgentPhase::Working, true));
        std::fs::remove_dir_all(&repo).ok();
    }

    /// 量一次 StopFailure 的处理耗时(`cargo test --release -p gtree-core --lib 量_stop_failure -- --ignored --nocapture`):
    /// 10MB 的会话记录,错误在末尾;hook 只带类型,要读末尾补全
    #[test]
    #[ignore]
    fn 量_stop_failure_耗时() {
        let repo = temp_repo("bench-sf");
        let t = repo.join("big.jsonl");
        let now = now_secs();
        let filler = format!("{{\"type\":\"user\",\"message\":{{\"content\":\"{}\"}}}}\n", "x".repeat(1000));
        let rec = serde_json::json!({
            "type": "assistant", "timestamp": jiff::Timestamp::from_second(now).unwrap().to_string(),
            "isApiErrorMessage": true, "error": "rate_limit",
            "message": { "content": [{ "type": "text", "text": "You've hit your weekly limit · resets Nov 22 at 5am (Asia/Shanghai)" }] }
        });
        std::fs::write(&t, filler.repeat(10_000) + &format!("{rec}\n")).unwrap();
        let raw = serde_json::json!({
            "hook_event_name": "StopFailure", "session_id": "a", "cwd": repo, "transcript_path": t, "error": "rate_limit"
        })
        .to_string();
        let stop = serde_json::json!({ "hook_event_name": "Stop", "session_id": "a", "cwd": repo }).to_string();
        let n = 200;
        let time = |raw: &str| {
            let start = std::time::Instant::now();
            for _ in 0..n {
                let ev = parse_hook_payload(raw).unwrap();
                apply_event(&ev, now).unwrap();
            }
            start.elapsed() / n
        };
        let _ = time(&raw);
        let sf = time(&raw);
        let st = time(&stop);
        let start = std::time::Instant::now();
        for _ in 0..n {
            let h = crate::interrupt::from_stop_failure(&serde_json::from_str(&raw).unwrap(), now);
            crate::interrupt::enrich(h, &t, now).unwrap();
        }
        let only = start.elapsed() / n;
        println!("StopFailure 整个 apply_event: {sf:?};Stop: {st:?};识别 + 读末尾补全: {only:?}");
        std::fs::remove_dir_all(&repo).ok();
    }

    #[test]
    fn 老状态文件没有中断字段照常读_没有中断时不写这个字段() {
        let old = r#"{"agent":"claude","session":"s","workdir":"/r","phase":"error","detail":"","prompt":"","turns":1,"started_at":0,"updated_at":0}"#;
        let st: AgentState = serde_json::from_str(old).unwrap();
        assert!(st.interruption.is_none());
        assert!(!serde_json::to_string(&st).unwrap().contains("interruption"));
    }

    #[test]
    fn 开它的gtree不在了就清掉() {
        let repo = temp_repo("dead-owner");
        let now = now_secs();
        // 一个刚退出的进程号,当作崩掉的 gtree
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        let mut a = hook("UserPromptSubmit", "orphan", &repo);
        a.tab = format!("{dead}-0");
        apply_event(&a, now).unwrap();
        let mut b = hook("UserPromptSubmit", "mine", &repo);
        b.tab = new_tab_id();
        apply_event(&b, now).unwrap();

        let left: Vec<String> = sessions_for(&repo).into_iter().map(|s| s.session).collect();
        assert_eq!(left, ["mine"]);
        std::fs::remove_dir_all(&repo).ok();
    }
}
