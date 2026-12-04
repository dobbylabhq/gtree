# 通用 Agent 集成框架设计

> 目标：让 gtree 支持任意 AI Agent（Claude Code / Codex / Antigravity / 未来更多），新增一个 agent 只需少量代码。

## 当前痛点

| 问题 | 现状 |
|------|------|
| 硬编码枚举 | `agent_args.rs` 的 `Agent` 只有 Claude/Codex |
| 重复代码 | `claude_integration.rs` 和 `codex_integration.rs` 结构相似但各自维护 |
| 到处分支 | `ai_terminal.rs`、`agent.rs` 里根据 agent 类型做 match |
| UI 分散 | 设置面板、子命令都要为每个 agent 单独写 |

## 目标架构

```
┌─────────────────────────────────────────────────────────────┐
│                    Agent Registry (全局)                     │
├─────────────────────────────────────────────────────────────┤
│  ┌──────────┐  ┌──────────┐  ┌──────────┐  ┌──────────┐    │
│  │  Claude  │  │  Codex   │  │Antigravity│  │   ...    │    │
│  │ Provider │  │ Provider │  │ Provider │  │ Provider │    │
│  └────┬─────┘  └────┬─────┘  └────┬─────┘  └────┬─────┘    │
└───────┼─────────────┼─────────────┼─────────────┼──────────┘
        │             │             │             │
        └─────────────┴─────────────┴─────────────┘
                          │
                    ┌─────┴─────┐
                    │ 统一 trait │  AgentProvider
                    └─────┬─────┘
                          │
        ┌─────────────────┼─────────────────┐
        ▼                 ▼                 ▼
   启动终端          hook 集成           MCP 注册
  spawn_*()     install/uninstall    mcp add/remove
```

## 核心 trait 设计

```rust
/// 一个 Agent 的完整集成能力
trait AgentProvider: Send + Sync + 'static {
    /// 唯一标识（存盘、配置、命令行参数都用这个）
    fn id(&self) -> &'static str;
    
    /// 显示名称（UI 上展示）
    fn name(&self) -> &'static str;
    
    /// 命令行工具名（用于 PATH 查找）
    fn binary_name(&self) -> &'static str;
    
    /// 启动命令模板
    fn spawn_command(&self, ctx: SpawnContext) -> (String, Vec<String>);
    
    /// 是否安装/可检测到
    fn is_detected(&self) -> bool;
    
    /// Hook 集成（可选，如 Codex/Claude）
    fn hook_integration(&self) -> Option<Box<dyn HookIntegration>>;
    
    /// MCP 服务名（注册 gtree mcp 时用）
    fn mcp_name(&self) -> &'static str;
    
    /// 终端标题解析状态
    fn parse_title_phase(&self, title: &str) -> Option<AgentPhase>;
    
    /// 从历史续接会话的命令
    fn resume_command(&self, session_id: &str) -> (String, Vec<String>);
}

struct SpawnContext {
    cwd: &Path,
    resume: Option<&str>,      // 续接会话
    prompt: Option<&str>,      // 首条消息
    extra_args: String,        // 用户配置的额外参数
}
```

## 数据驱动配置

每个 Agent 只需提供一份**声明式配置**，不用写重复代码：

```rust
// crates/gtree-ui/src/agent_providers/mod.rs

lazy_static! {
    static ref AGENT_PROVIDERS: Vec<Box<dyn AgentProvider>> = vec![
        Box::new(ClaudeProvider),
        Box::new(CodexProvider), 
        Box::new(AntigravityProvider::new()), // 新 agent 只需加这一行
    ];
}

// Claude 的配置
struct ClaudeProvider;
impl AgentProvider for ClaudeProvider {
    fn id(&self) -> &'static str { "claude" }
    fn name(&self) -> &'static str { "Claude Code" }
    fn binary_name(&self) -> &'static str { "claude" }
    
    fn spawn_command(&self, ctx: SpawnContext) -> (String, Vec<String>) {
        // 原有的 shell_command 逻辑
    }
    
    fn hook_integration(&self) -> Option<Box<dyn HookIntegration>> {
        Some(Box::new(ClaudeHookIntegration))
    }
    
    fn parse_title_phase(&self, title: &str) -> Option<AgentPhase> {
        // 原有的 claude_phase 逻辑
    }
}

// Antigravity 的配置（新增）
struct AntigravityProvider;
impl AgentProvider for AntigravityProvider {
    fn id(&self) -> &'static str { "antigravity" }
    fn name(&self) -> &'static str { "Antigravity" }
    fn binary_name(&self) -> &'static str { "agy" }
    
    fn spawn_command(&self, ctx: SpawnContext) -> (String, Vec<String>) {
        let shell = std::env::var("SHELL").unwrap_or_else(|| "/bin/zsh".into());
        let bin = self.find_binary()?;
        let extra = ctx.extra_args;
        let first = ctx.prompt.map(|p| format!(" -p {}", quote(p))).unwrap_or_default();
        (
            shell.clone(),
            vec!["-lic".into(), format!("{bin}{extra}{first}; exec {shell} -l")],
        )
    }
    
    // ... 其他方法
}
```

