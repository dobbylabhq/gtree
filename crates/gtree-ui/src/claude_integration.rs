//! Claude Code 集成:安装 / 卸载 / 查状态。`gtree install-claude` 和设置面板共用。
//!
//! ## 装了什么
//! 0. 固定入口 `~/.gtree/bin/gtree`:一个只有一行 `exec` 的小脚本,转去执行真正的 gtree。
//!    下面的 hook 脚本和 MCP 都调它,不写 .app 的路径 —— 用户把 app 放在哪、挪到哪、
//!    从「下载」里直接双击都行;正式版每次启动把入口改指向自己([`on_launch`])。
//! 1. 安装目录(默认 `~/.claude/gtree`,用户可改)里两个脚本:`agent-hook.sh`(状态上报)、
//!    `session-context.sh`(新会话注入别处 agent 的近况)。脚本里写的是固定入口;
//!    老版本写的是 .app 的绝对路径,`status` 报「需要更新」,正式版启动时自动迁过来;
//! 2. `~/.claude/settings.json` 的 hooks 里每个事件一条 gtree 自己的条目(见 [`HOOKS`]);
//! 3. 删掉旧版往 `~/.claude/CLAUDE.md` 追加的 `<!-- gtree-snapshot -->` 段;
//! 4. `claude mcp add -s user gtree -- <固定入口> mcp`。
//!
//! ## 「自己的条目」怎么认
//! command 里含**任何一个装过的目录**(`<目录>/`)的条目就是 gtree 的。装过的目录记在
//! `~/.gtree/settings.json` 的 `claude_integration`(连同关掉的 hook),所以换过位置后
//! 旧位置的条目也能认出来清掉。默认目录永远算在内(没有记录的老版本装在那里)。
//! **绝不碰别人的条目**(用户自己的、其他工具的)。
//!
//! ## 约定
//! 模块里不打印、不弹窗:每个操作返回 [`Report`](做了哪几步 + 第一个失败的原因),
//! 由 CLI / 界面各自翻成当前语言(`describe_*`)。所有函数都吃一个 [`Env`],测试给临时 HOME。
//! MCP 要起 `claude` 子进程(慢,`mcp get` 还会试连),只在调用方明确要时做,界面放后台。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// `~/.gtree/settings.json` 里的键
const PREFS_KEY: &str = "claude_integration";
const LEGACY_SCRIPT: &str = "snapshot-hook.sh";
const BACKUP_NAME: &str = "settings.json.gtree.bak";

/// 两个脚本。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Script {
    /// 生命周期事件 → `gtree agent-event`(卡片状态、通知、时间线)
    Agent,
    /// SessionStart → `gtree session-context`(注入别处 agent 的近况)
    Context,
    /// PreToolUse(Edit / Write 类)/ PostToolUse(Bash)/ UserPromptSubmit / Stop → `gtree edit-guard`:
    /// 同一个 worktree 里别的会话刚改过这个文件就提醒;送别的会话留的话(B9)
    Guard,
}

impl Script {
    pub const ALL: [Script; 3] = [Script::Agent, Script::Context, Script::Guard];

    pub fn file_name(self) -> &'static str {
        match self {
            Script::Agent => "agent-hook.sh",
            Script::Context => "session-context.sh",
            Script::Guard => "edit-guard.sh",
        }
    }

    fn sub(self) -> crate::hook_kit::Sub {
        use crate::hook_kit::Sub;
        match self {
            Script::Agent => Sub::AgentEvent,
            Script::Context => Sub::SessionContext,
            Script::Guard => Sub::EditGuard,
        }
    }

    /// 脚本内容。**改模板 = 所有已安装的人状态变成「需要更新」**(正式版启动时自动升级),别为措辞改它。
    ///
    /// 由 `hook_kit` 生成(三家共用):gtree 不在 / 太旧 / 崩溃 / 卡住 / 输出不合格时都回 Claude Code 合格的 `{}`,
    /// 退出码恒为 0、不出 stderr。不带 `--agent`:老版本的 gtree 也认。
    pub fn content(self, exe: &str) -> String {
        let uses: Vec<(&str, u32)> = HOOKS.iter().filter(|h| h.script == self).map(|h| (h.event, h.timeout)).collect();
        crate::hook_kit::script("", &format!("Claude Code · {}", self.sub().name()), self.sub(), exe, &uses)
    }
}

/// 一条要注册的 hook。`id` 存进 `disabled_hooks`,别改。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HookSpec {
    pub id: &'static str,
    pub event: &'static str,
    /// 空 = 不写 matcher(全部)
    pub matcher: &'static str,
    pub script: Script,
    pub timeout: u32,
}

/// 注册哪些事件是权衡过的:`PreToolUse` 限定到会改文件 / 跑命令的工具,而不是 `*` ——
/// Read/Grep 也回调一次纯属浪费,工具密集的会话里这是每轮几十次 fork 的差别。
pub const HOOKS: &[HookSpec] = &[
    HookSpec { id: "SessionStart", event: "SessionStart", matcher: "", script: Script::Agent, timeout: 10 },
    HookSpec { id: "SessionStart.context", event: "SessionStart", matcher: "", script: Script::Context, timeout: 5 },
    HookSpec { id: "UserPromptSubmit", event: "UserPromptSubmit", matcher: "", script: Script::Agent, timeout: 10 },
    HookSpec {
        id: "PreToolUse",
        event: "PreToolUse",
        matcher: "Edit|Write|MultiEdit|NotebookEdit|Bash|Task",
        script: Script::Agent,
        timeout: 10,
    },
    // 同一个 worktree 里两个会话没有 git 隔离,改同一个文件会当场互相覆盖:改之前提醒(只有改文件的工具)
    HookSpec {
        id: "PreToolUse.guard",
        event: "PreToolUse",
        matcher: "Edit|Write|MultiEdit|NotebookEdit",
        script: Script::Guard,
        timeout: 5,
    },
    // Agent 要 `git worktree add` 而那个仓库有空闲的 worktree:拦一次、列出来让它复用(每个会话每个仓库只拦一次)
    HookSpec { id: "PreToolUse.worktree", event: "PreToolUse", matcher: "Bash", script: Script::Guard, timeout: 5 },
    // 队友的留言取原文之前:弹 Claude Code 自己的确认框(「总是允许」也绕不过 hook 的 ask)
    HookSpec {
        id: "PreToolUse.message",
        event: "PreToolUse",
        matcher: "mcp__gtree__read_message",
        script: Script::Guard,
        timeout: 5,
    },
    // Bash 改了什么从入参看不出来:跑完按修改时间认领;顺带送别的会话留的话、认出「被别人的半成品挡住」(B9)
    HookSpec { id: "PostToolUse.guard", event: "PostToolUse", matcher: "Bash", script: Script::Guard, timeout: 10 },
    // 空闲的会话不跑工具,别人留的话等用户下次跟它说话时送到
    HookSpec { id: "UserPromptSubmit.guard", event: "UserPromptSubmit", matcher: "", script: Script::Guard, timeout: 5 },
    HookSpec { id: "Notification", event: "Notification", matcher: "", script: Script::Agent, timeout: 10 },
    HookSpec { id: "Stop", event: "Stop", matcher: "", script: Script::Agent, timeout: 10 },
    // 这一轮因 API 错误结束(额度用完、断网、要重新登录……)时 Claude Code 发它而不发 Stop:认出原因、几点恢复
    HookSpec { id: "StopFailure", event: "StopFailure", matcher: "", script: Script::Agent, timeout: 10 },
    // 正要结束这一轮、却有人在等它回话:拦一下,看完再停
    HookSpec { id: "Stop.guard", event: "Stop", matcher: "", script: Script::Guard, timeout: 5 },
    HookSpec { id: "SessionEnd", event: "SessionEnd", matcher: "", script: Script::Agent, timeout: 10 },
];

/// 后来版本才加的 hook。安装记录里没有 `known_hooks` 的(这些 hook 出现之前装的)按「没装过它们」算 ——
/// 升级后它们缺条目是「有新的没装」(启动时自动补),不是「被别人删了」。
const ADDED_LATER: &[&str] = &["PreToolUse.guard", "PostToolUse.guard", "UserPromptSubmit.guard", "Stop.guard", "PreToolUse.message", "PreToolUse.worktree", "StopFailure"];

/// 装过的 hook id(见 [`Record::known_hooks`])。
fn known_hooks(rec: &Record) -> Vec<String> {
    if rec.known_hooks.is_empty() {
        HOOKS.iter().map(|h| h.id).filter(|id| !ADDED_LATER.contains(id)).map(str::to_string).collect()
    } else {
        rec.known_hooks.clone()
    }
}

pub fn hook_by_id(id: &str) -> Option<&'static HookSpec> {
    HOOKS.iter().find(|h| h.id == id)
}

/// 操作的对象:哪个 HOME、当前可执行文件是谁。测试给临时 HOME。
#[derive(Clone, Debug)]
pub struct Env {
    pub home: PathBuf,
    pub exe: String,
}

