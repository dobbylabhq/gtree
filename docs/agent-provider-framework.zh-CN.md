# Agent 接入框架

> English: [agent-provider-framework.md](agent-provider-framework.md)

gtree 通过一套框架支持多个命令行编程 agent —— 目前是 Claude Code、Codex 和 Antigravity —— 加一个新 agent 只需少量代码。分两层:

| 层 | crate / 文件 | 负责 |
|---|---|---|
| `AgentProvider` | `crates/gtree-ui/src/agent_providers/` | 启动、续接、终端标题、设置、安装 / 连接 |
| `HookAdapter` | `crates/gtree-core/src/hook_adapter.rs` | 各家 hook 的 JSON 格式 ↔ gtree 内部的事件和响应 |

## AgentProvider

实现这个 trait 并在 `init_registry()` 里注册;开始页、`+` 菜单、⌘T 选择器、设置(启动参数、连接 / 安装行)、会话恢复、委派、
交接和彻底卸载都会自动接上。

```rust
// crates/gtree-ui/src/agent_providers/mod.rs
pub fn init_registry() -> &'static AgentRegistry {
    REGISTRY.get_or_init(|| {
        let mut registry = AgentRegistry::new();
        registry.register(Box::new(ClaudeProvider));
        registry.register(Box::new(CodexProvider));
        registry.register(Box::new(AntigravityProvider));
        registry
    })
}
```

必须实现的方法:

| 方法 | 用途 |
|---|---|
| `id()` | 稳定的标识,存盘、配置和命令行都用它(`"claude"`、`"codex"`、`"antigravity"`) |
| `name()` | 显示名(`"Claude Code"` …) |
| `binary_name()` | 在 `PATH` 里查找的可执行文件名 |
| `args_prefs_key()` | 用户额外启动参数在设置里的键(如 `"claude_args"`) |
| `spawn_command(SpawnContext)` | 新会话的程序 + 参数 |
| `resume_command(session_id, extra_args)` | 续接会话的程序 + 参数 |
| `is_detected()` / `find_binary()` | 装了没有?装在哪?(可能在后台线程调) |
| `parse_title_phase(title)` | 从终端标题读出 agent 状态,读不出返回 `None` |

`SpawnContext` 带 `cwd`、`resume`、`prompt`(首句,待处理和委派用)、`extra_args`(来自设置;委派时为空)和 `delegate_depth`。

可选方法(有默认实现):

| 方法 | 用途 |
|---|---|
| `short_name()`、`icon()`、`brand_color()` | 展示 |
| `always_visible()` | 总是列在开始页、`+` 菜单和 ⌘T 选择器里(Claude Code)。其他 agent 在设置里连上后才出现 |
| `before_spawn(cwd)` | 启动前的准备(Codex 预先信任项目目录) |
| `delegated_command(prompt, depth)` | 委派时的启动方式;导出 `GTREE_DELEGATE_DEPTH`,不带用户的启动参数 |
| `parse_title_topic(title)` | 标题里的话题部分 |
| `title_reports_session()` | 标题能否看出 agent 在不在、在聊什么(只有 Claude Code 是 true)。为 false 时,标签名取自 hook 报的提问 / 续接的会话标题,没有状态的标签按「开着、空闲」算,而不是普通 shell |
| `continue_command(extra_args)` | 不知道会话 id 时「接着这个目录里最近的对话」(如 `agy --continue`) |
| `prompt_log(workspace)` | agent 自己的提问记录 `(unix 毫秒, 会话 id)`,会话恢复时用来补出 hook 没报的会话 id |
| `supports_resume()`、`supports_delegation()` | 能力开关 |
| `args_placeholder()` | 启动参数输入框的占位文字 |
| `uses_claude_prompt_box()` | 替用户打字时按 Claude Code 的输入框解析 |
| `install_guide()` | 官方安装命令 + 文档地址;设置里可在内嵌终端里可见地执行 |
| `integration()` | hook / MCP 集成(见下文) |
| `exec_argv(prompt)` | 就地 `exec` 这个 agent 的参数(界面没开时的 `gtree handoff`) |
| `availability(ctx)` | 装没装 / 登没登录 / 额度,给交接决策卡用。只在后台线程调;慢的检查缓存 60 秒(`availability_cached`) |

渲染时从不扫盘:检测结果缓存在全局(`ProviderDetectState`),由后台刷新。

### AgentIntegration

`integration()` 返回一个 `AgentIntegration`,含 `status`、`install(with_mcp)`、`uninstall(with_mcp)` 和 `auto_upgrade`。实现它就接上了:

- 设置 → Agent 里这家自己的一行(连接 / 断开 / 修复)—— 只在用户点**这一行**时安装,绝不因为连接另一家而顺带装上;
- `gtree install-agent <id> [--no-mcp]` / `gtree uninstall-agent <id> [--no-mcp]`(以及 `install-claude`、`install-codex`、
  `install-antigravity` 等快捷命令);
