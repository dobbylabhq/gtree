//! 各处共用的词:按钮、相对时间、claude 状态、视图名。

pub struct Common {
    pub cancel: &'static str,

    // 相对时间
    pub just_now: &'static str,
    pub minutes_ago: fn(i64) -> String,
    pub hours_ago: fn(i64) -> String,
    pub days_ago: fn(i64) -> String,

    // 视图名(侧栏导航、菜单「视图」共用)
    pub tab_graph: &'static str,
    pub tab_diff: &'static str,
    pub tab_timeline: &'static str,
    pub tab_ai: &'static str,
    /// 菜单「当前 worktree」(⌘2):选中那条线的主页 —— 有会话是对话,没有是开始页
    pub tab_current: &'static str,
    /// 布局改版后弹一次的说明
    pub layout_hint: &'static str,
    pub tab_network: &'static str,
    /// 「提交历史」导航项(原「改动」):分段切换 提交历史(tab_graph)/ 对比(tab_diff)
    pub tab_changes: &'static str,
    /// 菜单栏里「改动」下面的子项:「改动 › 提交历史」
    pub changes_sub: fn(&str) -> String,
    /// 升级到 4 个导航项后第一次打开的提示
    pub nav_v2_title: &'static str,
    pub nav_v2_body: &'static str,

    // 状态图标的悬停说明
    pub tip_working: &'static str,
    pub tip_tool: &'static str,
    pub tip_waiting: &'static str,
    pub tip_error: &'static str,
    pub tip_idle: &'static str,
    pub tip_term_only: &'static str,
    /// MR 的状态词:「MR !4283 · 未合并」
    pub mr_open: &'static str,
    pub mr_merged: &'static str,
    pub mr_closed: &'static str,
    /// MR 浮层底部的提示
    pub mr_click: &'static str,
    /// 侧栏「+24 −3」的悬停:(文件数, 其中新文件数, 「+24 −3」)
    pub lines_tip: fn(usize, usize, &str) -> String,
    /// 只改了文件模式、一行没变时侧栏写的:「1 个文件」
    pub files_short: fn(usize) -> String,

    // 进行中的 merge / rebase / cherry-pick 横幅(参数:操作名、冲突文件数)
    pub pending_conflicts: fn(&str, usize) -> String,
    pub pending_resolved: fn(&str) -> String,
}

pub const EN: Common = Common {
    cancel: "Cancel",

    just_now: "just now",
    minutes_ago: |n| format!("{n}m ago"),
    hours_ago: |n| format!("{n}h ago"),
    days_ago: |n| format!("{n}d ago"),

    tab_graph: "History",
    tab_diff: "Compare",
    tab_timeline: "AI changes",
    tab_ai: "AI",
    tab_current: "Current Worktree",
    layout_hint: "The Workbench now lives in the sidebar and each worktree's start page. Uncommitted changes and AI edits are under Changes on the right (⌃⇧G).",
    tab_network: "Inbox",

    tip_working: "AI · thinking",
    tip_tool: "AI · running a tool",
    tip_waiting: "AI · waiting for you",
    tip_error: "AI · stopped",
    tip_idle: "AI · open, idle",
    tip_term_only: "Terminal open (Claude not running)",
    mr_open: "Not merged",
    mr_merged: "Merged",
    mr_closed: "Closed",
    mr_click: "Click to open in the browser",
    lines_tip: |n, new, lines| { let f = if n == 1 { "1 uncommitted file".to_string() } else { format!("{n} uncommitted files") }; let nf = match new { 0 => String::new(), 1 => " (1 new)".into(), k => format!(" ({k} new)") }; if lines.is_empty() { format!("{f}{nf}") } else { format!("{f}{nf} · {lines} lines") } },
    files_short: |n| if n == 1 { "1 file".into() } else { format!("{n} files") },

    pending_conflicts: |op, n| {
        if n == 1 {
            format!("{op} conflict: 1 file — resolve it in your editor")
        } else {
            format!("{op} conflict: {n} files — resolve them in your editor")
        }
    },
    pending_resolved: |op| format!("{op} in progress: conflicts resolved, ready to continue"),
    tab_changes: "History",
    changes_sub: |s| format!("Changes › {s}"),
    nav_v2_title: "Simpler navigation",
    nav_v2_body: "Graph, Diff and Timeline now live under Changes; Network is now Inbox. ⌘1–⌘4 follow the sidebar order.",
};