## Hook 集成的统一抽象

```rust
/// Hook 集成的统一接口
trait HookIntegration: Send + Sync {
    /// 配置文件路径
    fn config_path(&self, home: &Path) -> PathBuf;
    
    /// 读取当前 hooks 配置
    fn read_hooks(&self, path: &Path) -> Result<HooksConfig, String>;
    
    /// 写入 hooks 配置
    fn write_hooks(&self, path: &Path, cfg: &HooksConfig) -> Result<(), String>;
    
    /// 生成 hook 脚本内容
    fn hook_script(&self, script: HookScript, exe: &str) -> String;
    
    /// 需要注册的事件列表
    fn hook_events(&self) -> &[HookEventSpec];
    
    /// 是否需要「信任」机制（Codex 需要，Claude 不需要）
    fn needs_trust(&self) -> bool;
    
    /// 计算信任哈希（如果需要）
    fn trust_hash(&self, event: &str, command: &str) -> Option<String>;
}

// Claude 和 Codex 分别实现这个 trait
struct ClaudeHookIntegration;
struct CodexHookIntegration;
```

## 迁移计划：从当前代码到通用框架

### Phase 1: 提取公共逻辑（不破坏现有功能）

1. **新建 `gtree-ui/src/agent_provider/mod.rs`**
   - 定义 `AgentProvider` trait
   - 实现 `AgentRegistry`（全局单例）

2. **将现有 Claude/Codex 包装成 Provider**
   ```rust
   // 保留现有代码，只做适配层
   pub struct LegacyClaudeProvider;
   impl AgentProvider for LegacyClaudeProvider {
       fn spawn_command(&self, ctx: SpawnContext) -> (String, Vec<String>) {
           // 直接调用现有的 shell_command()
           shell_command(ctx.resume, ctx.prompt)
       }
       // ... 其他方法同理
   }
   ```

3. **替换硬编码分支**
   - `ai_terminal.rs`：用 `AgentRegistry::get(id).spawn_command()` 替换 match
   - `agent_args.rs`：用动态列表替换 `Agent` enum

### Phase 2: 接入 Antigravity

1. **实现 `AntigravityProvider`**
   ```rust
   struct AntigravityProvider;
   impl AgentProvider for AntigravityProvider {
       // ... 实现 trait 方法
   }
   ```

2. **调研 Antigravity 的 hook 机制**
   - 如果不支持 hooks：Phase 1 即可，标题识别足够
   - 如果支持 hooks：实现 `AntigravityHookIntegration`

3. **UI 自动适配**
   - 设置面板自动列出自定义参数输入框
   - 「新建会话」菜单自动列出所有可用 agent

### Phase 3: 清理旧代码（可选）

- 将 `claude_integration.rs`、`codex_integration.rs` 逐步迁移到各自 Provider
- 删除重复代码

## Antigravity CLI 实测信息(已验证)

