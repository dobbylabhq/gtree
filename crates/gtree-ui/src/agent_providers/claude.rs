//! Claude Code Provider

use std::path::PathBuf;

use super::{format_extra, login_shell, shell_quote, AgentIntegration, AgentProvider, InstallGuide, IntegrationStatus, SpawnContext};

pub struct ClaudeProvider;

struct ClaudeIntegration;

impl AgentIntegration for ClaudeIntegration {
    fn status(&self, env: &crate::claude_integration::Env) -> IntegrationStatus {
        let st = crate::claude_integration::status(env);
        let complete = st.health() == crate::claude_integration::Health::Installed;
        IntegrationStatus {
            detected: ClaudeProvider.is_detected() || st.installed,
            installed: st.installed,
            complete,
            bad_file: None,
            // Claude Code 的自动升级在 `claude_integration::on_launch` 里做(同时迁固定入口、补新 hook)
            needs_upgrade: false,
        }
    }

    fn install(&self, env: &crate::claude_integration::Env, with_mcp: bool) -> Result<Option<String>, String> {
        let opts = crate::claude_integration::InstallOpts::from_record(env, with_mcp);
        let rep = crate::claude_integration::install(env, &opts);
        if let Some(f) = &rep.failure {
            return Err(crate::claude_integration::describe_failure(f));
        }
        Ok(None)
    }

    fn uninstall(&self, env: &crate::claude_integration::Env, with_mcp: bool) -> Result<(), String> {
        let rep = crate::claude_integration::uninstall(env, with_mcp);
        if let Some(f) = &rep.failure {
            return Err(crate::claude_integration::describe_failure(f));
        }
        Ok(())
    }
}

static CLAUDE_INTEGRATION: ClaudeIntegration = ClaudeIntegration;

impl AgentProvider for ClaudeProvider {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn name(&self) -> &'static str {
        "Claude Code"
    }

    fn icon(&self) -> &'static str {
        "agent-claude"
    }

    fn brand_color(&self) -> Option<u32> {
        // Anthropic / Claude 标志性暖陶土橙
        Some(0xD97757)
    }

    fn binary_name(&self) -> &'static str {
        "claude"
    }

    fn always_visible(&self) -> bool {
        true
    }

    fn args_prefs_key(&self) -> &'static str {
        "claude_args"
    }

    fn spawn_command(&self, ctx: SpawnContext) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        let extra = format_extra(&ctx.extra_args);
        let resume = ctx.resume.map(|id| format!(" --resume {}", shell_quote(id))).unwrap_or_default();
        let prompt = ctx
            .prompt
            .filter(|p| !p.trim().is_empty())
            .map(|p| format!(" {}", shell_quote(p)))
            .unwrap_or_default();

        let claude = format!("claude{extra}{resume}{prompt}");
        Some((shell.clone(), vec!["-lic".into(), format!("{claude}; exec {shell} -l")]))
    }

    fn resume_command(&self, session_id: &str, extra_args: &str) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        let extra = format_extra(extra_args);
        let id = shell_quote(session_id);
        Some((shell.clone(), vec!["-lic".into(), format!("claude{extra} --resume {id}; exec {shell} -l")]))
    }

    fn delegated_command(&self, prompt: &str, depth: u32) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        let q = shell_quote(prompt);
        let env = gtree_net::gui_rpc::DEPTH_ENV;
        // 委派出去的 agent 用不着「建议下一句」:那段灰字放在输入框里,和用户没发的草稿分不开,send_to_tab 就一直不敢打字
        Some((
            shell.clone(),
            vec!["-lic".into(), format!("export {env}={depth} CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=false; claude {q}; exec {shell} -l")],
        ))
    }

    fn is_detected(&self) -> bool {
        self.find_binary().is_some()
    }

    fn find_binary(&self) -> Option<PathBuf> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        std::env::split_paths(&path)
            .chain([
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
                home.as_ref().map(|h| h.join(".local/bin")).unwrap_or_default(),
                home.map(|h| h.join(".npm-global/bin")).unwrap_or_default(),
            ])
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| d.join("claude"))
            .find(|p| p.is_file())
    }

    fn parse_title_phase(&self, title: &str) -> Option<gtree_core::AgentPhase> {
        // Claude Code 把标题设成「图标 + 当前话题」(实测 2.1):空闲是 `✳ 话题`,干活时是轮换的 `◐` `◑`
        let mut chars = title.chars();
        let (icon, space) = (chars.next()?, chars.next()?);
        if space != ' ' || icon.is_alphanumeric() || icon.is_ascii() {
            return None;
        }
        Some(if icon == '✳' { gtree_core::AgentPhase::Idle } else { gtree_core::AgentPhase::Working })
    }

    fn parse_title_topic(&self, title: &str) -> Option<String> {
        self.parse_title_phase(title)?;
        let topic: String = title.chars().skip(2).collect();
        if topic.is_empty() || topic == "Claude Code" { None } else { Some(topic) }
    }

    fn args_placeholder(&self) -> &'static str {
        crate::i18n::t().settings.agent_args_ph
    }

    fn title_reports_session(&self) -> bool {
        true
    }

    fn uses_claude_prompt_box(&self) -> bool {
        true
    }

    fn install_guide(&self) -> Option<InstallGuide> {
        Some(InstallGuide {
            shell_cmd: "curl -fsSL https://claude.ai/install.sh | bash",
            docs_url: "https://docs.anthropic.com/en/docs/claude-code",
        })
    }

    fn integration(&self) -> Option<&'static dyn AgentIntegration> {
        Some(&CLAUDE_INTEGRATION)
    }

    /// 登录:只看本地有没有凭据(API key 环境变量 / `~/.claude.json` 里的 `oauthAccount` / `.credentials.json`),不发请求、
    /// 不碰钥匙串;额度:Claude Code 不落盘用量,只能从 P1 认出的「额度用完 · 几点恢复」来。
    fn availability(&self, ctx: &super::AvailCtx) -> super::Availability {
        let installed = self.is_detected();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let cfg = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
        let signed_in = super::availability_cached("claude", move || claude_signed_in(home.as_deref(), cfg.as_deref()));
        super::Availability { installed, signed_in, quota: claude_quota(ctx) }
    }
}