impl Env {
    /// `$HOME` + 当前可执行文件。没有 HOME 是 None。
    pub fn current() -> Option<Env> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        let exe = std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "gtree".into());
        Some(Env { home, exe })
    }

    pub fn claude_dir(&self) -> PathBuf {
        self.home.join(".claude")
    }
    pub fn settings_path(&self) -> PathBuf {
        self.claude_dir().join("settings.json")
    }
    pub fn backup_path(&self) -> PathBuf {
        self.claude_dir().join(BACKUP_NAME)
    }
    pub fn default_dir(&self) -> PathBuf {
        self.claude_dir().join("gtree")
    }
    fn claude_md(&self) -> PathBuf {
        self.claude_dir().join("CLAUDE.md")
    }
    pub(crate) fn prefs_path(&self) -> PathBuf {
        crate::prefs::path_in(&self.home)
    }
    /// 固定入口 `~/.gtree/bin/gtree`(见模块说明)
    pub fn launcher(&self) -> PathBuf {
        self.home.join(".gtree").join("bin").join("gtree")
    }
    /// 写进 hook 脚本、MCP 注册的命令路径
    pub fn launcher_cmd(&self) -> String {
        self.launcher().to_string_lossy().to_string()
    }
}

/// 固定入口的内容:转去执行 `exe`。`exe` 不在了(app 删了)就静默退出 —— hook 跑在
/// 用户的 Claude Code 会话里,不能报错打断它。
pub fn launcher_content(exe: &str) -> String {
    format!(
        "#!/bin/sh\n\
         # gtree 的固定入口:Claude Code 的 hook 和 MCP 都调它,不直接写 .app 的路径。\n\
         # gtree 正式版每次启动会把下面这行改成自己的位置,勿手改。\n\
         exe=\"{exe}\"\n\
         [ -x \"$exe\" ] || exit 0\n\
         exec \"$exe\" \"$@\"\n"
    )
}

/// 把固定入口指向 `exe`。内容没变就不写;返回是否改了。
pub fn write_launcher(env: &Env, exe: &str) -> std::io::Result<bool> {
    let p = env.launcher();
    let want = launcher_content(exe);
    if std::fs::read_to_string(&p).ok().as_deref() == Some(want.as_str()) {
        return Ok(false);
    }
    std::fs::create_dir_all(p.parent().expect("has parent"))?;
    // 先写临时文件再 rename:hook 随时可能在跑它,别让它读到写了一半的脚本
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, want)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&tmp, &p)?;
    Ok(true)
}

/// 正式版每次启动(后台线程):固定入口指向自己;老版本装的(脚本 / MCP 里写的是 .app
/// 绝对路径、脚本模板是旧的)升级到这一版。只自动修「路径 / 模板旧了」这类问题,而且**只动已经装着的、
/// 不加回用户在 settings.json 里删掉的条目**;配置坏了、被改是用户或别的工具动的,不替人做主,留给设置里的「需要更新」。
/// Codex / Antigravity 等其他 agent 同理(各自的 [`AgentIntegration::auto_upgrade`](crate::agent_providers::AgentIntegration::auto_upgrade)),
/// 没连上的绝不顺带装。
pub fn on_launch() {
    // Dev 版、cargo run 不碰入口,免得和正式版来回抢;被 macOS 转移运行的(从下载处直接打开)
    // 路径是临时的,重启就没了 —— 也不碰,别把装在应用程序里的那份的入口抢过来
    if crate::updater::release_bundle().is_none_or(|b| crate::updater::is_translocated(&b)) {
        return;
    }
    let Some(env) = Env::current() else { return };
    if !path_is_safe(&env.exe) || write_launcher(&env, &env.exe).is_err() {
        return;
    }
    upgrade_claude(&env);
    for p in crate::agent_providers::init_registry().all() {
        if p.id() == "claude" {
            continue;
        }
        if let Some(integ) = p.integration() {
            if let Err(e) = integ.auto_upgrade(&env) {
                tracing::warn!("升级 {} 集成失败: {e}", p.name());
            }
        }
    }
}

fn upgrade_claude(env: &Env) {
    let st = status(env);
    let only_path = !st.problems.is_empty()
        && st.problems.iter().all(|p| matches!(p, Problem::ExeChanged { .. } | Problem::ScriptOutdated | Problem::NewHooks));
    if !st.installed || !only_path {
        return;
    }
    let mcp = matches!(mcp_status(&env.launcher_cmd()), McpStatus::Registered { exe_matches: false });
    let rep = install(env, &InstallOpts::from_record(env, mcp));
    if let Some(f) = rep.failure {
        tracing::warn!("迁移 Claude Code 集成到固定入口失败: {}", describe_failure(&f));
    }
}

/// `~/.gtree/settings.json` 里的 `claude_integration`。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// 当前安装目录;None = 默认
    pub dir: Option<PathBuf>,
    /// 装过的其他目录(换位置前的)—— 认「自己的条目」用
    pub past_dirs: Vec<PathBuf>,
    /// 用户关掉的 hook(`HookSpec::id`),重装时保持关闭
    pub disabled_hooks: Vec<String>,
    /// 通过 gtree 装过、没卸 —— 条目被别人删光时据此报「需要更新」而不是「未安装」
    pub installed: bool,
    /// 装的时候有哪些 hook(`HookSpec::id`)。新版本加了 hook,这里没有的那些缺条目不算「被删了」;
    /// 在这里、没关掉、却不在 settings.json 里的 = 用户手动删的:当成关掉,修复 / 升级都不加回来
    pub known_hooks: Vec<String>,
    /// settings.json 是 gtree 建的:卸载后只剩 `{}` 就删掉
    pub created_settings: bool,
}

pub fn load_record(env: &Env) -> Record {
    crate::prefs::get_at(&env.prefs_path(), PREFS_KEY)
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn save_record(env: &Env, r: &Record) {
    if let Ok(v) = serde_json::to_value(r) {
        crate::prefs::set_at(&env.prefs_path(), PREFS_KEY, v);
    }
}

/// 当前安装目录(记录里的,或默认)。
pub fn install_dir(env: &Env, rec: &Record) -> PathBuf {
    rec.dir.clone().unwrap_or_else(|| env.default_dir())
}

/// 认「自己的条目」用的全部目录:默认 + 当前 + 装过的。
fn known_dirs(env: &Env, rec: &Record) -> Vec<PathBuf> {
    let mut v = vec![env.default_dir()];
    v.extend(rec.dir.iter().cloned());
    v.extend(rec.past_dirs.iter().cloned());
    let mut seen = BTreeSet::new();
    v.retain(|d| seen.insert(d.clone()));
    v
}

/// 认 `dir` 里 gtree 条目用的字符串:三个脚本的完整路径(含旧版的 snapshot-hook.sh)。
///
/// 按**完整脚本路径**而不是目录前缀认 —— 用户要是把安装位置选成 `~/.claude` 本身,
/// 按前缀会把别的工具放在 `~/.claude/hooks/` 下的条目也当成自己的删掉。
fn needles(dir: &Path) -> Vec<String> {
    Script::ALL
        .iter()
        .map(|s| s.file_name())
        .chain([LEGACY_SCRIPT])
        .map(|n| dir.join(n).to_string_lossy().to_string())
        .collect()
}

fn needles_of(dirs: &[PathBuf]) -> Vec<String> {
    dirs.iter().flat_map(|d| needles(d)).collect()
}

fn mentions(text: &str, needles: &[String]) -> bool {
    needles.iter().any(|n| text.contains(n.as_str()))
}

/// 一条 hook 的命令:脚本在才跑(带事件名);不在就读掉输入、回 `{}`(见 `hook_kit::command`)。
fn command_for(dir: &Path, spec: &HookSpec) -> String {
    crate::hook_kit::command(&dir.join(spec.script.file_name()), "", spec.event)
}

/// 条目里的所有 command 字符串。
fn entry_commands(entry: &Value) -> Vec<String> {
    entry
        .get("hooks")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|h| h.get("command").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 这条是不是 gtree 的(指向装过的任一目录里的脚本)。按整条 JSON 文本找,结构怪一点的也认得出。
fn is_own_entry(entry: &Value, needles: &[String]) -> bool {
    mentions(&serde_json::to_string(entry).unwrap_or_default(), needles)
}

enum SettingsFile {
    Missing,
    Ok(Value),
    Bad(String),
}

fn read_settings(path: &Path) -> SettingsFile {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => SettingsFile::Missing,
        Err(e) => SettingsFile::Bad(e.to_string()),
        Ok(s) if s.trim().is_empty() => SettingsFile::Ok(json!({})),
        Ok(s) => match serde_json::from_str::<Value>(&s) {
            Ok(v) if v.is_object() => SettingsFile::Ok(v),
            Ok(_) => SettingsFile::Bad("not a JSON object".into()),
            Err(e) => SettingsFile::Bad(e.to_string()),
        },
    }
}

// ───────────────────────── 状态 ─────────────────────────

/// 「需要更新」的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// 脚本里写的 gtree 路径不是当前这个(换了版本位置 / dev 版)
    ExeChanged { script_exe: String },
    /// 该在的脚本不在
    ScriptMissing,
    /// 脚本内容和这一版生成的不同(模板变了 / 被手改)
    ScriptOutdated,
    /// 关掉的 hook 却还有条目
    EntryUnexpected,
    /// settings.json 里有指向旧安装目录的条目
    StaleLocation,
    /// settings.json 读不了 / 不是合法 JSON
    BadSettings(String),
    /// 新版本多了 hook,还没装上(启动时自动补,不需要用户操作)
    NewHooks,
}

