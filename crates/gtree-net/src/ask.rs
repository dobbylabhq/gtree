//! 「问」:让另一个 agent 的**会话分身**回答问题,不打扰它本人。
//!
//! `claude -p --resume <对方会话> --fork-session "<问题>" --output-format json`:
//! 分身带着对方的全部上下文回答,答完即弃;对方的会话文件不变(2026-10-08 实测,
//! 见 docs/agent-network.md「验证记录」)。
//!
//! 几条约束:
//! - 分身**只答不改**:禁用改文件 / 跑命令的工具,prompt 里也说清楚;
//! - 分身不能再去问别人(防套娃):给分身的环境打上 `GTREE_FORK=1`,它的 MCP 服务看到就拒绝;
//! - 要在对方会话的工作目录里跑:Claude 按 cwd 找会话文件,换个目录就找不到;
//! - 清掉继承来的 Claude 会话标记变量,不然分身会以为自己是「子会话」而不保存记录。

use anyhow::{anyhow, bail, Context, Result};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// 分身禁用的工具:改文件、跑命令一律不许 —— 它只是来答题的。
const DENIED_TOOLS: &str = "Edit Write MultiEdit NotebookEdit Bash";
/// 只描述「父会话」的环境变量,传给分身会让它关掉记录保存(见 CLAUDE.md 踩坑)。
const PARENT_VARS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
];

/// 当前进程是不是某次「问」分叉出来的分身(或分身的子进程)。
pub fn inside_fork() -> bool {
    std::env::var_os("GTREE_FORK").is_some()
}

#[derive(Debug, Clone)]
pub struct Target {
    /// 对方的会话 id
    pub session: String,
    /// 对方会话所在目录(分身要在这里跑)
    pub cwd: PathBuf,
}

/// 找某个 worktree 上「最近那个」claude 会话:先看 hook 写的状态文件(最准、最快),
/// 没有就扫 Claude 的会话记录,取在这个目录里最近结束的那个。
pub fn target_of(workdir: &Path) -> Option<Target> {
    if let Some(st) = gtree_core::agent::load_for(workdir) {
        if !st.session.is_empty() {
            return Some(Target { session: st.session, cwd: st.workdir });
        }
    }
    use gtree_core::claude_sessions::{Agent, SessionIndex};
    let dir = SessionIndex::default_projects_dir()?;
    // 读界面存的磁盘缓存再增量补读:这里跑在 `gtree mcp` / `gtree call` 这类独立进程里,每次「问」都是新进程,
    // 以前每次都把几 GB 记录从头解析(release 6 秒多)。只读不写:这份索引只收 Claude 的会话,
    // 写回去会把缓存里 Codex / Antigravity 的那部分冲掉,界面下次启动又得重读它们
    let mut idx = SessionIndex::new(dir);
    if let Some(cache) = SessionIndex::default_cache_path() {
        idx = idx.with_cache(cache);
    }
    idx.refresh();
    let s = idx.sessions_under(&[workdir.to_path_buf()]).into_iter().find(|s| s.agent == Agent::Claude)?;
    let cwd = s.last_cwd.clone().unwrap_or_else(|| workdir.to_path_buf());
    Some(Target { session: s.session_id, cwd })
}

#[derive(Debug, Clone)]
pub struct Answer {
    pub text: String,
    pub fork_session: String,
    pub cost_usd: f64,
    pub duration_ms: i64,
}

/// 找 claude 可执行文件。从 Finder 启动的 GUI 没有用户 shell 的 PATH,所以除了 PATH
/// 还看几个常见安装位置。
pub fn find_claude() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GTREE_CLAUDE_BIN") {
        return Some(PathBuf::from(p));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let c = dir.join("claude");
            if c.is_file() {
                return Some(c);
            }
        }
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    [
        home.join(".local/bin/claude"),
        home.join(".claude/local/claude"),
        PathBuf::from("/opt/homebrew/bin/claude"),
        PathBuf::from("/usr/local/bin/claude"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// 给分身的问题:说清楚它是谁、该怎么答。
pub fn fork_prompt(asker: &str, question: &str) -> String {
    if crate::en() {
        return format!(
            "[gtree] Another agent ({asker}) wants to ask you a question. You are a temporary fork of this session and only answer: \
             don't modify any files or run commands that change anything; based on what you already know in this session, \
             answer concisely and concretely (file paths, function names, conclusions). If you don't know, say so.\n\nQuestion: {question}"
        );
    }
    format!(
        "【gtree】另一个 agent({asker})想问你一个问题。你是本会话的一个临时分身,只负责回答:\
         不要修改任何文件、不要执行会改动东西的命令;根据你在这个会话里已经知道的内容,\
         简洁、具体地回答(给出文件路径、函数名、结论),不知道就直说不知道。\n\n问题:{question}"
    )
}

/// 让 `target` 的分身回答 `prompt`。阻塞,调用方放后台线程。
pub fn ask_fork(target: &Target, prompt: &str, model: Option<&str>, timeout: Duration) -> Result<Answer> {
    let claude = find_claude().ok_or_else(|| anyhow!("{}", crate::tr("找不到 claude 命令(可设 GTREE_CLAUDE_BIN)", "Can't find the claude command (set GTREE_CLAUDE_BIN)")))?;
    let mut cmd = Command::new(&claude);
    // 问题走 stdin 而不是命令行参数:`--disallowedTools` 收多个值,跟在后面的位置参数
    // 会被它当成又一个工具名吃掉(实测报「No deferred tool marker…Provide a prompt」)
    cmd.current_dir(&target.cwd)
        .args(["-p", "--resume", &target.session, "--fork-session", "--output-format", "json"])
        .args(["--disallowedTools", DENIED_TOOLS])
        .env("GTREE_FORK", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        cmd.args(["--model", m]);
    }
    for v in PARENT_VARS {
        cmd.env_remove(v);
    }
    let started = Instant::now();
    let mut child = cmd.spawn().with_context(|| format!("启动 {}", claude.display()))?;
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(prompt.as_bytes()).context("把问题写给分身")?;
        // drop 关掉管道:claude 读到 EOF 才开始答
    }
    // 读管道放线程里,免得输出大时子进程写满管道卡住、而我们在等它退出
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let out_t = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let err_t = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            if crate::en() {
                bail!("The other agent's fork didn't finish answering in {} s; gave up", timeout.as_secs());
            }
            bail!("对方的分身 {} 秒没答完,已放弃", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();
    let duration_ms = started.elapsed().as_millis() as i64;
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).map_err(|_| {
        let msg = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
        let msg = crate::look::truncate(msg, 300);
        if crate::en() {
            anyhow!("The fork gave no valid answer (exit code {:?}): {msg}", status.code())
        } else {
            anyhow!("分身没给出有效回答(退出码 {:?}):{msg}", status.code())
        }
    })?;
    if v.get("is_error").and_then(|b| b.as_bool()) == Some(true) {
        let r = v.get("result").and_then(|r| r.as_str()).unwrap_or(crate::tr("未知错误", "unknown error"));
        if crate::en() {
            bail!("The fork failed: {r}");
        }
        bail!("分身出错:{r}");
    }
    Ok(Answer {
        text: v.get("result").and_then(|r| r.as_str()).unwrap_or_default().to_string(),
        fork_session: v.get("session_id").and_then(|r| r.as_str()).unwrap_or_default().to_string(),
        cost_usd: v.get("total_cost_usd").and_then(|c| c.as_f64()).unwrap_or(0.0),
        duration_ms,
    })
}
