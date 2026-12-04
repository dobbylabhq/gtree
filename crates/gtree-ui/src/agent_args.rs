//! 新开 Agent(Claude Code / Codex / Antigravity / …)时默认带的参数(设置 →「AI」一节;偏好 `<id>_args`,默认空)。
//!
//! 用户自己点的「新开 / 接回会话 / 带一句话起」都带上;**委派出去的 agent 不带**:委派有自己的批准规则,
//! 用户若配了 `--dangerously-skip-permissions` 之类,自动带进去会绕过它。
//! 参数原样拼进 `$SHELL -lic "<bin> <参数> …"` —— 这是用户自己的 shell、自己写的参数,和在终端里敲一样(引号照 shell 的规矩),
//! 只去掉换行(免得一行变两条命令)。

use gpui::*;
use gpui_component::input::{InputEvent, InputState};

use crate::agent_providers::init_registry;

/// 设置里的启动参数输入框(按注册表顺序动态生成;要窗口才能建:RootView 建好时建一次)。
pub(crate) struct AgentArgsInputs {
    pub inputs: Vec<(&'static str, Entity<InputState>)>,
}
impl Global for AgentArgsInputs {}

impl AgentArgsInputs {
    pub(crate) fn get(&self, id: &str) -> Option<&Entity<InputState>> {
        self.inputs.iter().find(|(k, _)| *k == id).map(|(_, v)| v)
    }
}

fn prefs_key(agent_id: &str) -> Option<&'static str> {
    init_registry().get(agent_id).map(|p| p.args_prefs_key())
}

/// 这个 agent 现在配的参数(去掉首尾空白和换行;没配是空串)。
pub(crate) fn get(agent_id: &str) -> String {
    let Some(key) = prefs_key(agent_id) else { return String::new() };
    clean(&crate::prefs::get_str(key).unwrap_or_default())
}

fn clean(s: &str) -> String {
    s.split(['\n', '\r']).map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

/// 拼进命令行用:有参数时是「空格 + 参数」,没有是空串。
#[allow(dead_code)]
pub(crate) fn suffix(agent_id: &str) -> String {
    crate::agent_providers::format_extra(&get(agent_id))
}

/// 输入框的占位示例(各 provider 的参数格式不同)。
pub(crate) fn placeholder(agent_id: &str) -> &'static str {
    init_registry().get(agent_id).map(|p| p.args_placeholder()).unwrap_or("")
}

/// 为所有已注册的 provider 建输入框;回车 / 失焦时存。
pub(crate) fn init(window: &mut Window, cx: &mut App) {
    if cx.has_global::<AgentArgsInputs>() {
        return;
    }
    let mut inputs = Vec::new();
    for provider in init_registry().all() {
        let id = provider.id();
        let key = provider.args_prefs_key();
        let ph = provider.args_placeholder();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph).default_value(get(id)));
        cx.subscribe(&input, move |input, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                let v = clean(&input.read(cx).value());
                if v != get(id) {
                    crate::prefs::set_str(key, &v);
                    tracing::info!("agent args for {} set", key);
                }
            }
        })
        .detach();
        inputs.push((id, input));
    }
    cx.set_global(AgentArgsInputs { inputs });
}

#[cfg(test)]
mod tests {
    #[test]
    fn 换行去掉_多余空白收起() {
        assert_eq!(
            super::clean("  --teammate-mode tmux \n --dangerously-skip-permissions \r\n"),
            "--teammate-mode tmux --dangerously-skip-permissions"
        );
        assert_eq!(super::clean("   "), "");
    }
}
