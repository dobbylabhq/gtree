//! Codex 集成(B3 第 1 期):把 gtree 的 hook 装进 `~/.codex/hooks.json`、替用户写好信任、注册 MCP。
//!
//! Codex 的 hook 是照 Claude Code 的格式做的(事件 / 输入字段 / 输出字段同名),所以三个脚本调的还是同一组
//! `gtree` 子命令,只是 `agent-event` 多带 `--agent codex`。和 Claude 集成(`claude_integration.rs`)不同的几处:
//!
//! - **信任**:Codex 要求第三方 hook 由用户在 `/hooks` 里审核信任(按 hook 内容的哈希),否则不跑。
//!   用户在 gtree 里点「连上 Codex」就是同意 —— 我们替他把**我们自己那几条**的 `trusted_hash` 写进
//!   `~/.codex/config.toml` 的 `[hooks.state."<键>"]`(算法见 [`trust_hash`],依据 Codex 开源代码里的哈希实现)。
//!   哈希是 Codex 内部实现,哪天对不上了 Codex 会跳过我们的 hook:状态页按「装了却从没收到 Codex 事件」提示去 `/hooks`。
//! - **信任按位置记**(键 = hooks.json 路径 : 事件 : 第几组 : 第几个):所以我们的条目**追加在每个事件的末尾**,
//!   重装时**原地替换**,不挪动别人条目的位置 —— 挪了别人已经信任的条目就会变成未信任。
//! - `config.toml` 只做文本增删(只动我们写过的那几段),不整体解析重写:用户的注释、格式原样保留。
//! - 只装全局 `~/.codex/hooks.json`:实测仓库级的在 `codex exec` 下不生效;`codex exec`(非交互)本来就不跑 hook。
//! - Codex 没有 Notification:「等你授权」靠 PermissionRequest;可信任的事件里没有 SessionEnd,不装。
//! - MCP 子进程拿不到会话变量:`codex mcp add` 时带 `GTREE_AGENT=codex`,会话靠进程链认(`mcp::session_by_agent_pid`)。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::claude_integration::{write_launcher, Env};
use crate::hook_kit::{self, Sub};

const AGENT: &str = "codex";
const PREFS_KEY: &str = "codex_integration";
const BACKUP_NAME: &str = "hooks.json.gtree.bak";
const CONFIG_BACKUP: &str = "config.toml.gtree.bak";

/// 三个脚本(内容只转发,判断都在 Rust 里)。文件名与 Claude 那边一样,但放在 `~/.codex/gtree/`。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Script {
    Agent,
    Context,
    Guard,
}

impl Script {
    const ALL: [Script; 3] = [Script::Agent, Script::Context, Script::Guard];

    fn file_name(self) -> &'static str {
        match self {
            Script::Agent => "agent-hook.sh",
            Script::Context => "session-context.sh",
            Script::Guard => "edit-guard.sh",
        }
    }

    fn sub(self) -> Sub {
        match self {
            Script::Agent => Sub::AgentEvent,
            Script::Context => Sub::SessionContext,
            Script::Guard => Sub::EditGuard,
        }
    }

    /// 脚本由 `hook_kit` 生成:gtree 不在 / 太旧 / 崩溃 / 卡住 / 输出不合格时都回 Codex 合格的 `{}`。
    fn content(self, exe: &str) -> String {
        let uses: Vec<(&str, u32)> = HOOKS.iter().filter(|h| h.script == self).map(|h| (h.event, h.timeout)).collect();
        hook_kit::script(AGENT, &format!("Codex · {}", self.sub().name()), self.sub(), exe, &uses)
    }
}

/// 一条要装的 hook。`event` 用 hooks.json 里的写法(驼峰),信任键里用蛇形(见 [`snake`])。`id` 存进「装过哪些」清单,别改。
struct Spec {
    id: &'static str,
    event: &'static str,
    matcher: &'static str,
    script: Script,
    timeout: u32,
}

/// Codex 上装哪些。对照 Claude 那张表:没有 Notification(等授权走 PermissionRequest)、没有 SessionEnd(不可信任);
/// 改文件的工具叫 `apply_patch`。
const HOOKS: &[Spec] = &[
    Spec { id: "SessionStart", event: "SessionStart", matcher: "", script: Script::Agent, timeout: 10 },
    Spec { id: "SessionStart.context", event: "SessionStart", matcher: "", script: Script::Context, timeout: 5 },
    Spec { id: "UserPromptSubmit", event: "UserPromptSubmit", matcher: "", script: Script::Agent, timeout: 10 },
    Spec { id: "UserPromptSubmit.guard", event: "UserPromptSubmit", matcher: "", script: Script::Guard, timeout: 5 },
    // request_user_input:Codex 停下来问你问题,也算「在等你」
    Spec { id: "PreToolUse", event: "PreToolUse", matcher: "Bash|apply_patch|request_user_input", script: Script::Agent, timeout: 10 },
    Spec { id: "PreToolUse.guard", event: "PreToolUse", matcher: "apply_patch", script: Script::Guard, timeout: 5 },
    Spec { id: "PermissionRequest", event: "PermissionRequest", matcher: "", script: Script::Agent, timeout: 10 },
    Spec { id: "PostToolUse.guard", event: "PostToolUse", matcher: "Bash", script: Script::Guard, timeout: 10 },
    Spec { id: "Stop", event: "Stop", matcher: "", script: Script::Agent, timeout: 10 },
    Spec { id: "Stop.guard", event: "Stop", matcher: "", script: Script::Guard, timeout: 5 },
];

/// `~/.gtree/settings.json` 里的 `codex_integration`。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub installed: bool,
    /// 我们写进 config.toml 的信任键 —— 卸载 / 重装时只删这些
    pub trusted_keys: Vec<String>,
    /// 装过哪些(`Spec::id`)。在清单里却不在 hooks.json 里的 = 用户手动删的,修复 / 升级不加回来。
    /// 空 = 加这份清单之前装的:按「全都装过」算
    pub known_hooks: Vec<String>,
}