- **可执行文件**：`agy`(本机位于 `~/.local/bin/agy`)
- **交互首条消息**：`agy -i <prompt>` / `--prompt-interactive`(注意 `-p` 是非交互单次打印 `--print`)
- **续接会话**：`agy --conversation <id>`(或 `-c` / `--continue`)
- **配置文件**：`~/.gemini/antigravity-cli/settings.json`
- **全局自定义目录**：`~/.gemini/config/`
  - **Lifecycle Hooks**：`~/.gemini/config/hooks.json`(JSON 格式，支持 `SessionStart` / `PreToolUse` / `PostToolUse` / `PreInvocation` / `PostInvocation` / `Stop`，payload 为 camelCase protojson，通过 stdin/stdout JSON 交互)
  - **MCP 配置**：`~/.gemini/config/mcp_config.json`(也支持 `agy mcp add/remove/list`)

## 迁移进度

- [x] **Phase 1: Provider 框架 + 现有代码迁移 + Antigravity 接入**
  - `crates/gtree-ui/src/agent_providers/{mod,claude,codex,antigravity}.rs`
  - `agent_args.rs`、设置页启动参数、开始页按钮、`+` 菜单、⌘T 选择器、`ai_terminal.rs` 启动 / 续接 / 委派 / 重启 / 标题解析、`session_restore.rs`、`gui_rpc.rs`、`gtree-net` MCP & `delegate` 插件、`gtree-core/src/agent.rs` 进程识别均已迁移到 `AgentRegistry`
- [x] **Phase 2: 适配器层 (`HookAdapter`) + 统一生命周期 (下载安装 / 连接 / 彻底卸载) + Antigravity Hook & MCP 集成**
  - `crates/gtree-core/src/hook_adapter.rs`：`HookAdapter` trait + `HookReply` 语义响应（`ClaudeHookAdapter` / `AntigravityHookAdapter`），业务层（`agent.rs` / `guard.rs` / `session-context`）与各家 JSON 线缆格式完全解耦
  - `crates/gtree-ui/src/antigravity_integration.rs`：只增删 `~/.gemini/config/hooks.json["gtree"]` 与 `mcp_config.json["mcpServers"]["gtree"]`，先备份、坏 JSON 拒写、卸载彻底清空
  - `AgentProvider::install_guide()` + `AgentProvider::integration()`：未安装时设置页给「下载安装」（内嵌终端透明执行官方安装命令）；`uninstall.rs` 遍历 `AgentRegistry` 卸载全部已注册 agent 的 hook / 脚本 / MCP；新增 `gtree install-agent <id>` / `uninstall-agent <id>` 与 `install-antigravity` / `uninstall-antigravity` 子命令

## 新增第四个 Agent 的工作量

假设要接入一个新 agent（比如未来的 `cursor-ai`）：

```rust
// 1. 新建文件：gtree-ui/src/agent_providers/cursor.rs

pub struct CursorProvider;

impl AgentProvider for CursorProvider {
    fn id(&self) -> &'static str { "cursor" }
    fn name(&self) -> &'static str { "Cursor AI" }
    fn binary_name(&self) -> &'static str { "cursor" }
    
    fn spawn_command(&self, ctx: SpawnContext) -> (String, Vec<String>) {
        // agent 特定的启动命令
    }
    
    fn parse_title_phase(&self, title: &str) -> Option<AgentPhase> {
        // 从终端标题解析状态
    }
    
    // 没有 hook 集成的话，其他方法默认实现即可
}

// 2. 注册：gtree-ui/src/agent_provider/mod.rs
lazy_static! {
    static ref AGENT_PROVIDERS: Vec<Box<dyn AgentProvider>> = vec![
        Box::new(ClaudeProvider),
        Box::new(CodexProvider),
        Box::new(AntigravityProvider),
        Box::new(CursorProvider), // ← 只需加这一行
    ];
}
```

**无需修改的其他地方**：
- 设置面板 ✅ 自动生成
- 子命令 ✅ 自动处理
- 状态解析 ✅ 通过 trait 分发
- UI 图标/颜色 ✅ 从 id 自动映射

## 优先级建议

1. **先让 Antigravity 能跑起来**（Phase 1 简化版）
   - 实现 `AntigravityProvider`
   - 只做 title 识别，不管 hooks
   - 用户可以在 gtree 里起 Antigravity，看到状态

2. **需要时再加 hook 集成**
   - 调研 Antigravity 的 hooks 机制
   - 实现完整的状态上报

3. **最后再重构旧代码**
   - 把 Claude/Codex 也迁移成 Provider
   - 删除重复代码

这样最快验证可行性，也能马上给用户用。
