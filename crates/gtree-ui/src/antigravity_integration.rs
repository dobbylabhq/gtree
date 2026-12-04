//! Google Antigravity CLI (`agy`) 集成:把 gtree 的 hook 装进 `~/.gemini/config/hooks.json`、
//! 把 `gtree mcp` 注册进 `~/.gemini/config/mcp_config.json`。
//!
//! 严格遵守写别人家配置的硬约束(三家通用的约定见 `hook_kit` 与 architecture.md「Agent 集成的安装」):
//! 1. **只增删自己的条目**:
//!    - `hooks.json` 顶层是命名 hook 映射,gtree 只读写顶层键 `"gtree"`,绝不碰用户的其他 hook;
//!    - `mcp_config.json` 只读写 `mcpServers["gtree"]`,绝不碰用户的其他 MCP 服务;
//! 2. **先备份、坏 JSON 拒写**:修改前备份 `*.gtree.bak`;原文件不是合法 JSON 时拒绝改动、报错退出;
//! 3. **永不影响 agy**:agy 的 PreToolUse / Stop **必须**输出 `decision`(`{}` 不合格,PreToolUse 会被当成拦下 ——
//!    出过事故:装了 gtree 的 agy 改不了文件)。脚本和命令按事件写死放行响应(`hook_kit`),gtree 不在 / 太旧 /
//!    崩溃 / 卡住 / 输出不合格时都输出它。**不注册 PreToolUse**:它的 decision 没有中性值 —— `allow` 是「自动批准」
//!    (会绕过用户在 agy 里的权限设置,危险命令也直接放行),`ask` 又给本来自动执行的工具加确认。改文件的记录挪到
//!    PostToolUse(事后,只上报,输出恒为 `{}`);撞车提醒、留话靠 PreInvocation 注入、Stop 拦一下。
//!    代价:run_command 改了哪些文件认不出来(没有开跑时间),「在问你」(ask_question)认不出来;
//! 4. **尊重用户的手动删除**:记下装过哪些条目(`known_hooks`),装过却不在了的 = 用户删的,状态不报「需要修复」,
//!    修复 / 启动时的自动升级也不加回来;只有没连上时点「连上」(全新安装)才全部装上。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::claude_integration::{write_launcher, Env};
use crate::hook_kit::{self, Sub};

const AGENT: &str = "antigravity";
const PREFS_KEY: &str = "antigravity_integration";
const HOOKS_KEY: &str = "gtree";
const MCP_KEY: &str = "gtree";
const HOOKS_BACKUP: &str = "hooks.json.gtree.bak";
const MCP_BACKUP: &str = "mcp_config.json.gtree.bak";
/// MCP 注册在「装过哪些」清单里的名字
const MCP_ID: &str = "mcp";
/// 旧版本多出来的脚本(PreToolUse 专用的状态上报;现在事件名由命令带进去,同一个脚本按事件输出放行响应)
const LEGACY_SCRIPTS: &[&str] = &["agent-pretool-hook.sh"];

/// 三个转发脚本(逻辑都在 Rust 里,改逻辑重新编译即可,不用重装)。放在 `~/.gemini/config/gtree/`。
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

    fn content(self, exe: &str) -> String {
        let uses: Vec<(&str, u32)> = HOOKS.iter().filter(|h| h.script == self).map(|h| (h.event, h.timeout)).collect();
        hook_kit::script(AGENT, &format!("Antigravity · {}", self.sub().name()), self.sub(), exe, &uses)
    }

    /// 认「这条是不是这个脚本的」用的完整路径(含旧版文件名)
    fn needles(self, dir: &Path) -> Vec<String> {
        let mut v = vec![dir.join(self.file_name()).to_string_lossy().to_string()];
        if self == Script::Agent {
            v.extend(LEGACY_SCRIPTS.iter().map(|n| dir.join(n).to_string_lossy().to_string()));
        }
        v
    }
}

/// 一条要装的 hook。`id` 存进「装过哪些」清单,别改。
#[derive(Clone, Copy, Debug)]
struct Spec {
    id: &'static str,
    event: &'static str,
    /// Some = 分组写法(PreToolUse / PostToolUse 要 matcher + hooks);None = 扁平 handler
    matcher: Option<&'static str>,
    script: Script,
    timeout: u32,
}

