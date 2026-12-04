//! 通用 Agent Provider 框架
//!
//! 让所有 AI Agent(Claude Code / Codex / Antigravity / 未来更多)都能以统一方式接入 gtree。
//! 新增一个 agent 只需实现 [`AgentProvider`] trait 并在 [`init_registry`] 里注册一行。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gpui::{App, Global};

pub mod antigravity;
pub mod claude;
pub mod codex;

pub use antigravity::AntigravityProvider;
pub use claude::ClaudeProvider;
pub use codex::CodexProvider;

/// Agent 启动上下文
#[derive(Clone, Debug)]
pub struct SpawnContext<'a> {
    /// 工作目录
    pub cwd: &'a Path,
    /// 续接的会话 ID(None = 新会话)
    pub resume: Option<&'a str>,
    /// 首条消息(协作视图 / 委派时用)
    pub prompt: Option<&'a str>,
    /// 用户配置的额外参数(来自设置面板,已清洗换行;委派时为空)
    pub extra_args: String,
    /// 委派深度(0 = 用户直接启动)
    pub delegate_depth: u32,
}

impl<'a> SpawnContext<'a> {
    pub fn new(cwd: &'a Path) -> Self {
        Self { cwd, resume: None, prompt: None, extra_args: String::new(), delegate_depth: 0 }
    }

    pub fn with_resume(mut self, id: &'a str) -> Self {
        self.resume = Some(id);
        self
    }

    pub fn with_prompt(mut self, prompt: &'a str) -> Self {
        self.prompt = Some(prompt);
        self
    }

    pub fn with_extra(mut self, extra: String) -> Self {
        self.extra_args = extra;
        self
    }

    pub fn with_delegate_depth(mut self, depth: u32) -> Self {
        self.delegate_depth = depth;
        self
    }
}

/// 未安装该 Agent 时的一键安装指引(在 gtree 内嵌终端里可见执行,不静默跑黑盒脚本)。
#[derive(Clone, Copy, Debug)]
pub struct InstallGuide {
    /// 官方安装命令(在登录 shell 里运行)
    pub shell_cmd: &'static str,
    /// 官方文档 / 下载页
    pub docs_url: &'static str,
}

/// 某 Agent 的 Hook / MCP 集成状态(设置页统一渲染、卸载前核对用)。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IntegrationStatus {
    pub detected: bool,
    /// 配置里有 gtree 的条目(用户把 gtree 的条目全删光了 = 没连上)
    pub installed: bool,
    /// 该装的都在、都是这一版的写法。**用户手动删掉的条目不算缺**(见 [`AgentIntegration`] 的约定)
    pub complete: bool,
    pub bad_file: Option<String>,
    /// 装着,但脚本 / 命令是旧版本的:正式版启动时 [`AgentIntegration::auto_upgrade`] 自动升级
    pub needs_upgrade: bool,
}

/// 某 Agent 的 Hook / MCP 安装与卸载能力。
///
/// 实现后自动接入:
/// - 设置 → Agent 页里**它自己那一行**的连接 / 断开 / 修复(只在用户点那一行时装,别的入口不顺带装);
/// - `gtree install-agent <id>` / `gtree uninstall-agent <id>`;
/// - 正式版启动时的自动升级([`AgentIntegration::auto_upgrade`]);
/// - 彻底卸载 gtree(`uninstall.rs`)时遍历所有 provider,确保每个 agent 写过的 hook / 脚本 / MCP 全部清干净。
///
/// 实现必须遵守(architecture.md「Agent 集成的安装」):
/// - hook 脚本用 `crate::hook_kit` 生成:gtree 不在 / 太旧 / 崩溃 / 卡住 / 输出不合格时,按该 agent 该事件输出放行响应;
/// - 只增删 gtree 自己的条目(按完整脚本路径认),坏 JSON 拒绝改动;
/// - 记下装过哪些条目;装过却不在了的是用户删的 —— `status` 不报缺,`install` 在**已经装着**时(修复 / 升级)
///   不加回来,只有没连上时的全新安装才全部装上;
/// - `uninstall` 删掉 gtree 的条目、脚本、MCP 注册、`*.gtree.bak` 备份、清单,删完只剩空壳的键 / 自己建的空文件一并去掉,
///   别家的一个字节都不动。
pub trait AgentIntegration: Send + Sync {
    fn status(&self, env: &crate::claude_integration::Env) -> IntegrationStatus;
    /// 返回 `Ok(Some(manual_hint))` 表示 hook 已装但 MCP 需要手动补一条命令。
    fn install(&self, env: &crate::claude_integration::Env, with_mcp: bool) -> Result<Option<String>, String>;
    fn uninstall(&self, env: &crate::claude_integration::Env, with_mcp: bool) -> Result<(), String>;

