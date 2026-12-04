//! 交接(handoff)的「任务」:一件事不绑在某一个 agent 会话上(设计见 docs/handoff.md)。
//!
//! 这里只放纯数据和纯函数:任务 / 任务事件的类型、从会话记录**末尾**读 TODO 和最后一段回复、
//! 拼交接包([`brief`],≤ [`BRIEF_MAX`] 字节,不调模型、不花钱)。存储在 gtree-net 的账本(schema v5),
//! 编排在 gtree-net 的 `handoff.rs`。

use crate::interrupt::{InterruptKind, Interruption};
use serde_json::Value;
use std::path::Path;

/// 交接 / 帮手开出来的会话启动时带的环境变量:它属于哪个任务。hook 继承 agent 的环境,
/// `gtree agent-event` 读到就把会话挂到这个任务上(同 [`crate::agent::TAB_ENV`] 的取法)。
pub const TASK_ENV: &str = "GTREE_TASK";

/// 和 [`TASK_ENV`] 一起带:这个会话在任务里是什么身份。[`ROLE_ASSIST`] = 委派出去的帮手(在别的 worktree 帮忙,
/// 原 agent 照样在做):它挂到任务上,每一轮进时间线,但**不**成为「现在谁在做」,它说话 / 被迫停下也不改任务的状态。
/// 没有这个变量 = 接手方(交接开出来的,成为现在做这件事的人)。
pub const TASK_ROLE_ENV: &str = "GTREE_TASK_ROLE";

/// [`TASK_ROLE_ENV`] 的值:帮手。
pub const ROLE_ASSIST: &str = "assist";

/// 交接包上限(字节)。
pub const BRIEF_MAX: usize = 6 * 1024;

/// 读会话记录末尾的上限:TODO(TodoWrite / update_plan)和最后一段回复都在末尾附近。
pub const TAIL_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    /// 有人在做 / 停着等下一句
    Active,
    /// 被迫停下(额度、断网……),见 `interrupt_kind` / `resume_at`
    Interrupted,
    /// 做完了(目前只有显式标记;90 天没动静的任务清理时一并当作结束)
    Done,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Active => "active",
            TaskStatus::Interrupted => "interrupted",
            TaskStatus::Done => "done",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "interrupted" => TaskStatus::Interrupted,
            "done" => TaskStatus::Done,
            _ => TaskStatus::Active,
        }
    }
}

/// 时间线上的一条。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// 一个会话挂到任务上(新建任务的第一个会话、交接开出来的会话)
    Start,
    /// 一轮做完(Stop):detail 是结论的开头,checkpoint 是这一轮的检查点
    Turn,
    /// 交给了别的 agent:agent = 接手方,detail = 附言
    Handoff,
    /// 被迫停下:detail = 原文
    Interrupt,
    /// 停下之后用户又说话了,接着做
    Resume,
    Done,
    /// 委派了一个帮手(发起方记):agent = 帮手是哪个 agent,session = 发起的会话,detail = 「帮手的 worktree: 要它做的事」
    Delegate,
    /// 帮手的会话挂上来了(帮手的 SessionStart 带着 `GTREE_TASK` + `GTREE_TASK_ROLE=assist`):
    /// agent / session = 帮手,detail = 帮手所在的 worktree。之后它的每一轮照常记 turn
    Assist,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Start => "start",
            EventKind::Turn => "turn",
            EventKind::Handoff => "handoff",
            EventKind::Interrupt => "interrupt",
            EventKind::Resume => "resume",
            EventKind::Done => "done",
            EventKind::Delegate => "delegate",
            EventKind::Assist => "assist",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "turn" => EventKind::Turn,
            "handoff" => EventKind::Handoff,
            "interrupt" => EventKind::Interrupt,
            "resume" => EventKind::Resume,
            "done" => EventKind::Done,
            "delegate" => EventKind::Delegate,
            "assist" => EventKind::Assist,
            // 认不出的(更新的版本写的)按 start 读:时间线上多一条「开始」,不出错
            _ => EventKind::Start,
        }
    }
}

