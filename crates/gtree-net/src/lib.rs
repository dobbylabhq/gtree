//! gtree 的 agent 协作网络。设计见 docs/agent-network.md。
//!
//! - [`ledger`]:跨项目账本(本地 SQLite)
//! - [`deps`]:项目依赖自动识别
//! - [`look`]:「看」—— 汇总所有项目上的 agent 与 worktree
//! - [`ask`]:「问」—— 让另一个 agent 的会话分身回答
//! - [`mcp`]:给 agent 的 MCP 服务(`gtree mcp`)
//! - [`memory`]:记忆 —— 每一轮的记录与检查点(影子提交)
//! - [`sim_tools`]:给 agent 的 iOS 模拟器工具(`sim_*`)
//! - [`sim_ui`]:按界面元素操作模拟器(读无障碍树、按文字点、等元素出现 / 画面停稳)
//! - [`team`]:队友可见 —— 进行中的改动经团队自己的 git 远端互相看到

pub mod ask;
pub mod deps;
pub mod guard;
pub mod handoff;
pub mod gui_rpc;
pub mod ledger;
pub mod look;
pub mod mcp;
pub mod orchestrate;
pub mod plugins;
pub mod memory;
pub mod sim_build;
pub mod sim_inspect;
pub mod sim_tools;
pub mod sim_ui;
pub mod team;
pub mod team_crypto;

// ───────────────────────── 发给 agent 的文字用哪种语言 ─────────────────────────
//
// 这个 crate 产出的话大多是给 agent 读的(hook 的 additionalContext、MCP 工具的返回、留言箱、分身的提问)。
// 不走界面那套 `t()` 结构体(gtree-net 不依赖界面),只在中文 / 英文之间二选一:界面语言是中文就中文,
// 其余(英文 / 日文)一律英文 —— 英文是 agent 读得最稳的。默认中文;gtree-ui 在进程启动时
// (各子命令之前)和切换界面语言时按界面语言调 [`set_english`]。

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// 测试里按线程设语言:测试并行跑,全局开关会互相干扰
    static TEST_ENGLISH: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// 发给 agent 的文字是否用英文。
pub fn set_english(on: bool) {
    #[cfg(test)]
    TEST_ENGLISH.with(|c| c.set(Some(on)));
    #[cfg(not(test))]
    ENGLISH.store(on, Ordering::Relaxed);
}

/// 当前是否用英文给 agent 说话。
pub fn en() -> bool {
    #[cfg(test)]
    if let Some(v) = TEST_ENGLISH.with(|c| c.get()) {
        return v;
    }
    ENGLISH.load(Ordering::Relaxed)
}

/// 按当前语言二选一。
pub fn tr<'a>(zh: &'a str, en_text: &'a str) -> &'a str {
    if en() { en_text } else { zh }
}

/// 重新识别已登记项目之间的自动依赖并写回账本。
pub fn refresh_deps(ledger: &mut ledger::Ledger, projects: &[ledger::Project]) {
    let roots: Vec<std::path::PathBuf> = projects.iter().map(|p| p.root.clone()).collect();
    let edges = deps::detect(&roots);
    let _ = ledger.replace_auto_deps(&edges);
}