    /// 正式版启动时(后台线程):**已经装着**且脚本 / 命令是旧版本的,升级成这一版(只改 gtree 自己的脚本和条目写法,
    /// 不加回用户删掉的、不碰 MCP)。没装、配置坏了、已是最新都什么也不做。返回是否升级了。
    fn auto_upgrade(&self, env: &crate::claude_integration::Env) -> Result<bool, String> {
        let st = self.status(env);
        if !st.installed || !st.needs_upgrade || st.bad_file.is_some() {
            return Ok(false);
        }
        self.install(env, false).map(|_| true)
    }
}

/// Agent 提供者的核心 trait。
///
/// 实现这个 trait 并注册到 [`init_registry`],开始页、「+」菜单、⌘T 选择器、
/// 设置页启动参数与连接 / 安装行、会话恢复、委派与彻底卸载都会自动适配。
pub trait AgentProvider: Send + Sync + 'static {
    /// 唯一标识(存盘、配置、命令行参数都用这个,如 `"claude"` / `"codex"` / `"antigravity"`)
    fn id(&self) -> &'static str;

    /// 显示名称(UI 上展示,如 `"Claude Code"` / `"Codex"` / `"Antigravity"`)
    fn name(&self) -> &'static str;

    /// 简短名称(标签等空间有限的场景)
    #[allow(dead_code)]
    fn short_name(&self) -> &'static str {
        self.name()
    }

    /// 图标名(必须存在于 `assets/icons/lucide/`)
    fn icon(&self) -> &'static str {
        "bot"
    }

    /// 品牌主色(0xRRGGBB):用于侧栏、标签页、历史对话、菜单和设置页渲染品牌 logo,None 时退回文字灰
    fn brand_color(&self) -> Option<u32> {
        None
    }

    /// 命令行工具名(用于 PATH 查找)
    fn binary_name(&self) -> &'static str;

    /// 是否始终展示在入口里(即使当前进程 PATH 未扫到;如默认主力 Claude Code)
    fn always_visible(&self) -> bool {
        false
    }

    /// 设置里「启动参数」存盘键名(如 `"claude_args"`)
    fn args_prefs_key(&self) -> &'static str;

    /// 启动前准备钩子(例如 Codex 预先写入受信任项目目录)
    fn before_spawn(&self, _cwd: &Path) {}

    /// 启动命令(程序 + 参数)
    fn spawn_command(&self, ctx: SpawnContext) -> Option<(String, Vec<String>)>;

    /// 从历史续接会话的命令
    fn resume_command(&self, session_id: &str, extra_args: &str) -> Option<(String, Vec<String>)>;

    /// 委派启动命令(带 `GTREE_DELEGATE_DEPTH`,不带用户自定义启动参数)
    fn delegated_command(&self, prompt: &str, depth: u32) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        let bin = self
            .find_binary()
            .map(|p| shell_quote(&p.to_string_lossy()))
            .unwrap_or_else(|| self.binary_name().to_string());
        let q = shell_quote(prompt);
        let env = gtree_net::gui_rpc::DEPTH_ENV;
        Some((shell.clone(), vec!["-lic".into(), format!("export {env}={depth}; {bin} {q}; exec {shell} -l")]))
    }

    /// 检测该 agent 是否已安装(可在后台线程执行)
    fn is_detected(&self) -> bool;

    /// 查找可执行文件路径
    fn find_binary(&self) -> Option<PathBuf>;

    /// MCP 服务名(注册 gtree mcp 时用)
    #[allow(dead_code)]
    fn mcp_name(&self) -> &'static str {
        self.id()
    }

    /// 从终端标题解析状态;返回 None 表示无法从标题识别
    fn parse_title_phase(&self, title: &str) -> Option<gtree_core::AgentPhase>;

    /// 终端标题里的话题(去掉状态图标后的部分)
    fn parse_title_topic(&self, title: &str) -> Option<String> {
        let _ = title;
        None
    }

    /// 终端标题里写着「agent 在不在、在聊什么」(Claude Code 的「✳ 话题」/ 转圈)。
    /// false(Codex、Antigravity:标题里没有状态 / 话题)时:标签名从 hook 报的提问 / 续接的会话标题来,
    /// 拿不到状态的 agent 标签照样算「开着、空闲」(侧栏出子行、重启时按 agent 记),不按 shell 处理
    fn title_reports_session(&self) -> bool {
        false
    }

    /// 「继续这个目录里最近一段对话」的命令(不知道会话 id 时用,如 `agy --continue`)。None = 没有这种参数
    fn continue_command(&self, extra_args: &str) -> Option<(String, Vec<String>)> {
        let _ = extra_args;
        None
    }

    /// 这个 agent 自己记的、在 `workspace` 目录里的提问记录:(提问时间 unix 毫秒, 会话 id),按时间先后。
    /// 会话恢复拿它和终端里按回车的时间对,补出 hook 没报的会话 id。做 IO,只在启动读记录 / 后台调。默认没有
    fn prompt_log(&self, workspace: &Path) -> Vec<(i64, String)> {
        let _ = workspace;
        Vec::new()
    }

    /// agent 是否支持续接历史会话
    fn supports_resume(&self) -> bool {
        true
    }

    /// 是否支持委派(作为被委派方)
    fn supports_delegation(&self) -> bool {
        true
    }

    /// 设置里额外参数的占位符提示(支持多语言)
    fn args_placeholder(&self) -> &'static str {
        ""
    }

    /// 是否使用 Claude Code 的终端输入框样式(供 `say_to_tab` 判草稿用)
    fn uses_claude_prompt_box(&self) -> bool {
        false
    }

    /// 未安装该 Agent 时的一键安装命令与官方文档
    fn install_guide(&self) -> Option<InstallGuide> {
        None
    }

    /// Hook / MCP 集成能力(实现后自动接入设置页连接、CLI 子命令与彻底卸载)
    fn integration(&self) -> Option<&'static dyn AgentIntegration> {
        None
    }

    /// 在当前终端里**就地**起这个 agent 的参数表(`gtree handoff` 界面没开时 exec 它):程序 + 参数,首句是 `prompt`。
    /// 不经过 shell、不接 `exec $SHELL -l`(exec 掉的是 gtree 自己,agent 退出后回到用户原来的 shell)。
    fn exec_argv(&self, prompt: Option<&str>) -> Vec<String> {
        let bin = self.find_binary().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| self.binary_name().to_string());
        let mut v = vec![bin];
        if let Some(p) = prompt.filter(|p| !p.trim().is_empty()) {
            v.push(p.to_string());
        }
        v
    }

    /// 「换谁接着做」决策卡上的候选状态:装没装、登没登录、额度。会起子进程 / 读盘,**只在后台线程调**
    /// (打开卡片 / 交接时),不轮询;慢的部分有缓存(见 [`availability_cached`])。默认只知道装没装。
    fn availability(&self, _ctx: &AvailCtx) -> Availability {
        Availability { installed: self.is_detected(), ..Default::default() }
    }
}

