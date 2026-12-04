//! 装进别家 agent 配置的 hook:三家(Claude Code / Codex / Antigravity,以后接的也一样)共用的
//! **脚本生成器 + fail-open 约定**。各家的 `*_integration.rs` 只描述「哪个事件跑哪个子命令、超时几秒」,
//! 脚本长什么样、出错时输出什么都在这里,一处保证。
//!
//! ## 硬要求:hook 在任何情况下都不能影响 agent 本身
//! gtree 不存在(app 被拖进废纸篓、`~/.gtree/bin/gtree` 指向的程序没了)、被卸载、版本太旧不认识这个 agent、
//! 崩溃、卡住、输出空或垃圾 —— 都要向 agent 输出**该 agent、该事件下合格的「放行 / 无操作」响应**。
//! 各家合格的空响应不一样(见 [`gtree_core::hook_adapter::Contract`]):Claude Code / Codex 全是 `{}`;
//! Antigravity 的 PreToolUse 必须 `{"decision":"allow"}`、Stop 必须 `{"decision":"stop"}` —— 给 `{}` 的话 agy
//! 把编辑当成被拦(出过事故)。所以:
//!
//! 1. **命令层**([`command`]):脚本文件不在 / 不可读时,把输入读掉、直接输出放行响应(安装时按事件写死);
//! 2. **脚本层**([`script`]):放行响应按「事件 → 响应」表写死在脚本里(事件名由命令行第一个参数带进来);
//!    调 gtree 有时限(比 agent 给 hook 的超时短),gtree 被杀、退出码非 0、输出空 / 多行 / 不是 `{…}` /
//!    缺该事件的必填字段,一律换成放行响应;stdout 只输出一次 JSON,stderr 不出声,退出码恒为 0;
//! 3. **Rust 层**(`gtree edit-guard` / `session-context` 带 `--agent` / `--event`):解析失败、panic 时也按
//!    该 agent 该事件输出放行响应(`hook_adapter::pass_response`),任何回复都编成合契约的形状(有测试)。
//!
//! 只转发 payload,判断逻辑全在 Rust 里(CLAUDE.md「写别人家的 hook」)。

use std::path::Path;

use gtree_core::hook_adapter::contract_for;

/// 脚本调 gtree 的哪个子命令。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sub {
    /// `gtree agent-event`:只上报状态,输出与它无关 —— 脚本先输出放行响应再转发
    AgentEvent,
    /// `gtree session-context`:输出注入新会话的上下文
    SessionContext,
    /// `gtree edit-guard`:输出撞车提醒 / 留言 / 拦一下
    EditGuard,
}

impl Sub {
    pub fn name(self) -> &'static str {
        match self {
            Sub::AgentEvent => "agent-event",
            Sub::SessionContext => "session-context",
            Sub::EditGuard => "edit-guard",
        }
    }
}

/// gtree 最多跑几秒:比 agent 给这条 hook 的超时短 2 秒(至少 1 秒),脚本自己来得及输出放行响应。
pub fn limit_for(timeout: u32) -> u32 {
    timeout.saturating_sub(2).max(1)
}

/// 路径能不能原样放进脚本的双引号里(`"` `$` `` ` `` `\` 换行会写坏脚本)。
pub fn path_is_safe(p: &str) -> bool {
    !p.contains(['"', '$', '`', '\\', '\n'])
}

/// 单引号包起来的 shell 字面量。
fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// 写进 agent 配置的 hook 命令:脚本在才跑(第一个参数是事件名);不在(卸载没走完、目录被删)就把输入读掉、
/// 输出该事件的放行响应 —— 否则 agent 每个事件都报一次 hook 出错,Antigravity 还会拦下工具调用。
///
/// 只给有**中性**放行响应的事件用(`Contract::neutral`):没有中性值的事件(Antigravity 的 PreToolUse,
/// `allow` = 自动批准)框架不注册 —— 放行响应本身就会改变 agent 的行为。
pub fn command(script: &Path, agent: &str, event: &str) -> String {
    let c = contract_for(agent, event);
    debug_assert!(c.neutral, "{agent} 的 {event} 没有中性的放行响应,不能注册");
    let p = sq(&script.to_string_lossy());
    let pass = sq(c.pass);
    format!("if [ -r {p} ]; then /bin/sh {p} {event}; else cat >/dev/null 2>&1; printf '%s\\n' {pass}; fi")
}