#[derive(Clone, Debug)]
pub struct HookStatus {
    pub spec: HookSpec,
    /// 没被用户关掉(在设置里关的,或者在 settings.json 里手动删掉的)
    pub enabled: bool,
    /// 用户在 settings.json 里手动删掉的(装过、没在设置里关、条目却没了):当成关掉,不报、不自动加回来
    pub removed: bool,
    /// settings.json 里有这一条(事件 + matcher + 指向当前目录的脚本)
    pub present: bool,
    /// 这一条的 command(装好后就是它)
    pub command: String,
    pub script_exists: bool,
    /// 脚本里写的 gtree 路径
    pub script_exe: Option<String>,
    pub exe_matches: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    NotInstalled,
    Installed,
    NeedsUpdate,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub dir: PathBuf,
    pub is_default_dir: bool,
    pub settings_path: PathBuf,
    pub installed: bool,
    pub hooks: Vec<HookStatus>,
    /// 备份文件(存在才有)
    pub backup: Option<PathBuf>,
    /// 旧版 CLAUDE.md 快照段还在
    pub legacy_prompt: bool,
    /// settings.json 里还有条目指向的旧目录
    pub stale_dirs: Vec<PathBuf>,
    pub problems: Vec<Problem>,
    pub exe: String,
}

impl Status {
    pub fn health(&self) -> Health {
        if !self.installed {
            Health::NotInstalled
        } else if self.problems.is_empty() {
            Health::Installed
        } else {
            Health::NeedsUpdate
        }
    }
}

/// 脚本里写的 gtree 路径:`"<exe>" agent-event` / `session-context` / `edit-guard` 引号里那段。
fn script_exe(text: &str) -> Option<String> {
    for line in text.lines() {
        for tail in ["\" agent-event", "\" session-context", "\" edit-guard"] {
            if let Some(i) = line.find(tail) {
                let head = &line[..i];
                let start = head.rfind('"')? + 1;
                return Some(head[start..].to_string());
            }
        }
    }
    None
}

/// 读 settings.json 和安装目录,算出现状。只读文件,很快;不碰 MCP(见 [`mcp_status`])。
pub fn status(env: &Env) -> Status {
    let rec = load_record(env);
    let dir = install_dir(env, &rec);
    let launcher = env.launcher_cmd();
    let cur = needles(&dir);
    let all = needles_of(&known_dirs(env, &rec));
    let settings_path = env.settings_path();

    let mut problems = Vec::new();
    let (hooks_obj, settings_bad) = match read_settings(&settings_path) {
        SettingsFile::Missing => (serde_json::Map::new(), None),
        SettingsFile::Ok(v) => (
            v.get("hooks").and_then(Value::as_object).cloned().unwrap_or_default(),
            None,
        ),
        SettingsFile::Bad(e) => (serde_json::Map::new(), Some(e)),
    };

    // 所有「自己的」条目,以及其中指向旧目录的
    let mut any_own = false;
    let mut stale: BTreeSet<PathBuf> = BTreeSet::new();
    for entries in hooks_obj.values() {
        for e in entries.as_array().into_iter().flatten() {
            if !is_own_entry(e, &all) {
                continue;
            }
            any_own = true;
            let text = serde_json::to_string(e).unwrap_or_default();
            if !mentions(&text, &cur) {
                for d in known_dirs(env, &rec) {
                    if d != dir && mentions(&text, &needles(&d)) {
                        stale.insert(d);
                    }
                }
            }
        }
    }

    let scripts: Vec<(Script, Option<String>)> = Script::ALL
        .iter()
        .map(|s| (*s, std::fs::read_to_string(dir.join(s.file_name())).ok()))
        .collect();
    let script_text = |s: Script| scripts.iter().find(|(x, _)| *x == s).and_then(|(_, t)| t.clone());

    // 用户把 gtree 的条目全删光了 = 不想连了:按没连上算,别报「需要修复」(settings.json 坏了另说)
    let installed = any_own || (rec.installed && settings_bad.is_some());
    let known = known_hooks(&rec);
    // 用户手动删掉的:装过(在清单里)、没关掉、现在却没有条目。只对 gtree 记过清单的安装算(rec.installed;
    // 更老的版本没有记录,缺的照旧补上)
    let track_removals = installed && rec.installed && settings_bad.is_none();

    let mut entry_outdated = false;
    let hooks: Vec<HookStatus> = HOOKS
        .iter()
        .map(|spec| {
            let command = command_for(&dir, spec);
            let needle = dir.join(spec.script.file_name()).to_string_lossy().to_string();
            // 按事件 + matcher + 脚本完整路径认这一条;命令不是这一版的写法 = 要升级(不算没装)
            let entry = hooks_obj.get(spec.event).and_then(Value::as_array).and_then(|arr| {
                arr.iter().find(|e| {
                    let matcher = e.get("matcher").and_then(Value::as_str).unwrap_or("");
                    matcher == spec.matcher && entry_commands(e).iter().any(|c| c.contains(&needle))
                })
            });
            let present = entry.is_some();
            if entry.is_some_and(|e| !entry_commands(e).iter().any(|c| *c == command)) {
                entry_outdated = true;
            }
            let text = script_text(spec.script);
            let exe_in_script = text.as_deref().and_then(script_exe);
            let off = rec.disabled_hooks.iter().any(|d| d == spec.id);
            let removed = track_removals && !off && !present && known.iter().any(|k| k == spec.id);
            HookStatus {
                spec: *spec,
                enabled: !off && !removed,
                removed,
                present,
                command,
                script_exists: text.is_some(),
                exe_matches: exe_in_script.as_deref() == Some(launcher.as_str()),
                script_exe: exe_in_script,
            }
        })
        .collect();

    // 新版本加的、还没装过的 hook:缺条目、缺脚本都归到「有新的没装」,别报成「被删了」
    let is_new = |h: &HookStatus| h.enabled && !h.present && !known.iter().any(|k| k == h.spec.id);
    if installed {
        if let Some(e) = settings_bad {
            problems.push(Problem::BadSettings(e));
        } else {
            // 没记过清单的老安装缺了条目:照旧补上(归到「有新的没装」那类,启动时自动处理)
            if hooks.iter().any(|h| is_new(h) || (!track_removals && h.enabled && !h.present)) {
                problems.push(Problem::NewHooks);
            }
            if hooks.iter().any(|h| !h.enabled && !h.removed && h.present) {
                problems.push(Problem::EntryUnexpected);
            }
            if !stale.is_empty() {
                problems.push(Problem::StaleLocation);
            }
        }
        // 只看开着的 hook 用到的脚本
        let needed: Vec<Script> = Script::ALL
            .into_iter()
            .filter(|s| hooks.iter().any(|h| h.enabled && !is_new(h) && h.spec.script == *s))
            .collect();
        let mut missing = false;
        let mut exe_changed = None;
        // 条目的命令是旧写法(没带事件名 / 没有兜底)也算模板旧了,和脚本一起升级
        let mut outdated = entry_outdated;
        for s in needed {
            match script_text(s) {
                None => missing = true,
                Some(t) => {
                    match script_exe(&t) {
                        Some(x) if x != launcher => exe_changed = Some(x),
                        _ => {}
                    }
                    if t != s.content(&launcher) {
                        outdated = true;
                    }
                }
            }
        }
        if missing {
            problems.push(Problem::ScriptMissing);
        }
        if let Some(x) = exe_changed {
            problems.push(Problem::ExeChanged { script_exe: x });
        } else if outdated {
            problems.push(Problem::ScriptOutdated);
        }
    }

    let backup = env.backup_path();
    Status {
        is_default_dir: dir == env.default_dir(),
        dir,
        settings_path,
        installed,
        hooks,
        backup: backup.exists().then_some(backup),
        legacy_prompt: std::fs::read_to_string(env.claude_md())
            .ok()
            .is_some_and(|t| strip_snapshot_prompt(&t).is_some()),
        stale_dirs: stale.into_iter().collect(),
        problems,
        exe: env.exe.clone(),
    }
}

// ───────────────────────── 操作 ─────────────────────────