/// [`AgentProvider::availability`] 的输入:现在各会话的 agent 状态(Claude 的额度只能从 P1 认出的「额度用完 · 几点恢复」来)。
#[derive(Default)]
pub struct AvailCtx<'a> {
    pub sessions: &'a [gtree_core::AgentState],
    pub now: i64,
}

/// 候选 agent 的可用状态。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Availability {
    pub installed: bool,
    /// 登没登录;判断不了为 None(不当成没登录)
    pub signed_in: Option<bool>,
    pub quota: Option<gtree_core::quota::Quota>,
}

/// 慢的判断(起子进程、读大文件)缓存 60 秒:卡片一会儿开一会儿关不用每次都跑。
pub fn availability_cached<T: Clone + Send + 'static>(key: &'static str, f: impl FnOnce() -> T) -> T {
    use std::any::Any;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    type Entry = (Instant, Box<dyn Any + Send>);
    static CACHE: Mutex<Option<HashMap<&'static str, Entry>>> = Mutex::new(None);
    let ttl = Duration::from_secs(60);
    if let Ok(c) = CACHE.lock() {
        if let Some((at, v)) = c.as_ref().and_then(|m| m.get(key)) {
            if at.elapsed() < ttl {
                if let Some(v) = v.downcast_ref::<T>() {
                    return v.clone();
                }
            }
        }
    }
    let v = f();
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new).insert(key, (Instant::now(), Box::new(v.clone())));
    }
    v
}

