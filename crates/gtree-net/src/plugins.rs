//! 插件:`~/.gtree/plugins/<名字>/plugin.toml` + 一个脚本,自动变成给 agent 的 MCP 工具。
//!
//! gtree 提供基础能力(开标签、发话、等做完、读结论、请用户批准 …),插件把它们组合成工作流 ——
//! 内置的「委派」(`delegate`)就是一个插件:批准 → 开标签干活 → 等做完 → 交回结论。
//! 用户把内置插件复制到自己的目录改,同名的顶替内置的;也可以让 agent 帮着写一个新的。
//!
//! 插件怎么跑:脚本在调用方的工作目录里执行;参数以环境变量 `GTREE_ARG_<名字大写>` 给出(整份 JSON 在
//! `GTREE_ARGS_JSON`);PATH 最前面是当前这个 gtree,脚本里 `gtree call <工具> 键=值` 调基础能力;
//! stdout 交回给 agent,退出码非 0 当失败。调用方按 Esc 时整个进程组被结束。
//!
//! **安全**:插件能做的都是 gtree 基础能力能做的,开标签 / 发话仍由界面弹卡片批准(`gui_rpc`);
//! 但脚本本身是用户机器上的任意程序 —— 只从用户自己的目录和内置的读,不从仓库里读(别让克隆下来的仓库带插件进来)。

use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Deserialize)]
pub struct Param {
    pub name: String,
    #[serde(default = "default_type", rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub description_en: String,
    #[serde(default, rename = "enum")]
    pub choices: Vec<String>,
}

fn default_type() -> String {
    "string".into()
}

#[derive(Debug, Clone, Deserialize)]
struct Manifest {
    name: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    title_en: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    description_en: String,
    run: String,
    #[serde(default)]
    timeout_minutes: Option<f64>,
    #[serde(default)]
    params: Vec<Param>,
}

#[derive(Debug, Clone)]
pub struct Plugin {
    pub name: String,
    pub title: String,
    pub title_en: String,
    pub description: String,
    pub description_en: String,
    pub params: Vec<Param>,
    pub script: PathBuf,
    pub dir: PathBuf,
    pub builtin: bool,
    pub timeout: Duration,
}

/// 内置插件:编译进二进制,第一次用到时写到 `~/.gtree/plugins/.builtin/<名字>/`(内容变了就重写)。
const BUILTIN: &[(&str, &[(&str, &str)])] = &[(
    "delegate",
    &[("plugin.toml", include_str!("../plugins/delegate/plugin.toml")), ("run.sh", include_str!("../plugins/delegate/run.sh"))],
)];

/// 基础工具的名字,插件不许重名(否则 agent 分不清)。
const RESERVED: &[&str] = &[
    "who_is_working", "who_touches", "project_deps", "history", "recall", "ask", "tell", "read_message", "wait_reply",
    "list_tabs", "read_tab_screen", "open_agent_tab", "send_to_tab", "request_approval", "wait_tab_idle", "read_tab_result", "interrupt_tab",
];

pub fn user_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(PathBuf::from(home).join(".gtree").join("plugins"))
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 40 && n.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        && !n.starts_with("sim_") && !RESERVED.contains(&n)
}

/// 插件读不了的原因。界面按当前语言翻译(`i18n::delegate`);`Display` 给日志和 agent 看。
#[derive(Debug, Clone, PartialEq)]
pub enum LoadError {
    /// plugin.toml 读不了 / 格式不对(原文)
    Manifest(String),
    /// name 不合法或和自带工具重名
    BadName(String),
    BadParamName(String),
    /// (参数, type)
    BadParamType(String, String),
    /// run 指的脚本不存在或不在插件目录里
    NoScript(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let en = crate::en();
        match self {
            LoadError::Manifest(e) => write!(f, "plugin.toml: {e}"),
            LoadError::BadName(n) if en => write!(f, "name \"{n}\" is invalid: use lowercase letters, digits and _, and don't reuse a gtree tool name"),
            LoadError::BadName(n) => write!(f, "name「{n}」不合法:只能用小写字母、数字、下划线,且不能和 gtree 自带的工具重名"),
            LoadError::BadParamName(n) if en => write!(f, "parameter name \"{n}\" is invalid"),
            LoadError::BadParamName(n) => write!(f, "参数名「{n}」不合法"),
            LoadError::BadParamType(n, t) if en => write!(f, "parameter \"{n}\" has unknown type \"{t}\" (string / integer / number / boolean)"),
            LoadError::BadParamType(n, t) => write!(f, "参数「{n}」的 type「{t}」不认识(string / integer / number / boolean)"),
            LoadError::NoScript(r) if en => write!(f, "script \"{r}\" not found (it must be inside the plugin folder)"),
            LoadError::NoScript(r) => write!(f, "脚本「{r}」不存在(要放在插件目录里)"),
        }
    }
}

