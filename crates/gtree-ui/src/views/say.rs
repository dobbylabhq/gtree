//! 替用户 / 别的 agent 往某个终端标签里的 Claude Code 打一句话 —— 唯一的入口。
//!
//! 以前三处各查各的(委派 `rpc_send_input`、协作视图 / 手机的 `paste_into_claude`、重启后的 `send_continue`),
//! 口径不一:有的不查「在等授权」,有的不查「在干活」。现在都走 [`RootView::say_to_tab`],规则一处写清:
//! 1. 标签还开着、Claude Code 没退出;
//! 2. 没停在等用户处理的提示上(授权 / 问题)—— 这时打字会被当成回答;
//! 3. 在干活时:用户本人([`SayPolicy::User`])可以发,交给 Claude Code 自己排队(2.1 实测忙时回车是排队不是打断);
//!    委派、重启后接着做一律不发;
//! 4. 输入框里没有用户打了一半的字(暗淡的「建议下一句」不算,见 `gpui_term::prompt`);
//! 5. 程序开着括号粘贴 —— 不开的话多行内容每个换行都会被当成一次提交。

use super::ai_terminal::{combine_phase, AiTerminal};
use super::root::RootView;
use gpui::Context;

/// 谁在发,决定忙的时候能不能发。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SayPolicy {
    /// 用户本人(手机上发的):忙时也发,Claude Code 排队
    User,
    /// 别的 agent 委派 / 协作视图转交的话:忙时不发(会插进它这一轮)
    Delegate,
    /// 重启后让接回来的会话「接着做」:同 Delegate
    Restore,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SayError {
    /// 标签已经关了
    Closed,
    /// 标签里没在跑 Claude Code(已退出 / 是 shell)
    NotAgent,
    /// 正在干活(只对委派 / 接着做)
    Busy,
    /// 停在等用户处理的提示上
    WaitingUser,
    /// 输入框里有用户没发出去的字
    Draft,
    /// 屏幕上没找到输入框(停在菜单之类的界面上)
    NoInputBox,
    /// 程序没开括号粘贴
    NoPaste,
}

impl SayError {
    /// 给 agent 看的说明(中, 英)。界面上的文字另走 i18n。
    pub(crate) fn agent_text(self) -> (&'static str, &'static str) {
        match self {
            SayError::Closed => ("那个标签已经关了。", "That tab has been closed."),
            SayError::NotAgent => ("那个标签里没在跑 agent。", "No agent is running in that tab."),
            SayError::Busy => (
                "它正在干活,打字会插进它这一轮。等它做完(wait_tab_idle)再发。",
                "It's busy; typing now would cut into its turn. Wait for it to finish (wait_tab_idle), then send.",
            ),
            SayError::WaitingUser => (
                "它停在等用户处理的提示上(授权 / 问题),这时打字会被当成回答。请用户先处理。",
                "It's sitting on a prompt for the user (permission / question); typing now would answer it. Ask the user to handle it first.",
            ),
            SayError::Draft => ("它的输入框里有用户没发出去的草稿,不能替用户发。", "Its input box has an unsent draft from the user; not typing over it."),
            SayError::NoInputBox => ("它现在没停在输入框上(可能开着菜单)。", "It isn't at its input box right now (a menu may be open)."),
            SayError::NoPaste => (
                "那个标签里的程序现在不收粘贴(可能不是在 agent 里)。",
                "The program in that tab isn't accepting a paste right now (it may not be at the agent prompt).",
            ),
        }
    }
}