fn known(rec: &Record) -> Vec<String> {
    if rec.known_hooks.is_empty() {
        HOOKS.iter().map(|h| h.id.to_string()).collect()
    } else {
        rec.known_hooks.clone()
    }
}

fn load_record(env: &Env) -> Record {
    crate::prefs::get_at(&env.prefs_path(), PREFS_KEY).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

fn save_record(env: &Env, r: &Record) {
    if let Ok(v) = serde_json::to_value(r) {
        crate::prefs::set_at(&env.prefs_path(), PREFS_KEY, v);
    }
}

/// Codex 的配置目录:`$CODEX_HOME`,没设就是 `~/.codex`。
pub fn codex_home(env: &Env) -> PathBuf {
    std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| env.home.join(".codex"))
}

fn scripts_dir(env: &Env) -> PathBuf {
    codex_home(env).join("gtree")
}

fn hooks_path(env: &Env) -> PathBuf {
    codex_home(env).join("hooks.json")
}

fn config_path(env: &Env) -> PathBuf {
    codex_home(env).join("config.toml")
}

/// hook 的命令:脚本在才跑(带上事件名);不在(卸载没清干净、目录被删)就把输入读掉、照样回 `{}` ——
/// 否则 Codex 每个事件都报一次 hook 出错(包一层的写法本身就是兜底卸载残留)。见 `hook_kit::command`。
fn command_for(dir: &Path, spec: &Spec) -> String {
    hook_kit::command(&dir.join(spec.script.file_name()), AGENT, spec.event)
}

/// hooks.json 里有没有这一条(按事件 + matcher + 脚本路径认),以及它是不是这一版的命令。
fn find(root: &Value, dir: &Path, spec: &Spec) -> (bool, bool) {
    let needle = dir.join(spec.script.file_name()).to_string_lossy().to_string();
    let want = command_for(dir, spec);
    let groups = root.get("hooks").and_then(|h| h.get(spec.event)).and_then(Value::as_array);
    for g in groups.into_iter().flatten() {
        if g.get("matcher").and_then(Value::as_str).unwrap_or("") != spec.matcher {
            continue;
        }
        if serde_json::to_string(g).unwrap_or_default().contains(&needle) {
            return (true, g.pointer("/hooks/0/command").and_then(Value::as_str) == Some(want.as_str()));
        }
    }
    (false, false)
}

/// 认「自己的条目」:命令里出现我们脚本的完整路径(同 Claude 那边,不用目录前缀)。
fn needles(dir: &Path) -> Vec<String> {
    Script::ALL.iter().map(|s| dir.join(s.file_name()).to_string_lossy().to_string()).collect()
}

fn is_own(group: &Value, needles: &[String]) -> bool {
    let text = serde_json::to_string(group).unwrap_or_default();
    needles.iter().any(|n| text.contains(n.as_str()))
}

// ───────────────────────── 找 codex ─────────────────────────

/// codex 可执行文件:PATH 里的(终端装的),再看桌面 app 自带的那份。
pub fn find_codex() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GTREE_CODEX_BIN").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    std::env::split_paths(&path)
        .chain([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
            home.join(".local/bin"),
            home.join(".npm-global/bin"),
        ])
        .map(|d| d.join("codex"))
        .chain([
            PathBuf::from("/Applications/Codex.app/Contents/Resources/codex"),
            home.join("Applications/Codex.app/Contents/Resources/codex"),
        ])
        .find(|p| p.is_file())
}

/// 这台机器上有没有 Codex(装了命令行、桌面 app,或者用过 —— 有 `~/.codex`)。
pub fn detected(env: &Env) -> bool {
    find_codex().is_some() || codex_home(env).is_dir()
}

// ───────────────────────── 信任 ─────────────────────────