- 正式版启动时自动升级过时的脚本;
- gtree 的彻底卸载,它会遍历所有 provider。

每个集成都必须遵守:

- 用 `crate::hook_kit` 生成 hook 脚本:无论发生什么(gtree 不在、太旧、崩溃、卡住、输出不合格),agent 拿到的都是该 agent、
  该事件下合格的放行响应;退出码恒为 0,stderr 保持安静。
- 只增删 gtree 自己的条目,按完整脚本路径识别。配置文件不是合法 JSON 时拒绝修改。
- 记下装过哪些条目。装过却不见了的是用户删的:`status` 不报缺失,修复 / 升级也不加回来。只有全新安装才全部装上。
- `uninstall` 删掉 gtree 的条目、脚本、MCP 注册、`*.gtree.bak` 备份和安装记录,以及因此变空的键或文件 —— 别人的一概不动。

现有集成:`claude_integration.rs`(`~/.claude/settings.json`)、`codex_integration.rs`(`~/.codex/hooks.json` 和 `config.toml`,
hook 预先信任)、`antigravity_integration.rs`(`~/.gemini/config/hooks.json` 和 `mcp_config.json`)。

## HookAdapter

gtree-core 的状态机,以及 gtree-net 的撞车提醒、留话和账本,只认统一的 `HookEvent` 和 `HookReply`。各家的 JSON 格式由
`HookAdapter` 处理:

| 方法 | 用途 |
|---|---|
| `id()`、`handles_agent(agent)` | 身份(Claude 适配器也处理 Codex,Codex 的 hook 用 Claude 的 snake_case 格式) |
| `matches_payload(v)` | 嗅探原始 payload 是不是这种格式 |
| `decode(v) -> HookEvent` | stdin 的 JSON → 统一事件 |
| `encode(event, HookReply) -> Value` | 统一响应 → 这家的 stdout JSON。每个(事件, 响应)组合都必须满足 `contract(event)`(有测试) |
| `contract(event)`、`pass_response(event)` | 每个事件下合格的 / 放行的响应长什么样 |
| `extract_edited_files`、`is_shell_tool`、`extract_shell_command` | 工具调用改了哪些文件;shell 工具跑完后按 mtime 认领 |
| `is_user_question_tool` | 表示「在等用户」的工具调用 |
| `summarize_tool` | 工具调用的人话摘要 |
| `binary_prefixes()` | 在进程树里找调用方 agent 用的可执行文件名 |
| `extract_transcript_reply(v)` | 从一行会话记录里取 agent 最后的回复 |
| `interruption(payload)` | 这个 hook 是否表示 agent 被迫停下(额度、网络、登录…)—— 见 [handoff.zh-CN.md](handoff.zh-CN.md) |

`HookReply` 是 `Pass`、`Context(text)`、`Ask(reason)`、`Deny(reason)`、`BlockStop(reason)` 之一。

**各家「合格的空响应」不一样。** Claude Code 和 Codex 对所有事件都接受 `{}`。Antigravity 的 `PreToolUse` 和 `Stop` **必须**带
`decision`:`{"decision":"allow"}` / `{"decision":"stop"}` —— `PreToolUse` 给 `{}` 会被当成拦下。而 Antigravity 的 `allow` 是
「自动批准」,不是「不表态」,会绕过用户自己的权限设置;没有中性值的事件一律不注册(`Contract::neutral`)。所以 gtree 不挂
Antigravity 的 `PreToolUse`,改从 `PostToolUse` 记录改动。查各家的官方契约,别凭印象(agy:
`strings ~/.local/bin/agy | grep 'Input/Output Contract'`)。

## Antigravity CLI 参考

- 可执行文件:`agy`(如 `~/.local/bin/agy`)
- 交互模式带首句:`agy -i <prompt>` / `--prompt-interactive`(`-p` 是非交互的 `--print`)
- 续接:`agy --conversation <id>`;接着最近一次:`agy --continue` / `-c`
- 设置:`~/.gemini/antigravity-cli/settings.json`
- hook:`~/.gemini/config/hooks.json` —— `SessionStart` / `PreToolUse` / `PostToolUse` / `PreInvocation` / `PostInvocation` /
  `Stop`;payload 是 camelCase 的 protojson,走 stdin / stdout
- MCP:`~/.gemini/config/mcp_config.json`(或 `agy mcp add/remove/list`)

## 加一个 agent

1. 新建 `crates/gtree-ui/src/agent_providers/<name>.rs`,实现 `AgentProvider`(必须的方法;其余有默认实现),在 `init_registry()` 里注册。
2. 如果这个 agent 有 hook:在 gtree-core 里实现并注册 `HookAdapter`,再加一个 `AgentIntegration`,安装由 `hook_kit` 生成的脚本。
3. 如果这个 agent 不能通过终端标题报告状态,让 `title_reports_session()` 保持 false,能的话提供 `prompt_log()`,以便重启后恢复会话。

设置、菜单、子命令、状态分发和卸载都不用改。