/// 成功做完的一步。
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// 在这个目录写好了两个脚本
    WroteScripts { dir: PathBuf },
    /// 改了 settings.json:现在注册着 `hooks` 条 gtree 的条目、删了 `removed` 条旧的
    UpdatedSettings { path: PathBuf, backup: Option<PathBuf>, hooks: usize, removed: usize },
    /// 删掉了这个目录里 gtree 的脚本(目录空了连目录一起删)
    RemovedScripts { dir: PathBuf },
    /// 删掉了旧版 CLAUDE.md 里的快照段
    RemovedLegacyPrompt { path: PathBuf },
    Mcp(McpOutcome),
}

#[derive(Clone, Debug, PartialEq)]
pub enum McpOutcome {
    Registered,
    Removed,
    /// 找不到 claude 命令(附手动执行的命令)
    NoClaude { manual: String },
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailStep {
    /// 路径里有 `"` `$` `` ` `` `\` 或不是绝对路径 —— 会写坏脚本里的引号
    UnsafePath,
    CreateDir,
    WriteScript,
    /// settings.json 不是合法 JSON:不动它,免得把用户的配置抹成 {}
    BadSettings,
    WriteSettings,
    WriteClaudeMd,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub step: FailStep,
    pub path: PathBuf,
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub steps: Vec<Step>,
    /// 第一个失败的步骤;之后的步骤没有做
    pub failure: Option<Failure>,
}

impl Report {
    #[cfg(test)]
    pub fn ok(&self) -> bool {
        self.failure.is_none()
    }
    fn fail(mut self, step: FailStep, path: &Path, error: impl ToString) -> Report {
        self.failure = Some(Failure { step, path: path.to_path_buf(), error: error.to_string() });
        self
    }
}

#[derive(Clone, Debug)]
pub struct InstallOpts {
    pub dir: PathBuf,
    /// 关掉的 hook id
    pub disabled: Vec<String>,
    /// 顺带注册 MCP(起 claude 子进程)
    pub mcp: bool,
}

impl InstallOpts {
    /// 按记录(目录、关掉的 hook)重装。已经装着时,用户在 settings.json 里手动删掉的 hook 也算关掉 ——
    /// 修复、升级、启动时的自动更新都不把它们加回来(要加回来在设置里把那一条的开关打开)。
    pub fn from_record(env: &Env, mcp: bool) -> InstallOpts {
        let rec = load_record(env);
        let mut disabled = rec.disabled_hooks.clone();
        for id in user_removed(env) {
            if !disabled.contains(&id) {
                disabled.push(id);
            }
        }
        InstallOpts { dir: install_dir(env, &rec), disabled, mcp }
    }
}

/// 用户在 settings.json 里手动删掉的 hook(见 [`HookStatus::removed`])。
pub fn user_removed(env: &Env) -> Vec<String> {
    status(env).hooks.iter().filter(|h| h.removed).map(|h| h.spec.id.to_string()).collect()
}

fn path_is_safe(p: &str) -> bool {
    !p.contains(['"', '$', '`', '\\', '\n'])
}

/// 安装(幂等;重装、换目录都走它)。
pub fn install(env: &Env, opts: &InstallOpts) -> Report {
    let mut rep = Report::default();
    let dir = opts.dir.clone();
    let dir_s = dir.to_string_lossy().to_string();
    if !dir.is_absolute() || !path_is_safe(&dir_s) {
        return rep.fail(FailStep::UnsafePath, &dir, "");
    }
    let launcher = env.launcher_cmd();
    for p in [&env.exe, &launcher] {
        if !path_is_safe(p) {
            return rep.fail(FailStep::UnsafePath, Path::new(p), "");
        }
    }

    // 先看 settings.json 能不能读,读不了就什么都别动
    let settings_path = env.settings_path();
    let mut root = match read_settings(&settings_path) {
        SettingsFile::Missing => json!({}),
        SettingsFile::Ok(v) => v,
        SettingsFile::Bad(e) => return rep.fail(FailStep::BadSettings, &settings_path, e),
    };

    // 0) 固定入口,先指向执行安装的这个 gtree(正式版启动时再改指向自己)。
    // 自己是被 macOS 转移运行的临时副本、而入口已经有了(多半指向应用程序里那份),就别改它
    let transient = crate::updater::is_translocated(Path::new(&env.exe));
    if !(transient && env.launcher().exists()) {
        if let Err(e) = write_launcher(env, &env.exe) {
            return rep.fail(FailStep::WriteScript, &env.launcher(), e);
        }
    }

    // 1) 脚本
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return rep.fail(FailStep::CreateDir, &dir, e);
    }
    for s in Script::ALL {
        let p = dir.join(s.file_name());
        if let Err(e) = crate::hook_kit::write_script(&p, &s.content(&launcher)) {
            return rep.fail(FailStep::WriteScript, &p, e);
        }
    }
    // 旧版本装的是只管快照的 Stop hook,已被 agent-hook.sh 取代
    let _ = std::fs::remove_file(dir.join(LEGACY_SCRIPT));
    rep.steps.push(Step::WroteScripts { dir: dir.clone() });

    // 2) settings.json:先清掉所有目录下 gtree 的条目,再按当前列表加 —— 重装能收敛、不叠加
    let mut rec = load_record(env);
    let mut dirs = known_dirs(env, &rec);
    if !dirs.contains(&dir) {
        dirs.push(dir.clone());
    }
    let prefixes = needles_of(&dirs);
    let enabled: Vec<&HookSpec> =
        HOOKS.iter().filter(|h| !opts.disabled.iter().any(|d| d == h.id)).collect();
    let removed = remove_own_entries(&mut root, &prefixes);
    {
        let obj = root.as_object_mut().expect("checked object");
        let hooks = obj.entry("hooks").or_insert_with(|| json!({}));
        if !hooks.is_object() {
            *hooks = json!({});
        }
        let hooks = hooks.as_object_mut().expect("just set");
        for spec in &enabled {
            let mut entry = json!({ "hooks": [ {
                "type": "command",
                "command": command_for(&dir, spec),
                "timeout": spec.timeout,
            } ] });
            if !spec.matcher.is_empty() {
                entry.as_object_mut().expect("object").insert("matcher".into(), json!(spec.matcher));
            }
            let slot = hooks.entry(spec.event.to_string()).or_insert_with(|| json!([]));
            if !slot.is_array() {
                *slot = json!([]);
            }
            slot.as_array_mut().expect("array").push(entry);
        }
        prune_empty(hooks);
    }
    let existed = settings_path.exists();
    match write_settings(env, &root) {
        Ok(backup) => rep.steps.push(Step::UpdatedSettings {
            path: settings_path.clone(),
            backup,
            hooks: enabled.len(),
            removed,
        }),
        Err(e) => return rep.fail(FailStep::WriteSettings, &settings_path, e),
    }
    rec.created_settings |= !existed;

    // 3) 旧位置的脚本:换过目录的话清掉
    for d in &dirs {
        if *d != dir && remove_scripts(d) {
            rep.steps.push(Step::RemovedScripts { dir: d.clone() });
        }
    }

    // 4) 旧版 CLAUDE.md 快照段。只删两个标记之间的内容,文件其余部分原样保留
    let md = env.claude_md();
    if let Ok(text) = std::fs::read_to_string(&md) {
        if let Some(cleaned) = strip_snapshot_prompt(&text) {
            if let Err(e) = std::fs::write(&md, cleaned) {
                return rep.fail(FailStep::WriteClaudeMd, &md, e);
            }
            rep.steps.push(Step::RemovedLegacyPrompt { path: md });
        }
    }

    // 5) 记下来
    let old = install_dir(env, &rec);
    if old != dir && !rec.past_dirs.contains(&old) {
        rec.past_dirs.push(old);
    }
    rec.past_dirs.retain(|d| *d != dir);
    rec.dir = (dir != env.default_dir()).then(|| dir.clone());
    rec.disabled_hooks = opts.disabled.clone();
    rec.installed = true;
    rec.known_hooks = HOOKS.iter().map(|h| h.id.to_string()).collect();
    save_record(env, &rec);

    // 6) MCP
    if opts.mcp {
        rep.steps.push(Step::Mcp(mcp_register(&launcher)));
    }
    rep
}