/// `InterruptKind` ↔ 账本里存的字符串(和状态文件里的 serde 写法一致)。
pub fn interrupt_kind_str(k: InterruptKind) -> &'static str {
    match k {
        InterruptKind::UsageLimit => "usage_limit",
        InterruptKind::RateLimited => "rate_limited",
        InterruptKind::Network => "network",
        InterruptKind::AuthExpired => "auth_expired",
        InterruptKind::AccountUnavailable => "account_unavailable",
        InterruptKind::ContextTooLong => "context_too_long",
        InterruptKind::Other => "other",
    }
}

pub fn parse_interrupt_kind(s: &str) -> Option<InterruptKind> {
    Some(match s {
        "usage_limit" => InterruptKind::UsageLimit,
        "rate_limited" => InterruptKind::RateLimited,
        "network" => InterruptKind::Network,
        "auth_expired" => InterruptKind::AuthExpired,
        "account_unavailable" => InterruptKind::AccountUnavailable,
        "context_too_long" => InterruptKind::ContextTooLong,
        "other" => InterruptKind::Other,
        _ => return None,
    })
}

/// 一个任务(账本 `tasks` 表的一行)。
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub id: i64,
    pub workdir: std::path::PathBuf,
    /// 第一句真人提问
    pub goal: String,
    pub status: TaskStatus,
    /// 现在谁在做(`claude` / `codex` …)
    pub owner_agent: String,
    /// 现在谁在做(会话 id;交接刚批准、新会话还没起来时为空)
    pub owner_session: String,
    pub created: i64,
    pub updated: i64,
    /// 被迫停下时的原因(见 [`interrupt_kind_str`]),没停为 None
    pub interrupt_kind: Option<InterruptKind>,
    /// 几点恢复(unix 秒),0 = 不知道
    pub resume_at: i64,
    /// 现在那个会话的记录文件(拼交接包时读末尾)
    pub transcript: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskEvent {
    pub id: i64,
    pub task_id: i64,
    pub ts: i64,
    pub kind: EventKind,
    pub agent: String,
    pub session: String,
    pub detail: String,
    pub checkpoint: String,
}

// ── 会话记录末尾:TODO、最后一段回复 ─────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoItem {
    pub text: String,
    pub done: bool,
    pub in_progress: bool,
}

/// 从会话记录末尾读出来的东西。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TranscriptTail {
    /// 最新的 TODO 列表(Claude 的 TodoWrite、Codex 的 update_plan);末尾没有就是 None
    pub todos: Option<Vec<TodoItem>>,
    /// 最后一段**正常**回复(跳过 API 错误记录 —— 中断那一轮没有 Stop,turns 里缺它,只能从这里拿)
    pub last_reply: Option<String>,
}