/// hooks.json 里的事件名 → Codex 信任键 / 哈希里用的蛇形写法。
fn snake(event: &str) -> String {
    let mut out = String::new();
    for (i, c) in event.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// 键名排序、无空白的 JSON(= JS 的 `JSON.stringify` 作用在按键排过序的对象上)。
fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let body: Vec<String> = keys
                .iter()
                .map(|k| format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), canonical(&m[k.as_str()])))
                .collect();
            format!("{{{}}}", body.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// 一条 command hook 的信任哈希(与 Codex 0.140 源码里的算法一致):
/// `sha256:` + sha256(规范 JSON `{event_name, hooks:[{type,command,timeout,async}], matcher?}`)。
/// user_prompt_submit / stop 不带 matcher;其余事件有 matcher 才带。
fn trust_hash(event_snake: &str, matcher: Option<&str>, command: &str, timeout: u32) -> String {
    use sha2::{Digest, Sha256};
    let mut node = json!({
        "event_name": event_snake,
        "hooks": [{ "type": "command", "command": command, "timeout": timeout.max(1), "async": false }],
    });
    let takes_matcher = !matches!(event_snake, "user_prompt_submit" | "stop");
    if let (true, Some(m)) = (takes_matcher, matcher) {
        node["matcher"] = json!(m);
    }
    let digest = Sha256::digest(canonical(&node).as_bytes());
    format!("sha256:{}", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// TOML 基本字符串里的转义(反斜杠、双引号)。
fn toml_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn state_header(key: &str) -> String {
    format!("[hooks.state.\"{}\"]", toml_str(key))
}

/// 从 config.toml 文本里删掉这些键的 `[hooks.state."<键>"]` 段:表头 + 紧跟着的 `键 = 值` 行,
/// 遇到空行 / 注释 / 下一个表头就停(后面的注释多半是写给下一节的)。别的原样保留。
fn remove_state_blocks(text: &str, keys: &[String]) -> String {
    let headers: Vec<String> = keys.iter().map(|k| state_header(k)).collect();
    let mut out = String::new();
    let mut skipping = false;
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        if skipping && (t.is_empty() || t.starts_with('#') || t.starts_with('[')) {
            skipping = false;
        }
        if t.starts_with('[') && headers.iter().any(|h| h == t) {
            skipping = true;
        }
        if !skipping {
            out.push_str(line);
        }
    }
    // Codex 自己写信任时会先建一个空的 `[hooks.state]` 表头;下面的键都删完了就把它也去掉
    if !out.lines().any(|l| l.trim_start().starts_with("[hooks.state.")) {
        let lines: Vec<&str> = out.split_inclusive('\n').collect();
        let mut kept = String::new();
        for (i, line) in lines.iter().enumerate() {
            if line.trim() == "[hooks.state]" {
                let next = lines[i + 1..].iter().map(|l| l.trim()).find(|l| !l.is_empty());
                if next.is_none_or(|n| n.starts_with('[')) {
                    continue;
                }
            }
            kept.push_str(line);
        }
        out = kept;
    }
    // 删段落后可能留下连着的空行,收成一个;文末只留一个换行
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    if out.ends_with("\n\n") {
        out = format!("{}\n", out.trim_end_matches('\n'));
    }
    out
}

fn append_state_blocks(text: &str, entries: &[(String, String)]) -> String {
    let mut out = text.trim_end_matches('\n').to_string();
    for (key, hash) in entries {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&format!("{}\nenabled = true\ntrusted_hash = \"{}\"", state_header(key), toml_str(hash)));
    }
    out.push('\n');
    out
}

/// 别人的组在 `before` → `after` 之间换了位置的,给出它们每个 handler 的(旧键, 新键)。
/// 别人的组相对顺序不变(我们只删 / 改自己的、新的追加在末尾),逐事件把别人的组按顺序对上即可。
fn others_moved(before: &Value, after: &Value, nd: &[String], source: &Path) -> Vec<(String, String)> {
    let src = source.to_string_lossy();
    let mut out = Vec::new();
    let Some(bh) = before.get("hooks").and_then(Value::as_object) else { return out };
    for (ev, arr) in bh {
        let Some(arr) = arr.as_array() else { continue };
        let old_ix: Vec<(usize, usize)> = arr
            .iter()
            .enumerate()
            .filter(|(_, g)| !is_own(g, nd))
            .map(|(i, g)| (i, g.get("hooks").and_then(Value::as_array).map_or(0, |h| h.len())))
            .collect();
        let new_ix: Vec<usize> = after
            .pointer(&format!("/hooks/{}", ev.replace('~', "~0").replace('/', "~1")))
            .and_then(Value::as_array)
            .map(|a| a.iter().enumerate().filter(|(_, g)| !is_own(g, nd)).map(|(i, _)| i).collect())
            .unwrap_or_default();
        let ev_snake = snake(ev);
        for ((oi, handlers), ni) in old_ix.into_iter().zip(new_ix) {
            if oi != ni {
                for hi in 0..handlers {
                    out.push((format!("{src}:{ev_snake}:{oi}:{hi}"), format!("{src}:{ev_snake}:{ni}:{hi}")));
                }
            }
        }
    }
    out
}

/// 把 config.toml 里这些键的 `[hooks.state."<旧键>"]` 表头改成新键(信任跟着 hook 挪位置)。
fn rename_state_blocks(text: &str, moves: &[(String, String)]) -> String {
    if moves.is_empty() {
        return text.to_string();
    }
    text.split_inclusive('\n')
        .map(|line| {
            let t = line.trim();
            match moves.iter().find(|(o, _)| state_header(o) == t) {
                Some((_, n)) => line.replace(t, &state_header(n)),
                None => line.to_string(),
            }
        })
        .collect()
}

/// 用 Codex 自己的 app-server 写信任(Codex 公开的 JSON-RPC 接口):`hooks/list` 拿到我们每条的
/// key 和 Codex 自己算的 `currentHash` → `config/batchWrite` upsert `hooks.state` → 再 `hooks/list` 核对都是 trusted。
/// 返回写了信任的键。起不来、超时、核对不过都返回错误,调用方退回自算哈希。
fn trust_via_app_server(env: &Env, nd: &[String], expected: usize) -> Result<Vec<String>, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    let bin = find_codex().ok_or("codex not found")?;
    let mut child = Command::new(bin)
        .arg("app-server")
        .env("CODEX_HOME", codex_home(env))
        .current_dir(&env.home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let (tx, rx) = mpsc::channel::<Value>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if tx.send(v).is_err() {
                    break;
                }
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut next_id = 0u64;
    let mut call = |method: &str, params: Value| -> Result<Value, String> {
        next_id += 1;
        let id = next_id;
        writeln!(stdin, "{}", json!({ "id": id, "method": method, "params": params })).map_err(|e| e.to_string())?;
        stdin.flush().map_err(|e| e.to_string())?;
        loop {
            let left = deadline.checked_duration_since(Instant::now()).ok_or("timeout")?;
            let v = rx.recv_timeout(left).map_err(|_| "timeout".to_string())?;
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(e) = v.get("error") {
                    return Err(e.to_string());
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    };
    let result = (|| {
        call(
            "initialize",
            json!({ "clientInfo": { "name": "gtree", "title": null, "version": env!("CARGO_PKG_VERSION") },
                    "capabilities": { "experimentalApi": false, "requestAttestation": false } }),
        )?;
        let cwd = env.home.to_string_lossy().to_string();
        let ours = |list: &Value| -> Vec<(String, String, String)> {
            list.get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .flat_map(|e| e.get("hooks").and_then(Value::as_array).cloned().unwrap_or_default())
                .filter(|h| h.get("command").and_then(Value::as_str).is_some_and(|c| nd.iter().any(|n| c.contains(n.as_str()))))
                .map(|h| {
                    let s = |k: &str| h.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                    (s("key"), s("currentHash"), s("trustStatus"))
                })
                .collect()
        };
        let listed = ours(&call("hooks/list", json!({ "cwds": [cwd] }))?);
        if listed.len() != expected {
            return Err(format!("hooks/list 只列出 {} / {expected} 条", listed.len()));
        }
        let need: serde_json::Map<String, Value> = listed
            .iter()
            .filter(|(_, _, st)| st != "trusted")
            .map(|(k, h, _)| (k.clone(), json!({ "trusted_hash": h })))
            .collect();
        if !need.is_empty() {
            call(
                "config/batchWrite",
                json!({ "edits": [{ "keyPath": "hooks.state", "value": Value::Object(need), "mergeStrategy": "upsert" }],
                        "reloadUserConfig": true }),
            )?;
        }
        let verified = ours(&call("hooks/list", json!({ "cwds": [cwd] }))?);
        if verified.len() != expected || verified.iter().any(|(_, _, st)| st != "trusted") {
            return Err("核对没通过".into());
        }
        Ok(verified.into_iter().map(|(k, _, _)| k).collect())
    })();
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// 在 gtree 里开 Codex 之前,把这个仓库(主 worktree 的根)写成 Codex 的受信任项目,免得每个新 worktree 第一次开
/// Codex 都先问一遍「是否信任这个目录」。已经有这一项的不动(用户可能设成了别的)。
pub fn trust_project(env: &Env, repo_root: &Path) {
    let root = std::fs::canonicalize(repo_root).unwrap_or(repo_root.to_path_buf());
    let header = format!("[projects.\"{}\"]", toml_str(&root.to_string_lossy()));
    let cfg = config_path(env);
    let old = std::fs::read_to_string(&cfg).unwrap_or_default();
    if old.lines().any(|l| l.trim() == header) {
        return;
    }
    let mut text = old.trim_end_matches('\n').to_string();
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(&format!("{header}\ntrust_level = \"trusted\"\n"));
    let _ = write_with_backup(&cfg, &text, None);
}

// ───────────────────────── 状态 ─────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// 这台机器上有 Codex
    pub detected: bool,
    /// hooks.json 里有我们的条目(用户把我们的条目全删光了 = 没连上)
    pub installed: bool,
    /// 该装的(用户没删的)条目、脚本、信任都齐(没齐 = 需要修复)
    pub complete: bool,
    /// hooks.json 读不了(坏 JSON 等)—— 这时不动它
    pub bad_file: Option<String>,
    /// 装着,但脚本 / 命令是旧版本的(或这一版新加了 hook):启动时自动升级(不加回用户删掉的)
    pub needs_upgrade: bool,
    /// 装过、被用户手动删掉的条目(`Spec::id`)
    pub removed: Vec<String>,
}

pub fn status(env: &Env) -> Status {
    let mut st = Status { detected: detected(env), ..Default::default() };
    let root = match read_hooks(&hooks_path(env)) {
        Ok(v) => v,
        Err(e) => {
            st.bad_file = Some(e);
            return st;
        }
    };
    let dir = scripts_dir(env);
    let nd = needles(&dir);
    let own: usize = root
        .get("hooks")
        .and_then(Value::as_object)
        .map(|h| h.values().filter_map(Value::as_array).flatten().filter(|g| is_own(g, &nd)).count())
        .unwrap_or(0);
    st.installed = own > 0;
    if !st.installed {
        return st;
    }
    let rec = load_record(env);
    let known = known(&rec);
    let found: Vec<(&Spec, bool, bool)> = HOOKS.iter().map(|h| {
        let (p, c) = find(&root, &dir, h);
        (h, p, c)
    }).collect();
    st.removed = found.iter().filter(|(h, p, _)| !p && known.iter().any(|k| k == h.id)).map(|(h, _, _)| h.id.to_string()).collect();
    let present = found.iter().filter(|(_, p, _)| *p).count();
    // 我们的条目得是这一版的写法(命令、matcher 改过的旧安装、多出来的组都算要升级)
    let cmds_ok = found.iter().all(|(_, p, c)| !p || *c) && own == present;
    let missing_new = found.iter().any(|(h, p, _)| !p && !known.iter().any(|k| k == h.id));
    let launcher = env.launcher_cmd();
    let scripts_ok = Script::ALL
        .iter()
        .filter(|s| found.iter().any(|(h, p, _)| *p && h.script == **s))
        .all(|s| std::fs::read_to_string(dir.join(s.file_name())).is_ok_and(|t| t == s.content(&launcher)));
    let config = std::fs::read_to_string(config_path(env)).unwrap_or_default();
    let trusted = !rec.trusted_keys.is_empty() && rec.trusted_keys.iter().all(|k| config.contains(&state_header(k)));
    st.complete = cmds_ok && scripts_ok && !missing_new && trusted;
    st.needs_upgrade = !cmds_ok || !scripts_ok || missing_new;
    st
}

/// 读 hooks.json:不存在 = 空;坏 JSON / 不是对象 = 错误(调用方据此拒绝改动)。
fn read_hooks(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.to_string()),
        Ok(s) if s.trim().is_empty() => Ok(json!({})),
        Ok(s) => match serde_json::from_str::<Value>(&s) {
            Ok(v) if v.is_object() => Ok(v),
            Ok(_) => Err("not a JSON object".into()),
            Err(e) => Err(e.to_string()),
        },
    }
}

// ───────────────────────── 装 / 卸 ─────────────────────────

/// 一次安装 / 卸载的结果。`error` 有值就是失败了(停在那一步,前面做过的不回滚 —— 都是幂等的,重来即可)。
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub hooks: usize,
    pub backup: Option<PathBuf>,
    pub mcp: Option<Result<(), String>>,
    pub error: Option<String>,
}

