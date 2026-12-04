//! 改文件前的撞车提醒(PreToolUse 的 Edit / Write 类,`gtree edit-guard`)。
//!
//! 同一个 worktree 里开着两个会话时,它们共用一个目录、没有 git 隔离:改同一个文件会**当场互相覆盖**,
//! 连合并冲突都不会有。跨 worktree 的重叠对 agent 没什么用(合并时 git 会说),这才是它必须在动手前
//! 一刻知道的。做法:每次改文件记一笔(`agent-event` 里调 [`record`]),改之前查同一个 worktree 里
//! 别的**还活着**的会话有没有在「我上次改它之后」改过它 —— 我在它之后已经改过,说明我已经看过最新的,
//! 不再重复提醒。只提醒,不拦(hook 输出 `additionalContext`,不带 `permissionDecision`)。
//!
//! 光提醒不够,撞上了得能商量(B9):agent 用 MCP `tell` 给对方**本人**留话(账本往来表,action = tell),
//! 这里负责送到 —— 对方下次改文件 / 跑 Bash、用户下次跟它说话时塞进 `additionalContext`;它正要结束
//! 这一轮而有没看的话,拦一下(Stop 的 `decision: block`)让它先看完。另外两件也在这里:
//! - Bash 里改的文件(sed / python / 重定向)工具入参里看不出来:开跑前记时间,跑完把这段时间里
//!   修改时间变了的未提交文件记到这个会话名下;
//! - Bash 输出里有报错、且提到别的活会话刚改过的文件 → 告诉它「这是别人改到一半的,先通知对方」。

use std::path::{Path, PathBuf};

use crate::ledger::{Ledger, Link, LinkAction, LinkStatus, NewLink};

/// 只看这么久(秒)以内别人的改动;更早的,对方多半已经做完、我也早该读过新内容了。
pub const WINDOW_SECS: i64 = 30 * 60;

/// 这次工具调用改的是哪些文件:(worktree 根, 相对路径)。
/// 通过 `gtree_core::hook_adapter` 提取各家改文件工具的原始路径,再统一归属到 worktree。
pub fn edited_files(tool_name: &str, tool_input: &serde_json::Value, cwd: &Path) -> Vec<(PathBuf, String)> {
    let mut raws: Vec<String> = Vec::new();
    for adapter in gtree_core::hook_adapter::ALL_ADAPTERS {
        let got = adapter.extract_edited_files(tool_name, tool_input);
        if !got.is_empty() {
            raws = got;
            break;
        }
    }
    raws.iter().filter_map(|raw| locate(raw, cwd)).collect()
}

/// 一个文件路径落在哪个 worktree 里:(worktree 根, 相对路径)。
fn locate(raw: &str, cwd: &Path) -> Option<(PathBuf, String)> {
    let file = if Path::new(raw).is_absolute() { PathBuf::from(raw) } else { cwd.join(raw) };
    // 新建的文件还不存在:按它所在的目录找工作区
    let probe = file.parent().unwrap_or(&file);
    let workdir = crate::look::workdir_of(probe)?;
    let wd = std::fs::canonicalize(&workdir).unwrap_or(workdir.clone());
    let abs = match std::fs::canonicalize(&file) {
        Ok(p) => p,
        Err(_) => std::fs::canonicalize(probe).ok()?.join(file.file_name()?),
    };
    let rel = abs.strip_prefix(&wd).ok()?.to_string_lossy().to_string();
    (!rel.is_empty()).then_some((workdir, rel))
}

/// 记一次改文件。
pub fn record(ledger: &Ledger, session: &str, workdir: &Path, rel: &str, now: i64) {
    if !session.is_empty() {
        let _ = ledger.record_edit(now, session, workdir, rel);
    }
}

/// 要不要提醒、提醒什么。`alive(session)` 返回那个会话还活着时它在做什么(活着但不知道在做什么就是空串),
/// 已经结束的返回 None。
pub fn check(
    ledger: &Ledger,
    session: &str,
    workdir: &Path,
    rel: &str,
    now: i64,
    alive: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    // 自己这一次的记录可能已经先写进去了(两个 hook 并行跑),只看这一秒之前的
    let mine = ledger.last_edit_by(session, workdir, rel, now).ok().flatten().unwrap_or(0);
    let others: Vec<(String, i64, String)> = ledger
        .recent_edits_by_others(workdir, rel, session, now - WINDOW_SECS)
        .ok()?
        .into_iter()
        .filter(|(_, ts)| *ts > mine)
        .filter_map(|(s, ts)| alive(&s).map(|doing| (s, ts, doing)))
        .collect();
    let (sid, ts, doing) = others.first()?;
    let mins = ((now - ts) / 60).max(0);
    if crate::en() {
        let when = if mins == 0 { "just now".to_string() } else { format!("{mins} min ago") };
        let who = if others.len() > 1 { format!("{} other sessions in this same worktree", others.len()) } else { "another session in this same worktree".to_string() };
        let doing = if doing.is_empty() { String::new() } else { format!(" (it's working on: \"{doing}\")") };
        return Some(format!(
            "[gtree] Heads up: {rel} was edited {when} by {who}{doing}, session id {id}. You share the same directory with no git isolation — \
             what you have in context may be stale, and editing it as-is would overwrite its changes. Re-read the file before editing; if you're \
             both changing the same spot, use gtree's tell tool (to = {id}) to agree on who goes first and who waits — it will see your message \
             the next time it runs a tool.",
            id = short(sid),
        ));
    }
    let when = if mins == 0 { "刚刚".to_string() } else { format!("{mins} 分钟前") };
    let who = if others.len() > 1 { format!("同一个工作区里另外 {} 个会话", others.len()) } else { "同一个工作区里的另一个会话".to_string() };
    let doing = if doing.is_empty() { String::new() } else { format!("(它在做:「{doing}」)") };
    Some(format!(
        "[gtree] 注意:{rel} {when}被{who}改过{doing},会话 id {id}。你们共用同一个目录、没有 git 隔离 —— \
         你手上的内容可能已经过期,照旧改会覆盖它的改动。改之前先重新读一遍这个文件;如果你们要改的是同一处,\
         用 gtree 的 tell 工具(to = {id})跟它商量谁先改、谁等对方做完 —— 对方会在它下一次跑工具时看到。",
        id = short(sid),
    ))
}