/// 卸载:删 gtree 的条目(所有装过的目录)、删脚本、`claude mcp remove`(`mcp` 为真时)。
pub fn uninstall(env: &Env, mcp: bool) -> Report {
    let mut rep = Report::default();
    let mut rec = load_record(env);
    let dirs = known_dirs(env, &rec);
    let prefixes = needles_of(&dirs);

    let settings_path = env.settings_path();
    match read_settings(&settings_path) {
        SettingsFile::Missing => {}
        SettingsFile::Bad(e) => return rep.fail(FailStep::BadSettings, &settings_path, e),
        SettingsFile::Ok(mut root) => {
            let removed = remove_own_entries(&mut root, &prefixes);
            if let Some(h) = root.get_mut("hooks").and_then(Value::as_object_mut) {
                prune_empty(h);
            }
            if removed > 0 {
                // 删完只剩空的 `hooks`:这个空壳键也去掉(原来没有 / 是空的,语义一样)
                if root.get("hooks").and_then(Value::as_object).is_some_and(|h| h.is_empty()) {
                    root.as_object_mut().expect("checked object").remove("hooks");
                }
                // settings.json 是 gtree 建的、现在什么都不剩了:删掉,不留空文件
                let res = if rec.created_settings && root.as_object().is_some_and(|o| o.is_empty()) {
                    std::fs::remove_file(&settings_path).map(|_| None)
                } else {
                    write_settings(env, &root)
                };
                match res {
                    // 备份下面就删了,不提它
                    Ok(_) => rep.steps.push(Step::UpdatedSettings {
                        path: settings_path.clone(),
                        backup: None,
                        hooks: 0,
                        removed,
                    }),
                    Err(e) => return rep.fail(FailStep::WriteSettings, &settings_path, e),
                }
            }
        }
    }
    for d in &dirs {
        if remove_scripts(d) {
            rep.steps.push(Step::RemovedScripts { dir: d.clone() });
        }
    }
    // 备份只为装 / 卸的那一刻兜底;卸干净之后就没用了
    let _ = std::fs::remove_file(env.backup_path());
    rec.installed = false;
    rec.known_hooks.clear();
    rec.created_settings = false;
    save_record(env, &rec);
    if mcp {
        rep.steps.push(Step::Mcp(mcp_unregister()));
    }
    rep
}

/// 开 / 关一条 hook。已安装就立即改 settings.json(按记录重装一遍,不碰 MCP);
/// 没装只记下来,装的时候生效。
pub fn set_hook_enabled(env: &Env, id: &str, on: bool) -> Report {
    // 先把用户在 settings.json 里手动删掉的记成关掉(重装时它们保持删掉的样子),再改这一条
    let removed = user_removed(env);
    let mut rec = load_record(env);
    for r in removed {
        if !rec.disabled_hooks.contains(&r) {
            rec.disabled_hooks.push(r);
        }
    }
    rec.disabled_hooks.retain(|d| d != id);
    if !on && hook_by_id(id).is_some() {
        rec.disabled_hooks.push(id.to_string());
    }
    save_record(env, &rec);
    if status(env).installed {
        // 按刚记下的开关装,别用 `from_record`:它会把这条(现在还没有条目)又当成「用户删掉的」
        install(env, &InstallOpts { dir: install_dir(env, &rec), disabled: rec.disabled_hooks.clone(), mcp: false })
    } else {
        Report::default()
    }
}

/// 换安装位置。已安装 = 在新位置重装(旧位置的条目与脚本一并清掉);没装只改记录。
pub fn change_dir(env: &Env, new_dir: &Path) -> Report {
    let mut rec = load_record(env);
    let s = new_dir.to_string_lossy().to_string();
    if !new_dir.is_absolute() || !path_is_safe(&s) {
        return Report::default().fail(FailStep::UnsafePath, new_dir, "");
    }
    if status(env).installed {
        let opts = InstallOpts { dir: new_dir.to_path_buf(), disabled: rec.disabled_hooks.clone(), mcp: false };
        return install(env, &opts);
    }
    let old = install_dir(env, &rec);
    if old != new_dir && !rec.past_dirs.contains(&old) {
        rec.past_dirs.push(old);
    }
    rec.past_dirs.retain(|d| d != new_dir);
    rec.dir = (new_dir != env.default_dir()).then(|| new_dir.to_path_buf());
    save_record(env, &rec);
    Report::default()
}

/// 删掉所有 gtree 的条目,返回删了几条。
fn remove_own_entries(root: &mut Value, prefixes: &[String]) -> usize {
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else { return 0 };
    let mut removed = 0;
    for (_, entries) in hooks.iter_mut() {
        if let Some(arr) = entries.as_array_mut() {
            let before = arr.len();
            arr.retain(|e| !is_own_entry(e, prefixes));
            removed += before - arr.len();
        }
    }
    removed
}

/// 清掉为空的事件键,别在用户配置里留空数组。
fn prune_empty(hooks: &mut serde_json::Map<String, Value>) {
    hooks.retain(|_, v| !v.as_array().is_some_and(|a| a.is_empty()));
}

/// 先备份再写。返回备份路径(原来没有 settings.json 就不备份)。
fn write_settings(env: &Env, root: &Value) -> std::io::Result<Option<PathBuf>> {
    let path = env.settings_path();
    let backup = if path.exists() {
        std::fs::copy(&path, env.backup_path())?;
        Some(env.backup_path())
    } else {
        std::fs::create_dir_all(env.claude_dir())?;
        None
    };
    let text = serde_json::to_string_pretty(root).map_err(std::io::Error::other)?;
    std::fs::write(&path, text)?;
    Ok(backup)
}

/// 删目录里 gtree 的脚本,目录空了就删目录。删了任何东西返回 true。只删认识的文件名。
fn remove_scripts(dir: &Path) -> bool {
    let mut any = false;
    for name in Script::ALL.iter().map(|s| s.file_name()).chain([LEGACY_SCRIPT]) {
        if std::fs::remove_file(dir.join(name)).is_ok() {
            any = true;
        }
    }
    if any && std::fs::read_dir(dir).is_ok_and(|mut it| it.next().is_none()) {
        let _ = std::fs::remove_dir(dir);
    }
    any
}

/// 去掉旧版 install-claude 追加进 CLAUDE.md 的快照 prompt(`<!-- gtree-snapshot -->` 到
/// `<!-- /gtree-snapshot -->`)。没有这段返回 None(不用改文件)。
pub fn strip_snapshot_prompt(text: &str) -> Option<String> {
    const OPEN: &str = "<!-- gtree-snapshot -->";
    const CLOSE: &str = "<!-- /gtree-snapshot -->";
    let start = text.find(OPEN)?;
    let end = text[start..].find(CLOSE)? + start + CLOSE.len();
    // 连同这段前后多出来的空行一起去掉
    let head = text[..start].trim_end_matches('\n');
    let tail = text[end..].trim_start_matches('\n');
    Some(match (head.is_empty(), tail.is_empty()) {
        (true, _) => tail.to_string(),
        (false, true) => format!("{head}\n"),
        (false, false) => format!("{head}\n\n{tail}"),
    })
}

// ───────────────────────── MCP ─────────────────────────

/// MCP 注册情况(`claude mcp get gtree`,会试连,慢 —— 放后台)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpStatus {
    /// 注册了;`exe_matches` = 命令是当前这个 gtree
    Registered { exe_matches: bool },
    NotRegistered,
    /// 没有 claude 命令,查不了
    NoClaude,
}

pub fn mcp_status(exe: &str) -> McpStatus {
    let Some(bin) = gtree_net::ask::find_claude() else { return McpStatus::NoClaude };
    match std::process::Command::new(&bin)
        .args(["mcp", "get", "gtree"])
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(o) if o.status.success() => {
            let out = String::from_utf8_lossy(&o.stdout);
            let cmd = out
                .lines()
                .find_map(|l| l.trim().strip_prefix("Command:").map(|c| c.trim().to_string()));
            McpStatus::Registered { exe_matches: cmd.is_none_or(|c| c == exe) }
        }
        Ok(_) => McpStatus::NotRegistered,
        Err(_) => McpStatus::NoClaude,
    }
}