/// 生成脚本。`agent`:hook 脚本 `--agent` 的值,空 = Claude Code(不带 `--agent`,老版本 gtree 也认);
/// `uses`:这个脚本被哪些事件调用、对应 hook 的超时(秒)。
pub fn script(agent: &str, title: &str, sub: Sub, exe: &str, uses: &[(&str, u32)]) -> String {
    // 事件 → (放行响应, 时限),同一事件取最短的超时
    let mut events: Vec<(&str, u32)> = Vec::new();
    for &(ev, timeout) in uses {
        match events.iter_mut().find(|(e, _)| *e == ev) {
            Some(slot) => slot.1 = slot.1.min(timeout),
            None => events.push((ev, timeout)),
        }
    }
    let default_limit = events.iter().map(|(_, t)| limit_for(*t)).min().unwrap_or(3);
    let flag = if agent.is_empty() { String::new() } else { format!(" --agent {agent}") };

    let mut s = String::new();
    s.push_str("#!/bin/sh\n");
    s.push_str(&format!("# gtree hook({title})。由 gtree 生成,勿手改(重装 / 升级会覆盖)。\n"));
    s.push_str("# 不管 gtree 在不在、跑不跑得起来、输出什么,这里只向 agent 输出一份该事件下合格的响应,拿不准就输出放行;\n");
    s.push_str("# 不往 stderr 写,退出码恒为 0,gtree 超过时限直接放弃。\n");
    s.push_str("ev=\"$1\"\n");
    s.push_str("payload=$(command -p cat 2>/dev/null)\n");
    // 老版本的命令不带事件名:从 payload 里认(只认事件名字段,别被正文里的字样骗了)
    s.push_str("if [ -z \"$ev\" ]; then\n  case \"$payload\" in\n");
    for (ev, _) in &events {
        let pats: Vec<String> = ["\"hookEventName\":", "\"hookEventName\": ", "\"hook_event_name\":", "\"hook_event_name\": "]
            .iter()
            .map(|k| format!("*{}*", sq(&format!("{k}\"{ev}\""))))
            .collect();
        s.push_str(&format!("    {}) ev={ev} ;;\n", pats.join("|")));
    }
    s.push_str("  esac\nfi\n");
    // 事件 → 放行响应 + 时限
    s.push_str("case \"$ev\" in\n");
    for (ev, timeout) in &events {
        s.push_str(&format!("  {ev}) pass={}; limit={} ;;\n", sq(contract_for(agent, ev).pass), limit_for(*timeout)));
    }
    s.push_str(&format!("  *) pass={}; limit={default_limit} ;;\nesac\n", sq(contract_for(agent, "").pass)));

    // 跑 gtree,最多 $limit 秒(看门狗到点 kill -9;gtree 先跑完就把看门狗连同它的 sleep 一起收掉)
    let run = |redirect: &str| {
        format!(
            "printf '%s' \"$payload\" | \"{exe}\" {sub}{flag} --event \"$ev\" {redirect} &\n\
             pid=$!\n\
             ( trap 'kill \"$s\" 2>/dev/null; exit 0' TERM; command -p sleep \"$limit\" & s=$!; wait \"$s\"; kill -9 \"$pid\" 2>/dev/null ) >/dev/null 2>&1 &\n\
             dog=$!\n\
             wait \"$pid\" 2>/dev/null\n\
             kill \"$dog\" 2>/dev/null\n",
            sub = sub.name()
        )
    };

    if sub == Sub::AgentEvent {
        // 只上报:先把放行响应交出去,再转发
        s.push_str("printf '%s\\n' \"$pass\"\n");
        s.push_str("[ -n \"$payload\" ] || exit 0\n");
        s.push_str(&run(">/dev/null 2>&1"));
        s.push_str("exit 0\n");
        return s;
    }

    // 该事件下 gtree 的输出合不合格(规则同 `Contract::accepts`;sh 解析不了 JSON,只看形状和必填字段)
    s.push_str("ok() {\n  case \"$ev\" in\n");
    for (ev, _) in &events {
        let c = contract_for(agent, ev);
        if c.empty_only {
            s.push_str(&format!("    {ev}) [ \"$1\" = '{{}}' ]; return ;;\n"));
        } else if !c.decisions.is_empty() {
            let pats: Vec<String> = c.decisions.iter().map(|d| format!("*{}*", sq(&format!("\"decision\":\"{d}\"")))).collect();
            s.push_str(&format!("    {ev}) case \"$1\" in {}) return 0 ;; esac; return 1 ;;\n", pats.join("|")));
        }
    }
    s.push_str("  esac\n  return 0\n}\n");
    s.push_str("out=''\n");
    s.push_str("tmp=$(command -p mktemp \"${TMPDIR:-/tmp}/gtree-hook.XXXXXX\" 2>/dev/null)\n");
    s.push_str("if [ -n \"$tmp\" ]; then\n");
    s.push_str(&run(">\"$tmp\" 2>/dev/null"));
    s.push_str("  out=$(command -p cat \"$tmp\" 2>/dev/null)\n  command -p rm -f \"$tmp\" 2>/dev/null\nfi\n");
    s.push_str("nl='\n'\n");
    s.push_str("case \"$out\" in\n  *\"$nl\"*) out='' ;;\n  '{'*'}') ok \"$out\" || out='' ;;\n  *) out='' ;;\nesac\n");
    s.push_str("[ -n \"$out\" ] || out=\"$pass\"\n");
    s.push_str("printf '%s\\n' \"$out\"\n");
    s.push_str("exit 0\n");
    s
}