/// 读文件末尾最多 `max` 字节(第一行可能被截断,解析时会被跳过)。
pub fn read_tail(path: &Path, max: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.take(max).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// 会话记录末尾 [`TAIL_BYTES`] 里的 TODO 和最后一段回复。读不到返回空。
pub fn scan_transcript(path: &Path) -> TranscriptTail {
    if path.as_os_str().is_empty() {
        return TranscriptTail::default();
    }
    read_tail(path, TAIL_BYTES).map(|t| scan_tail(&t)).unwrap_or_default()
}

/// [`scan_transcript`] 的纯函数部分。从后往前,两样都找到就停。
pub fn scan_tail(text: &str) -> TranscriptTail {
    let mut out = TranscriptTail::default();
    for line in text.lines().rev() {
        if out.todos.is_some() && out.last_reply.is_some() {
            break;
        }
        // 先用便宜的子串判断挡掉绝大多数行(工具输出、元数据),不逐行解析 JSON
        let maybe_todo = out.todos.is_none() && (line.contains("\"TodoWrite\"") || line.contains("update_plan"));
        let maybe_reply = out.last_reply.is_none()
            && !line.contains("\"isApiErrorMessage\":true")
            && (line.contains("\"type\":\"assistant\"") || line.contains("\"agent_message\""));
        if !maybe_todo && !maybe_reply {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if maybe_todo {
            if let Some(t) = todos_of(&v) {
                out.todos = Some(t);
                continue;
            }
        }
        if maybe_reply {
            out.last_reply = reply_of(&v);
        }
    }
    out
}

fn todos_of(v: &Value) -> Option<Vec<TodoItem>> {
    // Claude Code:assistant 消息里的 tool_use { name: TodoWrite, input: { todos: [{content, status, activeForm}] } }
    if let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) {
        for b in blocks.iter().rev() {
            if b.get("type").and_then(Value::as_str) == Some("tool_use") && b.get("name").and_then(Value::as_str) == Some("TodoWrite") {
                let list = b.pointer("/input/todos").and_then(Value::as_array)?;
                return Some(list.iter().filter_map(|t| item(t, "content")).collect());
            }
        }
    }
    // Codex:response_item { type: function_call, name: update_plan, arguments: "{\"plan\":[{step, status}]}" }
    let p = v.get("payload").unwrap_or(v);
    if p.get("name").and_then(Value::as_str) == Some("update_plan") {
        let args: Value = match p.get("arguments") {
            Some(Value::String(s)) => serde_json::from_str(s).ok()?,
            Some(a) => a.clone(),
            None => return None,
        };
        let list = args.get("plan").and_then(Value::as_array)?;
        return Some(list.iter().filter_map(|t| item(t, "step")).collect());
    }
    None
}

fn item(t: &Value, key: &str) -> Option<TodoItem> {
    let text = t.get(key).and_then(Value::as_str)?.trim().to_string();
    let status = t.get("status").and_then(Value::as_str).unwrap_or("");
    Some(TodoItem { text, done: status == "completed", in_progress: status == "in_progress" })
}

fn reply_of(v: &Value) -> Option<String> {
    if v.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    // Codex rollout:event_msg { type: agent_message, message }
    if let Some(p) = v.get("payload").filter(|p| p.get("type").and_then(Value::as_str) == Some("agent_message")) {
        return p.get("message").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    }
    crate::hook_adapter::ALL_ADAPTERS.iter().find_map(|a| a.extract_transcript_reply(v))
}

// ── 交接包 ─────────────────────────────────────────────────────────

/// 为什么换人。
#[derive(Debug, Clone, PartialEq)]
pub enum Reason {
    /// 上一位被迫停下
    Interrupted(Interruption),
    /// 上一位自己要交出去(MCP 调了 handoff),用户同意了
    Requested,
    /// 用户自己点 / 敲命令
    User,
}

/// 拼交接包要的数据(gtree-net 从账本 / 会话记录 / git 取好交进来)。
#[derive(Debug, Clone, Default)]
pub struct BriefInput {
    pub task_id: i64,
    /// 上一位的显示名(Claude Code / Codex …)
    pub from_agent: String,
    pub reason: Option<Reason>,
    pub goal: String,
    /// 后来追加的真人提问(时间正序,不含目标那句)
    pub later_prompts: Vec<String>,
    /// 最近几轮的 (提问, 结论),时间正序
    pub recent_turns: Vec<(String, String)>,
    /// 更早的轮数(只写条数)
    pub earlier_turns: usize,
    pub todos: Option<Vec<TodoItem>>,
    /// `git diff --stat` 的输出(已截好)
    pub diff_stat: String,
    /// 没提交的文件数
    pub dirty_files: usize,
    pub checkpoint: String,
    /// 最后在做什么(中断前最后一段回复 / 最后一轮的结论)
    pub last_doing: String,
    /// 用户或上一位 agent 的附言
    pub note: String,
    /// 英文(`gtree_net::tr` 的同一判断:中文界面中文,其余英文)
    pub en: bool,
}

/// 「5:00」「11-22 05:00」:恢复时间给人看的写法(本机时区)。
pub fn clock(ts: i64, now: i64) -> String {
    let tz = jiff::tz::TimeZone::system();
    let Ok(t) = jiff::Timestamp::from_second(ts) else { return String::new() };
    let z = t.to_zoned(tz.clone());
    let same_day = jiff::Timestamp::from_second(now).map(|n| n.to_zoned(tz).date() == z.date()).unwrap_or(false);
    if same_day || (ts - now).abs() < 20 * 3600 {
        z.strftime("%H:%M").to_string()
    } else {
        z.strftime("%m-%d %H:%M").to_string()
    }
}

/// 被迫停下的原因,写进交接包开头那句(中 / 英)。
fn reason_phrase(i: &Interruption, now: i64, en: bool) -> String {
    let at = i.resets_at.map(|t| clock(t, now)).filter(|s| !s.is_empty());
    match (i.kind, en) {
        (InterruptKind::UsageLimit, false) => match at {
            Some(t) => format!("它额度用完了({t} 恢复)"),
            None => "它额度用完了".into(),
        },
        (InterruptKind::UsageLimit, true) => match at {
            Some(t) => format!("and ran out of usage (resets {t})"),
            None => "and ran out of usage".into(),
        },
        (InterruptKind::Network, false) => "它断网了".into(),
        (InterruptKind::Network, true) => "and lost its network connection".into(),
        (InterruptKind::AuthExpired, false) => "它的登录过期了".into(),
        (InterruptKind::AuthExpired, true) => "and its sign-in expired".into(),
        (InterruptKind::AccountUnavailable, false) => "它的账号暂时用不了".into(),
        (InterruptKind::AccountUnavailable, true) => "and its account became unavailable".into(),
        (InterruptKind::ContextTooLong, false) => "它的对话太长了".into(),
        (InterruptKind::ContextTooLong, true) => "and its conversation got too long".into(),
        (_, false) => "它那边出错停下了".into(),
        (_, true) => "and stopped on an error".into(),
    }
}

/// 交接包开头那句(产品评审定稿的文案,2026-11-30)。
pub fn intro(from: &str, reason: Option<&Reason>, now: i64, en: bool) -> String {
    let from = if from.is_empty() { if en { "another agent" } else { "另一个 agent" } } else { from };
    match (reason, en) {
        (Some(Reason::Interrupted(i)), false) => {
            format!("【gtree 转交】这件事原来由 {from} 在做,{},用户让你接着做。下面是它做到的地方:", reason_phrase(i, now, false))
        }
        (Some(Reason::Interrupted(i)), true) => format!(
            "[Handed over by gtree] {from} was working on this {}. The user asked you to continue. Here's where it left off:",
            reason_phrase(i, now, true)
        ),
        (Some(Reason::Requested), false) => format!("【gtree 转交】这件事原来由 {from} 在做,它主动交给你,用户同意了。下面是它做到的地方:"),
        (Some(Reason::Requested), true) => {
            format!("[Handed over by gtree] {from} was working on this; it handed this to you and the user agreed. Here's where it left off:")
        }
        (_, false) => format!("【gtree 转交】这件事原来由 {from} 在做,用户让你接着做。下面是它做到的地方:"),
        (_, true) => format!("[Handed over by gtree] {from} was working on this. The user asked you to continue. Here's where it left off:"),
    }
}

/// 按字符截断到不超过 `max` 字节,截了就补「…」。
pub fn clip_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let ell = "…";
    if max <= ell.len() {
        return String::new();
    }
    let mut end = max - ell.len();
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ell}", &s[..end])
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 拼交接包:接手方的第一句话。**≤ [`BRIEF_MAX`] 字节**,有什么用什么(没有的段落省略)。
///
/// 开头、目标、「要更多细节」和附言必有(各自有上限);中间几段按重要程度分剩下的预算:
/// 最后在做 > TODO > 现场 > 后来的要求 > 进展,预算用完的段落截短或省略。显示顺序照 handoff.md 第五节。
pub fn brief(b: &BriefInput, now: i64) -> String {
    let en = b.en;
    let l = |zh: &'static str, e: &'static str| if en { e } else { zh };
    let head = format!(
        "{}\n{}{}",
        intro(&b.from_agent, b.reason.as_ref(), now, en),
        l("目标:", "Goal: "),
        clip_bytes(b.goal.trim(), 700)
    );
    let mut tail = if en {
        format!(
            "For more detail: call gtree's MCP tool task(id={}) for the full timeline (gtree task #{}); history / recall work as usual.",
            b.task_id, b.task_id
        )
    } else {
        format!("要更多细节:调 gtree 的 MCP 工具 task(id={}) 看完整时间线(gtree 任务 #{});history / recall 照常能用。", b.task_id, b.task_id)
    };
    if !b.note.trim().is_empty() {
        tail.push_str(&format!("\n{}{}", l("附言:", "Note: "), clip_bytes(b.note.trim(), 900)));
    }

    // 中间各段的原文(尚未按预算截)
    let later = if b.later_prompts.is_empty() {
        String::new()
    } else {
        let n = b.later_prompts.len();
        let shown: Vec<String> = b.later_prompts.iter().rev().take(8).rev().map(|p| format!("- {}", clip_bytes(&one_line(p), 240))).collect();
        let more = if n > 8 { if en { format!(" ({} earlier not shown)", n - 8) } else { format!("(更早的 {} 条没列)", n - 8) } } else { String::new() };
        format!("{}{more}\n{}", l("后来的要求:", "Later requests:"), shown.join("\n"))
    };
    let progress = if b.recent_turns.is_empty() {
        String::new()
    } else {
        let mut s = l("进展:", "Progress:").to_string();
        if b.earlier_turns > 0 {
            s.push_str(&if en { format!(" ({} earlier turns not shown)", b.earlier_turns) } else { format!("(更早还有 {} 轮)", b.earlier_turns) });
        }
        for (p, sum) in &b.recent_turns {
            let p = clip_bytes(&one_line(p), 160);
            let sum = clip_bytes(&one_line(sum), 600);
            s.push_str(&format!("\n- {}{p}\n  → {sum}", l("问:", "Asked: ")));
        }
        s
    };
    let todo = match &b.todos {
        Some(t) if !t.is_empty() => {
            let done = t.iter().filter(|i| i.done).count();
            let mut s = if en { format!("TODO ({done}/{} done):", t.len()) } else { format!("TODO(完成 {done}/{}):", t.len()) };
            for i in t {
                let mark = if i.done { "[x]" } else if i.in_progress { "[~]" } else { "[ ]" };
                s.push_str(&format!("\n{mark} {}", clip_bytes(&one_line(&i.text), 160)));
            }
            s
        }
        _ => String::new(),
    };
    let scene = {
        let mut parts = Vec::new();
        if !b.diff_stat.trim().is_empty() {
            parts.push(if en {
                format!("uncommitted changes ({} files):\n{}", b.dirty_files, b.diff_stat.trim_end())
            } else {
                format!("没提交的改动({} 个文件):\n{}", b.dirty_files, b.diff_stat.trim_end())
            });
        } else if b.dirty_files > 0 {
            parts.push(if en { format!("{} uncommitted files", b.dirty_files) } else { format!("{} 个文件没提交", b.dirty_files) });
        }
        if !b.checkpoint.is_empty() {
            let ck = &b.checkpoint[..b.checkpoint.len().min(10)];
            parts.push(if en { format!("latest checkpoint {ck} (`git diff HEAD {ck}`)") } else { format!("最近检查点 {ck}(`git diff HEAD {ck}` 看)") });
        }
        if parts.is_empty() { String::new() } else { format!("{}{}", l("现场:", "Working tree: "), parts.join("\n")) }
    };
    // 最后在做 = 最后一轮的结论(没被打断、或者打断前那段就是上一轮的结尾)时不重复写
    let dup = b.recent_turns.last().is_some_and(|(_, s)| one_line(s) == one_line(&b.last_doing));
    let last = if b.last_doing.trim().is_empty() || dup { String::new() } else { format!("{}{}", l("最后在做:", "Last working on: "), b.last_doing.trim()) };

    // 预算:总上限减去必有的头尾和段间换行
    let sep = 2; // 段与段之间 "\n\n"
    let mut budget = BRIEF_MAX.saturating_sub(head.len() + tail.len() + sep * 7);
    let mut take = |s: &str, cap: usize| -> String {
        if s.is_empty() || budget < 40 {
            return String::new();
        }
        let out = clip_bytes(s, cap.min(budget));
        budget -= out.len();
        out
    };
    // 按重要程度分预算
    let last = take(&last, 1500);
    let todo = take(&todo, 1200);
    let scene = take(&scene, 1000);
    let later = take(&later, 1100);
    let progress = take(&progress, 2400);
    let parts: Vec<&str> = [head.as_str(), later.as_str(), progress.as_str(), todo.as_str(), scene.as_str(), last.as_str(), tail.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let out = parts.join("\n\n");
    // 兜底(按上面的预算不会超)
    clip_bytes(&out, BRIEF_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(kind: InterruptKind, resets: Option<i64>) -> Interruption {
        Interruption { kind, message: "You've hit your limit".into(), resets_at: resets, at: 1000 }
    }

    #[test]
    fn scan_tail_找到最后的_todo_和正常回复_跳过_api_错误() {
        let lines = [
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"TodoWrite","input":{"todos":[{"content":"旧","status":"pending"}]}}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"早的回复"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"TodoWrite","input":{"todos":[{"content":"改登录","status":"completed"},{"content":"写测试","status":"in_progress"},{"content":"更新文档","status":"pending"}]}}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"正在写 auth 的测试,还差刷新 token 那条"}]}}"#,
            r#"{"type":"assistant","isApiErrorMessage":true,"error":"rate_limit","message":{"content":[{"type":"text","text":"You've hit your limit · resets 5am"}]}}"#,
            r#"{"type":"cost-state"}"#,
        ];
        let t = scan_tail(&lines.join("\n"));
        let todos = t.todos.unwrap();
        assert_eq!(todos.len(), 3);
        assert!(todos[0].done && todos[1].in_progress && !todos[2].done);
        assert_eq!(t.last_reply.as_deref(), Some("正在写 auth 的测试,还差刷新 token 那条"));
    }

    #[test]
    fn scan_tail_认_codex_的_update_plan_和_agent_message() {
        let lines = [
            r#"{"type":"response_item","payload":{"type":"function_call","name":"update_plan","arguments":"{\"plan\":[{\"step\":\"读代码\",\"status\":\"completed\"},{\"step\":\"改\",\"status\":\"pending\"}]}"}}"#,
            r#"{"type":"event_msg","payload":{"type":"agent_message","message":"改好了一半"}}"#,
        ];
        let t = scan_tail(&lines.join("\n"));
        assert_eq!(t.todos.unwrap().len(), 2);
        assert_eq!(t.last_reply.as_deref(), Some("改好了一半"));
        assert_eq!(scan_tail("garbage\n{}"), TranscriptTail::default());
    }

    fn input(en: bool) -> BriefInput {
        BriefInput {
            task_id: 42,
            from_agent: "Claude Code".into(),
            reason: Some(Reason::Interrupted(int(InterruptKind::UsageLimit, Some(1000 + 3600)))),
            goal: "把登录改成 OAuth".into(),
            later_prompts: vec!["顺便补测试".into()],
            recent_turns: vec![("把登录改成 OAuth".into(), "改好了 auth.rs".into())],
            earlier_turns: 3,
            todos: Some(vec![TodoItem { text: "写测试".into(), done: false, in_progress: true }]),
            diff_stat: " src/auth.rs | 10 +++++-----\n 1 file changed".into(),
            dirty_files: 1,
            checkpoint: "abcdef1234567".into(),
            last_doing: "正在写刷新 token 的测试".into(),
            note: "注意别动 db 层".into(),
            en,
        }
    }

    #[test]
    fn brief_各段都在_中英两份() {
        let zh = brief(&input(false), 1000);
        for s in ["【gtree 转交】", "Claude Code", "额度用完", "恢复", "目标:把登录改成 OAuth", "后来的要求", "顺便补测试", "进展", "更早还有 3 轮", "TODO", "[~] 写测试", "现场", "abcdef1234", "最后在做:正在写刷新 token 的测试", "task(id=42)", "#42", "附言:注意别动 db 层"] {
            assert!(zh.contains(s), "缺 {s}:\n{zh}");
        }
        let en = brief(&input(true), 1000);
        for s in ["[Handed over by gtree]", "ran out of usage (resets", "Goal:", "Later requests", "Progress", "TODO (0/1 done)", "Last working on", "task(id=42)", "Note:"] {
            assert!(en.contains(s), "missing {s}:\n{en}");
        }
    }

    #[test]
    fn brief_有上限_最后在做和附言不被挤掉() {
        let mut b = input(false);
        let big = "很长的一段话".repeat(2000);
        b.goal = big.clone();
        b.later_prompts = (0..50).map(|i| format!("{i} {big}")).collect();
        b.recent_turns = (0..20).map(|i| (format!("问 {i}"), big.clone())).collect();
        b.todos = Some((0..200).map(|i| TodoItem { text: format!("{i} {big}"), done: false, in_progress: false }).collect());
        b.diff_stat = big.clone();
        b.last_doing = format!("最后在做的事 {big}");
        let s = brief(&b, 1000);
        assert!(s.len() <= BRIEF_MAX, "{}", s.len());
        assert!(s.contains("最后在做:最后在做的事"));
        assert!(s.contains("附言:注意别动 db 层"));
        assert!(s.contains("task(id=42)"));
    }

    #[test]
    fn brief_没什么数据时也成立() {
        let b = BriefInput { task_id: 7, goal: "修 bug".into(), en: false, ..Default::default() };
        let s = brief(&b, 0);
        assert!(s.starts_with("【gtree 转交】这件事原来由 另一个 agent 在做,用户让你接着做。"));
        assert!(!s.contains("TODO") && !s.contains("现场"));
        let r = intro("Claude Code", Some(&Reason::Requested), 0, true);
        assert!(r.contains("it handed this to you and the user agreed"));
    }

    #[test]
    fn clip_bytes_不切坏字符() {
        let s = "中文中文";
        for n in 0..=12 {
            let c = clip_bytes(s, n);
            assert!(c.len() <= n.max(0));
        }
        assert_eq!(clip_bytes("abc", 3), "abc");
    }

    #[test]
    fn kinds_roundtrip() {
        for k in [EventKind::Start, EventKind::Turn, EventKind::Handoff, EventKind::Interrupt, EventKind::Resume, EventKind::Done, EventKind::Delegate, EventKind::Assist] {
            assert_eq!(EventKind::parse(k.as_str()), k);
        }
        assert_eq!(EventKind::parse("将来的新种类"), EventKind::Start);
        for k in [InterruptKind::UsageLimit, InterruptKind::Network, InterruptKind::Other, InterruptKind::ContextTooLong] {
            assert_eq!(parse_interrupt_kind(interrupt_kind_str(k)), Some(k));
        }
    }
}
