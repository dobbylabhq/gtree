//! Codex Provider

use std::path::{Path, PathBuf};

use super::{format_extra, login_shell, shell_quote, AgentIntegration, AgentProvider, InstallGuide, IntegrationStatus, SpawnContext};

pub struct CodexProvider;

struct CodexIntegration;

impl AgentIntegration for CodexIntegration {
    fn status(&self, env: &crate::claude_integration::Env) -> IntegrationStatus {
        let st = crate::codex_integration::status(env);
        IntegrationStatus {
            detected: st.detected,
            installed: st.installed,
            complete: st.complete,
            bad_file: st.bad_file,
            needs_upgrade: st.needs_upgrade,
        }
    }

    fn install(&self, env: &crate::claude_integration::Env, with_mcp: bool) -> Result<Option<String>, String> {
        let rep = crate::codex_integration::install(env, with_mcp);
        if let Some(e) = rep.error {
            return Err(e);
        }
        match rep.mcp {
            Some(Err(manual)) => Ok(Some(manual)),
            _ => Ok(None),
        }
    }

    fn uninstall(&self, env: &crate::claude_integration::Env, with_mcp: bool) -> Result<(), String> {
        let rep = crate::codex_integration::uninstall(env, with_mcp);
        if let Some(e) = rep.error {
            return Err(e);
        }
        Ok(())
    }
}

static CODEX_INTEGRATION: CodexIntegration = CodexIntegration;

impl AgentProvider for CodexProvider {
    fn id(&self) -> &'static str {
        "codex"
    }

    fn name(&self) -> &'static str {
        "Codex"
    }

    fn icon(&self) -> &'static str {
        "agent-codex"
    }

    fn brand_color(&self) -> Option<u32> {
        // OpenAI / Codex 标志性翡翠绿
        Some(0x10A37F)
    }

    fn binary_name(&self) -> &'static str {
        "codex"
    }

    fn args_prefs_key(&self) -> &'static str {
        "codex_args"
    }

    fn before_spawn(&self, cwd: &Path) {
        // 仓库先写成 Codex 的受信任项目:在 gtree 新建的 worktree 里第一次开 Codex 不再先问「是否信任这个目录」
        if let (Some(env), Ok(root)) = (crate::claude_integration::Env::current(), gtree_core::worktree::discover_workspace_root(cwd)) {
            crate::codex_integration::trust_project(&env, &root);
        }
    }

    fn spawn_command(&self, ctx: SpawnContext) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        // PATH 里有 codex 就直接叫它(用户自己装的版本);没有就用桌面 app 自带的那份
        let bin = self.find_binary().map(|p| shell_quote(&p.to_string_lossy())).unwrap_or_else(|| "codex".into());
        let extra = format_extra(&ctx.extra_args);
        if let Some(id) = ctx.resume {
            let id = shell_quote(id);
            return Some((shell.clone(), vec!["-lic".into(), format!("{bin} resume {id}{extra}; exec {shell} -l")]));
        }
        let first = ctx
            .prompt
            .filter(|p| !p.trim().is_empty())
            .map(|p| format!(" {}", shell_quote(p)))
            .unwrap_or_default();
        Some((shell.clone(), vec!["-lic".into(), format!("{bin}{extra}{first}; exec {shell} -l")]))
    }

    fn resume_command(&self, session_id: &str, extra_args: &str) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        let bin = self.find_binary().map(|p| shell_quote(&p.to_string_lossy())).unwrap_or_else(|| "codex".into());
        let extra = format_extra(extra_args);
        let id = shell_quote(session_id);
        Some((shell.clone(), vec!["-lic".into(), format!("{bin} resume {id}{extra}; exec {shell} -l")]))
    }

    /// `codex resume --last`:这个目录里最近的那段
    fn continue_command(&self, extra_args: &str) -> Option<(String, Vec<String>)> {
        let shell = login_shell();
        let bin = self.find_binary().map(|p| shell_quote(&p.to_string_lossy())).unwrap_or_else(|| "codex".into());
        let extra = format_extra(extra_args);
        Some((shell.clone(), vec!["-lic".into(), format!("{bin} resume --last{extra}; exec {shell} -l")]))
    }

    fn is_detected(&self) -> bool {
        self.find_binary().is_some()
    }

    fn find_binary(&self) -> Option<PathBuf> {
        crate::codex_integration::find_codex()
    }

    fn parse_title_phase(&self, _title: &str) -> Option<gtree_core::AgentPhase> {
        // Codex 的终端标题不显示状态,全靠 hook
        None
    }

    fn args_placeholder(&self) -> &'static str {
        crate::i18n::t().settings.agent_args_codex_ph
    }

    fn install_guide(&self) -> Option<InstallGuide> {
        Some(InstallGuide {
            shell_cmd: "npm install -g @openai/codex",
            docs_url: "https://github.com/openai/codex",
        })
    }

    fn integration(&self) -> Option<&'static dyn AgentIntegration> {
        Some(&CODEX_INTEGRATION)
    }

    /// 登录:`codex login status`(只读本地凭据,不发请求;3 秒超时,缓存 60 秒);额度:最近一份 rollout 末尾的 `rate_limits`。
    fn availability(&self, _ctx: &super::AvailCtx) -> super::Availability {
        let Some(bin) = self.find_binary() else { return super::Availability::default() };
        let home = crate::claude_integration::Env::current().map(|e| crate::codex_integration::codex_home(&e));
        super::availability_cached("codex", move || super::Availability {
            installed: true,
            signed_in: codex_signed_in(&bin, home.as_deref()),
            quota: home.as_deref().and_then(gtree_core::quota::codex_quota),
        })
    }
}