impl Report {
    pub fn ok(&self) -> bool {
        self.error.is_none()
    }
    fn fail(mut self, what: impl std::fmt::Display) -> Self {
        self.error = Some(what.to_string());
        self
    }
}

fn write_with_backup(path: &Path, text: &str, backup: Option<&Path>) -> std::io::Result<Option<PathBuf>> {
    let saved = match backup {
        Some(b) if path.exists() => {
            std::fs::copy(path, b)?;
            Some(b.to_path_buf())
        }
        _ => None,
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)?;
    Ok(saved)
}

/// 装(幂等):脚本 → hooks.json(每个事件里我们的组原地替换 / 追加到末尾)→ 信任 → MCP。
/// 已经装着时(修复、升级)**不加回用户删掉的条目**;没装时(全新连上)全部装上。
pub fn install(env: &Env, mcp: bool) -> Report {
    install_with(env, mcp, true)
}

/// `app_server`:信任先走 Codex 自己的 app-server(测试里关掉,免得起真的 codex)。
fn install_with(env: &Env, mcp: bool, app_server: bool) -> Report {
    let mut rep = Report::default();
    let hooks_file = hooks_path(env);
    let mut root = match read_hooks(&hooks_file) {
        Ok(v) => v,
        Err(e) => return rep.fail(format!("{}: {e}", hooks_file.display())),
    };
    let st = status(env);
    let skip: Vec<String> = if st.installed { st.removed } else { Vec::new() };
    let enabled: Vec<&Spec> = HOOKS.iter().filter(|h| !skip.iter().any(|s| s == h.id)).collect();

    // 0) 固定入口(同 Claude:先指向执行安装的这个 gtree,正式版启动时再改指向自己)
    let transient = crate::updater::is_translocated(Path::new(&env.exe));
    if !(transient && env.launcher().exists()) {
        if let Err(e) = write_launcher(env, &env.exe) {
            return rep.fail(format!("{}: {e}", env.launcher().display()));
        }
    }
    let launcher = env.launcher_cmd();
    if !hook_kit::path_is_safe(&launcher) {
        return rep.fail(format!("{launcher}: 路径里有引号等特殊字符"));
    }

    // 1) 脚本
    let dir = scripts_dir(env);
    for s in Script::ALL {
        let p = dir.join(s.file_name());
        if let Err(e) = hook_kit::write_script(&p, &s.content(&launcher)) {
            return rep.fail(format!("{}: {e}", p.display()));
        }
    }

    // 2) hooks.json
    let nd = needles(&dir);
    let before = root.clone();
    let obj = root.as_object_mut().expect("read_hooks 保证是对象");
    let hooks = obj.entry("hooks").or_insert_with(|| json!({}));
    if !hooks.is_object() {
        *hooks = json!({});
    }
    let hooks = hooks.as_object_mut().expect("just set");
    let mut events: Vec<&str> = HOOKS.iter().map(|h| h.event).collect();
    events.dedup();
    for event in &events {
        let wanted: Vec<Value> = enabled
            .iter()
            .filter(|h| h.event == *event)
            .map(|h| {
                let mut g = json!({ "hooks": [{ "type": "command", "command": command_for(&dir, h), "timeout": h.timeout }] });
                if !h.matcher.is_empty() {
                    g["matcher"] = json!(h.matcher);
                }
                g
            })
            .collect();
        let slot = hooks.entry(event.to_string()).or_insert_with(|| json!([]));
        if !slot.is_array() {
            *slot = json!([]);
        }
        let arr = slot.as_array_mut().expect("array");
        // 我们已有的组按原位置换成新的;多出来的(旧版本装多了)删掉;不够的追加在末尾
        let mut own_ix: Vec<usize> = arr.iter().enumerate().filter(|(_, g)| is_own(g, &nd)).map(|(i, _)| i).collect();
        let mut fresh = wanted.into_iter();
        for &i in &own_ix {
            match fresh.next() {
                Some(g) => arr[i] = g,
                None => arr[i] = Value::Null,
            }
        }
        arr.retain(|g| !g.is_null());
        arr.extend(fresh);
        own_ix.clear();
    }
    // 别的事件里残留的我们的组(以前装过、这一版不装了)
    for (ev, arr) in hooks.iter_mut() {
        if events.contains(&ev.as_str()) {
            continue;
        }
        if let Some(a) = arr.as_array_mut() {
            a.retain(|g| !is_own(g, &nd));
        }
    }
    hooks.retain(|_, v| !v.as_array().is_some_and(|a| a.is_empty()));
    let text = match serde_json::to_string_pretty(&root) {
        Ok(t) => t,
        Err(e) => return rep.fail(e),
    };
    match write_with_backup(&hooks_file, &text, Some(&codex_home(env).join(BACKUP_NAME))) {
        Ok(b) => rep.backup = b,
        Err(e) => return rep.fail(format!("{}: {e}", hooks_file.display())),
    }
    rep.hooks = enabled.len();
    let source = std::fs::canonicalize(&hooks_file).unwrap_or(hooks_file.clone());
    // 删掉旧版本多装的组可能让别人的组往前挪:它们的信任跟着搬到新位置
    let moves = others_moved(&before, &root, &nd, &source);

    // 3) 信任。先走 Codex 自己的 app-server(hooks/list 拿 Codex 算的哈希 → config/batchWrite → 再核对),
    //    Codex 哪天改了哈希算法也不会悄悄失效;起不来 / 核对不过,再按自算的哈希写(算法同 `trust_hash`)
    let mut rec = load_record(env);
    rec.known_hooks = HOOKS.iter().map(|h| h.id.to_string()).collect();
    let cfg = config_path(env);
    if !moves.is_empty() {
        if let Ok(old) = std::fs::read_to_string(&cfg) {
            let _ = std::fs::write(&cfg, rename_state_blocks(&old, &moves));
        }
    }
    if app_server {
        if let Ok(keys) = trust_via_app_server(env, &nd, enabled.len()) {
            // 旧位置留下的、这次没用上的我们的键清掉
            let stale: Vec<String> = rec.trusted_keys.iter().filter(|k| !keys.contains(k)).cloned().collect();
            if let Ok(old) = std::fs::read_to_string(&cfg) {
                let t = remove_state_blocks(&old, &stale);
                if t != old {
                    let _ = std::fs::write(&cfg, t);
                }
            }
            rec.trusted_keys = keys;
            rec.installed = true;
            save_record(env, &rec);
            if mcp {
                rep.mcp = Some(mcp_register(&launcher));
            }
            return rep;
        }
    }
    let mut trust: Vec<(String, String)> = Vec::new();
    if let Some(hooks) = root.get("hooks").and_then(Value::as_object) {
        for (ev, arr) in hooks {
            let Some(arr) = arr.as_array() else { continue };
            for (gi, g) in arr.iter().enumerate().filter(|(_, g)| is_own(g, &nd)) {
                let matcher = g.get("matcher").and_then(Value::as_str);
                let Some(handlers) = g.get("hooks").and_then(Value::as_array) else { continue };
                for (hi, h) in handlers.iter().enumerate() {
                    let cmd = h.get("command").and_then(Value::as_str).unwrap_or_default();
                    let timeout = h.get("timeout").and_then(Value::as_u64).unwrap_or(600) as u32;
                    let ev_snake = snake(ev);
                    let key = format!("{}:{ev_snake}:{gi}:{hi}", source.to_string_lossy());
                    trust.push((key, trust_hash(&ev_snake, matcher, cmd, timeout)));
                }
            }
        }
    }
    let old = std::fs::read_to_string(&cfg).unwrap_or_default();
    let mut drop_keys = rec.trusted_keys.clone();
    drop_keys.extend(trust.iter().map(|(k, _)| k.clone()));
    let new_text = append_state_blocks(&remove_state_blocks(&old, &drop_keys), &trust);
    if new_text != old {
        if let Err(e) = write_with_backup(&cfg, &new_text, Some(&codex_home(env).join(CONFIG_BACKUP))) {
            return rep.fail(format!("{}: {e}", cfg.display()));
        }
    }
    rec.trusted_keys = trust.into_iter().map(|(k, _)| k).collect();
    rec.installed = true;
    save_record(env, &rec);

    // 4) MCP
    if mcp {
        rep.mcp = Some(mcp_register(&launcher));
    }
    rep
}