/// 读一个插件目录。坏的(toml 写错、名字不合法、脚本不存在)返回 Err,说清楚哪里不对 —— 设置里列出来给用户看。
pub fn load_dir(dir: &Path, builtin: bool) -> Result<Plugin, LoadError> {
    let text = std::fs::read_to_string(dir.join("plugin.toml")).map_err(|e| LoadError::Manifest(e.to_string()))?;
    let m: Manifest = toml::from_str(&text).map_err(|e| LoadError::Manifest(e.to_string()))?;
    if !valid_name(&m.name) {
        return Err(LoadError::BadName(m.name));
    }
    for p in &m.params {
        if !(p.name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') && !p.name.is_empty()) {
            return Err(LoadError::BadParamName(p.name.clone()));
        }
        if !matches!(p.kind.as_str(), "string" | "integer" | "number" | "boolean") {
            return Err(LoadError::BadParamType(p.name.clone(), p.kind.clone()));
        }
    }
    let script = dir.join(&m.run);
    // 脚本必须在插件目录里
    let inside = script.canonicalize().ok().zip(dir.canonicalize().ok()).is_some_and(|(s, d)| s.starts_with(d));
    if !inside || !script.is_file() {
        return Err(LoadError::NoScript(m.run));
    }
    Ok(Plugin {
        title: if m.title.is_empty() { m.name.clone() } else { m.title },
        title_en: m.title_en,
        description: m.description,
        description_en: m.description_en,
        params: m.params,
        script,
        dir: dir.to_path_buf(),
        builtin,
        timeout: Duration::from_secs_f64(m.timeout_minutes.unwrap_or(30.0).clamp(0.1, 240.0) * 60.0),
        name: m.name,
    })
}

/// 把内置插件写到磁盘上(脚本要能执行)。内容没变不动。
fn materialize_builtins() -> Vec<PathBuf> {
    let Some(base) = user_dir().map(|d| d.join(".builtin")) else { return Vec::new() };
    let mut dirs = Vec::new();
    for (name, files) in BUILTIN {
        let dir = base.join(name);
        let _ = std::fs::create_dir_all(&dir);
        for (file, content) in *files {
            let p = dir.join(file);
            if std::fs::read_to_string(&p).ok().as_deref() != Some(*content) {
                let _ = std::fs::write(&p, content);
            }
            #[cfg(unix)]
            if file.ends_with(".sh") {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
            }
        }
        dirs.push(dir);
    }
    dirs
}

/// 一个插件目录的状态(给设置面板列出来用)。
#[derive(Debug, Clone)]
pub struct Entry {
    pub dir: PathBuf,
    pub builtin: bool,
    pub plugin: Result<Plugin, LoadError>,
    /// 被同名的用户插件顶替了(只对内置的有意义)
    pub overridden: bool,
}

/// 全部插件目录,含坏的。用户的排在内置的前面。
pub fn scan() -> Vec<Entry> {
    let mut out = Vec::new();
    if let Some(dir) = user_dir() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            dirs.sort();
            for d in dirs {
                if d.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                    continue;
                }
                out.push(Entry { plugin: load_dir(&d, false), dir: d, builtin: false, overridden: false });
            }
        }
    }
    let user_names: Vec<String> = out.iter().filter_map(|e| e.plugin.as_ref().ok().map(|p| p.name.clone())).collect();
    for d in materialize_builtins() {
        let plugin = load_dir(&d, true);
        let overridden = plugin.as_ref().is_ok_and(|p| user_names.contains(&p.name));
        out.push(Entry { dir: d, builtin: true, plugin, overridden });
    }
    out
}