/// gtree 代发的自动通知(「X 这一轮做完了」)的开头。这类话只送不拦 Stop,也不算「商量过」。
/// 按发出时的语言写成中文或英文(见 [`auto_prefix`]);认的时候两种都认([`is_auto`]、`Ledger::tell_peers`)——
/// 账本里可能留着切换语言之前写的。
pub const AUTO_PREFIX: &str = "[自动]";
/// 英文版的 [`AUTO_PREFIX`]。
pub const AUTO_PREFIX_EN: &str = "[auto]";

/// 当前语言下自动通知的开头。
pub fn auto_prefix() -> &'static str {
    crate::tr(AUTO_PREFIX, AUTO_PREFIX_EN)
}

/// 是不是 gtree 代发的自动通知(中英两种开头都认)。
pub fn is_auto(question: &str) -> bool {
    question.starts_with(AUTO_PREFIX) || question.starts_with(AUTO_PREFIX_EN)
}

/// 会话 id 的短写(前 8 位),agent 之间互相称呼用。
pub fn short(session: &str) -> &str {
    &session[..session.len().min(8)]
}

/// hook 的输出:有话说就是 `additionalContext`,没有就是 `{}`。
pub fn hook_output(context: Option<String>) -> String {
    event_output("PreToolUse", context)
}

/// 按事件给出 hook 要的 JSON。Stop 用 `decision: block` 让它先别停(`reason` 就是要它看的话)。
pub fn event_output(event: &str, context: Option<String>) -> String {
    match (event, context) {
        (_, None) => "{}".to_string(),
        ("Stop", Some(c)) => serde_json::json!({ "decision": "block", "reason": c }).to_string(),
        (ev, Some(c)) => serde_json::json!({
            "hookSpecificOutput": { "hookEventName": ev, "additionalContext": c }
        })
        .to_string(),
    }
}

/// PreToolUse 请用户确认这次工具调用:Claude Code 弹它自己的确认框、显示原因,用户允许就照常执行。
/// 比 `deny` 好:不显示成红色的「hook error」,也不用 AI 被拒后再试一次。
pub fn ask_output(reason: &str) -> String {
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "ask",
            "permissionDecisionReason": reason
        }
    })
    .to_string()
}

/// PreToolUse 拦下这次工具调用、把原因交给 AI(不问用户)。只用在「AI 换个做法就行」的事上。
pub fn deny_output(reason: &str) -> String {
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason
        }
    })
    .to_string()
}

/// 这条命令要 `git worktree add`、那个仓库有空闲的 worktree:返回拦下的原因。
/// 同一个会话对同一个仓库只拦一次 —— AI 看过列表还坚持新建(都不合适),第二次放行。
fn worktree_add_check(session: &str, command: &str, cwd: &Path) -> Option<String> {
    if !command.contains("worktree") {
        return None;
    }
    let repo = crate::look::worktree_add_target(command, cwd)?;
    let common = gix::discover(&repo).ok()?.common_dir().to_path_buf();
    let common = std::fs::canonicalize(&common).unwrap_or(common);
    let mark = PathBuf::from(std::env::var_os("HOME")?).join(".gtree").join("worktree-nudged").join(format!(
        "{}-{:016x}",
        short(session),
        {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            common.hash(&mut h);
            h.finish()
        }
    ));
    if mark.exists() {
        return None;
    }
    let note = crate::look::worktree_add_note(&repo)?;
    let _ = std::fs::create_dir_all(mark.parent()?);
    let _ = std::fs::write(&mark, "");
    Some(note)
}

/// 同一个 worktree 里还活着的会话(含自己)。
fn live_sessions(workdir: &Path) -> Vec<gtree_core::agent::AgentState> {
    let Some(common) = gix::open(workdir).ok().map(|r| r.common_dir().to_path_buf()) else { return Vec::new() };
    gtree_core::agent::load_sessions(&common)
        .into_iter()
        .filter(|st| crate::look::same_path(&st.workdir, workdir))
        .collect()
}

fn doing_of(st: &gtree_core::agent::AgentState) -> String {
    if st.prompt.trim().is_empty() { String::new() } else { one_line(&st.prompt, 40) }
}

/// `gtree edit-guard` 的全部:经 [`gtree_core::hook_adapter`] 解码入参、执行统一业务逻辑、再编码回本家协议 JSON。
pub fn run(raw: &str, now: i64) -> String {
    run_for(raw, now, None)
}

/// 按指定 agent(可选)对应的适配器执行 `edit-guard`。
pub fn run_for(raw: &str, now: i64, agent: Option<&str>) -> String {
    run_with(raw, now, agent, None)
}