/// 对齐 Antigravity `hooks.json` 规范:SessionStart / PreInvocation / Stop 是扁平 handler 数组,
/// PostToolUse 是 matcher + hooks 分组。精确 matcher,绝不用 `*` —— read_file / grep 不需要触发。
/// **没有 PreToolUse**(见模块说明:没有中性的放行响应,框架不注册这种事件,`hook_adapter::Contract::neutral`)。
/// PostToolUse 只上报(`agent-event`),不挂 edit-guard:agy 的 PostToolUse 只认 `{}`,送不出话,留话会被白白标成已送达。
const HOOKS: &[Spec] = &[
    Spec { id: "SessionStart", event: "SessionStart", matcher: None, script: Script::Agent, timeout: 10 },
    Spec { id: "SessionStart.context", event: "SessionStart", matcher: None, script: Script::Context, timeout: 5 },
    Spec { id: "PreInvocation", event: "PreInvocation", matcher: None, script: Script::Agent, timeout: 10 },
    Spec { id: "PreInvocation.guard", event: "PreInvocation", matcher: None, script: Script::Guard, timeout: 5 },
    Spec { id: "PostToolUse", event: "PostToolUse", matcher: Some("edit_file|write_file|run_command"), script: Script::Agent, timeout: 10 },
    Spec { id: "Stop", event: "Stop", matcher: None, script: Script::Agent, timeout: 10 },
    Spec { id: "Stop.guard", event: "Stop", matcher: None, script: Script::Guard, timeout: 5 },
];

/// 加「装过哪些」清单之前那版装的条目 id(记录里没有清单时按它们算;这一版新加的 `PostToolUse` 不在里面 = 升级时补上)。
/// 旧版的 PreToolUse 两组是 gtree 自己的、这一版不再装:升级 / 修复时整组删掉。
const LEGACY_KNOWN: &[&str] = &[
    "SessionStart", "SessionStart.context", "PreInvocation", "PreInvocation.guard", "PreToolUse", "PreToolUse.guard",
    "PostToolUse.guard", "Stop", "Stop.guard", MCP_ID,
];

/// `~/.gtree/settings.json` 里的 `antigravity_integration`。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub installed: bool,
    /// 装过哪些(`Spec::id`,外加 MCP 的 `"mcp"`)。在清单里却不在配置里的 = 用户手动删的,不自动加回来。
    /// 空 = 加这份清单之前装的:按「全都装过」算
    pub known_hooks: Vec<String>,
    /// hooks.json / mcp_config.json 是 gtree 建的:卸载后只剩空对象就整个删掉
    pub created_hooks_file: bool,
    pub created_mcp_file: bool,
}

