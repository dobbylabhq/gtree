//! 底部状态栏、主区顶部工具条。

pub struct Status {
    pub loading: &'static str,
    pub fetching: &'static str,
    pub fetch: &'static str,
    pub last_updated: fn(&str) -> String,
    pub abort: &'static str,
    pub resolved_continue: &'static str,
    pub open_editor_to_resolve: &'static str,
    pub continue_: &'static str,
    pub expand_files_panel: &'static str,
    pub collapse_files_panel: &'static str,
    pub dirty: &'static str,
    pub clean: &'static str,
    /// 状态栏:有手机连着
    pub phone_connected: &'static str,
    pub relay_on: &'static str,
    pub relay_off: &'static str,
    /// 当前 worktree 上开在别处(别的终端 / 别的 gtree 窗口)的 AI:(在哪, 几个)
    pub ai_elsewhere: fn(&str, usize) -> String,
    pub other_gtree: &'static str,
    pub other_terminal: &'static str,
    /// 浮层里还没提问过的会话的标题
    pub no_prompt: &'static str,
    pub pid: fn(u32) -> String,
    /// 浮层行尾:打开那段对话的回放
    pub view_transcript: &'static str,
}

pub const EN: Status = Status {
    loading: "Loading…",
    fetching: "Fetching…",
    fetch: "Fetch",
    last_updated: |ago| format!("Updated {ago}"),
    abort: "Abort",
    resolved_continue: "Resolved, continue",
    open_editor_to_resolve: "Resolve in editor",
    continue_: "Continue",
    expand_files_panel: "Show files & changes ⌥⌘B",
    collapse_files_panel: "Hide files & changes ⌥⌘B",
    dirty: "Uncommitted changes",
    clean: "No changes",
    phone_connected: "Phone connected",
    relay_on: "Relay connected",
    relay_off: "Relay offline",
    ai_elsewhere: |at, n| format!("{n} AI open in {at}"),
    other_gtree: "another gtree window",
    other_terminal: "another terminal",
    no_prompt: "(no question yet)",
    pid: |p| format!("PID {p}"),
    view_transcript: "View conversation",
};

pub const JA: Status = Status {
    loading: "読み込み中…",
    fetching: "フェッチ中…",
    fetch: "フェッチ",
    last_updated: |ago| format!("最終更新 {ago}"),
    abort: "中止",
    resolved_continue: "解決済み、続行",
    open_editor_to_resolve: "エディタで解決",
    continue_: "続行",
    expand_files_panel: "ファイルと変更を表示 ⌥⌘B",
    collapse_files_panel: "ファイルと変更を隠す ⌥⌘B",
    dirty: "未コミットの変更あり",
    clean: "変更なし",
    phone_connected: "スマホ接続中",
    relay_on: "中継に接続済み",
    relay_off: "中継に未接続",
    ai_elsewhere: |at, n| format!("{at}{}で AI が {n} 件開いています", cjk_gap(at)),
    other_gtree: "別の gtree ウィンドウ",
    other_terminal: "別のターミナル",
    no_prompt: "(まだ質問なし)",
    pid: |p| format!("プロセス {p}"),
    view_transcript: "会話を見る",
};

pub const ZH: Status = Status {
    loading: "加载中…",
    fetching: "拉取中…",
    fetch: "拉取",
    last_updated: |ago| format!("上次更新 {ago}"),
    abort: "中止",
    resolved_continue: "已解决,继续",
    open_editor_to_resolve: "打开编辑器解决",
    continue_: "继续",
    expand_files_panel: "显示文件和改动 ⌥⌘B",
    collapse_files_panel: "收起文件和改动 ⌥⌘B",
    dirty: "有未提交改动",
    clean: "无改动",
    phone_connected: "手机已连接",
    relay_on: "中继已连接",
    relay_off: "中继未连上",
    ai_elsewhere: |at, n| format!("{at}{}里开着 {n} 个 AI", cjk_gap(at)),
    other_gtree: "另一个 gtree 窗口",
    other_terminal: "别的终端",
    no_prompt: "(还没提问)",
    pid: |p| format!("进程 {p}"),
    view_transcript: "看对话",
};

/// 拉丁文名字(`iTerm`)后面接中日文时空一格,汉字结尾的(「别的终端」)不空。
fn cjk_gap(s: &str) -> &'static str {
    if s.ends_with(|c: char| c.is_ascii_alphanumeric()) { " " } else { "" }
}