/// 同 [`run_for`],`event` 是 hook 脚本带来的事件名(`--event`):payload 解析不了、里面没有事件名时,
/// 照它输出该 agent、该事件下合格的放行响应(Antigravity 的 PreToolUse 是 `{"decision":"allow"}`,不是 `{}`)。
pub fn run_with(raw: &str, now: i64, agent: Option<&str>, event: Option<&str>) -> String {
    use gtree_core::hook_adapter::{adapter_for, resolve_adapter, HookReply};
    let hint = event.unwrap_or("");
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return adapter_for(agent.unwrap_or("")).pass_response(hint).to_string();
    };
    let adapter = resolve_adapter(agent, &v);
    let mut ev = adapter.decode(&v);
    if ev.event.is_empty() {
        ev.event = hint.to_string();
    }
    if crate::ask::inside_fork() || ev.session_id.is_empty() {
        return adapter.encode(&ev.event, HookReply::Pass).to_string();
    }
    // shell 命令只为一件事拦:要新建 worktree,而那个仓库里有空闲的可以复用。其余命令什么都不做(每条命令都会调到这里,要快)
    if ev.event == "PreToolUse" && adapter.is_shell_tool(&ev.tool_name) {
        let cmd = adapter.extract_shell_command(&ev.tool_input);
        let reply = match worktree_add_check(&ev.session_id, cmd, &ev.cwd) {
            Some(r) => HookReply::Deny(r),
            None => HookReply::Pass,
        };
        return adapter.encode(&ev.event, reply).to_string();
    }
    // 要请用户确认这次改动时的原因(和队友改到了同一处)
    let mut deny: Option<String> = None;
    let ctx = (|| {
        let ledger = Ledger::open_default().ok()?;
        let mut parts: Vec<String> = Vec::new();
        match ev.event.as_str() {
            // 取队友留言原文:弹确认框,写明谁、多少字、开头几个字
            "PreToolUse" if ev.tool_name == "mcp__gtree__read_message" => {
                let id = ev.tool_input.get("id").and_then(|v| v.as_str()).unwrap_or_default();
                let wd = crate::look::workdir_of(&ev.cwd).unwrap_or_else(|| ev.cwd.clone());
                let text = crate::team::message_preview(&wd, id).unwrap_or_else(|| {
                    if crate::en() { format!("No unread message with id {id}") } else { format!("没有编号为 {id} 的待看留言") }
                });
                // 用户点「允许」后 read_message 才会跑:先发一张一次性票据给它核对
                crate::team::issue_read_ticket(id, now);
                deny = Some(text);
                return None;
            }
            "PreToolUse" => {
                for (workdir, rel) in edited_files(&ev.tool_name, &ev.tool_input, &ev.cwd) {
                    let sessions = live_sessions(&workdir);
                    let alive = |s: &str| sessions.iter().find(|st| st.session == s).map(doing_of);
                    parts.extend(check(&ledger, &ev.session_id, &workdir, &rel, now, alive));
                    // 队友(别的电脑上)也在改这个文件、还没推送(队友可见开着才有缓存)。
                    // 改到同一处的:拦下这次改动(立刻返回 deny + 原因,不在 hook 里等人)
                    if let Some(n) = crate::team::agent_notice(&workdir, &rel, &ev.tool_input, &ev.session_id, now) {
                        if n.block {
                            // 同一处:请用户在 Claude Code 自己的确认框里拍板(允许就直接改,不用 AI 再试一次);
                            // 给 AI 的那段排进它的留言箱,下一次跑工具时看到
                            let _ = ledger.start_link(
                                LinkAction::Tell,
                                LinkStatus::Pending,
                                &NewLink {
                                    from_session: format!("{TEAM_FROM}gtree"),
                                    from_workdir: workdir.clone(),
                                    to_session: ev.session_id.clone(),
                                    to_workdir: workdir.clone(),
                                    question: n.text,
                                },
                            );
                            deny = Some(n.human);
                        } else {
                            parts.push(n.text);
                        }
                    }
                }
            }
            // 用户说到 worktree(「开个 worktree 做 X」):提一下有哪些可以复用,别又新建一个
            "UserPromptSubmit" if crate::look::mentions_worktree(&ev.prompt) => {
                parts.extend(crate::look::reusable_note(&ev.cwd));
            }
            "PostToolUse" if adapter.is_shell_tool(&ev.tool_name) => {
                if let Some(workdir) = crate::look::workdir_of(&ev.cwd) {
                    record_bash_edits(&ledger, &ev.session_id, &workdir, now);
                    let output = tool_output(raw);
                    let sessions = live_sessions(&workdir);
                    let alive = |s: &str| sessions.iter().find(|st| st.session == s).map(doing_of);
                    parts.extend(blocked_by_others(&ledger, &ev.session_id, &workdir, &output, now, alive));
                }
            }
            _ => {}
        }
        // 这次要请用户确认:留言箱留到下一次再送(刚排进去的那段也在里面,这次送了确认框里看不到、AI 也收不到)
        if deny.is_some() {
            return None;
        }
        // 别人留给它的话:这几个事件都送;Stop 只为「真有人在等回话」的拦,自动通知等下次再送。
        // 「队友给你留了话、问用户要不要看」不在干活中途送(跑工具时),等这一轮结束或用户下次说话
        let stop = ev.event == "Stop";
        let mid_work = matches!(ev.event.as_str(), "PreToolUse" | "PostToolUse");
        let inbox: Vec<Link> = ledger
            .pending_tells(&ev.session_id)
            .ok()?
            .into_iter()
            .filter(|l| !(stop && is_auto(&l.question)))
            .filter(|l| !(mid_work && l.from_session.starts_with(TEAM_NOTICE)))
            .collect();
        if !inbox.is_empty() {
            parts.push(format_inbox(&inbox));
            for l in &inbox {
                let _ = ledger.set_link_status(l.id, LinkStatus::Done);
            }
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    })();
    let reply = if let Some(reason) = deny {
        HookReply::Ask(format!("gtree · {reason}"))
    } else if let Some(c) = ctx {
        if ev.event == "Stop" { HookReply::BlockStop(c) } else { HookReply::Context(c) }
    } else {
        HookReply::Pass
    };
    adapter.encode(&ev.event, reply).to_string()
}