/// 能用的插件(同名时用户的优先)。
pub fn load_all() -> Vec<Plugin> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for e in scan() {
        if let Ok(p) = e.plugin {
            if !seen.contains(&p.name) {
                seen.push(p.name.clone());
                out.push(p);
            }
        }
    }
    out
}

pub fn find(name: &str) -> Option<Plugin> {
    if !valid_name(name) {
        return None;
    }
    load_all().into_iter().find(|p| p.name == name)
}

/// 插件目录的指纹:变了就通知 Claude Code 重新拉工具列表。
pub fn fingerprint() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Some(dir) = user_dir() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut items: Vec<(String, u128)> = rd
                .flatten()
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .map(|e| {
                    let m = std::fs::metadata(e.path().join("plugin.toml"))
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    (e.file_name().to_string_lossy().to_string(), m)
                })
                .collect();
            items.sort();
            items.hash(&mut h);
        }
    }
    h.finish()
}

/// MCP 工具定义。
pub fn tool_json(p: &Plugin) -> Value {
    let en = crate::en();
    let pick = |zh: &str, e: &str| if en && !e.is_empty() { e.to_string() } else if zh.is_empty() { e.to_string() } else { zh.to_string() };
    let mut props = serde_json::Map::new();
    let mut required = Vec::new();
    for prm in &p.params {
        let mut v = json!({ "type": prm.kind, "description": pick(&prm.description, &prm.description_en) });
        if !prm.choices.is_empty() {
            v["enum"] = json!(prm.choices);
        }
        props.insert(prm.name.clone(), v);
        if prm.required {
            required.push(prm.name.clone());
        }
    }
    let tag = if p.builtin { "" } else { crate::tr("(用户插件)", "(user plugin) ") };
    json!({
        "name": p.name,
        "description": format!("{tag}{}", pick(&p.description, &p.description_en)),
        "inputSchema": { "type": "object", "properties": props, "required": required }
    })
}

/// 跑插件。`caller_session`:发起的会话(交给脚本里的 `gtree call`,卡片上写清是谁)。
pub fn run(p: &Plugin, cwd: &Path, caller_session: &str, args: &Value, cancel: &AtomicBool) -> anyhow::Result<String> {
    use std::process::{Command, Stdio};
    for prm in p.params.iter().filter(|x| x.required) {
        if args.get(&prm.name).is_none_or(|v| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty())) {
            anyhow::bail!("{}", if crate::en() { format!("missing parameter {}", prm.name) } else { format!("缺参数 {}", prm.name) });
        }
    }
    let mut cmd = Command::new("/bin/sh");
    cmd.arg(&p.script).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // 脚本里的 `gtree` 就是现在这个(Dev 版调 Dev 版,别跑到 PATH 里的正式版去)
    if let Some(bin_dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let path = std::env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{}:{path}", bin_dir.display()));
    }
    if let Some(obj) = args.as_object() {
        for (k, v) in obj {
            let val = match v {
                Value::String(s) => s.clone(),
                Value::Null => continue,
                other => other.to_string(),
            };
            cmd.env(format!("GTREE_ARG_{}", k.to_uppercase()), val);
        }
    }
    cmd.env("GTREE_ARGS_JSON", args.to_string())
        .env("GTREE_CALLER_SESSION", caller_session)
        .env("GTREE_PLUGIN_DIR", &p.dir)
        .env("GTREE_LANG", if crate::en() { "en" } else { "zh" });
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn()?;
    // 输出边跑边读,别让管道写满把脚本卡住
    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_t = std::thread::spawn(move || read_capped(out_pipe.as_mut()));
    let err_t = std::thread::spawn(move || read_capped(err_pipe.as_mut()));
    let begin = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break Some(st);
        }
        if cancel.load(Ordering::Relaxed) || begin.elapsed() > p.timeout {
            kill_group(&mut child);
            break None;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let out = out_t.join().unwrap_or_default();
    let err = err_t.join().unwrap_or_default();
    match status {
        None if cancel.load(Ordering::Relaxed) => anyhow::bail!("{}", crate::tr("已取消。", "Cancelled.")),
        None => anyhow::bail!(
            "{}",
            if crate::en() { format!("Plugin {} ran past its time limit and was stopped.", p.name) } else { format!("插件 {} 超时,已经停下。", p.name) }
        ),
        Some(st) if st.success() => Ok(out.trim().to_string()),
        Some(st) => {
            let why = if err.trim().is_empty() { out.trim() } else { err.trim() };
            anyhow::bail!("{}", if crate::en() { format!("Plugin {} failed ({st}): {why}", p.name) } else { format!("插件 {} 失败({st}):{why}", p.name) })
        }
    }
}

