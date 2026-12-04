//! Agent Hook 协议适配器层(JSON 双向编解码 + 工具语义归一化)。
//!
//! 设计原则:
//! - `gtree-core` 状态机与 `gtree-net` 撞车提醒 / 留言 / 账本逻辑**只认统一的 [`HookEvent`] 和 [`HookReply`]**,
//!   完全不知道外面是 Claude Code、Codex、Antigravity 还是未来接入的第 N 个 agent。
//! - 新增一家 agent 只需实现 [`HookAdapter`] 并注册到 [`ALL_ADAPTERS`],core 与 net 业务逻辑零改动。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::agent::{one_line, patch_files, rel_or_base, HookEvent};
use crate::interrupt::{self, Interruption};

/// 业务层产出的语义化 Hook 响应(与各家 JSON 协议解耦)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookReply {
    /// 正常放行,无额外提示
    Pass,
    /// 向 agent 注入上下文提示(如 SessionStart 简报、撞车提醒、留言箱)
    Context(String),
    /// 询问用户确认本次工具调用(如与队友改到同一处)
    Ask(String),
    /// 拒绝本次工具调用并把原因交给 agent(如提醒复用空闲 worktree)
    Deny(String),
    /// 阻止本轮 Stop 并把原因交给 agent(如还有未读留话)
    BlockStop(String),
}

/// 某家 agent、某个事件下「合格的 hook 输出」的最小契约。
///
/// gtree 装进别家配置的 hook **在任何情况下都不能影响 agent 本身**(gtree 不在、被卸载、版本太旧不认识这个 agent、
/// 崩溃、超时、输出空或垃圾):脚本层按这份契约兜底 —— 安装时把 [`Contract::pass`] 写死进脚本,拿到 gtree 的输出后
/// 按和 [`Contract::accepts`] 同一套规则做最小校验,不合格就换成 `pass`(gtree-ui 的 `hook_kit`)。
/// 各家「合格的空响应」各不相同:Claude Code / Codex 所有事件 `{}` 都行;Antigravity 的 PreToolUse / Stop
/// **必须**带 `decision`,`{}` 不合格 —— PreToolUse 会被当成拦下(实测:装了 gtree 的 agy 改不了任何文件)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contract {
    /// 放行 / 无操作时输出的 JSON(单行、紧凑)
    pub pass: &'static str,
    /// 非空 = 输出里必须带 `"decision":"<其中之一>"`
    pub decisions: &'static [&'static str],
    /// 只接受 `{}`(Antigravity 的 PostToolUse)
    pub empty_only: bool,
    /// `pass` 是不是**中性**的:等于「gtree 不在」—— 不批准、不拦、不多问,agent 照它自己的设置走。
    /// **不是中性的事件,框架就不注册**(`hook_kit::command` 断言,各家集成有测试):Antigravity 的 PreToolUse
    /// 只有 allow / deny / ask / force_ask / deny_unless_prior_grant,`allow` 是「自动批准这次工具调用」(会绕过用户
    /// 在 agy 里的权限设置),`ask` 又给本来自动执行的工具加确认 —— 没有中性值,所以 gtree 不给 agy 注册 PreToolUse。
    /// 以后接的 agent 照这条:先查清每个事件有没有中性的放行响应,没有就别挂。
    pub neutral: bool,
}

impl Contract {
    /// 任何 JSON 对象都行,放行是 `{}`。
    pub const ANY: Contract = Contract { pass: "{}", decisions: &[], empty_only: false, neutral: true };

    /// `out`(去掉首尾空白)是不是这个事件下合格的输出:单行、合法 JSON 对象;要 decision 的得带
    /// `"decision":"<值>"`(serde_json 紧凑输出);`empty_only` 只认 `{}`。脚本里的校验是它的近似(sh 解析不了 JSON)。
    pub fn accepts(&self, out: &str) -> bool {
        let out = out.trim();
        if out.contains('\n') || !serde_json::from_str::<Value>(out).is_ok_and(|v| v.is_object()) {
            return false;
        }
        if self.empty_only {
            return out == "{}";
        }
        self.decisions.is_empty() || self.decisions.iter().any(|d| out.contains(&format!("\"decision\":\"{d}\"")))
    }
}