/// 把收到的话排成一段给 agent 看。
/// 队友(别的电脑上)的留言转进本机会话时,`from_session` 记成这个前缀 + 队友名;
/// 正文已经是排好的整段话(`team::message_for_agent`),原样给。
pub const TEAM_FROM: &str = "team:";
/// 「队友给你留了话」的通知(只有元数据):干活中途不送,等这一轮结束 / 用户下次说话。
pub const TEAM_NOTICE: &str = "team-notice:";

fn format_inbox(inbox: &[Link]) -> String {
    let (team, local): (Vec<&Link>, Vec<&Link>) =
        inbox.iter().partition(|l| l.from_session.starts_with(TEAM_FROM) || l.from_session.starts_with(TEAM_NOTICE));
    let mut parts: Vec<String> = team.iter().map(|l| l.question.clone()).collect();
    if !local.is_empty() {
        let en = crate::en();
        let mut s = String::from(crate::tr(
            "[gtree] 有别的会话给你留了话(它们是本人,不是分身):\n",
            "[gtree] Other sessions left you messages (from the sessions themselves, not forks):\n",
        ));
        for l in local {
            let id = short(&l.from_session);
            s.push_str(&if en { format!("- session {id} says: {}\n", l.question) } else { format!("- 会话 {id} 说:{}\n", l.question) });
        }
        s.push_str(crate::tr(
            "需要回话就用 gtree 的 tell 工具(to = 对方会话 id);谈好谁先改之后照约定做,让路的一方先做别的部分。",
            "To reply, use gtree's tell tool (to = their session id). Once you've agreed on who edits first, stick to it; whoever yields works on other parts first.",
        ));
        parts.push(s);
    }
    parts.join("\n\n")
}

/// 记下这次改文件(`agent-event` 收到 PreToolUse 时调)。Bash 看不出改了什么,先记下开跑时间,
/// 跑完(PostToolUse,`edit-guard`)再按修改时间认领。
pub fn record_event(ev: &gtree_core::agent::HookEvent, now: i64) {
    let shell = gtree_core::hook_adapter::adapter_for(&ev.agent).is_shell_tool(&ev.tool_name);
    // 改文件的工具:PreToolUse 时记;不注册 PreToolUse 的 agent(Antigravity:它的 PreToolUse 没有中性的放行响应)
    // 在 PostToolUse(事后)记。Claude / Codex 的 PostToolUse 只挂 shell 工具,不会重复记
    let edit_event = ev.event == "PreToolUse" || (ev.event == "PostToolUse" && !shell);
    if !edit_event {
        return;
    }
    if shell {
        if let Some(p) = bash_marker(&ev.session_id) {
            let _ = std::fs::create_dir_all(p.parent().unwrap_or(Path::new(".")));
            // 开跑时间 + 目录:收尾时要看同一工作区里别的会话的 Bash 是不是也在跑
            let _ = std::fs::write(p, format!("{}\n{}", now_ms(), ev.cwd.display()));
        }
        return;
    }
    let files = edited_files(&ev.tool_name, &ev.tool_input, &ev.cwd);
    if files.is_empty() {
        return;
    }
    let Ok(ledger) = Ledger::open_default() else { return };
    // 一个补丁可能跨 worktree(少见):按 worktree 分组记
    let mut by_wd: Vec<(PathBuf, Vec<String>)> = Vec::new();
    for (wd, rel) in files {
        match by_wd.iter_mut().find(|(w, _)| *w == wd) {
            Some((_, v)) => v.push(rel),
            None => by_wd.push((wd, vec![rel])),
        }
    }
    for (wd, rels) in by_wd {
        record_and_notify(&ledger, &ev.session_id, &wd, &rels, now);
    }
}

/// 记下改了哪些文件,并**告诉被改的一方**:同一个 worktree 里别的活会话 30 分钟内也改过这些文件的,
/// 给它留一条自动通知。撞车提醒只到「后改的人」那里;实测(2026-10-10,两个真会话)后改的那个会避开对方的改动,
/// 但不会想到去说一声,先改的那个回头看到文件变了,只能猜是谁动的 —— 这件事不能指望模型自觉。
fn record_and_notify(ledger: &Ledger, session: &str, workdir: &Path, files: &[String], now: i64) {
    if files.is_empty() || session.is_empty() {
        return;
    }
    for rel in files {
        record(ledger, session, workdir, rel, now);
    }
    let live = live_sessions(workdir);
    let doing = live.iter().find(|st| st.session == session).map(doing_of).unwrap_or_default();
    let mut by_peer: Vec<(String, Vec<&String>)> = Vec::new();
    for rel in files {
        for (other, _) in ledger.recent_edits_by_others(workdir, rel, session, now - WINDOW_SECS).unwrap_or_default() {
            if !live.iter().any(|st| st.session == other) {
                continue;
            }
            match by_peer.iter_mut().find(|(p, _)| *p == other) {
                Some((_, fs)) => fs.push(rel),
                None => by_peer.push((other, vec![rel])),
            }
        }
    }
    for (peer, fs) in by_peer {
        // 同一个文件的通知它还没看到,就不再叠一条
        let pending = ledger.pending_tells(&peer).unwrap_or_default();
        let fresh: Vec<&String> = fs
            .into_iter()
            .filter(|f| !pending.iter().any(|l| l.from_session == session && is_auto(&l.question) && l.question.contains(f.as_str())))
            .collect();
        if fresh.is_empty() {
            continue;
        }
        let list = fresh.iter().map(|f| f.as_str()).collect::<Vec<_>>().join(crate::look::sep());
        let question = if crate::en() {
            let doing = if doing.is_empty() { String::new() } else { format!(" (I'm working on \"{doing}\")") };
            format!(
                "{AUTO_PREFIX_EN} I just edited {list}, which you also edited{doing}. The parts of the file you didn't write are mine — \
                 don't revert them as if they were accidental; what you have in context may be stale, so re-read before touching it again."
            )
        } else {
            let doing = if doing.is_empty() { String::new() } else { format!("(我在做「{doing}」)") };
            format!(
                "{AUTO_PREFIX} 我刚改了你也改过的 {list}{doing}。文件里不是你改的那部分是我的,别当成意外改回去;\
                 你手上的内容可能已经过期,再动它之前先重读。"
            )
        };
        let _ = ledger.start_link(
            LinkAction::Tell,
            LinkStatus::Pending,
            &NewLink {
                from_session: session.to_string(),
                from_workdir: workdir.to_path_buf(),
                to_session: peer,
                to_workdir: workdir.to_path_buf(),
                question,
            },
        );
    }
}