/// 跑一个命令,最多等 `secs` 秒;返回 (退出成功, stdout + stderr)。超时杀掉返回 None。
pub fn run_with_timeout(bin: &Path, args: &[&str], secs: u64) -> Option<(bool, String)> {
    use std::io::Read;
    let mut child = std::process::Command::new(bin)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    let begin = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let mut out = String::new();
                if let Some(mut o) = child.stdout.take() {
                    let _ = o.read_to_string(&mut out);
                }
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut out);
                }
                return Some((st.success(), out));
            }
            Ok(None) if begin.elapsed().as_secs() < secs => std::thread::sleep(std::time::Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// 所有**装了的** provider 的候选状态(后台线程调)。
pub fn availability_all(ctx: &AvailCtx) -> Vec<(&'static str, Availability)> {
    init_registry().all().into_iter().map(|p| (p.id(), p.availability(ctx))).filter(|(_, a)| a.installed).collect()
}

/// 全局 Agent 注册表(按注册顺序保序)
pub struct AgentRegistry {
    providers: Vec<Box<dyn AgentProvider>>,
}

impl AgentRegistry {
    fn new() -> Self {
        Self { providers: Vec::new() }
    }

    fn register(&mut self, provider: Box<dyn AgentProvider>) {
        self.providers.push(provider);
    }

    /// 获取指定 ID 的 provider
    pub fn get(&self, id: &str) -> Option<&dyn AgentProvider> {
        self.providers.iter().find(|p| p.id() == id).map(|p| p.as_ref())
    }

    /// 按注册顺序获取所有 provider
    pub fn all(&self) -> Vec<&dyn AgentProvider> {
        self.providers.iter().map(|p| p.as_ref()).collect()
    }

    /// 检测所有 provider(后台线程调用)
    pub fn detect_all(&self) -> HashMap<&'static str, bool> {
        self.providers.iter().map(|p| (p.id(), p.is_detected())).collect()
    }
}

static REGISTRY: OnceLock<AgentRegistry> = OnceLock::new();

/// 初始化并获取全局注册表
pub fn init_registry() -> &'static AgentRegistry {
    REGISTRY.get_or_init(|| {
        let mut registry = AgentRegistry::new();
        registry.register(Box::new(ClaudeProvider));
        registry.register(Box::new(CodexProvider));
        registry.register(Box::new(AntigravityProvider));
        registry
    })
}

/// 后台扫描结果缓存(渲染时直接读内存,绝不在主线程扫盘)
#[derive(Default)]
pub(crate) struct ProviderDetectState {
    detected: HashMap<&'static str, bool>,
}
impl Global for ProviderDetectState {}

