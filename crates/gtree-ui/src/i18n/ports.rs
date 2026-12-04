//! 左下角「端口」:各项目开着哪些端口、还有没有人在用、停掉没人用的。文案由产品子 agent 定稿。

pub struct Ports {
    /// 入口的悬停说明
    pub entry_tip: &'static str,
    /// 有没人在用的端口时入口的悬停说明:(个数)
    pub entry_tip_unused: fn(usize) -> String,
    pub title: &'static str,
    /// 分组:AI 会话临时目录里的(行里的位置写这个)
    pub scratch: &'static str,
    pub outside: &'static str,
    pub other_apps: fn(usize) -> String,
    // 状态
    pub ai_using: &'static str,
    /// 在 gtree 的某个终端标签里:(标签名)
    pub in_tab: fn(&str) -> String,
    /// 标签没有话题时的名字:(第几个)
    pub terminal_n: fn(usize) -> String,
    pub other_terminal: &'static str,
    pub terminal_closed: &'static str,
    pub worktree_removed: &'static str,
    pub no_ai_here: &'static str,
    /// 开了多久:(秒)
    pub started: fn(u64) -> String,
    pub lan: &'static str,
    // 按钮
    pub stop: &'static str,
    pub stop_unused: fn(usize) -> String,
    pub open_browser: &'static str,
    pub show_terminal: &'static str,
    // 确认
    pub confirm_ai_title: fn(u16) -> String,
    pub confirm_ai_detail: &'static str,
    pub confirm_other_title: fn(u16) -> String,
    pub confirm_other_detail: &'static str,
    /// 「在你的终端里」「不在项目里」的停止确认
    pub confirm_plain_title: fn(u16) -> String,
    pub confirm_plain_detail: &'static str,
    pub confirm_all_title: fn(usize) -> String,
    pub stop_anyway: &'static str,
    // 结果
    pub stopped: fn(u16) -> String,
    pub stop_failed: fn(u16) -> String,
    pub restarted: fn(u16) -> String,
    pub changed: fn(u16) -> String,
    pub empty: &'static str,
    pub scanning: &'static str,
    // 终端块上的端口小标签 + 右面板「端口」页
    /// 终端块右上角小标签的悬停说明:(个数)
    pub chip_tip: fn(usize) -> String,
    /// 右面板标签名
    pub panel_tab: &'static str,
    pub panel_tip: &'static str,
    /// 这条线上不是从某个终端标签里开的端口(分组标题)
    pub panel_other: &'static str,
    pub panel_empty: &'static str,
}

fn ago_zh(s: u64) -> String {
    match s {
        0..=3599 => format!("{} 分钟前开的", (s / 60).max(1)),
        3600..=86_399 => format!("{} 小时前开的", s / 3600),
        _ => format!("{} 天前开的", s / 86_400),
    }
}
fn ago_en(s: u64) -> String {
    let (n, u) = match s {
        0..=3599 => ((s / 60).max(1), "minute"),
        3600..=86_399 => (s / 3600, "hour"),
        _ => (s / 86_400, "day"),
    };
    format!("Started {n} {u}{} ago", if n == 1 { "" } else { "s" })
}
fn ago_ja(s: u64) -> String {
    match s {
        0..=3599 => format!("{} 分前に起動", (s / 60).max(1)),
        3600..=86_399 => format!("{} 時間前に起動", s / 3600),
        _ => format!("{} 日前に起動", s / 86_400),
    }
}

pub const EN: Ports = Ports {
    entry_tip: "Open ports",
    entry_tip_unused: |n| format!("Open ports · {n} not in use"),
    title: "Ports",
    scratch: "AI scratch worktree",
    outside: "Outside your projects",
    other_apps: |n| format!("Other apps · {n}"),
    ai_using: "In use by AI",
    in_tab: |t| format!("In “{t}”"),
    terminal_n: |n| format!("Terminal {n}"),
    other_terminal: "In another terminal",
    terminal_closed: "Its terminal was closed",
    worktree_removed: "Its worktree was removed",
    no_ai_here: "No AI on this worktree now",
    started: ago_en,
    lan: "Reachable on your network",
    stop: "Stop",
    stop_unused: |n| format!("Stop unused ({n})"),
    open_browser: "Open in browser",
    show_terminal: "Show terminal",
    confirm_ai_title: |p| format!("The AI may still be using :{p}"),
    confirm_ai_detail: "The AI on this worktree is working. Anything it has open on this port will stop loading.",
    confirm_other_title: |p| format!("Stop :{p}?"),
    confirm_other_detail: "It's running in another terminal window, and that command will stop too.",
    confirm_plain_title: |p| format!("Stop :{p}?"),
    confirm_plain_detail: "The command that opened it will stop too.",
    confirm_all_title: |n| format!("Stop {n} unused ports?"),
    stop_anyway: "Stop anyway",
    stopped: |p| format!("Stopped :{p}"),
    stop_failed: |p| format!("Couldn't stop :{p}. You may need to stop it yourself."),
    restarted: |p| format!("Stopped :{p}, but something started it again"),
    changed: |p| format!(":{p} has already changed. The list is refreshed."),
    empty: "No open ports in your projects",
    scanning: "Checking…",
    chip_tip: |n| format!("{n} port{} opened in this terminal. Click to see them on the right", if n == 1 { "" } else { "s" }),
    panel_tab: "Ports",
    panel_tip: "Ports opened on this worktree, grouped by terminal",
    panel_other: "Not from a terminal here",
    panel_empty: "No open ports on this worktree",
};