/// 这个会话的 Bash 开跑时间记在哪(`~/.gtree/bash/<会话>`)。
fn bash_marker(session: &str) -> Option<PathBuf> {
    if session.is_empty() || session.contains(['/', '.']) {
        return None;
    }
    Some(crate::ledger::default_path()?.parent()?.join("bash").join(session))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Bash 跑完:开跑之后修改时间变过的未提交文件,记到这个会话名下。另一个会话的 Bash 恰好同时在跑时,
/// 两边都会记上 —— 宁多勿漏:多记的后果是一次多余的提醒,漏记就是今天这种互相看不见。
fn record_bash_edits(ledger: &Ledger, session: &str, workdir: &Path, now: i64) {
    let Some(marker) = bash_marker(session) else { return };
    let Some(start) = std::fs::read_to_string(&marker).ok().and_then(|s| s.lines().next()?.trim().parse::<i64>().ok()) else { return };
    let _ = std::fs::remove_file(&marker);
    // 同一工作区里别的会话的 Bash 还在跑:这段时间里变了的文件分不清是谁改的,这次不认领,
    // 留给最后跑完的那个统一认领。两边都记的话,实测(2026-10-10)一个跑了 7 分钟的出图命令期间,
    // 另一个会话的每条短命令都把出图写的文件认成自己的,接着给对方发「我改了你的文件」、
    // 「报错落在别人的半成品上」—— 全是误报。
    if concurrent_bash(session, workdir, now_ms()) {
        return;
    }
    // 这段时间里别的会话用 Edit / apply_patch 改的文件已经记在它名下了,不是我这条命令改的:跳过。
    // 实测(2026-10-10):我一次 26 秒的 cargo build 期间,另一个会话用 Edit 改了 website 下的几个文件,
    // 被这条命令认领走,对方随后收到「我改了你也改过的文件」—— 没有 Bash 在跑,上面的并发判断拦不住。
    let since = start / 1000 - 1;
    let theirs: Vec<String> = ledger
        .recent_edits(workdir, since)
        .unwrap_or_default()
        .into_iter()
        .filter(|(s, _, _)| s != session)
        .map(|(_, p, _)| p)
        .collect();
    let mut touched = Vec::new();
    for rel in dirty_files(workdir).into_iter().filter(|r| !theirs.contains(r)) {
        let modified = std::fs::metadata(workdir.join(&rel))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);
        if modified.is_some_and(|m| touched_since(m, start)) {
            touched.push(rel);
        }
    }
    record_and_notify(ledger, session, workdir, &touched, now);
}

/// 同一工作区里有没有别的会话的 Bash 正在跑(开跑标记还在、不超过 30 分钟 —— 被打断的命令不会有收尾,标记会留下)。
fn concurrent_bash(session: &str, workdir: &Path, now_ms: i64) -> bool {
    let Some(dir) = bash_marker(session).and_then(|p| p.parent().map(Path::to_path_buf)) else { return false };
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    rd.flatten().any(|e| {
        if e.file_name().to_string_lossy() == session {
            return false;
        }
        let Ok(text) = std::fs::read_to_string(e.path()) else { return false };
        let mut lines = text.lines();
        let started = lines.next().and_then(|l| l.trim().parse::<i64>().ok()).unwrap_or(0);
        let cwd = lines.next().map(Path::new);
        now_ms - started < (WINDOW_SECS * 1000) && cwd.is_some_and(|c| c.starts_with(workdir))
    })
}

/// 修改时间 `m` 是否在开跑时间 `start` 之后(都是毫秒)。只有秒级精度的文件系统(时间没有毫秒部分)才往前放 1 秒 ——
/// 一律放宽的话,同一秒里别的会话刚改的文件会被这次 Bash 一并认领,真正改它的人反倒被当成「改过之后又被我改了」。
fn touched_since(m: i64, start: i64) -> bool {
    if m % 1000 == 0 { m >= start - 1000 } else { m >= start }
}

/// 未提交的文件(相对 worktree 根):改过的、新加的;删掉的和未跟踪的整个目录不算。
fn dirty_files(workdir: &Path) -> Vec<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(workdir)
        .args(["status", "--porcelain=v1", "-z"])
        .output();
    match out {
        Ok(o) if o.status.success() => parse_porcelain_z(&String::from_utf8_lossy(&o.stdout)),
        _ => Vec::new(),
    }
}

fn parse_porcelain_z(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = s.split('\0').filter(|e| !e.is_empty());
    while let Some(e) = it.next() {
        if e.len() < 4 {
            continue;
        }
        let (xy, path) = (&e[..2], &e[3..]);
        // 改名 / 复制:后面跟一段原路径
        if xy.contains(['R', 'C']) {
            it.next();
        }
        if xy.contains('D') || path.ends_with('/') {
            continue;
        }
        out.push(path.to_string());
    }
    out
}

/// PostToolUse 的工具输出(Bash 是 `{stdout, stderr}`,也可能直接是字符串)。
fn tool_output(raw: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
    match v.get("tool_response") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(r) => ["stdout", "stderr"].iter().filter_map(|k| r.get(k).and_then(|x| x.as_str())).collect::<Vec<_>>().join("\n"),
        None => String::new(),
    }
}