/// 各家 Agent 的 Hook 协议适配器。
pub trait HookAdapter: Send + Sync {
    /// 适配器唯一标识(如 `"claude"` / `"antigravity"`)
    fn id(&self) -> &'static str;

    /// 该适配器覆盖的 agent 名称列表(例如 Claude 适配器同时覆盖 `"claude"` 与 `"codex"`)
    fn handles_agent(&self, agent: &str) -> bool {
        agent == self.id()
    }

    /// 自动嗅探原始 JSON payload 是否属于本家协议
    fn matches_payload(&self, v: &Value) -> bool;

    /// 把本家 stdin JSON 解码成 gtree 统一的 [`HookEvent`]
    fn decode(&self, v: &Value) -> HookEvent;

    /// 把业务层语义结果 [`HookReply`] 编码成本家期望的 stdout JSON。任何(事件, 回复)组合的输出都必须满足
    /// [`HookAdapter::contract`](有测试逐个核对)。
    fn encode(&self, event: &str, reply: HookReply) -> Value;

    /// 该事件下合格输出的契约。事件名用本家 hooks 配置里的写法,解码后归一化的名字也要认。
    fn contract(&self, event: &str) -> Contract {
        let _ = event;
        Contract::ANY
    }

    /// 该事件下「什么都不做、放行」的响应:payload 解析失败、出错时都输出它。
    fn pass_response(&self, event: &str) -> Value {
        serde_json::from_str(self.contract(event).pass).unwrap_or_else(|_| json!({}))
    }

    /// 从一次工具调用里提取要改的文件路径(原始路径,由上层归属到 worktree)
    fn extract_edited_files(&self, tool_name: &str, tool_input: &Value) -> Vec<String>;

    /// 该工具是否是 shell 执行类工具(用于 PostToolUse 按 mtime 归属改动和报错归因)
    fn is_shell_tool(&self, tool_name: &str) -> bool;

    /// 从 shell 工具入参提取命令行文本
    fn extract_shell_command<'a>(&self, tool_input: &'a Value) -> &'a str;

    /// 该工具是否是「停下来问用户问题」(映射为 `AgentPhase::Waiting`)
    fn is_user_question_tool(&self, tool_name: &str) -> bool;

    /// 把本家工具调用翻译成人话摘要(返回 `None` 时交由默认逻辑兜底)
    fn summarize_tool(&self, tool_name: &str, tool_input: &Value, cwd: &Path) -> Option<String>;

    /// 本家可执行文件名(小写)前缀,用于进程树反查调用方(如 `["claude", "codex"]` / `["agy", "antigravity"]`)
    fn binary_prefixes(&self) -> &'static [&'static str];

    /// 从会话记录 jsonl 的一行 JSON 里提取本家最后一段助手回复(供 `memory::last_assistant_text` / 委派回报结论用)
    fn extract_transcript_reply(&self, v: &Value) -> Option<String>;

    /// 这次 hook 是不是「agent 被迫停下」(额度用完、断网、要重新登录……),是的话认出原因。
    /// 只看 payload,不读文件;信息不够时由 `agent::apply_event` 去会话记录末尾补(见 [`crate::interrupt::enrich`])。
    fn interruption(&self, payload: &Value) -> Option<Interruption>;
}

// ───────────────────────── Claude / Codex 适配器 ─────────────────────────

/// Claude Code 与 Codex 共用的适配器(Codex hook 协议沿用 Claude 的 snake_case 字段与输出格式)。
pub struct ClaudeHookAdapter;

impl HookAdapter for ClaudeHookAdapter {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn handles_agent(&self, agent: &str) -> bool {
        matches!(agent, "" | "claude" | "codex")
    }

    fn matches_payload(&self, v: &Value) -> bool {
        v.get("hook_event_name").is_some() || v.get("session_id").is_some()
    }

    fn decode(&self, v: &Value) -> HookEvent {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        HookEvent {
            event: s("hook_event_name"),
            session_id: s("session_id"),
            cwd: PathBuf::from(s("cwd")),
            tool_name: s("tool_name"),
            tool_input: v.get("tool_input").cloned().unwrap_or(Value::Null),
            prompt: s("prompt"),
            message: s("message"),
            tab: String::new(),
            transcript: s("transcript_path"),
            agent: String::new(),
            interruption: None,
        }
    }