fn load_record(env: &Env) -> Record {
    crate::prefs::get_at(&env.prefs_path(), PREFS_KEY)
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn save_record(env: &Env, r: &Record) {
    if let Ok(v) = serde_json::to_value(r) {
        crate::prefs::set_at(&env.prefs_path(), PREFS_KEY, v);
    }
}

fn known(rec: &Record) -> Vec<String> {
    if rec.known_hooks.is_empty() {
        LEGACY_KNOWN.iter().map(|s| s.to_string()).collect()
    } else {
        rec.known_hooks.clone()
    }
}

/// Antigravity 全局自定义目录:`$GTREE_AGY_CONFIG_DIR` 或 `~/.gemini/config`。
pub fn config_dir(env: &Env) -> PathBuf {
    std::env::var_os("GTREE_AGY_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| env.home.join(".gemini").join("config"))
}

pub fn scripts_dir(env: &Env) -> PathBuf {
    config_dir(env).join("gtree")
}

pub fn hooks_path(env: &Env) -> PathBuf {
    config_dir(env).join("hooks.json")
}

pub fn mcp_path(env: &Env) -> PathBuf {
    config_dir(env).join("mcp_config.json")
}

fn command_for(dir: &Path, spec: &Spec) -> String {
    hook_kit::command(&dir.join(spec.script.file_name()), AGENT, spec.event)
}

fn handler(dir: &Path, spec: &Spec) -> Value {
    json!({ "type": "command", "command": command_for(dir, spec), "timeout": spec.timeout })
}

/// 构造写入 `hooks.json["gtree"]` 的配置(只含 `skip` 之外的条目);一条都不剩时 None。
/// `enabled` 沿用用户在原条目上设的值(agy 自己的「临时关掉这一组」开关)。
fn build_gtree_hook_entry(dir: &Path, skip: &[String], enabled: Option<bool>) -> Option<Value> {
    let mut obj = Map::new();
    obj.insert("enabled".into(), json!(enabled.unwrap_or(true)));
    let mut any = false;
    for spec in HOOKS.iter().filter(|h| !skip.iter().any(|s| s == h.id)) {
        any = true;
        let item = match spec.matcher {
            Some(m) => json!({ "matcher": m, "hooks": [handler(dir, spec)] }),
            None => handler(dir, spec),
        };
        let slot = obj.entry(spec.event.to_string()).or_insert_with(|| json!([]));
        slot.as_array_mut().expect("array").push(item);
    }
    any.then_some(Value::Object(obj))
}

/// gtree 条目里有没有这一条(按事件 + matcher + 脚本路径认),以及它是不是这一版的写法。
fn find(entry: Option<&Value>, dir: &Path, spec: &Spec) -> (bool, bool) {
    let Some(items) = entry.and_then(|e| e.get(spec.event)).and_then(Value::as_array) else { return (false, false) };
    let nd = spec.script.needles(dir);
    let want = command_for(dir, spec);
    for it in items {
        if let Some(m) = spec.matcher {
            if it.get("matcher").and_then(Value::as_str) != Some(m) {
                continue;
            }
        }
        let text = serde_json::to_string(it).unwrap_or_default();
        if nd.iter().any(|n| text.contains(n.as_str())) {
            let cmd = match spec.matcher {
                Some(_) => it.pointer("/hooks/0/command"),
                None => it.get("command"),
            };
            return (true, cmd.and_then(Value::as_str) == Some(want.as_str()));
        }
    }
    (false, false)
}

/// 查找 `agy` 可执行文件。
pub fn find_agy() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GTREE_AGY_BIN").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    std::env::split_paths(&path)
        .chain([
            home.as_ref().map(|h| h.join(".local/bin")).unwrap_or_default(),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
            home.map(|h| h.join("bin")).unwrap_or_default(),
        ])
        .filter(|d| !d.as_os_str().is_empty())
        .map(|d| d.join("agy"))
        .find(|p| p.is_file())
}

pub fn detected(env: &Env) -> bool {
    find_agy().is_some() || env.home.join(".gemini").join("antigravity-cli").is_dir()
}

/// 读取 JSON 对象文件:不存在返回空对象;内容空白返回空对象;不是合法 JSON 对象报错。
fn read_json_object(path: &Path) -> Result<Map<String, Value>, String> {
    if !path.exists() {
        return Ok(Map::new());
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{} 不是合法 JSON: {e}", path.display()))?;
    match v {
        Value::Object(m) => Ok(m),
        _ => Err(format!("{} 顶层必须是 JSON 对象", path.display())),
    }
}

fn backup_and_write_json(path: &Path, backup_name: &str, obj: &Map<String, Value>) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
        if path.exists() {
            let bak = parent.join(backup_name);
            let _ = std::fs::copy(path, &bak);
        }
    }
    let body = serde_json::to_string_pretty(&Value::Object(obj.clone())).map_err(|e| format!("序列化失败: {e}"))?;
    let tmp = path.with_extension("json.gtree.tmp");
    std::fs::write(&tmp, format!("{body}\n")).map_err(|e| format!("写入失败: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("替换文件失败: {e}"))
}

fn mcp_registered(mcp: &Map<String, Value>) -> bool {
    mcp.get("mcpServers").and_then(Value::as_object).is_some_and(|m| m.contains_key(MCP_KEY))
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub detected: bool,
    pub installed: bool,
    /// 该装的(用户没删的)都在、都是这一版的写法
    pub complete: bool,
    pub bad_file: Option<String>,
    /// 装着,但脚本 / 命令是旧版本的:启动时自动升级(不加回用户删掉的)
    pub needs_upgrade: bool,
    /// 装过、被用户手动删掉的条目(`Spec::id` / `"mcp"`)
    pub removed: Vec<String>,
}

pub fn status(env: &Env) -> Status {
    let det = detected(env);
    let bad = |e: String| Status { detected: det, installed: load_record(env).installed, bad_file: Some(e), ..Default::default() };
    let hooks = match read_json_object(&hooks_path(env)) {
        Ok(m) => m,
        Err(e) => return bad(e),
    };
    let mcp = match read_json_object(&mcp_path(env)) {
        Ok(m) => m,
        Err(e) => return bad(e),
    };
    let rec = load_record(env);
    let dir = scripts_dir(env);
    let entry = hooks.get(HOOKS_KEY);
    let found: Vec<(&Spec, bool, bool)> = HOOKS.iter().map(|s| {
        let (present, current) = find(entry, &dir, s);
        (s, present, current)
    }).collect();
    let mcp_ok = mcp_registered(&mcp);
    // gtree 那一组里还有任何事件(含这一版不再装的旧条目,如 PreToolUse)就算装着
    let entry_nonempty = entry.and_then(Value::as_object).is_some_and(|o| o.keys().any(|k| k != "enabled"));
    let installed = mcp_ok || entry_nonempty;
    if !installed {
        return Status { detected: det, ..Default::default() };
    }
    let known = known(&rec);
    let mut removed: Vec<String> =
        found.iter().filter(|(s, p, _)| !p && known.iter().any(|k| k == s.id)).map(|(s, _, _)| s.id.to_string()).collect();
    if !mcp_ok && known.iter().any(|k| k == MCP_ID) {
        removed.push(MCP_ID.into());
    }
    let launcher = env.launcher_cmd();
    let needed: Vec<Script> =
        Script::ALL.into_iter().filter(|sc| found.iter().any(|(s, p, _)| *p && s.script == *sc)).collect();
    let scripts_ok = needed
        .iter()
        .all(|s| std::fs::read_to_string(dir.join(s.file_name())).is_ok_and(|t| t == s.content(&launcher)));
    // gtree 那一组得和「这一版、去掉用户删的」逐字一致:命令旧了、这一版新加的没装、这一版不再装的旧条目
    // (PreToolUse)还在,都算要升级 —— 升级 / 修复时整组按这一版重写
    let enabled = entry.and_then(|e| e.get("enabled")).and_then(Value::as_bool);
    let entry_ok = entry.cloned() == build_gtree_hook_entry(&dir, &removed, enabled);
    // MCP:注册着、被用户删了、或者当初就没装(`--no-mcp`)都算齐
    let mcp_fine = mcp_ok || !known.iter().any(|k| k == MCP_ID) || removed.iter().any(|r| r == MCP_ID);
    Status {
        detected: det,
        installed,
        complete: scripts_ok && entry_ok && mcp_fine,
        bad_file: None,
        needs_upgrade: !scripts_ok || !entry_ok,
        removed,
    }
}

/// 安装 / 修复 / 升级:写脚本 → 更新 `hooks.json["gtree"]` → 更新 `mcp_config.json["mcpServers"]["gtree"]`。
/// 已经装着时(修复、升级)**不加回用户删掉的条目**;没装时(全新连上)全部装上。
pub fn install(env: &Env, with_mcp: bool) -> Result<Option<String>, String> {
    let st = status(env);
    if let Some(e) = st.bad_file {
        return Err(e);
    }
    let skip: Vec<String> = if st.installed { st.removed.clone() } else { Vec::new() };
    let _ = write_launcher(env, &env.exe);
    let exe = env.launcher_cmd();
    if !hook_kit::path_is_safe(&exe) {
        return Err(format!("{exe}: 路径里有引号等特殊字符"));
    }

    // 先校验两份配置文件,任一损坏则什么都不动
    let hooks_p = hooks_path(env);
    let mcp_p = mcp_path(env);
    let mut hooks = read_json_object(&hooks_p)?;
    let mut mcp = if with_mcp { Some(read_json_object(&mcp_p)?) } else { None };
    let mut rec = load_record(env);

    // 写转发脚本;旧版本多出来的删掉
    let dir = scripts_dir(env);
    for s in Script::ALL {
        let p = dir.join(s.file_name());
        hook_kit::write_script(&p, &s.content(&exe)).map_err(|e| format!("写脚本失败 {}: {e}", p.display()))?;
    }
    for n in LEGACY_SCRIPTS {
        let _ = std::fs::remove_file(dir.join(n));
    }

    // 写 hooks.json["gtree"]
    let enabled = hooks.get(HOOKS_KEY).and_then(|e| e.get("enabled")).and_then(Value::as_bool);
    let existed = hooks_p.exists();
    match build_gtree_hook_entry(&dir, &skip, enabled) {
        Some(e) => {
            hooks.insert(HOOKS_KEY.to_string(), e);
        }
        None => {
            hooks.remove(HOOKS_KEY);
        }
    }
    backup_and_write_json(&hooks_p, HOOKS_BACKUP, &hooks)?;
    rec.created_hooks_file |= !existed;

    // 写 mcp_config.json["mcpServers"]["gtree"](用户删过的不加回来)
    // 装着时清单里有 MCP(在或被删了)就继续记着
    let mut mcp_known = st.installed && known(&rec).iter().any(|k| k == MCP_ID);
    if let Some(mut mcp_obj) = mcp.take().filter(|_| !skip.iter().any(|s| s == MCP_ID)) {
        let existed = mcp_p.exists();
        let servers = mcp_obj.entry("mcpServers".to_string()).or_insert_with(|| Value::Object(Map::new()));
        let Some(m) = servers.as_object_mut() else {
            return Err(format!("{} 的 mcpServers 不是 JSON 对象", mcp_p.display()));
        };
        m.insert(MCP_KEY.to_string(), json!({ "command": exe, "args": ["mcp"], "env": { "GTREE_AGENT": AGENT } }));
        backup_and_write_json(&mcp_p, MCP_BACKUP, &mcp_obj)?;
        rec.created_mcp_file |= !existed;
        mcp_known = true;
    }

    rec.installed = true;
    rec.known_hooks = HOOKS.iter().map(|h| h.id.to_string()).collect();
    if mcp_known {
        rec.known_hooks.push(MCP_ID.into());
    }
    save_record(env, &rec);
    Ok(None)
}

/// 卸载 Antigravity 集成:只删 `hooks.json["gtree"]`、`mcp_config.json["mcpServers"]["gtree"]`、
/// `~/.gemini/config/gtree/` 里 gtree 的脚本、gtree 留下的备份与记录。其他用户的 hook 与 MCP 服务原样保留;
/// 删完只剩空壳的(空的 `mcpServers`、gtree 自己建的空文件)一并去掉。
pub fn uninstall(env: &Env, with_mcp: bool) -> Result<(), String> {
    let mut rec = load_record(env);
    let hooks_p = hooks_path(env);
    // 先都读一遍:任一是坏 JSON 就什么都不动
    let hooks = if hooks_p.exists() { Some(read_json_object(&hooks_p)?) } else { None };
    let mcp_p = mcp_path(env);
    let mcp = if with_mcp && mcp_p.exists() { Some(read_json_object(&mcp_p)?) } else { None };

    if let Some(mut hooks) = hooks {
        if hooks.remove(HOOKS_KEY).is_some() {
            if hooks.is_empty() && rec.created_hooks_file {
                std::fs::remove_file(&hooks_p).map_err(|e| format!("{}: {e}", hooks_p.display()))?;
            } else {
                backup_and_write_json(&hooks_p, HOOKS_BACKUP, &hooks)?;
            }
        }
    }
    if let Some(mut mcp) = mcp {
        let removed = mcp.get_mut("mcpServers").and_then(Value::as_object_mut).is_some_and(|m| m.remove(MCP_KEY).is_some());
        if removed {
            if mcp.get("mcpServers").and_then(Value::as_object).is_some_and(|m| m.is_empty()) {
                mcp.remove("mcpServers");
            }
            if mcp.is_empty() && rec.created_mcp_file {
                std::fs::remove_file(&mcp_p).map_err(|e| format!("{}: {e}", mcp_p.display()))?;
            } else {
                backup_and_write_json(&mcp_p, MCP_BACKUP, &mcp)?;
            }
        }
    }
    let dir = scripts_dir(env);
    for n in Script::ALL.iter().map(|s| s.file_name()).chain(LEGACY_SCRIPTS.iter().copied()) {
        let _ = std::fs::remove_file(dir.join(n));
        let _ = std::fs::remove_file(dir.join(n).with_extension("sh.gtree.tmp"));
    }
    if std::fs::read_dir(&dir).is_ok_and(|mut it| it.next().is_none()) {
        let _ = std::fs::remove_dir(&dir);
    }
    // 备份只为装 / 卸的那一刻兜底,卸干净之后就没用了
    let cfg = config_dir(env);
    for n in [HOOKS_BACKUP, "hooks.json.gtree.tmp", "mcp_config.json.gtree.tmp"] {
        let _ = std::fs::remove_file(cfg.join(n));
    }
    if with_mcp {
        let _ = std::fs::remove_file(cfg.join(MCP_BACKUP));
        rec = Record::default();
    } else {
        // MCP 留着:清单里只剩它
        rec = Record { known_hooks: vec![MCP_ID.into()], created_mcp_file: rec.created_mcp_file, ..Default::default() };
    }
    save_record(env, &rec);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook_kit::harness;

    fn tmp_env(tag: &str) -> (harness::Tmp, Env) {
        let t = harness::tmp(&format!("agy-{tag}"));
        let env = Env { home: t.0.clone(), exe: "/usr/local/bin/gtree".into() };
        (t, env)
    }

    fn read(p: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    const USER_HOOKS: &str = r#"{"my-lint":{"PostToolUse":[{"matcher":"run_command","hooks":[{"command":"./lint.sh"}]}]},"gtree-like":{"Stop":[{"command":"/x/gtree/edit-guard.sh"}]}}"#;
    const USER_MCP: &str = r#"{"mcpServers":{"other-srv":{"command":"node","args":["srv.js"]}},"theme":"dark"}"#;

    #[test]
    fn 装再卸_用户原有的配置语义完全一致() {
        let (_t, env) = tmp_env("roundtrip");
        std::fs::create_dir_all(config_dir(&env)).unwrap();
        std::fs::write(hooks_path(&env), USER_HOOKS).unwrap();
        std::fs::write(mcp_path(&env), USER_MCP).unwrap();

        install(&env, true).unwrap();
        let st = status(&env);
        assert!(st.installed && st.complete && st.bad_file.is_none() && st.removed.is_empty(), "{st:?}");
        let hooks = read(&hooks_path(&env));
        assert!(hooks.get("my-lint").is_some() && hooks.get("gtree").is_some());
        assert_eq!(read(&mcp_path(&env))["mcpServers"]["gtree"]["args"], json!(["mcp"]));

        uninstall(&env, true).unwrap();
        assert!(!status(&env).installed);
        assert_eq!(read(&hooks_path(&env)), serde_json::from_str::<Value>(USER_HOOKS).unwrap());
        assert_eq!(read(&mcp_path(&env)), serde_json::from_str::<Value>(USER_MCP).unwrap());
        assert!(!scripts_dir(&env).exists());
        for b in [HOOKS_BACKUP, MCP_BACKUP] {
            assert!(!config_dir(&env).join(b).exists(), "{b} 应删掉");
        }
        assert_eq!(load_record(&env), Record::default());
    }

    #[test]
    fn 原来没有配置文件_卸完不留空壳() {
        let (_t, env) = tmp_env("fresh");
        install(&env, true).unwrap();
        assert!(hooks_path(&env).exists() && mcp_path(&env).exists());
        uninstall(&env, true).unwrap();
        assert!(!hooks_path(&env).exists() && !mcp_path(&env).exists());
        assert!(!scripts_dir(&env).exists());
        // 原来有 mcp_config.json(别的键),删完 gtree 后空的 mcpServers 去掉
        std::fs::create_dir_all(config_dir(&env)).unwrap();
        std::fs::write(mcp_path(&env), r#"{"theme":"x"}"#).unwrap();
        install(&env, true).unwrap();
        uninstall(&env, true).unwrap();
        assert_eq!(read(&mcp_path(&env)), json!({ "theme": "x" }));
    }

    #[test]
    fn 用户删掉的条目_修复和升级都不加回来_全新连上才装() {
        let (_t, env) = tmp_env("removed");
        install(&env, true).unwrap();
        // 用户手动删掉 Stop 那两条
        let mut hooks = read(&hooks_path(&env));
        hooks["gtree"].as_object_mut().unwrap().remove("Stop");
        std::fs::write(hooks_path(&env), hooks.to_string()).unwrap();
        let st = status(&env);
        assert!(st.complete && !st.needs_upgrade, "用户删的不算没装全:{st:?}");
        assert_eq!(st.removed, vec!["Stop".to_string(), "Stop.guard".to_string()]);

        // 修复 / 升级(装着时的 install):不加回来
        install(&env, false).unwrap();
        assert!(read(&hooks_path(&env))["gtree"].get("Stop").is_none());
        // 模板变了(旧版脚本):需要升级,升级后仍不加回来
        std::fs::write(scripts_dir(&env).join("edit-guard.sh"), "#!/bin/sh\nprintf '{}'\n").unwrap();
        assert!(status(&env).needs_upgrade);
        install(&env, false).unwrap();
        let st = status(&env);
        assert!(st.complete && !st.needs_upgrade);
        assert!(read(&hooks_path(&env))["gtree"].get("Stop").is_none());

        // 用户把 gtree 整组删了、MCP 也删了 = 没连上;再点「连上」是全新安装,全部装上
        let mut hooks = read(&hooks_path(&env));
        hooks.as_object_mut().unwrap().remove("gtree");
        std::fs::write(hooks_path(&env), hooks.to_string()).unwrap();
        std::fs::write(mcp_path(&env), "{}").unwrap();
        assert!(!status(&env).installed);
        install(&env, true).unwrap();
        assert!(read(&hooks_path(&env))["gtree"].get("Stop").is_some());
        assert!(status(&env).complete);
    }

    /// PreToolUse 没有中性的放行响应(allow = 自动批准、ask = 多一道确认),gtree 不注册它;
    /// 每条注册的事件的放行响应都必须是中性的。
    #[test]
    fn 不注册没有中性放行响应的事件() {
        assert!(!HOOKS.iter().any(|h| h.event == "PreToolUse"));
        for h in HOOKS {
            assert!(gtree_core::hook_adapter::contract_for(AGENT, h.event).neutral, "{} 没有中性的放行响应", h.id);
        }
        let (_t, env) = tmp_env("nopre");
        install(&env, false).unwrap();
        assert!(read(&hooks_path(&env))["gtree"].get("PreToolUse").is_none());
    }

    /// 旧版装了 gtree 的 PreToolUse(会自动批准工具调用):升级 / 修复时删掉 gtree 的这两组,
    /// 用户自己的 PreToolUse(别的命名 hook)原样保留;这一版新加的 PostToolUse 补上。
    #[test]
    fn 升级时删掉_gtree_自己的_pretooluse_用户的原样在() {
        let (_t, env) = tmp_env("droppre");
        let dir = scripts_dir(&env);
        // 上一版生成的写法(`hook_kit::command` 现在不让生成 PreToolUse 的,手写)
        let cmd = |n: &str, ev: &str| {
            let p = dir.join(n).display().to_string();
            let pass = gtree_core::hook_adapter::contract_for(AGENT, ev).pass;
            format!("if [ -r '{p}' ]; then /bin/sh '{p}' {ev}; else cat >/dev/null 2>&1; printf '%s\\n' '{pass}'; fi")
        };
        let user = json!({ "safety-gate": { "PreToolUse": [{ "matcher": "run_command", "hooks": [{ "command": "./scripts/safety-check.sh" }] }] } });
        let mut all = user.clone();
        all["gtree"] = json!({
            "enabled": true,
            "SessionStart": [{"type":"command","command":cmd("agent-hook.sh","SessionStart"),"timeout":10},{"type":"command","command":cmd("session-context.sh","SessionStart"),"timeout":5}],
            "PreInvocation": [{"type":"command","command":cmd("agent-hook.sh","PreInvocation"),"timeout":10},{"type":"command","command":cmd("edit-guard.sh","PreInvocation"),"timeout":5}],
            "PreToolUse": [
                {"matcher":"edit_file|write_file|run_command|ask_question","hooks":[{"type":"command","command":cmd("agent-hook.sh","PreToolUse"),"timeout":10}]},
                {"matcher":"edit_file|write_file|run_command","hooks":[{"type":"command","command":cmd("edit-guard.sh","PreToolUse"),"timeout":5}]}
            ],
            "PostToolUse": [{"matcher":"run_command","hooks":[{"type":"command","command":cmd("edit-guard.sh","PostToolUse"),"timeout":10}]}],
            "Stop": [{"type":"command","command":cmd("agent-hook.sh","Stop"),"timeout":10},{"type":"command","command":cmd("edit-guard.sh","Stop"),"timeout":5}]
        });
        std::fs::create_dir_all(config_dir(&env)).unwrap();
        std::fs::write(hooks_path(&env), all.to_string()).unwrap();
        for s in Script::ALL {
            hook_kit::write_script(&dir.join(s.file_name()), &s.content(&env.launcher_cmd())).unwrap();
        }
        // 没有清单的旧记录
        let st = status(&env);
        assert!(st.installed && st.needs_upgrade && !st.complete, "{st:?}");
        // 启动时的自动升级走的就是装着时的 install
        install(&env, false).unwrap();
        let after = read(&hooks_path(&env));
        assert!(after["gtree"].get("PreToolUse").is_none(), "gtree 的 PreToolUse 要删掉:{after}");
        assert_eq!(after["safety-gate"], user["safety-gate"], "用户的 PreToolUse 原样在");
        assert_eq!(after["gtree"]["PostToolUse"][0]["matcher"], "edit_file|write_file|run_command");
        let st = status(&env);
        assert!(st.complete && !st.needs_upgrade, "{st:?}");
        // 卸载后只剩用户的
        uninstall(&env, false).unwrap();
        assert_eq!(read(&hooks_path(&env)), user);
    }

    #[test]
    fn 用户设的_enabled_false_保留() {
        let (_t, env) = tmp_env("enabled");
        install(&env, false).unwrap();
        let mut hooks = read(&hooks_path(&env));
        hooks["gtree"]["enabled"] = json!(false);
        std::fs::write(hooks_path(&env), hooks.to_string()).unwrap();
        install(&env, false).unwrap();
        assert_eq!(read(&hooks_path(&env))["gtree"]["enabled"], json!(false));
    }

    #[test]
    fn 旧版安装_报需要升级_升级后用新脚本() {
        let (_t, env) = tmp_env("legacy");
        // 旧版:PreToolUse 的状态上报指向 agent-pretool-hook.sh,命令不带事件名
        let dir = scripts_dir(&env);
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["agent-hook.sh", "agent-pretool-hook.sh", "session-context.sh", "edit-guard.sh"] {
            std::fs::write(dir.join(n), "#!/bin/sh\nprintf '{}\\n'\n").unwrap();
        }
        let old = |n: &str| format!("if [ -r '{}' ]; then /bin/sh '{}'; else cat >/dev/null 2>&1; printf '{{}}\\n'; fi", dir.join(n).display(), dir.join(n).display());
        let entry = json!({
            "enabled": true,
            "SessionStart": [{"type":"command","command":old("agent-hook.sh"),"timeout":10},{"type":"command","command":old("session-context.sh"),"timeout":5}],
            "PreInvocation": [{"type":"command","command":old("agent-hook.sh"),"timeout":10},{"type":"command","command":old("edit-guard.sh"),"timeout":5}],
            "PreToolUse": [
                {"matcher":"edit_file|write_file|run_command|ask_question","hooks":[{"type":"command","command":old("agent-pretool-hook.sh"),"timeout":10}]},
                {"matcher":"edit_file|write_file|run_command","hooks":[{"type":"command","command":old("edit-guard.sh"),"timeout":5}]}
            ],
            "PostToolUse": [{"matcher":"run_command","hooks":[{"type":"command","command":old("edit-guard.sh"),"timeout":10}]}],
            "Stop": [{"type":"command","command":old("agent-hook.sh"),"timeout":10},{"type":"command","command":old("edit-guard.sh"),"timeout":5}]
        });
        std::fs::create_dir_all(config_dir(&env)).unwrap();
        std::fs::write(hooks_path(&env), json!({ "gtree": entry }).to_string()).unwrap();
        std::fs::write(mcp_path(&env), json!({"mcpServers":{"gtree":{"command":"x","args":["mcp"]}}}).to_string()).unwrap();
        let st = status(&env);
        assert!(st.installed && st.needs_upgrade && st.removed.is_empty(), "{st:?}");
        install(&env, false).unwrap();
        let st = status(&env);
        assert!(st.complete && !st.needs_upgrade, "{st:?}");
        assert!(!dir.join("agent-pretool-hook.sh").exists());
        assert!(read(&hooks_path(&env))["gtree"].get("PreToolUse").is_none());
    }

    #[test]
    fn bad_json_is_never_overwritten() {
        let (_t, env) = tmp_env("badjson");
        std::fs::create_dir_all(config_dir(&env)).unwrap();
        std::fs::write(hooks_path(&env), "{ broken json").unwrap();
        assert!(install(&env, true).is_err());
        assert!(uninstall(&env, true).is_err());
        assert_eq!(std::fs::read_to_string(hooks_path(&env)).unwrap(), "{ broken json");
        assert!(status(&env).bad_file.is_some());
    }

    /// 每个事件 × gtree 的每种坏法:跑真实生成的命令 + 脚本,agy 拿到的必须是合格的放行响应。
    #[test]
    fn 每个事件_gtree_怎么坏_agy_都拿到合格的放行响应() {
        let (t, env) = tmp_env("failopen");
        let dir = scripts_dir(&env);
        let payload = |ev: &str| json!({ "conversationId": "c1", "hookEventName": ev, "cwd": "/nonexistent" }).to_string();
        for fake in harness::ALL_BAD {
            let exe = harness::fake_gtree(&t.0, fake);
            for s in Script::ALL {
                hook_kit::write_script(&dir.join(s.file_name()), &s.content(&exe.to_string_lossy())).unwrap();
            }
            // 并行跑(卡住的那种每条要等到时限)
            std::thread::scope(|sc| {
                for spec in HOOKS {
                    let (dir, payload) = (&dir, &payload);
                    sc.spawn(move || {
                        let (out, err, ok, took) = harness::run_hook(&command_for(dir, spec), &payload(spec.event));
                        let c = gtree_core::hook_adapter::contract_for(AGENT, spec.event);
                        assert!(ok && err.is_empty(), "{fake:?} {}: 退出码 / stderr {err}", spec.id);
                        assert_eq!(out, format!("{}\n", c.pass), "{fake:?} {}", spec.id);
                        assert!(took.as_secs() < spec.timeout as u64, "{fake:?} {} 用了 {took:?},超过 agy 给的 {} 秒", spec.id, spec.timeout);
                    });
                }
            });
        }
        // 脚本目录整个没了(gtree 卸载没走完 / 被删):命令本身兜底
        std::fs::remove_dir_all(&dir).unwrap();
        for spec in HOOKS {
            let (out, ..) = harness::run_hook(&command_for(&dir, spec), &payload(spec.event));
            assert_eq!(out, format!("{}\n", gtree_core::hook_adapter::contract_for(AGENT, spec.event).pass), "{}", spec.id);
        }
    }
}