/// 卸:删 hooks.json 里我们的组、config.toml 里我们写的信任、脚本、MCP 注册。别人的一律不动。
pub fn uninstall(env: &Env, mcp: bool) -> Report {
    let mut rep = Report::default();
    let hooks_file = hooks_path(env);
    let dir = scripts_dir(env);
    let nd = needles(&dir);
    let mut moved: Vec<(String, String)> = Vec::new();
    match read_hooks(&hooks_file) {
        Err(e) => return rep.fail(format!("{}: {e}", hooks_file.display())),
        Ok(mut root) if hooks_file.exists() => {
            let before = root.clone();
            if let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) {
                for (_, arr) in hooks.iter_mut() {
                    if let Some(a) = arr.as_array_mut() {
                        a.retain(|g| !is_own(g, &nd));
                    }
                }
                hooks.retain(|_, v| !v.as_array().is_some_and(|a| a.is_empty()));
            }
            // 删完只剩空的 `hooks`:去掉这个空壳键(原来就没有 / 空的,语义一样)
            if root.get("hooks").and_then(Value::as_object).is_some_and(|h| h.is_empty()) && before != root {
                root.as_object_mut().expect("object").remove("hooks");
            }
            let empty = root.as_object().is_some_and(|o| o.is_empty());
            let res = if empty {
                // 文件里只剩我们留下的空壳:删掉,别给用户留一个空 hooks.json
                std::fs::remove_file(&hooks_file)
            } else {
                serde_json::to_string_pretty(&root)
                    .map_err(std::io::Error::other)
                    .and_then(|t| std::fs::write(&hooks_file, t))
            };
            if let Err(e) = res {
                return rep.fail(format!("{}: {e}", hooks_file.display()));
            }
            // 我们的组删掉后,排在后面的别人的组往前挪了:把它们的信任搬到新位置,别让人家变成「未信任」
            let source = std::fs::canonicalize(&hooks_file).unwrap_or(hooks_file.clone());
            moved = others_moved(&before, &root, &nd, &source);
        }
        Ok(_) => {}
    }
    let mut rec = load_record(env);
    let cfg = config_path(env);
    if let Ok(old) = std::fs::read_to_string(&cfg) {
        let new_text = rename_state_blocks(&remove_state_blocks(&old, &rec.trusted_keys), &moved);
        if new_text != old {
            if let Err(e) = std::fs::write(&cfg, new_text) {
                return rep.fail(format!("{}: {e}", cfg.display()));
            }
        }
    }
    for s in Script::ALL {
        let _ = std::fs::remove_file(dir.join(s.file_name()));
        let _ = std::fs::remove_file(dir.join(s.file_name()).with_extension("sh.gtree.tmp"));
    }
    if std::fs::read_dir(&dir).is_ok_and(|mut it| it.next().is_none()) {
        let _ = std::fs::remove_dir(&dir);
    }
    // 备份只为装 / 卸的那一刻兜底,卸干净之后就没用了
    for b in [BACKUP_NAME, CONFIG_BACKUP] {
        let _ = std::fs::remove_file(codex_home(env).join(b));
    }
    rec.trusted_keys.clear();
    rec.known_hooks.clear();
    rec.installed = false;
    save_record(env, &rec);
    if mcp {
        rep.mcp = Some(mcp_unregister());
    }
    rep
}