    fn encode(&self, event: &str, reply: HookReply) -> Value {
        match reply {
            HookReply::Pass => json!({}),
            HookReply::Context(c) => {
                if event == "Stop" {
                    json!({ "decision": "block", "reason": c })
                } else {
                    json!({
                        "hookSpecificOutput": {
                            "hookEventName": event,
                            "additionalContext": c,
                        }
                    })
                }
            }
            HookReply::Ask(reason) => json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "ask",
                    "permissionDecisionReason": reason,
                }
            }),
            HookReply::Deny(reason) => json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                }
            }),
            HookReply::BlockStop(reason) => json!({
                "decision": "block",
                "reason": reason,
            }),
        }
    }

    fn extract_edited_files(&self, tool_name: &str, tool_input: &Value) -> Vec<String> {
        match tool_name {
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => tool_input
                .get("file_path")
                .or_else(|| tool_input.get("notebook_path"))
                .and_then(|v| v.as_str())
                .map(|s| vec![s.to_string()])
                .unwrap_or_default(),
            "apply_patch" => patch_files(tool_input.get("command").and_then(|v| v.as_str()).unwrap_or("")),
            _ => Vec::new(),
        }
    }

    fn is_shell_tool(&self, tool_name: &str) -> bool {
        tool_name == "Bash"
    }

    fn extract_shell_command<'a>(&self, tool_input: &'a Value) -> &'a str {
        tool_input.get("command").and_then(|v| v.as_str()).unwrap_or_default()
    }

    fn is_user_question_tool(&self, tool_name: &str) -> bool {
        tool_name == "request_user_input"
    }

    fn summarize_tool(&self, tool_name: &str, input: &Value, cwd: &Path) -> Option<String> {
        let arg = |k: &str| input.get(k).and_then(|x| x.as_str()).unwrap_or("");
        match tool_name {
            "apply_patch" => {
                let files = patch_files(arg("command"));
                Some(match files.as_slice() {
                    [] => "编辑文件".into(),
                    [one] => format!("编辑 {}", rel_or_base(one, cwd)),
                    [one, rest @ ..] => format!("编辑 {} 等 {} 个文件", rel_or_base(one, cwd), rest.len() + 1),
                })
            }
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
                let name = rel_or_base(arg("file_path"), cwd);
                Some(if name.is_empty() { "编辑文件".into() } else { format!("编辑 {name}") })
            }
            "Read" => {
                let name = rel_or_base(arg("file_path"), cwd);
                Some(if name.is_empty() { "读文件".into() } else { format!("读 {name}") })
            }
            "Bash" => {
                let c = one_line(arg("command"), 44);
                Some(if c.is_empty() { "执行命令".into() } else { format!("$ {c}") })
            }
            "Glob" | "Grep" => {
                let pat = one_line(arg("pattern"), 30);
                Some(if pat.is_empty() { "搜索".into() } else { format!("搜索 {pat}") })
            }
            "Task" => {
                let d = one_line(arg("description"), 40);
                Some(if d.is_empty() { "子任务".into() } else { format!("子任务:{d}") })
            }
            _ => None,
        }
    }

    fn binary_prefixes(&self) -> &'static [&'static str] {
        &["claude", "codex"]
    }

    fn extract_transcript_reply(&self, v: &Value) -> Option<String> {
        if v.get("type").and_then(|t| t.as_str()) != Some("assistant") {
            return None;
        }
        let text: String = v
            .pointer("/message/content")
            .and_then(|c| c.as_array())
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
                    .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        (!text.trim().is_empty()).then(|| text.trim().to_string())
    }

    /// Claude Code 这一轮因 API 错误结束时发 `StopFailure`(不发 Stop)。
    /// Codex 也走这个适配器,但它没有对应事件(出错的一轮只在 rollout 里以 task_complete 收尾,见 `agent::codex_turn_ended`),
    /// payload 里也没有结构化错误 —— 永远是 None,等抓到 Codex 的错误样本再接。
    fn interruption(&self, payload: &Value) -> Option<Interruption> {
        interrupt::from_stop_failure(payload, now_secs())
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ───────────────────────── Antigravity 适配器 ─────────────────────────

/// Google Antigravity CLI (`agy`) 适配器:camelCase protojson 输入与 `injectSteps` / `decision` 输出。
pub struct AntigravityHookAdapter;

impl HookAdapter for AntigravityHookAdapter {
    fn id(&self) -> &'static str {
        "antigravity"
    }

    fn handles_agent(&self, agent: &str) -> bool {
        matches!(agent, "antigravity" | "agy")
    }

    fn matches_payload(&self, v: &Value) -> bool {
        v.get("hookEventName").is_some() || v.get("conversationId").is_some()
    }

    fn decode(&self, v: &Value) -> HookEvent {
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let raw_event = s("hookEventName");
        // Antigravity 的 PreInvocation = 用户发话后进入模型调用,归一化为 UserPromptSubmit
        let event = match raw_event.as_str() {
            "PreInvocation" => "UserPromptSubmit".to_string(),
            _ => raw_event,
        };
        let cwd_str = {
            let c = s("cwd");
            if !c.is_empty() {
                c
            } else {
                v.get("workspacePaths")
                    .and_then(|a| a.as_array())
                    .and_then(|a| a.first())
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string()
            }
        };
        let tool_call = v.get("toolCall");
        let tool_name = tool_call.and_then(|t| t.get("name")).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let tool_input = tool_call.and_then(|t| t.get("args")).cloned().unwrap_or(Value::Null);
        let message = if s("terminationReason") == "ERROR" {
            let err = s("error");
            if err.is_empty() { "执行出错".into() } else { err }
        } else {
            String::new()
        };
        HookEvent {
            event,
            session_id: s("conversationId"),
            cwd: PathBuf::from(cwd_str),
            tool_name,
            tool_input,
            prompt: s("lastUserInput"),
            message,
            tab: String::new(),
            transcript: s("transcriptPath"),
            agent: "antigravity".into(),
            interruption: None,
        }
    }

    fn encode(&self, event: &str, reply: HookReply) -> Value {
        // 每个事件只产出契约允许的形状(agy 自带文档 `Input/Output Contract`):
        // PreToolUse 必带 decision(allow / deny / ask / force_ask);Stop 必带 decision(stop / continue / block);
        // PostToolUse 只认 `{}`;SessionStart / PreInvocation 可带 injectSteps
        match event {
            "PreToolUse" => match reply {
                HookReply::Pass | HookReply::BlockStop(_) => json!({ "decision": "allow" }),
                HookReply::Context(c) => json!({ "decision": "allow", "reason": c }),
                HookReply::Ask(reason) => json!({ "decision": "ask", "reason": reason }),
                HookReply::Deny(reason) => json!({ "decision": "deny", "reason": reason }),
            },
            // decision="continue" 阻止停下并附原因;其余一律 "stop"(放它停)
            "Stop" => match reply {
                HookReply::BlockStop(reason) | HookReply::Context(reason) => json!({ "decision": "continue", "reason": reason }),
                _ => json!({ "decision": "stop" }),
            },
            // SessionStart / PreInvocation(解码时归一化成 UserPromptSubmit):injectSteps 注入系统消息
            "SessionStart" | "UserPromptSubmit" | "PreInvocation" => match reply {
                HookReply::Pass => json!({}),
                HookReply::Context(c) | HookReply::Ask(c) | HookReply::Deny(c) | HookReply::BlockStop(c) => json!({
                    "injectSteps": [{ "systemMessage": { "systemMessage": c } }]
                }),
            },
            _ => json!({}),
        }
    }

    fn contract(&self, event: &str) -> Contract {
        match event {
            // allow = 自动批准(不是中性的「不表态」):gtree 不注册这个事件,这里只给万一被调到时的形状
            "PreToolUse" => Contract {
                pass: r#"{"decision":"allow"}"#,
                decisions: &["allow", "deny", "ask", "force_ask", "deny_unless_prior_grant"],
                empty_only: false,
                neutral: false,
            },
            // stop = 照常结束,中性
            "Stop" => Contract { pass: r#"{"decision":"stop"}"#, decisions: &["stop", "continue", "block"], empty_only: false, neutral: true },
            "PostToolUse" => Contract { pass: "{}", decisions: &[], empty_only: true, neutral: true },
            _ => Contract::ANY,
        }
    }

    fn extract_edited_files(&self, tool_name: &str, tool_input: &Value) -> Vec<String> {
        match tool_name {
            "edit_file" | "write_file" => tool_input
                .get("Path")
                .and_then(|v| v.as_str())
                .map(|s| vec![s.to_string()])
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn is_shell_tool(&self, tool_name: &str) -> bool {
        tool_name == "run_command"
    }

    fn extract_shell_command<'a>(&self, tool_input: &'a Value) -> &'a str {
        tool_input.get("CommandLine").and_then(|v| v.as_str()).unwrap_or_default()
    }

    fn is_user_question_tool(&self, tool_name: &str) -> bool {
        tool_name == "ask_question"
    }

    fn summarize_tool(&self, tool_name: &str, input: &Value, cwd: &Path) -> Option<String> {
        let arg = |k: &str| input.get(k).and_then(|x| x.as_str()).unwrap_or("");
        match tool_name {
            "edit_file" | "write_file" => {
                let name = rel_or_base(arg("Path"), cwd);
                Some(if name.is_empty() { "编辑文件".into() } else { format!("编辑 {name}") })
            }
            "read_file" => {
                let name = rel_or_base(arg("Path"), cwd);
                Some(if name.is_empty() { "读文件".into() } else { format!("读 {name}") })
            }
            "run_command" => {
                let c = one_line(arg("CommandLine"), 44);
                Some(if c.is_empty() { "执行命令".into() } else { format!("$ {c}") })
            }
            "ask_question" => Some("在问你".into()),
            _ => None,
        }
    }

    fn binary_prefixes(&self) -> &'static [&'static str] {
        &["agy", "antigravity"]
    }

    fn extract_transcript_reply(&self, v: &Value) -> Option<String> {
        if v.get("type").and_then(|t| t.as_str()) != Some("PLANNER_RESPONSE") {
            return None;
        }
        let text = v.get("content").and_then(|c| c.as_str()).unwrap_or("").trim();
        (!text.is_empty()).then(|| text.to_string())
    }

    /// Antigravity 的 Stop 带 `terminationReason: "ERROR"` + `error`(一句原文,没有结构化类型):只按原文归类
    fn interruption(&self, payload: &Value) -> Option<Interruption> {
        if payload.get("terminationReason").and_then(|x| x.as_str()) != Some("ERROR") {
            return None;
        }
        let err = payload.get("error").and_then(|x| x.as_str()).unwrap_or("").trim();
        Some(interrupt::build("", if err.is_empty() { "error" } else { err }, now_secs()))
    }
}