/// 在后台线程刷新所有 provider 的安装状态,完成后刷新窗口。
pub(crate) fn refresh_detected(cx: &mut App) {
    cx.default_global::<ProviderDetectState>();
    cx.spawn(async move |cx| {
        let map = cx.background_executor().spawn(async { init_registry().detect_all() }).await;
        cx.update(|cx| {
            let st = cx.default_global::<ProviderDetectState>();
            if st.detected != map {
                st.detected = map;
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// 某 provider 在这台机器上是否已检测到(读内存缓存;Codex 兼容已有 CodexState)。
pub(crate) fn is_detected(id: &str, cx: &App) -> bool {
    if id == "codex" && crate::views::claude_section::codex_detected(cx) {
        return true;
    }
    cx.try_global::<ProviderDetectState>()
        .and_then(|s| s.detected.get(id).copied())
        .unwrap_or(false)
}

/// UI 入口(开始页 / `+` 菜单 / ⌘T)里应该展示的 provider 列表:
/// 只有默认主力(`always_visible`,即 Claude Code)和**用户在设置里已连接开启的** agent 才展示,
/// 避免本机装了一堆 CLI 却没在 gtree 里启用时把菜单塞满。
pub(crate) fn visible_providers(cx: &App) -> Vec<&'static dyn AgentProvider> {
    init_registry()
        .all()
        .into_iter()
        .filter(|p| p.always_visible() || crate::views::claude_section::is_provider_enabled(p.id(), cx))
        .collect()
}

const DEFAULT_AGENT_KEY: &str = "default_agent";

/// 开始页主按钮默认启动的 agent(记住上次用户手动开的那一个;若已断开则退回列表第一个)。
pub(crate) fn default_agent(cx: &App) -> &'static dyn AgentProvider {
    let vis = visible_providers(cx);
    if let Some(saved) = crate::prefs::get_str(DEFAULT_AGENT_KEY) {
        if let Some(&p) = vis.iter().find(|p| p.id() == saved) {
            return p;
        }
    }
    vis.first().copied().or_else(|| init_registry().get("claude")).expect("at least one provider")
}

/// 记住用户最近一次主动启动的 agent(供开始页主按钮一键直达)。
pub(crate) fn set_default_agent(id: &str) {
    if init_registry().get(id).is_some() {
        crate::prefs::set_str(DEFAULT_AGENT_KEY, id);
    }
}

/// 用户的登录 shell(默认 `/bin/zsh`)。
pub fn login_shell() -> String {
    std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into())
}

/// 拼进命令行用:非空时前面补一个空格。
pub fn format_extra(extra: &str) -> String {
    let trimmed = extra.trim();
    if trimmed.is_empty() { String::new() } else { format!(" {trimmed}") }
}

/// Shell 单引号转义
pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    if !s.chars().any(|c| c.is_ascii_whitespace() || "'\"$&|;<>(){}[]*?#`.\\".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_context_builder() {
        let ctx = SpawnContext::new(Path::new("/repo"))
            .with_resume("sess-123")
            .with_prompt("fix bug")
            .with_extra("--verbose".into())
            .with_delegate_depth(1);

        assert_eq!(ctx.cwd, Path::new("/repo"));
        assert_eq!(ctx.resume, Some("sess-123"));
        assert_eq!(ctx.prompt, Some("fix bug"));
        assert_eq!(ctx.extra_args, "--verbose");
        assert_eq!(ctx.delegate_depth, 1);
    }

    #[test]
    fn registry_preserves_registration_order() {
        let reg = init_registry();
        let ids: Vec<&str> = reg.all().into_iter().map(|p| p.id()).collect();
        assert_eq!(ids, vec!["claude", "codex", "antigravity"]);
        assert!(reg.get("claude").is_some());
        assert!(reg.get("codex").is_some());
        assert!(reg.get("antigravity").is_some());
        assert!(reg.get("unknown").is_none());
    }

    #[test]
    fn shell_quote_basic() {
        assert_eq!(shell_quote("hello"), "hello");
        assert_eq!(shell_quote("hello world"), "'hello world'");
        assert_eq!(shell_quote("it's"), "'it'\"'\"'s'");
        assert_eq!(shell_quote(""), "''");
    }
}
