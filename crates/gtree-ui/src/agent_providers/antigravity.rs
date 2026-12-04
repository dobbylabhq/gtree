//! Google Antigravity CLI (`agy`) Provider
//!
//! 实测 `agy --help` 与官方文档(`~/.gemini/antigravity-cli/builtin/skills/`):
//! - 启动命令:`agy`
//! - 交互模式带首条消息:`agy -i <prompt>`(`-p` 是非交互单次打印模式)
//! - 续接会话:`agy --conversation <id>`
//! - 配置文件:`~/.gemini/antigravity-cli/settings.json`
//! - 全局自定义目录:`~/.gemini/config/`(hooks: `hooks.json`, MCP: `mcp_config.json`)

use std::path::PathBuf;

use super::{format_extra, login_shell, shell_quote, AgentIntegration, AgentProvider, InstallGuide, IntegrationStatus, SpawnContext};

pub struct AntigravityProvider;

struct AntigravityIntegration;

impl AgentIntegration for AntigravityIntegration {
    fn status(&self, env: &crate::claude_integration::Env) -> IntegrationStatus {
        let st = crate::antigravity_integration::status(env);
        IntegrationStatus {
            detected: st.detected,
            installed: st.installed,
            complete: st.complete,
            bad_file: st.bad_file,
            needs_upgrade: st.needs_upgrade,
        }
    }

    fn install(&self, env: &crate::claude_integration::Env, with_mcp: bool) -> Result<Option<String>, String> {
        crate::antigravity_integration::install(env, with_mcp)
    }

    fn uninstall(&self, env: &crate::claude_integration::Env, with_mcp: bool) -> Result<(), String> {
        crate::antigravity_integration::uninstall(env, with_mcp)
    }
}

static ANTIGRAVITY_INTEGRATION: AntigravityIntegration = AntigravityIntegration;