/// 用 claude 自己的命令改它的配置,不去手改 ~/.claude.json(那是 Claude Code 频繁读写的大文件)。
fn mcp_register(exe: &str) -> McpOutcome {
    let Some(bin) = gtree_net::ask::find_claude() else {
        return McpOutcome::NoClaude { manual: format!("claude mcp add -s user gtree -- \"{exe}\" mcp") };
    };
    let _ = std::process::Command::new(&bin)
        .args(["mcp", "remove", "gtree", "-s", "user"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match std::process::Command::new(&bin)
        .args(["mcp", "add", "-s", "user", "gtree", "--", exe, "mcp"])
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(o) if o.status.success() => McpOutcome::Registered,
        Ok(o) => McpOutcome::Failed(String::from_utf8_lossy(&o.stderr).trim().to_string()),
        Err(e) => McpOutcome::Failed(e.to_string()),
    }
}

fn mcp_unregister() -> McpOutcome {
    let Some(bin) = gtree_net::ask::find_claude() else {
        return McpOutcome::NoClaude { manual: "claude mcp remove gtree -s user".into() };
    };
    match std::process::Command::new(&bin)
        .args(["mcp", "remove", "gtree", "-s", "user"])
        .stdin(std::process::Stdio::null())
        .output()
    {
        // 本来就没注册也算卸干净了
        Ok(_) => McpOutcome::Removed,
        Err(e) => McpOutcome::Failed(e.to_string()),
    }
}

// ───────────────────────── 文案(CLI 与界面共用) ─────────────────────────

/// 一步的说明(当前语言)。
pub fn describe_step(s: &Step) -> String {
    let t = &crate::i18n::t().claude;
    match s {
        Step::WroteScripts { dir } => (t.step_scripts)(&dir.to_string_lossy()),
        Step::UpdatedSettings { path, backup, hooks, removed } => {
            let b = backup.as_ref().map(|b| b.to_string_lossy().to_string()).unwrap_or_default();
            (t.step_settings)(&path.to_string_lossy(), *hooks, *removed, &b)
        }
        Step::RemovedScripts { dir } => (t.step_removed_scripts)(&dir.to_string_lossy()),
        Step::RemovedLegacyPrompt { path } => (t.step_legacy_prompt)(&path.to_string_lossy()),
        Step::Mcp(m) => match m {
            McpOutcome::Registered => t.step_mcp_registered.to_string(),
            McpOutcome::Removed => t.step_mcp_removed.to_string(),
            McpOutcome::NoClaude { manual } => (t.step_mcp_no_claude)(manual),
            McpOutcome::Failed(e) => (t.step_mcp_failed)(e),
        },
    }
}

/// 失败的说明(当前语言)。
pub fn describe_failure(f: &Failure) -> String {
    let t = &crate::i18n::t().claude;
    let p = f.path.to_string_lossy();
    match f.step {
        FailStep::UnsafePath => (t.fail_unsafe_path)(&p),
        FailStep::CreateDir => (t.fail_create_dir)(&p, &f.error),
        FailStep::WriteScript => (t.fail_write_script)(&p, &f.error),
        FailStep::BadSettings => (t.fail_bad_settings)(&p, &f.error),
        FailStep::WriteSettings => (t.fail_write_settings)(&p, &f.error),
        FailStep::WriteClaudeMd => (t.fail_write_claude_md)(&p, &f.error),
    }
}

/// 「需要更新」原因的说明(当前语言)。
pub fn describe_problem(p: &Problem) -> String {
    let t = &crate::i18n::t().claude;
    match p {
        Problem::ExeChanged { script_exe } => (t.problem_exe_changed)(script_exe),
        Problem::ScriptMissing => t.problem_script_missing.to_string(),
        Problem::ScriptOutdated => t.problem_script_outdated.to_string(),
        Problem::NewHooks => t.problem_new_hooks.to_string(),
        Problem::EntryUnexpected => t.problem_entry_unexpected.to_string(),
        Problem::StaleLocation => t.problem_stale_location.to_string(),
        Problem::BadSettings(e) => (t.problem_bad_settings)(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempHome(PathBuf);
    impl Drop for TempHome {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_env(tag: &str) -> (TempHome, Env) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let home = std::env::temp_dir().join(format!("gtree-ci-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        // canonicalize:macOS 的 /var → /private/var,省得路径比较对不上
        let home = home.canonicalize().unwrap();
        (TempHome(home.clone()), Env { home, exe: "/opt/gtree/bin/gtree".into() })
    }

    fn opts(env: &Env) -> InstallOpts {
        InstallOpts::from_record(env, false)
    }

    fn settings(env: &Env) -> Value {
        serde_json::from_str(&std::fs::read_to_string(env.settings_path()).unwrap()).unwrap()
    }

    /// 某个事件下的条目数
    fn count(v: &Value, event: &str) -> usize {
        v["hooks"][event].as_array().map(|a| a.len()).unwrap_or(0)
    }

    #[test]
    fn 升级后新加的_hook_算有新的没装_不算被删了() {
        let (_g, env) = temp_env("newhooks");
        assert!(install(&env, &opts(&env)).ok());
        // 模拟「改文件前提醒」出现之前装的:记录里没有 known_hooks,settings.json 里也没有它的条目和脚本
        let mut rec = load_record(&env);
        rec.known_hooks.clear();
        save_record(&env, &rec);
        let mut v = settings(&env);
        for arr in v["hooks"].as_object_mut().unwrap().values_mut() {
            arr.as_array_mut().unwrap().retain(|e| !e.to_string().contains("edit-guard.sh"));
        }
        std::fs::write(env.settings_path(), serde_json::to_string_pretty(&v).unwrap()).unwrap();
        let _ = std::fs::remove_file(env.default_dir().join("edit-guard.sh"));

        let st = status(&env);
        assert_eq!(st.problems, vec![Problem::NewHooks], "只是有新的没装,别报被删了 / 脚本缺失");
        // 重装(启动时自动做)之后就齐了,并记下装过哪些
        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(status(&env).health(), Health::Installed);
        assert_eq!(load_record(&env).known_hooks.len(), HOOKS.len());
    }

    #[test]
    fn 升级前装的缺_stop_failure_算有新的没装_重装补上() {
        let (_g, env) = temp_env("stopfailure");
        assert!(install(&env, &opts(&env)).ok());
        // 加 StopFailure 之前那版装的:记录里有 known_hooks 但没有它,settings.json 里也没有它的条目
        let mut rec = load_record(&env);
        rec.known_hooks.retain(|h| h != "StopFailure");
        save_record(&env, &rec);
        let mut v = settings(&env);
        v["hooks"].as_object_mut().unwrap().remove("StopFailure");
        std::fs::write(env.settings_path(), serde_json::to_string_pretty(&v).unwrap()).unwrap();

        let st = status(&env);
        assert_eq!(st.problems, vec![Problem::NewHooks], "脚本没变,只是多了一个事件:启动时自动补");
        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(status(&env).health(), Health::Installed);
        assert_eq!(count(&settings(&env), "StopFailure"), 1);
    }

    /// 别的工具注册的条目
    fn other_tool_entry() -> Value {
        json!({ "matcher": "*", "hooks": [ { "type": "command", "command": "/Users/x/.othertool/hooks/notify.sh", "timeout": 5 } ] })
    }

    #[test]
    fn 安装后条目正确_重复安装不叠加() {
        let (_g, env) = temp_env("install");
        let rep = install(&env, &opts(&env));
        assert!(rep.ok(), "{rep:?}");
        let v = settings(&env);
        assert_eq!(count(&v, "SessionStart"), 2);
        // PreToolUse 三条:状态上报(改文件 / 跑命令)+ 改文件前的撞车提醒(只有改文件的工具)
        // + 取队友留言原文前的确认框(只有 read_message)+ 新建 worktree 前提醒复用(只有 Bash)
        assert_eq!(count(&v, "PreToolUse"), 4);
        // UserPromptSubmit / Stop 两条:状态上报 + 送别的会话留的话(B9)
        for e in ["UserPromptSubmit", "Stop"] {
            assert_eq!(count(&v, e), 2, "{e}");
        }
        assert_eq!(count(&v, "PostToolUse"), 1);
        for e in ["Notification", "SessionEnd"] {
            assert_eq!(count(&v, e), 1, "{e}");
        }
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "Edit|Write|MultiEdit|NotebookEdit|Bash|Task");
        assert_eq!(v["hooks"]["PreToolUse"][1]["matcher"], "Edit|Write|MultiEdit|NotebookEdit");
        let dir = env.default_dir();
        assert!(dir.join("agent-hook.sh").exists() && dir.join("session-context.sh").exists() && dir.join("edit-guard.sh").exists());
        let st = status(&env);
        assert_eq!(st.health(), Health::Installed, "{:?}", st.problems);
        assert!(st.hooks.iter().all(|h| h.present && h.exe_matches));

        // 再装一次:不叠加
        assert!(install(&env, &opts(&env)).ok());
        let v = settings(&env);
        assert_eq!(count(&v, "SessionStart"), 2);
        assert_eq!(count(&v, "Stop"), 2);
        assert_eq!(status(&env).health(), Health::Installed);
    }

    #[test]
    fn 别人的条目原样保留() {
        let (_g, env) = temp_env("others");
        let original = json!({
            "theme": "dark",
            "hooks": {
                "Stop": [ other_tool_entry() ],
                "PreToolUse": [ other_tool_entry() ],
                // 名字像但不是 gtree 目录下的
                "Notification": [ { "hooks": [ { "type": "command", "command": format!("/bin/sh \"{}-othertool/x.sh\"", env.default_dir().display()) } ] } ]
            }
        });
        std::fs::write(env.settings_path(), serde_json::to_string_pretty(&original).unwrap()).unwrap();

        assert!(install(&env, &opts(&env)).ok());
        let v = settings(&env);
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["hooks"]["Stop"][0], other_tool_entry());
        assert_eq!(v["hooks"]["PreToolUse"][0], other_tool_entry());
        assert_eq!(v["hooks"]["Notification"][0], original["hooks"]["Notification"][0]);
        assert_eq!(count(&v, "Stop"), 3);
        // 备份是装之前的样子
        let bak: Value = serde_json::from_str(&std::fs::read_to_string(env.backup_path()).unwrap()).unwrap();
        assert_eq!(bak, original);

        // 卸载后回到原样
        let rep = uninstall(&env, false);
        assert!(rep.ok(), "{rep:?}");
        assert_eq!(settings(&env), original);
    }

    #[test]
    fn 关掉某个_hook_重装保持关闭() {
        let (_g, env) = temp_env("disable");
        assert!(install(&env, &opts(&env)).ok());
        assert!(set_hook_enabled(&env, "Notification", false).ok());
        let v = settings(&env);
        assert_eq!(count(&v, "Notification"), 0);
        assert!(v["hooks"].get("Notification").is_none(), "空数组要清掉");
        assert_eq!(status(&env).health(), Health::Installed);

        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(count(&settings(&env), "Notification"), 0);
        let st = status(&env);
        let n = st.hooks.iter().find(|h| h.spec.id == "Notification").unwrap();
        assert!(!n.enabled && !n.present);

        assert!(set_hook_enabled(&env, "Notification", true).ok());
        assert_eq!(count(&settings(&env), "Notification"), 1);
    }

    #[test]
    fn 没装时关掉只记下来_装的时候生效() {
        let (_g, env) = temp_env("disable-before");
        assert!(set_hook_enabled(&env, "Stop", false).ok());
        assert!(!env.settings_path().exists());
        assert_eq!(status(&env).health(), Health::NotInstalled);
        assert!(install(&env, &opts(&env)).ok());
        // 关掉的是状态上报那条;同一事件上的留话送达(Stop.guard)是另一个开关
        let v = settings(&env);
        assert_eq!(count(&v, "Stop"), 1);
        assert!(!v["hooks"]["Stop"].to_string().contains("agent-hook.sh"));
    }

    #[test]
    fn 换目录后旧条目被清掉() {
        let (_g, env) = temp_env("move");
        std::fs::write(env.settings_path(), serde_json::to_string(&json!({"hooks": {"Stop": [other_tool_entry()]}})).unwrap())
            .unwrap();
        assert!(install(&env, &opts(&env)).ok());
        let new_dir = env.home.join("tools").join("gtree-hooks");
        let rep = change_dir(&env, &new_dir);
        assert!(rep.ok(), "{rep:?}");
        assert!(rep.steps.contains(&Step::RemovedScripts { dir: env.default_dir() }));

        let text = std::fs::read_to_string(env.settings_path()).unwrap();
        assert!(!mentions(&text, &needles(&env.default_dir())), "旧目录的条目应清掉");
        assert!(mentions(&text, &needles(&new_dir)));
        assert!(!env.default_dir().exists(), "旧目录空了要删");
        assert!(new_dir.join("agent-hook.sh").exists());
        let v = settings(&env);
        assert_eq!(count(&v, "Stop"), 3);
        assert_eq!(v["hooks"]["Stop"][0], other_tool_entry());

        // 有人把旧目录的条目又写回来了:认得出是自己的、报需要更新、重装清掉
        let mut v = settings(&env);
        v["hooks"]["Stop"].as_array_mut().unwrap().push(json!({ "hooks": [ { "type": "command",
            "command": command_for(&env.default_dir(), hook_by_id("Stop").unwrap()) } ] }));
        std::fs::write(env.settings_path(), v.to_string()).unwrap();
        let st = status(&env);
        assert_eq!(st.health(), Health::NeedsUpdate);
        assert!(st.problems.contains(&Problem::StaleLocation));
        assert_eq!(st.stale_dirs, vec![env.default_dir()]);
        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(count(&settings(&env), "Stop"), 3);
        assert_eq!(status(&env).health(), Health::Installed);
    }

    #[test]
    fn 装在_claude_目录本身也不误删别人() {
        let (_g, env) = temp_env("claude-root");
        let other = json!({ "hooks": [ { "type": "command",
            "command": format!("{}/hooks/other.sh", env.claude_dir().display()) } ] });
        std::fs::write(env.settings_path(), json!({ "hooks": { "Stop": [ other.clone() ] } }).to_string()).unwrap();
        assert!(change_dir(&env, &env.claude_dir()).ok());
        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(settings(&env)["hooks"]["Stop"][0], other);
        assert!(uninstall(&env, false).ok());
        assert_eq!(settings(&env)["hooks"]["Stop"], json!([other]));
        assert!(env.settings_path().exists(), "目录里别的文件(settings.json)不能删");
    }

    #[test]
    fn 卸载干净() {
        let (_g, env) = temp_env("uninstall");
        std::fs::write(env.claude_dir().join("CLAUDE.md"), "# 规则\n").unwrap();
        assert!(install(&env, &opts(&env)).ok());
        let rep = uninstall(&env, false);
        assert!(rep.ok(), "{rep:?}");
        // settings.json 是 gtree 建的,卸完什么都不剩:整个删掉;备份也不留
        assert!(!env.settings_path().exists());
        assert!(!env.backup_path().exists());
        assert!(!env.default_dir().exists());
        let st = status(&env);
        assert_eq!(st.health(), Health::NotInstalled);
        assert!(!load_record(&env).installed);
        // 用户的 CLAUDE.md 不动
        assert_eq!(std::fs::read_to_string(env.claude_dir().join("CLAUDE.md")).unwrap(), "# 规则\n");
    }

    #[test]
    fn 卸载不删目录里别的文件() {
        let (_g, env) = temp_env("uninstall-keep");
        assert!(install(&env, &opts(&env)).ok());
        std::fs::write(env.default_dir().join("mine.txt"), "x").unwrap();
        assert!(uninstall(&env, false).ok());
        assert!(env.default_dir().join("mine.txt").exists());
        assert!(!env.default_dir().join("agent-hook.sh").exists());
    }

    #[test]
    fn settings_不存在或是坏_json_不_panic() {
        let (_g, env) = temp_env("bad");
        // 不存在
        assert_eq!(status(&env).health(), Health::NotInstalled);
        assert!(uninstall(&env, false).ok());
        // 坏 JSON:状态照常给,安装 / 卸载拒绝动它
        std::fs::write(env.settings_path(), "{ not json").unwrap();
        let st = status(&env);
        assert_eq!(st.health(), Health::NotInstalled);
        let rep = install(&env, &opts(&env));
        assert_eq!(rep.failure.as_ref().map(|f| f.step), Some(FailStep::BadSettings));
        assert_eq!(std::fs::read_to_string(env.settings_path()).unwrap(), "{ not json");
        assert!(!env.default_dir().exists(), "失败时不该写脚本");
        let rep = uninstall(&env, false);
        assert_eq!(rep.failure.map(|f| f.step), Some(FailStep::BadSettings));
        // 不是对象 / hooks 不是对象
        std::fs::write(env.settings_path(), "[1,2]").unwrap();
        assert!(!install(&env, &opts(&env)).ok());
        std::fs::write(env.settings_path(), r#"{"hooks": 3}"#).unwrap();
        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(status(&env).health(), Health::Installed);
        // 装过后 settings 又坏了:需要更新
        std::fs::write(env.settings_path(), "oops").unwrap();
        let st = status(&env);
        assert_eq!(st.health(), Health::NeedsUpdate);
        assert!(matches!(st.problems[0], Problem::BadSettings(_)));
    }

    #[test]
    fn 可执行文件换了位置_脚本不用改() {
        let (_g, env) = temp_env("exe");
        assert!(install(&env, &opts(&env)).ok());
        // 脚本里是固定入口,入口指向安装它的 gtree
        let script = std::fs::read_to_string(env.default_dir().join("agent-hook.sh")).unwrap();
        assert!(script.contains(&format!("\"{}\" agent-event", env.launcher_cmd())));
        assert!(!script.contains(&env.exe));
        assert_eq!(std::fs::read_to_string(env.launcher()).unwrap(), launcher_content(&env.exe));
        // app 挪了位置:脚本仍然有效,只需把入口改指向新位置
        let moved = Env { exe: "/Applications/gtree.app/Contents/MacOS/gtree".into(), ..env.clone() };
        assert_eq!(status(&moved).health(), Health::Installed);
        assert!(write_launcher(&moved, &moved.exe).unwrap());
        assert!(!write_launcher(&moved, &moved.exe).unwrap(), "内容没变不该再写");
        assert!(std::fs::read_to_string(env.launcher()).unwrap().contains(&moved.exe));
    }

    #[test]
    fn 老版本写死_app_路径的脚本_报需要更新且重装后迁到入口() {
        let (_g, env) = temp_env("oldexe");
        assert!(install(&env, &opts(&env)).ok());
        let old = "/Users/a/Applications/gtree.app/Contents/MacOS/gtree";
        for s in Script::ALL {
            std::fs::write(env.default_dir().join(s.file_name()), s.content(old)).unwrap();
        }
        let st = status(&env);
        assert_eq!(st.health(), Health::NeedsUpdate);
        assert_eq!(st.problems, vec![Problem::ExeChanged { script_exe: old.into() }]);
        assert!(st.hooks.iter().all(|h| !h.exe_matches));
        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(status(&env).health(), Health::Installed);
    }

    #[test]
    fn 入口找不到程序时静默退出() {
        let (_g, env) = temp_env("launcher");
        write_launcher(&env, "/nonexistent/gtree").unwrap();
        let out = std::process::Command::new(env.launcher()).arg("agent-event").output().unwrap();
        assert!(out.status.success());
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
        // 找得到就原样转参数
        write_launcher(&env, "/bin/echo").unwrap();
        let out = std::process::Command::new(env.launcher()).args(["a b", "c"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "a b c\n");
    }

    #[test]
    fn 用户手动删掉的条目_不报需要修复_修复和升级都不加回来() {
        let (_g, env) = temp_env("deleted");
        assert!(install(&env, &opts(&env)).ok());
        // 用户在 settings.json 里删掉了「改文件前提醒」那一条
        let mut v = settings(&env);
        v["hooks"]["PreToolUse"].as_array_mut().unwrap().retain(|e| e["matcher"] != "Edit|Write|MultiEdit|NotebookEdit");
        std::fs::write(env.settings_path(), serde_json::to_string_pretty(&v).unwrap()).unwrap();
        let st = status(&env);
        assert_eq!(st.health(), Health::Installed, "{:?}", st.problems);
        let h = st.hooks.iter().find(|h| h.spec.id == "PreToolUse.guard").unwrap();
        assert!(h.removed && !h.enabled && !h.present);
        assert_eq!(user_removed(&env), vec!["PreToolUse.guard".to_string()]);

        // 修复 / 「连上」(按记录重装)、开关别的 hook:都不加回来
        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(count(&settings(&env), "PreToolUse"), 3);
        assert!(set_hook_enabled(&env, "Notification", false).ok());
        assert_eq!(count(&settings(&env), "PreToolUse"), 3);
        // 模板升级(脚本是旧的):启动时自动升级的那条路,也不加回来
        std::fs::write(env.default_dir().join("edit-guard.sh"), "#!/bin/sh\nprintf '{}'\n").unwrap();
        let st = status(&env);
        assert_eq!(st.problems, vec![Problem::ScriptOutdated]);
        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(count(&settings(&env), "PreToolUse"), 3);
        assert_eq!(status(&env).health(), Health::Installed);
        // 用户在设置里把它打开:才加回来
        assert!(set_hook_enabled(&env, "PreToolUse.guard", true).ok());
        assert_eq!(count(&settings(&env), "PreToolUse"), 4);
        assert_eq!(count(&settings(&env), "Notification"), 0, "关掉的那条仍关着");

        // gtree 的条目全被删光 = 用户不想连了:按没连上算,不报需要修复
        std::fs::write(env.settings_path(), "{}").unwrap();
        assert_eq!(status(&env).health(), Health::NotInstalled);
        // 脚本没了:装着时报缺
        assert!(install(&env, &opts(&env)).ok());
        std::fs::remove_file(env.default_dir().join("agent-hook.sh")).unwrap();
        assert!(status(&env).problems.contains(&Problem::ScriptMissing));
    }

    #[test]
    fn 旧写法的条目_报需要更新_升级后是新命令() {
        let (_g, env) = temp_env("oldcmd");
        assert!(install(&env, &opts(&env)).ok());
        // 0.3.x 的写法:`/bin/sh "<脚本>"`,不带事件名、没有兜底
        let mut v = settings(&env);
        for arr in v["hooks"].as_object_mut().unwrap().values_mut() {
            for e in arr.as_array_mut().unwrap() {
                let cmd = e["hooks"][0]["command"].as_str().unwrap().to_string();
                let script = Script::ALL.iter().find(|s| cmd.contains(s.file_name())).unwrap();
                e["hooks"][0]["command"] = json!(format!("/bin/sh \"{}\"", env.default_dir().join(script.file_name()).display()));
            }
        }
        std::fs::write(env.settings_path(), serde_json::to_string_pretty(&v).unwrap()).unwrap();
        let st = status(&env);
        assert_eq!(st.problems, vec![Problem::ScriptOutdated], "旧写法不算被删");
        assert!(st.hooks.iter().all(|h| h.present && !h.removed));
        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(status(&env).health(), Health::Installed);
        assert!(!settings(&env).to_string().contains("/bin/sh \\\""));
    }

    /// 每个事件 × gtree 的每种坏法:跑真实生成的命令 + 脚本,Claude Code 拿到的必须是合格的 `{}`,
    /// 退出码 0、没有 stderr、比 hook 的超时先结束。
    #[test]
    fn 每个事件_gtree_怎么坏_claude_都拿到合格的放行响应() {
        use crate::hook_kit::harness::{self, Fake};
        let (_g, env) = temp_env("failopen");
        let dir = env.default_dir();
        let payload = |ev: &str| json!({ "session_id": "s1", "hook_event_name": ev, "cwd": "/nonexistent" }).to_string();
        for fake in harness::ALL_BAD {
            let exe = harness::fake_gtree(&env.home, fake);
            for s in Script::ALL {
                crate::hook_kit::write_script(&dir.join(s.file_name()), &s.content(&exe.to_string_lossy())).unwrap();
            }
            std::thread::scope(|sc| {
                for spec in HOOKS {
                    let (dir, payload) = (&dir, &payload);
                    sc.spawn(move || {
                        let (out, err, ok, took) = harness::run_hook(&command_for(dir, spec), &payload(spec.event));
                        assert!(ok && err.is_empty(), "{fake:?} {}: {err}", spec.id);
                        assert_eq!(out, "{}\n", "{fake:?} {}", spec.id);
                        assert!(took.as_secs() < spec.timeout as u64, "{fake:?} {} 用了 {took:?}", spec.id);
                    });
                }
            });
        }
        // 正常的输出原样交出去
        let exe = harness::fake_gtree(&env.home, Fake::Echo(r#"{"decision":"block","reason":"x"}"#));
        crate::hook_kit::write_script(&dir.join("edit-guard.sh"), &Script::Guard.content(&exe.to_string_lossy())).unwrap();
        let (out, ..) = harness::run_hook(&command_for(&dir, hook_by_id("Stop.guard").unwrap()), &payload("Stop"));
        assert_eq!(out, "{\"decision\":\"block\",\"reason\":\"x\"}\n");
    }

    #[test]
    fn 老版本装的没有记录也认得出() {
        let (_g, env) = temp_env("legacy");
        // 老版本:默认目录、没有 ~/.gtree 记录,外加 snapshot-hook.sh 的旧条目
        let legacy = json!({ "hooks": { "Stop": [ { "hooks": [ { "type": "command",
            "command": format!("/bin/sh \"{}/snapshot-hook.sh\"", env.default_dir().display()) } ] } ] } });
        std::fs::write(env.settings_path(), legacy.to_string()).unwrap();
        let st = status(&env);
        assert!(st.installed);
        assert_eq!(st.health(), Health::NeedsUpdate);
        assert!(install(&env, &opts(&env)).ok());
        assert_eq!(count(&settings(&env), "Stop"), 2);
    }

    #[test]
    fn 不安全的路径拒绝() {
        let (_g, env) = temp_env("unsafe");
        let rep = change_dir(&env, Path::new("relative/dir"));
        assert_eq!(rep.failure.map(|f| f.step), Some(FailStep::UnsafePath));
        let rep = change_dir(&env, &env.home.join("a\"b"));
        assert_eq!(rep.failure.map(|f| f.step), Some(FailStep::UnsafePath));
    }

    #[test]
    fn 从脚本里读出_exe() {
        assert_eq!(script_exe(&Script::Agent.content("/a b/gtree")).as_deref(), Some("/a b/gtree"));
        assert_eq!(script_exe(&Script::Context.content("/x/gtree")).as_deref(), Some("/x/gtree"));
        assert_eq!(script_exe("#!/bin/sh\nexit 0\n"), None);
    }

    #[test]
    fn strips_only_the_snapshot_block() {
        let text = "# 我的规则\n\n<!-- gtree-snapshot -->\n## gtree 快照同步\n跑一下\n<!-- /gtree-snapshot -->\n\n## 别的\n内容\n";
        assert_eq!(strip_snapshot_prompt(text).unwrap(), "# 我的规则\n\n## 别的\n内容\n");
        // 在文件最前 / 最后
        assert_eq!(strip_snapshot_prompt("\n<!-- gtree-snapshot -->\nx\n<!-- /gtree-snapshot -->\n").unwrap(), "");
        assert_eq!(strip_snapshot_prompt("a\n<!-- gtree-snapshot -->x<!-- /gtree-snapshot -->\n").unwrap(), "a\n");
        // 没有这段 / 只有开头标记:不动
        assert!(strip_snapshot_prompt("a\nb\n").is_none());
        assert!(strip_snapshot_prompt("<!-- gtree-snapshot --> 没收尾").is_none());
    }

    #[test]
    fn 安装时删掉旧版快照段() {
        let (_g, env) = temp_env("legacy-md");
        let md = env.claude_dir().join("CLAUDE.md");
        std::fs::write(&md, "# r\n\n<!-- gtree-snapshot -->\nx\n<!-- /gtree-snapshot -->\n").unwrap();
        assert!(status(&env).legacy_prompt);
        let rep = install(&env, &opts(&env));
        assert!(rep.steps.contains(&Step::RemovedLegacyPrompt { path: md.clone() }));
        assert_eq!(std::fs::read_to_string(&md).unwrap(), "# r\n");
        assert!(!status(&env).legacy_prompt);
    }
}