// ───────────────────────── MCP ─────────────────────────

/// 用 codex 自己的命令改它的配置(和 Claude 那边一样,不手改 config.toml 里的 mcp_servers)。
fn mcp_register(launcher: &str) -> Result<(), String> {
    let Some(bin) = find_codex() else {
        return Err(format!("codex mcp add gtree --env GTREE_AGENT=codex -- \"{launcher}\" mcp"));
    };
    let _ = std::process::Command::new(&bin)
        .args(["mcp", "remove", "gtree"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match std::process::Command::new(&bin)
        .args(["mcp", "add", "gtree", "--env", "GTREE_AGENT=codex", "--", launcher, "mcp"])
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
        Err(e) => Err(e.to_string()),
    }
}

fn mcp_unregister() -> Result<(), String> {
    let Some(bin) = find_codex() else { return Ok(()) };
    std::process::Command::new(&bin)
        .args(["mcp", "remove", "gtree"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_env(tag: &str) -> (tempdir::Guard, Env) {
        let dir = std::env::temp_dir().join(format!("gtree-codex-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".codex")).unwrap();
        (tempdir::Guard(dir.clone()), Env { home: dir, exe: "/Applications/gtree.app/Contents/MacOS/gtree".into() })
    }

    mod tempdir {
        pub struct Guard(pub std::path::PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn 事件名转蛇形() {
        assert_eq!(snake("PreToolUse"), "pre_tool_use");
        assert_eq!(snake("UserPromptSubmit"), "user_prompt_submit");
        assert_eq!(snake("Stop"), "stop");
    }

    #[test]
    fn 规范_json_按键排序且无空白() {
        let v = json!({ "b": 1, "a": { "d": [true, "x"], "c": null } });
        assert_eq!(canonical(&v), r#"{"a":{"c":null,"d":[true,"x"]},"b":1}"#);
    }

    #[test]
    fn 信任哈希_user_prompt_submit_与_stop_不带_matcher() {
        assert_eq!(trust_hash("stop", Some("x"), "c", 5), trust_hash("stop", None, "c", 5));
        assert_ne!(trust_hash("pre_tool_use", Some("Bash"), "c", 5), trust_hash("pre_tool_use", None, "c", 5));
        assert!(trust_hash("stop", None, "c", 5).starts_with("sha256:"));
    }

    #[test]
    fn config_toml_只删自己那几段() {
        let text = "model = \"x\"\n\n[hooks.state.\"/h.json:stop:0:0\"]\nenabled = true\ntrusted_hash = \"sha256:aa\"\n\n# 用户的注释\n[mcp_servers.other]\ncommand = \"y\"\n";
        let out = remove_state_blocks(text, &["/h.json:stop:0:0".to_string()]);
        assert_eq!(out, "model = \"x\"\n\n# 用户的注释\n[mcp_servers.other]\ncommand = \"y\"\n");
        let back = append_state_blocks(&out, &[("/h.json:stop:0:0".into(), "sha256:bb".into())]);
        assert!(back.ends_with("[hooks.state.\"/h.json:stop:0:0\"]\nenabled = true\ntrusted_hash = \"sha256:bb\"\n"));
        assert!(back.contains("# 用户的注释"));
        // Codex 写信任时建的空 `[hooks.state]`:我们的键删完后一并去掉;有别人的键时保留
        let codex = "model = \"x\"\n\n[hooks.state]\n\n[hooks.state.\"/h.json:stop:0:0\"]\ntrusted_hash = \"sha256:aa\"\n";
        assert_eq!(remove_state_blocks(codex, &["/h.json:stop:0:0".to_string()]), "model = \"x\"\n");
        let shared = format!("{codex}\n[hooks.state.\"/h.json:stop:1:0\"]\ntrusted_hash = \"sha256:bb\"\n");
        assert!(remove_state_blocks(&shared, &["/h.json:stop:0:0".to_string()]).contains("[hooks.state]"));
    }

    #[test]
    fn 安装_重装_卸载_不动别人的条目() {
        let (_g, env) = temp_env("install");
        let other = json!({ "hooks": { "Stop": [ { "hooks": [ { "type": "command", "command": "/bin/sh /other/tool.sh" } ] } ] } });
        std::fs::write(hooks_path(&env), other.to_string()).unwrap();
        std::fs::write(config_path(&env), "model = \"gpt-5.5\"\n").unwrap();

        assert!(install_with(&env, false, false).ok());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(hooks_path(&env)).unwrap()).unwrap();
        let stop = v["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 3, "别人的 1 组 + 我们的 2 组");
        assert!(stop[0].to_string().contains("/other/tool.sh"), "别人的条目位置不动");
        let cfg = std::fs::read_to_string(config_path(&env)).unwrap();
        assert!(cfg.starts_with("model = \"gpt-5.5\"\n"));
        assert_eq!(cfg.matches("[hooks.state.").count(), HOOKS.len());
        assert!(cfg.contains(":stop:1:0\"]") && cfg.contains(":stop:2:0\"]"));
        let st = status(&env);
        assert!(st.installed && st.complete, "{st:?}");

        // 重装:收敛,不叠加
        assert!(install_with(&env, false, false).ok());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(hooks_path(&env)).unwrap()).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 3);
        assert_eq!(std::fs::read_to_string(config_path(&env)).unwrap().matches("[hooks.state.").count(), HOOKS.len());

        // 卸载:只剩别人的,config.toml 回到原样
        assert!(uninstall(&env, false).ok());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(hooks_path(&env)).unwrap()).unwrap();
        assert_eq!(v, other);
        assert_eq!(std::fs::read_to_string(config_path(&env)).unwrap(), "model = \"gpt-5.5\"\n");
        assert!(!scripts_dir(&env).exists());
    }

    #[test]
    fn 卸载时别人的组往前挪_信任跟着搬() {
        let (_g, env) = temp_env("moves");
        std::fs::write(config_path(&env), "").unwrap();
        // 先装我们的,再有别人的组排在我们后面(比如之后装的另一个工具)
        assert!(install_with(&env, false, false).ok());
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(hooks_path(&env)).unwrap()).unwrap();
        v["hooks"]["Stop"].as_array_mut().unwrap().push(json!({ "hooks": [ { "type": "command", "command": "/bin/sh /other/tool.sh" } ] }));
        std::fs::write(hooks_path(&env), v.to_string()).unwrap();
        let src = std::fs::canonicalize(hooks_path(&env)).unwrap().to_string_lossy().to_string();
        let old_key = format!("{src}:stop:2:0");
        let cfg = std::fs::read_to_string(config_path(&env)).unwrap();
        std::fs::write(config_path(&env), format!("{cfg}\n{}\nenabled = true\ntrusted_hash = \"sha256:other\"\n", state_header(&old_key))).unwrap();

        assert!(uninstall(&env, false).ok());
        let cfg = std::fs::read_to_string(config_path(&env)).unwrap();
        assert!(cfg.contains(&state_header(&format!("{src}:stop:0:0"))), "别人的信任搬到了新位置:\n{cfg}");
        assert!(cfg.contains("sha256:other"));
        assert!(!cfg.contains(&state_header(&old_key)));
        assert_eq!(cfg.matches("[hooks.state.").count(), 1, "我们的都删了,只剩别人的");
    }

    #[test]
    fn hook_命令在脚本不在时也回合法响应() {
        let dir = Path::new("/nonexistent/gtree");
        let cmd = command_for(dir, &HOOKS[0]);
        let out = std::process::Command::new("/bin/sh").arg("-c").arg(&cmd).stdin(std::process::Stdio::null()).output().unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "{}");
    }

    /// 每个事件 × gtree 的每种坏法:跑真实生成的命令 + 脚本,Codex 拿到的必须是 `{}`,退出码 0、没有 stderr、不超时。
    #[test]
    fn 每个事件_gtree_怎么坏_codex_都拿到合格的放行响应() {
        use crate::hook_kit::harness::{self, Fake};
        let t = harness::tmp("codex-failopen");
        let dir = t.0.join("gtree");
        let payload = |ev: &str| json!({ "session_id": "s1", "hook_event_name": ev, "cwd": "/nonexistent" }).to_string();
        for fake in harness::ALL_BAD.into_iter().chain([Fake::Echo("{\"decision\":\"block\",\"reason\":\"x\"}")]) {
            let exe = harness::fake_gtree(&t.0, fake);
            for s in Script::ALL {
                hook_kit::write_script(&dir.join(s.file_name()), &s.content(&exe.to_string_lossy())).unwrap();
            }
            std::thread::scope(|sc| {
                for spec in HOOKS {
                    let (dir, payload) = (&dir, &payload);
                    sc.spawn(move || {
                        let (out, err, ok, took) = harness::run_hook(&command_for(dir, spec), &payload(spec.event));
                        assert!(ok && err.is_empty(), "{fake:?} {}: {err}", spec.id);
                        let c = gtree_core::hook_adapter::contract_for(AGENT, spec.event);
                        assert!(c.accepts(&out), "{fake:?} {}: {out:?}", spec.id);
                        if !matches!(fake, Fake::Echo(_)) || spec.script == Script::Agent {
                            assert_eq!(out, "{}\n", "{fake:?} {}", spec.id);
                        }
                        assert!(took.as_secs() < spec.timeout as u64, "{fake:?} {} 用了 {took:?}", spec.id);
                    });
                }
            });
        }
    }

    #[test]
    fn 用户删掉的条目_修复不加回来_卸载后回到原样() {
        let (_g, env) = temp_env("removed");
        let user = json!({ "hooks": { "Stop": [ { "hooks": [ { "type": "command", "command": "/bin/sh /other/tool.sh" } ] } ] }, "x": 1 });
        std::fs::write(hooks_path(&env), user.to_string()).unwrap();
        std::fs::write(config_path(&env), "model = \"m\"\n").unwrap();
        assert!(install_with(&env, false, false).ok());
        assert!(status(&env).complete);
        // 用户在 hooks.json 里删掉我们的 PreToolUse 两组
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(hooks_path(&env)).unwrap()).unwrap();
        v["hooks"]["PreToolUse"].as_array_mut().unwrap().retain(|g| !g.to_string().contains("/gtree/"));
        std::fs::write(hooks_path(&env), v.to_string()).unwrap();
        let st = status(&env);
        assert_eq!(st.removed, vec!["PreToolUse".to_string(), "PreToolUse.guard".to_string()]);
        assert!(!st.needs_upgrade, "{st:?}");
        // 修复 / 升级:不加回来
        assert!(install_with(&env, false, false).ok());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(hooks_path(&env)).unwrap()).unwrap();
        assert!(v["hooks"].get("PreToolUse").is_none(), "{v}");
        let st = status(&env);
        assert!(st.complete, "{st:?}");
        // 卸载:回到装之前(语义一致),备份、脚本都不留
        assert!(uninstall(&env, false).ok());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(hooks_path(&env)).unwrap()).unwrap();
        assert_eq!(v, user);
        assert_eq!(std::fs::read_to_string(config_path(&env)).unwrap(), "model = \"m\"\n");
        assert!(!codex_home(&env).join(BACKUP_NAME).exists() && !codex_home(&env).join(CONFIG_BACKUP).exists());
        assert!(!scripts_dir(&env).exists());
    }

    #[test]
    fn 坏的_hooks_json_拒绝改动() {
        let (_g, env) = temp_env("bad");
        std::fs::write(hooks_path(&env), "{ not json").unwrap();
        assert!(!install_with(&env, false, false).ok());
        assert_eq!(std::fs::read_to_string(hooks_path(&env)).unwrap(), "{ not json");
    }
}