/// 第 1–3 条的纯逻辑(方便测试):`alive` 标签开着且没退出,`phase` 合起来的状态,`waiting_user` hook 说停在提示上。
pub(crate) fn gate(alive: bool, phase: Option<gtree_core::AgentPhase>, waiting_user: bool, policy: SayPolicy) -> Result<(), SayError> {
    if !alive {
        return Err(SayError::NotAgent);
    }
    if waiting_user {
        return Err(SayError::WaitingUser);
    }
    match phase {
        // 标题和 hook 都认不出:多半是 shell。用户本人的话绝不往 shell 里打
        None if policy == SayPolicy::User => Err(SayError::NotAgent),
        Some(p) if p.is_busy() && policy != SayPolicy::User => Err(SayError::Busy),
        _ => Ok(()),
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl RootView {
    /// 往标签 `tab` 里的 Claude Code 打 `text` 并回车。规则见模块说明。
    pub(crate) fn say_to_tab(&mut self, tab: &str, text: &str, policy: SayPolicy, cx: &mut Context<Self>) -> Result<(), SayError> {
        self.say_to_tab_with(tab, text, &[], policy, cx)
    }

    /// 同 [`RootView::say_to_tab`],先把 `images` 一张张贴进去:图片路径用括号粘贴发进 Claude Code 会变成 `[Image #n]`
    /// 附件(2.1.322 实测,同把文件拖进终端;当普通字打进去不会)。路径由调用方保证是本机存好的图片。
    pub(crate) fn say_to_tab_with(&mut self, tab: &str, text: &str, images: &[std::path::PathBuf], policy: SayPolicy, cx: &mut Context<Self>) -> Result<(), SayError> {
        let found = self.ai_terminals.values().flat_map(|w| w.tabs.iter()).find(|t| t.id() == tab);
        let Some(AiTerminal::Running(view, g)) = found else { return Err(SayError::Closed) };
        let outer = g.outer.borrow().clone();
        let term = view.read(cx).terminal().clone();
        // hook 状态取常驻扫描读好的那份(`agent_watch`,2 秒一扫),不在主线程读文件
        let hook = self.tab_sessions.get(tab);
        let hook_phase = hook.map(|s| s.effective_phase(now_secs()));
        let waiting_user = hook.is_some_and(|s| {
            s.phase == gtree_core::AgentPhase::Waiting && s.detail.trim() != gtree_core::agent::IDLE_WAIT_MESSAGE
        });
        let phase = combine_phase(hook_phase, outer.phase);
        gate(outer.exited.is_none(), phase, waiting_user, policy)?;
        let check_prompt_box = crate::agent_providers::init_registry()
            .get(g.agent)
            .map(|p| p.uses_claude_prompt_box())
            .unwrap_or(g.agent == "claude");
        if check_prompt_box {
            match term.read(cx).prompt_input() {
                None => return Err(SayError::NoInputBox),
                Some(s) if !s.is_empty() => return Err(SayError::Draft),
                Some(_) => {}
            }
        }
        if !term.read(cx).bracketed_paste() {
            return Err(SayError::NoPaste);
        }
        term.update(cx, |t, cx| {
            for img in images {
                t.paste(&img.to_string_lossy(), cx);
            }
            if !text.trim().is_empty() {
                // 贴完图片不会自己补空格,文字会紧贴着 `[Image #1]`
                if images.is_empty() {
                    t.paste(text, cx);
                } else {
                    t.paste(&format!(" {text}"), cx);
                }
            }
            t.input(&b"\r"[..], cx);
        });
        tracing::info!(tab, ?policy, len = text.len(), images = images.len(), "said to tab");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{gate, SayError, SayPolicy};
    use gtree_core::AgentPhase as P;

    #[test]
    fn rules() {
        // 退出了 / 停在提示上:谁都不能发
        assert_eq!(gate(false, Some(P::Idle), false, SayPolicy::User), Err(SayError::NotAgent));
        assert_eq!(gate(true, Some(P::Waiting), true, SayPolicy::User), Err(SayError::WaitingUser));
        // 忙:用户本人排队,委派 / 接着做不发
        assert_eq!(gate(true, Some(P::Working), false, SayPolicy::User), Ok(()));
        assert_eq!(gate(true, Some(P::Tool), false, SayPolicy::Delegate), Err(SayError::Busy));
        assert_eq!(gate(true, Some(P::Working), false, SayPolicy::Restore), Err(SayError::Busy));
        // 空闲都能发;认不出状态(shell)时用户本人的话不发
        assert_eq!(gate(true, Some(P::Idle), false, SayPolicy::Delegate), Ok(()));
        assert_eq!(gate(true, None, false, SayPolicy::User), Err(SayError::NotAgent));
        assert_eq!(gate(true, None, false, SayPolicy::Delegate), Ok(()));
    }
}