impl AgentProvider for AntigravityProvider {
    fn id(&self) -> &'static str {
        "antigravity"
    }

    fn name(&self) -> &'static str {
        "Antigravity"
    }

    fn short_name(&self) -> &'static str {
        "Antigravity"
    }

    fn icon(&self) -> &'static str {
        "agent-antigravity"
    }

    fn brand_color(&self) -> Option<u32> {
        // Google Antigravity 标志性蓝
        Some(0x4285F4)
    }

    fn binary_name(&self) -> &'static str {
        "agy"
    }

    fn args_prefs_key(&self) -> &'static str {
        "antigravity_args"
    }

    fn spawn_command(&self, ctx: SpawnContext) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        let bin = self.find_binary().map(|p| shell_quote(&p.to_string_lossy())).unwrap_or_else(|| "agy".into());
        let extra = format_extra(&ctx.extra_args);
        let resume = ctx
            .resume
            .map(|id| format!(" --conversation {}", shell_quote(id)))
            .unwrap_or_default();
        // `-i` / `--prompt-interactive` 在交互模式里跑首条消息并继续会话(`-p` 是单次非交互打印)
        let prompt = ctx
            .prompt
            .filter(|p| !p.trim().is_empty())
            .map(|p| format!(" -i {}", shell_quote(p)))
            .unwrap_or_default();

        Some((shell.clone(), vec!["-lic".into(), format!("{bin}{extra}{resume}{prompt}; exec {shell} -l")]))
    }

    fn resume_command(&self, session_id: &str, extra_args: &str) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        let bin = self.find_binary().map(|p| shell_quote(&p.to_string_lossy())).unwrap_or_else(|| "agy".into());
        let extra = format_extra(extra_args);
        let id = shell_quote(session_id);
        Some((shell.clone(), vec!["-lic".into(), format!("{bin}{extra} --conversation {id}; exec {shell} -l")]))
    }

    fn delegated_command(&self, prompt: &str, depth: u32) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        let bin = self.find_binary().map(|p| shell_quote(&p.to_string_lossy())).unwrap_or_else(|| "agy".into());
        let q = shell_quote(prompt);
        let env = gtree_net::gui_rpc::DEPTH_ENV;
        Some((shell.clone(), vec!["-lic".into(), format!("export {env}={depth}; {bin} -i {q}; exec {shell} -l")]))
    }

    fn is_detected(&self) -> bool {
        self.find_binary().is_some()
    }

    fn find_binary(&self) -> Option<PathBuf> {
        crate::antigravity_integration::find_agy()
    }

    fn parse_title_phase(&self, title: &str) -> Option<gtree_core::AgentPhase> {
        // 避免误匹配普通 shell 的目录名(如 `~/working`):仅在标题明确包含 Antigravity / agy 标记时解析
        let lower = title.to_ascii_lowercase();
        if !(lower.contains("antigravity") || lower.starts_with("agy")) {
            return None;
        }
        if lower.contains("working") || lower.contains("thinking") || lower.contains("generating") {
            Some(gtree_core::AgentPhase::Working)
        } else if lower.contains("waiting") || lower.contains("approval") {
            Some(gtree_core::AgentPhase::Waiting)
        } else {
            Some(gtree_core::AgentPhase::Idle)
        }
    }

    fn continue_command(&self, extra_args: &str) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        let bin = self.find_binary().map(|p| shell_quote(&p.to_string_lossy())).unwrap_or_else(|| "agy".into());
        let extra = format_extra(extra_args);
        Some((shell.clone(), vec!["-lic".into(), format!("{bin}{extra} --continue; exec {shell} -l")]))
    }

    /// `~/.gemini/antigravity-cli/history.jsonl`:每句提问一行,带 conversationId / workspace / timestamp(毫秒)
    fn prompt_log(&self, workspace: &std::path::Path) -> Vec<(i64, String)> {
        let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) else { return Vec::new() };
        gtree_core::claude_sessions::antigravity_prompt_log(std::path::Path::new(&home), workspace)
    }

    fn supports_resume(&self) -> bool {
        true
    }

    fn supports_delegation(&self) -> bool {
        true
    }

    fn args_placeholder(&self) -> &'static str {
        crate::i18n::t().settings.agent_args_agy_ph
    }

    fn install_guide(&self) -> Option<InstallGuide> {
        Some(InstallGuide {
            shell_cmd: "curl -fsSL https://antigravity.google/cli/install.sh | bash",
            docs_url: "https://antigravity.google/docs/getting-started",
        })
    }

    fn integration(&self) -> Option<&'static dyn AgentIntegration> {
        Some(&ANTIGRAVITY_INTEGRATION)
    }

    /// 交互模式带首条消息要 `-i`
    fn exec_argv(&self, prompt: Option<&str>) -> Vec<String> {
        let bin = self.find_binary().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "agy".into());
        let mut v = vec![bin];
        if let Some(p) = prompt.filter(|p| !p.trim().is_empty()) {
            v.push("-i".into());
            v.push(p.to_string());
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn agy_commands_use_interactive_and_conversation_flags() {
        let p = AntigravityProvider;
        let ctx = SpawnContext::new(Path::new("/repo"))
            .with_extra("--mode auto".into())
            .with_prompt("fix tests");
        let (_, args) = p.spawn_command(ctx).unwrap();
        assert!(args[1].contains("--mode auto"));
        assert!(args[1].contains("-i 'fix tests'"));

        let (_, cargs) = p.continue_command("").unwrap();
        assert!(cargs[1].contains(" --continue;"));

        let (_, rargs) = p.resume_command("conv-1", "--effort high").unwrap();
        assert!(rargs[1].contains("--effort high"));
        assert!(rargs[1].contains("--conversation conv-1"));
    }

    #[test]
    fn agy_title_ignores_unrelated_shell_dirs() {
        let p = AntigravityProvider;
        assert_eq!(p.parse_title_phase("~/working/gtree"), None);
        assert_eq!(p.parse_title_phase("zsh"), None);
        assert_eq!(p.parse_title_phase("Antigravity · working"), Some(gtree_core::AgentPhase::Working));
        assert_eq!(p.parse_title_phase("Antigravity"), Some(gtree_core::AgentPhase::Idle));
    }
}