/// 本地有没有 Claude Code 的登录凭据。
pub(crate) fn claude_signed_in(home: Option<&std::path::Path>, config_dir: Option<&std::path::Path>) -> Option<bool> {
    if std::env::var_os("ANTHROPIC_API_KEY").is_some_and(|v| !v.is_empty()) {
        return Some(true);
    }
    let home = home?;
    let dir = config_dir.map(|d| d.to_path_buf()).unwrap_or_else(|| home.join(".claude"));
    if dir.join(".credentials.json").is_file() {
        return Some(true);
    }
    // ~/.claude.json 可能几百 KB:只找子串,不整份解析
    let cfg = config_dir.map(|d| d.join(".claude.json")).unwrap_or_else(|| home.join(".claude.json"));
    let text = std::fs::read_to_string(cfg).ok()?;
    Some(text.contains("\"oauthAccount\"") && text.contains("\"accountUuid\""))
}

/// 有会话正停在「额度用完」上:用完了,几点恢复。
fn claude_quota(ctx: &super::AvailCtx) -> Option<gtree_core::quota::Quota> {
    let i = ctx
        .sessions
        .iter()
        .filter(|s| s.agent == "claude" || s.agent.is_empty())
        .filter_map(|s| s.interruption.as_ref())
        .filter(|i| i.kind == gtree_core::InterruptKind::UsageLimit && i.resets_at.is_none_or(|t| t > ctx.now))
        .max_by_key(|i| i.at)?;
    Some(gtree_core::quota::Quota { used_percent: Some(100.0), resets_at: i.resets_at, exhausted: true })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn claude_parse_title() {
        let p = ClaudeProvider;
        assert_eq!(p.parse_title_phase("✳ Hello"), Some(gtree_core::AgentPhase::Idle));
        assert_eq!(p.parse_title_phase("◐ Processing"), Some(gtree_core::AgentPhase::Working));
        assert_eq!(p.parse_title_phase("regular text"), None);
        assert_eq!(p.parse_title_topic("✳ Claude Code"), None);
        assert_eq!(p.parse_title_topic("✳ Fix bug"), Some("Fix bug".into()));
    }

    #[test]
    fn claude_登录凭据与额度用完() {
        let dir = std::env::temp_dir().join(format!("gtree-claude-avail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        if std::env::var_os("ANTHROPIC_API_KEY").is_none() {
            assert_eq!(claude_signed_in(Some(&dir), None), None, "没有配置文件 = 不知道");
            std::fs::write(dir.join(".claude.json"), r#"{"numStartups":3}"#).unwrap();
            assert_eq!(claude_signed_in(Some(&dir), None), Some(false));
            std::fs::write(dir.join(".claude.json"), r#"{"oauthAccount":{"accountUuid":"x"}}"#).unwrap();
            assert_eq!(claude_signed_in(Some(&dir), None), Some(true));
        }
        let st = |i: Option<gtree_core::Interruption>| gtree_core::AgentState {
            agent: "claude".into(), session: "s".into(), workdir: "/w".into(), phase: gtree_core::AgentPhase::Error, detail: String::new(),
            prompt: String::new(), turns: 0, started_at: 0, updated_at: 0, tab: String::new(), pid: 0, host: String::new(),
            transcript: String::new(), interruption: i,
        };
        let hit = gtree_core::Interruption { kind: gtree_core::InterruptKind::UsageLimit, message: String::new(), resets_at: Some(500), at: 100 };
        let sessions = [st(None), st(Some(hit))];
        let q = claude_quota(&crate::agent_providers::AvailCtx { sessions: &sessions, now: 200 }).unwrap();
        assert!(q.exhausted && q.resets_at == Some(500));
        assert!(claude_quota(&crate::agent_providers::AvailCtx { sessions: &sessions, now: 600 }).is_none(), "过了恢复时间就不算");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claude_spawn_adds_space_before_extra() {
        let p = ClaudeProvider;
        let ctx = SpawnContext::new(Path::new("/repo")).with_extra("--model opus".into());
        let (_, args) = p.spawn_command(ctx).unwrap();
        assert!(args[1].starts_with("claude --model opus;"));
    }
}