pub const JA: Ports = Ports {
    entry_tip: "使用中のポート",
    entry_tip_unused: |n| format!("使用中のポート · {n} 件が未使用"),
    title: "ポート",
    scratch: "AI の一時ワークツリー",
    outside: "プロジェクト外",
    other_apps: |n| format!("その他のアプリ · {n}"),
    ai_using: "AI が使用中",
    in_tab: |t| format!("「{t}」で実行中"),
    terminal_n: |n| format!("ターミナル {n}"),
    other_terminal: "別のターミナルで実行中",
    terminal_closed: "起動元のターミナルは閉じられています",
    worktree_removed: "ワークツリーは削除済みです",
    no_ai_here: "このワークツリーで AI は動いていません",
    started: ago_ja,
    lan: "LAN から接続可能",
    stop: "停止",
    stop_unused: |n| format!("未使用をすべて停止（{n}）"),
    open_browser: "ブラウザで開く",
    show_terminal: "ターミナルを表示",
    confirm_ai_title: |p| format!("AI がまだ :{p} を使っているかもしれません"),
    confirm_ai_detail: "このワークツリーでは AI が作業中です。停止すると、AI が開いているページにつながらなくなります。",
    confirm_other_title: |p| format!(":{p} を停止しますか？"),
    confirm_other_detail: "別のターミナルで実行中のため、そのコマンドも止まります。",
    confirm_plain_title: |p| format!(":{p} を停止しますか？"),
    confirm_plain_detail: "起動したコマンドも止まります。",
    confirm_all_title: |n| format!("未使用のポート {n} 件を停止しますか？"),
    stop_anyway: "停止する",
    stopped: |p| format!(":{p} を停止しました"),
    stop_failed: |p| format!(":{p} を停止できませんでした。手動で止めてください。"),
    restarted: |p| format!(":{p} を停止しましたが、再び起動されました"),
    changed: |p| format!(":{p} の状態が変わっていたため、一覧を更新しました"),
    empty: "プロジェクトで使用中のポートはありません",
    scanning: "確認中…",
    chip_tip: |n| format!("このターミナルで開いたポート {n} 件。クリックで右側に表示"),
    panel_tab: "ポート",
    panel_tip: "このワークツリーで開いているポート（ターミナルごと）",
    panel_other: "ここのターミナル以外で起動",
    panel_empty: "このワークツリーで開いているポートはありません",
};

pub const ZH: Ports = Ports {
    entry_tip: "开着的端口",
    entry_tip_unused: |n| format!("开着的端口 · {n} 个没人在用"),
    title: "端口",
    scratch: "AI 临时工作区",
    outside: "不在项目里",
    other_apps: |n| format!("其他应用 · {n}"),
    ai_using: "AI 在用",
    in_tab: |t| format!("在「{t}」里"),
    terminal_n: |n| format!("终端 {n}"),
    other_terminal: "在别的终端里",
    terminal_closed: "开它的终端已经关了",
    worktree_removed: "那条线已经删了",
    no_ai_here: "这条线现在没有 AI",
    started: ago_zh,
    lan: "局域网能访问",
    stop: "停止",
    stop_unused: |n| format!("停止没人在用的（{n}）"),
    open_browser: "在浏览器打开",
    show_terminal: "去终端",
    confirm_ai_title: |p| format!("AI 可能还在用 :{p}"),
    confirm_ai_detail: "这条线上的 AI 正在干活，停止后它打开的页面会连不上。",
    confirm_other_title: |p| format!("停止 :{p}？"),
    confirm_other_detail: "它开在别的终端窗口里，那边的命令会跟着停止。",
    confirm_plain_title: |p| format!("停止 :{p}？"),
    confirm_plain_detail: "开它的那条命令会跟着停止。",
    confirm_all_title: |n| format!("停止 {n} 个没人在用的端口？"),
    stop_anyway: "仍然停止",
    stopped: |p| format!("已停止 :{p}"),
    stop_failed: |p| format!(":{p} 停不下来，可能要你手动处理"),
    restarted: |p| format!(":{p} 停了，但又被重新开起来了"),
    changed: |p| format!(":{p} 的情况已经变了，列表已刷新"),
    empty: "项目里没有开着的端口",
    scanning: "正在查看…",
    chip_tip: |n| format!("这个终端里开了 {n} 个端口，点开在右边看"),
    panel_tab: "端口",
    panel_tip: "这条线开着的端口，按终端分组",
    panel_other: "不是这里的终端开的",
    panel_empty: "这条线没有开着的端口",
};