const MAX_OUTPUT: usize = 64 * 1024;

fn read_capped<R: std::io::Read>(r: Option<&mut R>) -> String {
    let Some(r) = r else { return String::new() };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    while let Ok(n) = r.read(&mut chunk) {
        if n == 0 {
            break;
        }
        if buf.len() < MAX_OUTPUT {
            buf.extend_from_slice(&chunk[..n.min(MAX_OUTPUT - buf.len())]);
        }
    }
    String::from_utf8_lossy(&buf).to_string()
}

fn kill_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let pg = child.id() as i32;
        // SAFETY: 只给自己起的进程组发信号
        unsafe {
            libc::killpg(pg, libc::SIGTERM);
        }
        for _ in 0..15 {
            if child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        unsafe {
            libc::killpg(pg, libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, toml: &str, script: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("plugin.toml"), toml).unwrap();
        std::fs::write(dir.join("run.sh"), script).unwrap();
    }

    #[test]
    fn builtin_delegate_parses() {
        let tmp = std::env::temp_dir().join(format!("gtp-b-{}", std::process::id()));
        let (_, files) = BUILTIN[0];
        write(&tmp, files[0].1, files[1].1);
        let p = load_dir(&tmp, true).unwrap();
        assert_eq!(p.name, "delegate");
        assert_eq!(p.params.iter().filter(|x| x.required).count(), 2);
        let j = tool_json(&p);
        assert_eq!(j["inputSchema"]["required"], json!(["worktree", "task"]));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn bad_manifests_are_explained() {
        let tmp = std::env::temp_dir().join(format!("gtp-x-{}", std::process::id()));
        write(&tmp, "name = \"ask\"\nrun = \"run.sh\"\n", "echo");
        assert!(matches!(load_dir(&tmp, false), Err(LoadError::BadName(_))));
        write(&tmp, "name = \"ok_one\"\nrun = \"../../etc/passwd\"\n", "echo");
        assert!(load_dir(&tmp, false).is_err());
        write(&tmp, "name = \"ok_one\"\nrun = \"run.sh\"\n[[params]]\nname = \"x\"\ntype = \"object\"\n", "echo");
        assert!(matches!(load_dir(&tmp, false), Err(LoadError::BadParamType(..))));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn runs_script_with_args_and_reports_failure() {
        let tmp = std::env::temp_dir().join(format!("gtp-r-{}", std::process::id()));
        write(&tmp, "name = \"echo_it\"\nrun = \"run.sh\"\n[[params]]\nname = \"msg\"\nrequired = true\n", "echo \"got:$GTREE_ARG_MSG:$GTREE_CALLER_SESSION\"\n[ \"$GTREE_ARG_MSG\" = boom ] && { echo bad >&2; exit 3; }\nexit 0\n");
        let p = load_dir(&tmp, false).unwrap();
        let no = AtomicBool::new(false);
        assert_eq!(run(&p, &tmp, "s1", &json!({"msg": "hi"}), &no).unwrap(), "got:hi:s1");
        let e = run(&p, &tmp, "s1", &json!({"msg": "boom"}), &no).unwrap_err().to_string();
        assert!(e.contains("bad"), "{e}");
        assert!(run(&p, &tmp, "s1", &json!({}), &no).is_err(), "缺必填参数");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cancel_kills_the_script() {
        let tmp = std::env::temp_dir().join(format!("gtp-c-{}", std::process::id()));
        write(&tmp, "name = \"slow\"\nrun = \"run.sh\"\n", "sleep 30\n");
        let p = load_dir(&tmp, false).unwrap();
        let flag = std::sync::Arc::new(AtomicBool::new(false));
        let f2 = flag.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            f2.store(true, Ordering::Relaxed);
        });
        let t = Instant::now();
        assert!(run(&p, &tmp, "", &json!({}), &flag).is_err());
        assert!(t.elapsed() < Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