/// `codex login status` 的输出 → 登没登录。跑不了时退回看 `auth.json` 在不在。
pub(crate) fn codex_signed_in(bin: &Path, home: Option<&Path>) -> Option<bool> {
    match super::run_with_timeout(bin, &["login", "status"], 3) {
        Some((ok, out)) => {
            let lower = out.to_ascii_lowercase();
            if lower.contains("not logged in") {
                Some(false)
            } else if lower.contains("logged in") {
                Some(true)
            } else {
                Some(ok)
            }
        }
        None => home.map(|h| h.join("auth.json").is_file()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用假的 codex 可执行(打印登录状态)和假的 rollout 判可用状态。
    #[test]
    fn 假_codex_的登录与额度() {
        let dir = std::env::temp_dir().join(format!("gtree-codex-avail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sessions/2026/11/30")).unwrap();
        let bin = dir.join("codex");
        let write_bin = |body: &str| {
            std::fs::write(&bin, format!("#!/bin/sh\n{body}\n")).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        write_bin("echo 'Logged in using ChatGPT'");
        assert_eq!(codex_signed_in(&bin, Some(&dir)), Some(true));
        write_bin("echo 'Not logged in' >&2; exit 1");
        assert_eq!(codex_signed_in(&bin, Some(&dir)), Some(false));
        // 跑不起来:看 auth.json
        assert_eq!(codex_signed_in(&dir.join("nope"), Some(&dir)), Some(false));
        std::fs::write(dir.join("auth.json"), "{}").unwrap();
        assert_eq!(codex_signed_in(&dir.join("nope"), Some(&dir)), Some(true));
        std::fs::write(
            dir.join("sessions/2026/11/30/rollout-x.jsonl"),
            r#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":91.5,"window_minutes":300,"resets_at":1800000000},"secondary":null,"rate_limit_reached_type":null}}}"#,
        )
        .unwrap();
        let q = gtree_core::quota::codex_quota(&dir).unwrap();
        assert_eq!((q.used_percent, q.resets_at, q.exhausted), (Some(91.5), Some(1800000000), false));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