// ───────────────────────── 适配器注册表 ─────────────────────────

static CLAUDE_ADAPTER: ClaudeHookAdapter = ClaudeHookAdapter;
static ANTIGRAVITY_ADAPTER: AntigravityHookAdapter = AntigravityHookAdapter;

/// 全部已注册的 Hook 协议适配器(新增 agent 只需在此处登记一个适配器)。
/// 嗅探顺序:更具体的协议放前面,Claude 作默认兜底。
pub const ALL_ADAPTERS: &[&'static dyn HookAdapter] = &[&ANTIGRAVITY_ADAPTER, &CLAUDE_ADAPTER];

/// 支持委派与集成的 Agent ID 列表(单一数据源,MCP schema 与校验共用)。
pub const SUPPORTED_AGENTS: &[&str] = &["claude", "codex", "antigravity"];

/// 判断一个进程名是否属于任一已注册 Agent。
pub fn is_known_agent_binary(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ALL_ADAPTERS
        .iter()
        .any(|a| a.binary_prefixes().iter().any(|p| n == *p || n.starts_with(p)))
}

/// 按 agent 标识(`--agent <name>`)选择适配器;不认识时退回 Claude 适配器。
pub fn adapter_for(agent: &str) -> &'static dyn HookAdapter {
    ALL_ADAPTERS
        .iter()
        .copied()
        .find(|a| a.handles_agent(agent))
        .unwrap_or(&CLAUDE_ADAPTER)
}