/// 先写临时文件再改名:hook 随时可能在跑,别让它读到写了一半的脚本。
pub fn write_script(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("sh.gtree.tmp");
    std::fs::write(&tmp, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&tmp, path)
}

/// 测试用:在临时目录里摆一个「假 gtree」,跑真实生成的脚本 / 命令,看 agent 拿到什么。
#[cfg(test)]
pub(crate) mod harness {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    pub struct Tmp(pub PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    pub fn tmp(tag: &str) -> Tmp {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let p = std::env::temp_dir().join(format!("gtree-hk-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p.canonicalize().unwrap())
    }

    /// gtree 的各种坏法。
    #[derive(Clone, Copy, Debug)]
    pub enum Fake {
        /// 程序不在
        Missing,
        /// 什么都不输出
        Empty,
        /// 输出 `{}`(老版本不认识这个 agent 时就是这样)
        EmptyObject,
        /// 输出垃圾(帮助文本、报错)
        Garbage,
        /// 输出半截 JSON 后退出码非 0
        Crash,
        /// 卡住不退出
        Hang,
        /// 正常:输出这一行
        Echo(&'static str),
    }

    /// 写一个假 gtree,返回它的路径(Missing 时返回一个不存在的路径)。
    pub fn fake_gtree(dir: &Path, f: Fake) -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let p = dir.join(format!("fake-gtree-{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let body = match f {
            Fake::Missing => return dir.join("no-such-gtree"),
            Fake::Empty => "cat >/dev/null; exit 0".to_string(),
            Fake::EmptyObject => "cat >/dev/null; echo '{}'".to_string(),
            Fake::Garbage => "cat >/dev/null; echo 'Usage: gtree [path]'; echo 'error: unknown flag --agent' >&2; exit 2".to_string(),
            Fake::Crash => "cat >/dev/null; printf '{\"decision\":\"al'; exit 101".to_string(),
            Fake::Hang => "exec sleep 30".to_string(),
            Fake::Echo(s) => format!("cat >/dev/null; printf '%s\\n' '{s}'"),
        };
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    }

    /// 像 agent 那样跑一条 hook 命令(`sh -c`,stdin 给 payload),返回 (stdout, stderr, 成功, 用时)。
    pub fn run_hook(cmd: &str, payload: &str) -> (String, String, bool, Duration) {
        // macOS 上 std 建管道和设 CLOEXEC 不是一步:并行起子进程时,别的线程 fork 出来的进程会继承这边管道的写端,
        // 一直占着到它退出 —— 这边读 stdout 就要等那么久(测出来「gtree 不在」也要 16 秒)。起进程这一步串行。
        static SPAWN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let t0 = Instant::now();
        let guard = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg(cmd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(guard);
        let _ = child.stdin.take().unwrap().write_all(payload.as_bytes());
        let out = child.wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
            out.status.success(),
            t0.elapsed(),
        )
    }

    pub const ALL_BAD: [Fake; 6] = [Fake::Missing, Fake::Empty, Fake::EmptyObject, Fake::Garbage, Fake::Crash, Fake::Hang];
}

#[cfg(test)]
mod tests {
    use super::harness::*;
    use super::*;
    use gtree_core::hook_adapter::contract_for;

    #[test]
    #[should_panic(expected = "没有中性的放行响应")]
    fn 没有中性放行响应的事件不能注册() {
        let _ = command(Path::new("/x/edit-guard.sh"), "antigravity", "PreToolUse");
    }

    #[test]
    fn 时限比_agent_的超时短() {
        assert_eq!(limit_for(5), 3);
        assert_eq!(limit_for(10), 8);
        assert_eq!(limit_for(1), 1);
    }

    #[test]
    fn 脚本不在时命令照样回放行响应() {
        let t = tmp("cmd");
        let p = t.0.join("nope.sh");
        for (agent, ev, want) in
            [("antigravity", "PostToolUse", "{}"), ("antigravity", "Stop", r#"{"decision":"stop"}"#), ("codex", "Stop", "{}"), ("", "PreToolUse", "{}")]
        {
            let (out, err, ok, _) = run_hook(&command(&p, agent, ev), "{\"x\":1}");
            assert!(ok && err.is_empty());
            assert_eq!(out, format!("{want}\n"), "{agent} {ev}");
        }
    }

    #[test]
    fn 合格的输出原样交出_不合格的换成放行() {
        let t = tmp("valid");
        let dir = &t.0;
        let uses = [("PreToolUse", 5), ("Stop", 5), ("PostToolUse", 10)];
        let cases: &[(&str, &str, &str, bool)] = &[
            ("antigravity", "PreToolUse", r#"{"decision":"ask","reason":"x"}"#, true),
            ("antigravity", "PreToolUse", r#"{"hookSpecificOutput":{"permissionDecision":"ask"}}"#, false),
            ("antigravity", "Stop", r#"{"decision":"continue","reason":"x"}"#, true),
            ("antigravity", "Stop", r#"{"decision":"block","reason":"x"}"#, true),
            ("antigravity", "PostToolUse", r#"{"decision":"deny"}"#, false),
            ("", "Stop", r#"{"decision":"block","reason":"x"}"#, true),
        ];
        for &(agent, ev, line, kept) in cases {
            let exe = fake_gtree(dir, Fake::Echo(line));
            let sp = dir.join(format!("g-{agent}.sh"));
            write_script(&sp, &script(agent, "t", Sub::EditGuard, &exe.to_string_lossy(), &uses)).unwrap();
            // 直接跑脚本(agy 的 PreToolUse 不会被注册,但脚本层的校验照样要对)
            let (out, err, ok, _) = run_hook(&format!("/bin/sh '{}' {ev}", sp.display()), "{}");
            assert!(ok && err.is_empty(), "{err}");
            let want = if kept { line } else { contract_for(agent, ev).pass };
            assert_eq!(out.trim_end(), want, "{agent} {ev} {line}");
        }
    }

    #[test]
    fn 老命令不带事件名时从_payload_认() {
        let t = tmp("legacy");
        let exe = fake_gtree(&t.0, Fake::EmptyObject);
        let sp = t.0.join("g.sh");
        write_script(&sp, &script("antigravity", "t", Sub::EditGuard, &exe.to_string_lossy(), &[("PreToolUse", 5), ("Stop", 5)])).unwrap();
        let cmd = format!("/bin/sh '{}'", sp.display());
        let (out, ..) = run_hook(&cmd, r#"{"hookEventName": "PreToolUse","lastUserInput":"Stop"}"#);
        assert_eq!(out.trim_end(), r#"{"decision":"allow"}"#);
        let (out, ..) = run_hook(&cmd, r#"{"hookEventName":"Stop","lastUserInput":"PreToolUse"}"#);
        assert_eq!(out.trim_end(), r#"{"decision":"stop"}"#);
    }
}