/// 输出里有没有明确的报错。只认报错的固定写法 —— 「0 failed」「errors: 0」这种成功输出里也有那几个词,
/// 按单词匹配会误报(2026-10-10 实测 `cargo test` 的「test result: ok. 3 passed; 0 failed」被当成了失败)。
fn looks_like_failure(output: &str) -> bool {
    output.lines().any(|l| {
        let t = l.trim_start();
        let lower = t.to_ascii_lowercase();
        lower.starts_with("error[") || lower.starts_with("error:") || t.contains("panicked at") || t.contains("FAILED")
            || lower.contains("fatal:") || lower.contains("command failed") || lower.contains("build failed")
    })
}

/// 输出里有报错,且报错提到的文件是别的活会话刚改过、我之后没碰过的 → 那多半是它改到一半的。
pub fn blocked_by_others(
    ledger: &Ledger,
    session: &str,
    workdir: &Path,
    output: &str,
    now: i64,
    alive: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if !looks_like_failure(output) {
        return None;
    }
    let mut hits: Vec<(String, String, String)> = Vec::new(); // (会话, 文件, 在做什么)
    for (sid, path, ts) in ledger.recent_edits(workdir, now - WINDOW_SECS).ok()? {
        if sid == session || hits.iter().any(|h| h.1 == path) || !output.contains(path.as_str()) {
            continue;
        }
        let mine = ledger.last_edit_by(session, workdir, &path, now + 1).ok().flatten().unwrap_or(0);
        if mine >= ts {
            continue;
        }
        if let Some(doing) = alive(&sid) {
            hits.push((sid, path, doing));
        }
    }
    if hits.is_empty() {
        return None;
    }
    let en = crate::en();
    let mut s = String::from(crate::tr(
        "[gtree] 这次的报错提到的文件,是同一工作区里别的会话刚改过、还没改完的:\n",
        "[gtree] The files in this error were just edited by another session in this same worktree, and it isn't done with them yet:\n",
    ));
    for (sid, path, doing) in &hits {
        let id = short(sid);
        s.push_str(&if en {
            let doing = if doing.is_empty() { String::new() } else { format!(" (working on \"{doing}\")") };
            format!("- {path}: session {id}{doing}\n")
        } else {
            let doing = if doing.is_empty() { String::new() } else { format!("(在做「{doing}」)") };
            format!("- {path}:会话 {id}{doing}\n")
        });
    }
    s.push_str(crate::tr(
        "这多半不是你的问题,别去改它的文件。用 gtree 的 tell 工具告诉它(报错位置、你被挡住了),\
         同时先做不依赖编译通过的部分。",
        "This is most likely not your problem — don't edit its files. Tell it with gtree's tell tool (where the error is, \
         and that you're blocked), and meanwhile work on parts that don't need the build to pass.",
    ));
    Some(s)
}

/// 一个会话这一轮做完(`agent-event` 收到 Stop):跟它商量过的、还活着的会话,自动告诉它们「我做完了、改了哪些」。
pub fn on_stop(ev: &gtree_core::agent::HookEvent, now: i64) {
    if ev.event != "Stop" || ev.session_id.is_empty() || crate::ask::inside_fork() {
        return;
    }
    let (Ok(ledger), Some(workdir)) = (Ledger::open_default(), crate::look::workdir_of(&ev.cwd)) else { return };
    let Ok(peers) = ledger.tell_peers(&ev.session_id, now - WINDOW_SECS) else { return };
    if peers.is_empty() {
        return;
    }
    let live = live_sessions(&workdir);
    let files = ledger.files_edited_by(&ev.session_id, &workdir, now - WINDOW_SECS).unwrap_or_default();
    let shown = || format!("{}{}", files.iter().take(8).cloned().collect::<Vec<_>>().join(crate::look::sep()), if files.len() > 8 { " …" } else { "" });
    let text = if crate::en() {
        let list = if files.is_empty() { "no files changed".to_string() } else { format!("edited {}", shown()) };
        format!("{AUTO_PREFIX_EN} I've finished this turn ({list}). If you were waiting on me, you can go ahead.")
    } else {
        let list = if files.is_empty() { "没改文件".to_string() } else { format!("改过 {}", shown()) };
        format!("{AUTO_PREFIX} 我这一轮做完了,{list}。在等我的话,可以接着做了。")
    };
    for peer in peers.iter().filter(|p| live.iter().any(|st| &st.session == *p)) {
        let _ = ledger.drop_pending_turn_done(&ev.session_id, peer);
        let _ = ledger.start_link(
            LinkAction::Tell,
            LinkStatus::Pending,
            &NewLink {
                from_session: ev.session_id.clone(),
                from_workdir: workdir.clone(),
                to_session: peer.clone(),
                to_workdir: workdir.clone(),
                question: text.clone(),
            },
        );
    }
}