/// `agent`(hook 脚本 `--agent` 的值,空 = Claude Code)在 `event` 下合格输出的契约。
pub fn contract_for(agent: &str, event: &str) -> Contract {
    adapter_for(agent).contract(event)
}

/// 根据原始 JSON 嗅探对应的适配器。
pub fn detect_adapter(v: &Value) -> &'static dyn HookAdapter {
    ALL_ADAPTERS
        .iter()
        .copied()
        .find(|a| a.matches_payload(v))
        .unwrap_or(&CLAUDE_ADAPTER)
}

/// 优先按 `--agent` 选适配器,未指定时从原始 JSON 自动嗅探。
pub fn resolve_adapter(agent: Option<&str>, v: &Value) -> &'static dyn HookAdapter {
    match agent.filter(|a| !a.is_empty()) {
        Some(a) => adapter_for(a),
        None => detect_adapter(v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{phase_of, AgentPhase};

    #[test]
    fn antigravity_adapter_decodes_and_encodes_all_events() {
        let raw: Value = serde_json::from_str(
            r#"{
                "conversationId": "conv-42",
                "workspacePaths": ["/repo"],
                "transcriptPath": "/tmp/transcript.jsonl",
                "lastUserInput": "fix unit test",
                "hookEventName": "PreToolUse",
                "cwd": "/repo",
                "toolCall": {
                    "id": "t1",
                    "name": "edit_file",
                    "args": { "Path": "/repo/src/lib.rs" }
                }
            }"#,
        )
        .unwrap();

        let adapter = detect_adapter(&raw);
        assert_eq!(adapter.id(), "antigravity");

        let ev = adapter.decode(&raw);
        assert_eq!(ev.event, "PreToolUse");
        assert_eq!(ev.session_id, "conv-42");
        assert_eq!(ev.tool_name, "edit_file");
        assert_eq!(ev.agent, "antigravity");
        assert_eq!(adapter.extract_edited_files(&ev.tool_name, &ev.tool_input), vec!["/repo/src/lib.rs"]);
        assert_eq!(phase_of(&ev), Some((AgentPhase::Tool, "编辑 src/lib.rs".into())));

        // 编码各事件响应
        assert_eq!(adapter.encode("PreToolUse", HookReply::Pass), json!({ "decision": "allow" }));
        assert_eq!(
            adapter.encode("PreToolUse", HookReply::Ask("same line".into())),
            json!({ "decision": "ask", "reason": "same line" })
        );
        assert_eq!(
            adapter.encode("SessionStart", HookReply::Context("hello".into())),
            json!({ "injectSteps": [{ "systemMessage": { "systemMessage": "hello" } }] })
        );
        assert_eq!(
            adapter.encode("Stop", HookReply::BlockStop("read inbox".into())),
            json!({ "decision": "continue", "reason": "read inbox" })
        );
    }

    #[test]
    fn antigravity_pre_invocation_and_error_stop() {
        let pre = json!({
            "conversationId": "c1",
            "hookEventName": "PreInvocation",
            "lastUserInput": "重构 hook 适配器",
            "cwd": "/repo"
        });
        let ev = detect_adapter(&pre).decode(&pre);
        assert_eq!(ev.event, "UserPromptSubmit");
        assert_eq!(phase_of(&ev), Some((AgentPhase::Working, "重构 hook 适配器".into())));

        let err_stop = json!({
            "conversationId": "c1",
            "hookEventName": "Stop",
            "terminationReason": "ERROR",
            "error": "rate limited",
            "cwd": "/repo"
        });
        let ev2 = detect_adapter(&err_stop).decode(&err_stop);
        assert_eq!(phase_of(&ev2), Some((AgentPhase::Error, "rate limited".into())));
        let i = detect_adapter(&err_stop).interruption(&err_stop).unwrap();
        assert_eq!((i.kind, i.message.as_str()), (crate::interrupt::InterruptKind::RateLimited, "rate limited"));
        assert!(detect_adapter(&pre).interruption(&pre).is_none());
    }

    #[test]
    fn claude_adapter_roundtrip_unchanged() {
        let raw = json!({
            "hook_event_name": "PreToolUse",
            "session_id": "s1",
            "cwd": "/repo",
            "tool_name": "Edit",
            "tool_input": { "file_path": "/repo/a.rs" }
        });
        let adapter = detect_adapter(&raw);
        assert_eq!(adapter.id(), "claude");
        let ev = adapter.decode(&raw);
        assert_eq!(ev.session_id, "s1");
        assert_eq!(
            adapter.encode("SessionStart", HookReply::Context("hi".into())),
            json!({ "hookSpecificOutput": { "hookEventName": "SessionStart", "additionalContext": "hi" } })
        );
        assert_eq!(
            adapter.encode("Stop", HookReply::BlockStop("wait".into())),
            json!({ "decision": "block", "reason": "wait" })
        );
    }

    #[test]
    fn claude_stop_failure_认出中断_其余事件不算() {
        let raw = json!({
            "hook_event_name": "StopFailure", "session_id": "s1", "cwd": "/repo", "transcript_path": "/t.jsonl",
            "error": "server_error", "last_assistant_message": "API Error: Connection lost mid-response."
        });
        let ev = crate::agent::parse_hook_payload(&raw.to_string()).unwrap();
        assert_eq!(ev.event, "StopFailure");
        let i = ev.interruption.clone().unwrap();
        assert_eq!(i.kind, crate::interrupt::InterruptKind::Network);
        assert_eq!(phase_of(&ev).map(|p| p.0), Some(AgentPhase::Error));
        let stop = json!({ "hook_event_name": "Stop", "session_id": "s1", "cwd": "/repo" });
        assert!(CLAUDE_ADAPTER.interruption(&stop).is_none());
        // Codex 走同一个适配器,它没有 StopFailure
        assert!(crate::agent::parse_hook_payload_for(&stop.to_string(), Some("codex")).unwrap().interruption.is_none());
    }

    /// 框架层保证:任何适配器、任何事件、任何回复编出来的都合各家契约;放行响应自己也合契约。
    #[test]
    fn 每家每个事件的任何回复都合契约() {
        let events = [
            "SessionStart", "UserPromptSubmit", "PreInvocation", "PostInvocation", "PreToolUse", "PostToolUse",
            "PermissionRequest", "Notification", "Stop", "StopFailure", "SessionEnd", "",
        ];
        let replies = || {
            vec![
                HookReply::Pass,
                HookReply::Context("c".into()),
                HookReply::Ask("a".into()),
                HookReply::Deny("d".into()),
                HookReply::BlockStop("b".into()),
            ]
        };
        for a in ALL_ADAPTERS {
            for ev in events {
                let c = a.contract(ev);
                assert!(c.accepts(c.pass), "{} {ev} 放行响应不合格", a.id());
                assert_eq!(a.pass_response(ev).to_string(), c.pass);
                for r in replies() {
                    let out = a.encode(ev, r.clone()).to_string();
                    assert!(c.accepts(&out), "{} {ev} {r:?} → {out}", a.id());
                }
            }
        }
        // agy 的 PreToolUse / Stop:`{}` 不合格(出过事故:编辑全被拦)
        assert!(!contract_for("antigravity", "PreToolUse").accepts("{}"));
        assert!(!contract_for("antigravity", "Stop").accepts("{}"));
        assert!(!contract_for("antigravity", "PostToolUse").accepts(r#"{"decision":"deny"}"#));
        // agy 的 PreToolUse 没有中性的放行响应(allow = 自动批准),其余都有
        assert!(!contract_for("antigravity", "PreToolUse").neutral);
        assert!(contract_for("antigravity", "Stop").neutral && contract_for("codex", "PreToolUse").neutral);
        assert_eq!(contract_for("antigravity", "Stop").pass, r#"{"decision":"stop"}"#);
        // Claude / Codex:`{}` 全都行,垃圾不行
        for agent in ["", "claude", "codex"] {
            assert!(contract_for(agent, "PreToolUse").accepts("{}"));
            assert!(!contract_for(agent, "Stop").accepts("Usage: gtree ..."));
            assert!(!contract_for(agent, "Stop").accepts("{\n}"));
        }
    }

    #[test]
    fn binary_detection_and_transcript_reply_extraction() {
        assert!(is_known_agent_binary("claude"));
        assert!(is_known_agent_binary("codex-aarch64-apple-darwin"));
        assert!(is_known_agent_binary("agy"));
        assert!(is_known_agent_binary("antigravity"));
        assert!(!is_known_agent_binary("zsh"));

        let agy_line = json!({ "type": "PLANNER_RESPONSE", "content": "已完成跨 agent 委派任务。" });
        assert_eq!(
            ANTIGRAVITY_ADAPTER.extract_transcript_reply(&agy_line).as_deref(),
            Some("已完成跨 agent 委派任务。")
        );
        let cc_line = json!({
            "type": "assistant",
            "message": { "content": [{ "type": "text", "text": "Done!" }] }
        });
        assert_eq!(CLAUDE_ADAPTER.extract_transcript_reply(&cc_line).as_deref(), Some("Done!"));
    }
}