pub const JA: Common = Common {
    cancel: "キャンセル",

    just_now: "たった今",
    minutes_ago: |n| format!("{n} 分前"),
    hours_ago: |n| format!("{n} 時間前"),
    days_ago: |n| format!("{n} 日前"),

    tab_graph: "コミット履歴",
    tab_diff: "比較",
    tab_timeline: "AI の変更",
    tab_ai: "AI",
    tab_current: "現在の worktree",
    layout_hint: "ワークベンチはサイドバーと各 worktree のスタートページに統合されました。未コミットの変更と AI の変更は右の「変更」(⌃⇧G)にあります。",
    tab_network: "対応待ち",

    tip_working: "AI · 思考中",
    tip_tool: "AI · ツール実行中",
    tip_waiting: "AI · あなたの応答待ち",
    tip_error: "AI · 途中停止",
    tip_idle: "AI · 起動中(待機)",
    tip_term_only: "ターミナルのみ(Claude は未起動)",
    mr_open: "未マージ",
    mr_merged: "マージ済み",
    mr_closed: "クローズ済み",
    mr_click: "クリックでブラウザで開く",
    lines_tip: |n, new, lines| { let nf = if new > 0 { format!("(うち新規 {new})") } else { String::new() }; if lines.is_empty() { format!("未コミットのファイル {n} 件{nf}") } else { format!("未コミットのファイル {n} 件{nf} · {lines} 行") } },
    files_short: |n| format!("{n} ファイル"),

    pending_conflicts: |op, n| format!("{op} のコンフリクト:{n} ファイル。エディタで解決してください"),
    pending_resolved: |op| format!("{op} 進行中:コンフリクトは解決済み。続行できます"),
    tab_changes: "コミット履歴",
    changes_sub: |s| format!("変更 › {s}"),
    nav_v2_title: "ナビゲーションをシンプルにしました",
    nav_v2_body: "Graph・Diff・タイムラインは「変更」にまとまり、コラボは「対応待ち」になりました。⌘1–⌘4 はサイドバーの順番です。",
};

pub const ZH: Common = Common {
    cancel: "取消",

    just_now: "刚刚",
    minutes_ago: |n| format!("{n} 分钟前"),
    hours_ago: |n| format!("{n} 小时前"),
    days_ago: |n| format!("{n} 天前"),

    tab_graph: "提交历史",
    tab_diff: "对比",
    tab_timeline: "AI 改动",
    tab_ai: "AI",
    tab_current: "当前 worktree",
    layout_hint: "工作台合进了左边的列表和每个 worktree 的开始页;没提交的改动和 AI 每一轮在右边「改动」(⌃⇧G)。",
    tab_network: "待处理",

    tip_working: "AI · 思考中",
    tip_tool: "AI · 执行中",
    tip_waiting: "AI · 等你回应",
    tip_error: "AI · 中途停了",
    tip_idle: "AI · 开着,空闲",
    tip_term_only: "终端开着(没在跑 claude)",
    mr_open: "未合并",
    mr_merged: "已合并",
    mr_closed: "已关闭",
    mr_click: "点击在浏览器打开",
    lines_tip: |n, new, lines| { let nf = if new > 0 { format!("(其中 {new} 个新文件)") } else { String::new() }; if lines.is_empty() { format!("{n} 个文件没提交{nf}") } else { format!("{n} 个文件没提交{nf} · {lines} 行") } },
    files_short: |n| format!("{n} 个文件"),

    pending_conflicts: |op, n| format!("{op} 冲突:{n} 个文件,请在编辑器中解决"),
    pending_resolved: |op| format!("{op} 进行中:冲突已解决,可继续"),
    tab_changes: "提交历史",
    changes_sub: |s| format!("改动 › {s}"),
    nav_v2_title: "导航变简单了",
    nav_v2_body: "Graph、Diff、时间线合到了「改动」里;协作改叫「待处理」。⌘1–⌘4 对应侧栏顺序。",
};

impl Common {
    /// Unix 时间戳 → 「5 分钟前」这类相对时间。
    pub fn relative_time(&self, ts: i64) -> String {
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(ts);
        let diff = (now - ts).max(0);
        if diff < 60 {
            self.just_now.to_string()
        } else if diff < 3600 {
            (self.minutes_ago)(diff / 60)
        } else if diff < 86400 {
            (self.hours_ago)(diff / 3600)
        } else {
            (self.days_ago)(diff / 86400)
        }
    }
}