fn one_line(s: &str, max: usize) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.chars().count() > max { format!("{}…", line.chars().take(max).collect::<String>()) } else { line.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(tag: &str) -> (Ledger, PathBuf) {
        let dir = std::env::temp_dir().join(format!("gtree-guard-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (Ledger::open(&dir.join("gtree.db")).unwrap(), dir)
    }

    /// 解析不了的输入 / 没有会话 id:按 `--agent` / `--event` 回该 agent 该事件下合格的放行响应(agy 的 PreToolUse 不是 `{}`)
    #[test]
    fn 坏输入按_agent_和事件回放行响应() {
        assert_eq!(run_with("not json", 0, Some("antigravity"), Some("PreToolUse")), r#"{"decision":"allow"}"#);
        assert_eq!(run_with("", 0, Some("antigravity"), Some("Stop")), r#"{"decision":"stop"}"#);
        assert_eq!(run_with("garbage", 0, Some("antigravity"), Some("PostToolUse")), "{}");
        assert_eq!(run_with("garbage", 0, Some("codex"), Some("Stop")), "{}");
        assert_eq!(run_with("garbage", 0, None, None), "{}");
        // 合法 JSON 但没有会话 id / 事件名:事件名取 `--event`
        assert_eq!(run_with("{}", 0, Some("antigravity"), Some("PreToolUse")), r#"{"decision":"allow"}"#);
        assert_eq!(run_with(r#"{"hookEventName":"Stop"}"#, 0, Some("antigravity"), None), r#"{"decision":"stop"}"#);
    }

    #[test]
    fn warns_only_about_live_sessions_that_edited_after_me() {
        let (l, dir) = temp_db("check");
        let wt = Path::new("/w/app");
        let alive = |s: &str| match s {
            "other" => Some("给时间线加恢复按钮".to_string()),
            _ => None,
        };
        // 别人 10 分钟前改过,我没改过 → 提醒,带上它在做什么
        l.record_edit(1000 - 600, "other", wt, "src/x.rs").unwrap();
        let msg = check(&l, "me", wt, "src/x.rs", 1000, alive).expect("should warn");
        assert!(msg.contains("src/x.rs") && msg.contains("10 分钟前") && msg.contains("给时间线加恢复按钮"));
        // 我在它之后改过(已经看过最新的)→ 不再提醒
        l.record_edit(1000 - 300, "me", wt, "src/x.rs").unwrap();
        assert!(check(&l, "me", wt, "src/x.rs", 1000, alive).is_none());
        // 已经结束的会话改的不算
        l.record_edit(1000 - 60, "gone", wt, "src/x.rs").unwrap();
        assert!(check(&l, "me", wt, "src/x.rs", 1000, alive).is_none());
        // 窗口外的不算
        l.record_edit(0, "other", wt, "src/old.rs").unwrap();
        assert!(check(&l, "me", wt, "src/old.rs", 1000 + WINDOW_SECS, alive).is_none());
        // 我自己这一秒刚写进去的记录(并行的 agent-event)不算「我已经改过」
        l.record_edit(2000 - 60, "other", wt, "src/y.rs").unwrap();
        l.record_edit(2000, "me", wt, "src/y.rs").unwrap();
        assert!(check(&l, "me", wt, "src/y.rs", 2000, alive).is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn output_is_valid_hook_json() {
        assert_eq!(hook_output(None), "{}");
        let v: serde_json::Value = serde_json::from_str(&hook_output(Some("x".into()))).unwrap();
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");
        assert_eq!(v["hookSpecificOutput"]["additionalContext"], "x");
        assert!(v["hookSpecificOutput"].get("permissionDecision").is_none(), "只提醒,不碰权限");
    }

    #[test]
    fn stop_blocks_and_other_events_add_context() {
        let v: serde_json::Value = serde_json::from_str(&event_output("Stop", Some("看一下".into()))).unwrap();
        assert_eq!(v["decision"], "block");
        assert_eq!(v["reason"], "看一下");
        let v: serde_json::Value = serde_json::from_str(&event_output("PostToolUse", Some("x".into()))).unwrap();
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PostToolUse");
        assert_eq!(event_output("Stop", None), "{}");
    }

    #[test]
    fn bash_claims_only_files_touched_after_it_started() {
        assert!(touched_since(5_001, 5_000));
        assert!(!touched_since(4_999, 5_000), "开跑前改的不是它改的");
        assert!(touched_since(4_000, 4_500), "秒级精度的文件系统放宽 1 秒");
    }

    #[test]
    fn only_real_failures_count() {
        assert!(looks_like_failure("error[E0308]: mismatched types"));
        assert!(looks_like_failure("   Compiling x\nerror: could not compile `x`"));
        assert!(looks_like_failure("thread 'main' panicked at src/x.rs:3:5"));
        assert!(looks_like_failure("test foo ... FAILED"));
        assert!(!looks_like_failure("test result: ok. 3 passed; 0 failed; 0 ignored"), "成功的测试输出不算");
        assert!(!looks_like_failure("found 0 errors"));
    }

    #[test]
    fn porcelain_z_keeps_changed_files_only() {
        let raw = " M src/a.rs\0?? new.txt\0R  b2.rs\0b1.rs\0 D gone.rs\0?? dir/\0A  added.rs\0";
        assert_eq!(parse_porcelain_z(raw), vec!["src/a.rs", "new.txt", "b2.rs", "added.rs"]);
    }

    #[test]
    fn blames_build_errors_on_live_sessions_half_done_files() {
        let (l, dir) = temp_db("blocked");
        let wt = Path::new("/w/app");
        let alive = |s: &str| (s == "other").then(|| "改状态栏".to_string());
        l.record_edit(900, "other", wt, "src/status_bar.rs").unwrap();
        let out = "error[E0308]: mismatched types\n --> src/status_bar.rs:278:35";
        let msg = blocked_by_others(&l, "me", wt, out, 1000, alive).expect("should hint");
        assert!(msg.contains("src/status_bar.rs") && msg.contains("改状态栏") && msg.contains("tell"));
        // 没报错不说
        assert!(blocked_by_others(&l, "me", wt, "Finished src/status_bar.rs", 1000, alive).is_none());
        // 我在它之后改过 → 是我自己的事
        l.record_edit(950, "me", wt, "src/status_bar.rs").unwrap();
        assert!(blocked_by_others(&l, "me", wt, out, 1000, alive).is_none());
        // 已经结束的会话不算
        l.record_edit(990, "gone", wt, "src/x.rs").unwrap();
        assert!(blocked_by_others(&l, "me", wt, "error in src/x.rs", 1000, alive).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tell_peers_ignore_auto_notices() {
        let (l, dir) = temp_db("peers");
        let wt = PathBuf::from("/w/app");
        let tell = |from: &str, to: &str, q: &str| {
            l.start_link(LinkAction::Tell, LinkStatus::Pending, &NewLink {
                from_session: from.into(), from_workdir: wt.clone(), to_session: to.into(), to_workdir: wt.clone(), question: q.into(),
            }).unwrap()
        };
        tell("a", "b", "我先改 x.rs,你等等");
        tell("c", "a", &format!("{AUTO_PREFIX} 我这一轮做完了"));
        assert_eq!(l.tell_peers("a", 0).unwrap(), vec!["b".to_string()]);
        assert_eq!(l.tell_peers("b", 0).unwrap(), vec!["a".to_string()]);
        assert_eq!(l.pending_tells("a").unwrap().len(), 1);
        let inbox = format_inbox(&l.pending_tells("b").unwrap());
        assert!(inbox.contains("会话 a 说:我先改 x.rs"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn turn_done_notices_do_not_pile_up() {
        let (l, dir) = temp_db("turn-done");
        let wt = PathBuf::from("/w/app");
        let tell = |from: &str, to: &str, q: &str| {
            l.start_link(LinkAction::Tell, LinkStatus::Pending, &NewLink {
                from_session: from.into(), from_workdir: wt.clone(), to_session: to.into(), to_workdir: wt.clone(), question: q.into(),
            }).unwrap()
        };
        tell("a", "b", "我先改 x.rs,你等等");
        tell("a", "b", &format!("{AUTO_PREFIX} 我这一轮做完了,改过 x.rs。"));
        tell("a", "b", &format!("{AUTO_PREFIX_EN} I've finished this turn (no files changed)."));
        tell("a", "b", &format!("{AUTO_PREFIX} 我刚改了你也改过的 y.rs"));
        tell("c", "b", &format!("{AUTO_PREFIX} 我这一轮做完了,没改文件。"));
        l.drop_pending_turn_done("a", "b").unwrap();
        let left: Vec<String> = l.pending_tells("b").unwrap().into_iter().map(|l| format!("{}:{}", l.from_session, l.question)).collect();
        assert_eq!(left.len(), 3, "{left:?}");
        assert!(left[0].starts_with("a:我先改") && left[1].contains("y.rs") && left[2].starts_with("c:"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn english_warnings_and_inbox() {
        let (l, dir) = temp_db("english");
        let wt = PathBuf::from("/w/app");
        crate::set_english(true);
        let alive = |s: &str| (s == "other-session").then(|| "add a restore button".to_string());
        l.record_edit(1000 - 600, "other-session", &wt, "src/x.rs").unwrap();
        let msg = check(&l, "me", &wt, "src/x.rs", 1000, alive).expect("should warn");
        assert!(msg.starts_with("[gtree] Heads up: src/x.rs was edited 10 min ago") && msg.contains("add a restore button") && msg.contains("to = other-s"), "{msg}");
        assert!(!msg.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "英文里不该混中文:{msg}");
        // 仍是合法的 hook JSON
        let v: serde_json::Value = serde_json::from_str(&hook_output(Some(msg.clone()))).unwrap();
        assert_eq!(v["hookSpecificOutput"]["additionalContext"], msg.as_str());
        // 收件箱
        l.start_link(LinkAction::Tell, LinkStatus::Pending, &NewLink {
            from_session: "abcdef123456".into(), from_workdir: wt.clone(), to_session: "me".into(), to_workdir: wt.clone(), question: "I'll take x.rs first".into(),
        }).unwrap();
        let inbox = format_inbox(&l.pending_tells("me").unwrap());
        assert!(inbox.starts_with("[gtree] Other sessions left you messages") && inbox.contains("- session abcdef12 says: I'll take x.rs first"), "{inbox}");
        let v: serde_json::Value = serde_json::from_str(&event_output("Stop", Some(inbox.clone()))).unwrap();
        assert_eq!((v["decision"].as_str(), v["reason"].as_str()), (Some("block"), Some(inbox.as_str())));
        // 报错归因
        let out = "error[E0308]: mismatched types\n --> src/x.rs:3:5";
        let hint = blocked_by_others(&l, "me", &wt, out, 1000, alive).unwrap();
        assert!(hint.starts_with("[gtree] The files in this error") && hint.contains("- src/x.rs: session other-se"), "{hint}");
        crate::set_english(false);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_notices_recognized_in_both_languages() {
        assert!(is_auto("[自动] 我这一轮做完了") && is_auto("[auto] I've finished this turn"));
        assert!(!is_auto("我先改 x.rs"));
        crate::set_english(true);
        assert_eq!(auto_prefix(), AUTO_PREFIX_EN);
        crate::set_english(false);
        assert_eq!(auto_prefix(), AUTO_PREFIX);
        // 不管哪种语言写的自动通知,都不算「商量过」
        let (l, dir) = temp_db("auto-both");
        let wt = PathBuf::from("/w/app");
        for (from, to, q) in [("c", "a", "[自动] 做完了"), ("d", "a", "[auto] done"), ("a", "b", "let me go first")] {
            l.start_link(LinkAction::Tell, LinkStatus::Pending, &NewLink {
                from_session: from.into(), from_workdir: wt.clone(), to_session: to.into(), to_workdir: wt.clone(), question: q.into(),
            }).unwrap();
        }
        assert_eq!(l.tell_peers("a", 0).unwrap(), vec!["b".to_string()]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_edit_tools_count() {
        let input = serde_json::json!({ "file_path": "/nonexistent/x.rs" });
        assert!(edited_files("Bash", &input, Path::new("/")).is_empty());
        assert!(edited_files("Read", &input, Path::new("/")).is_empty());
    }
}
