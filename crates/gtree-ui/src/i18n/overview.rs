//! 工作台:worktree 卡片、右键 Git 菜单、未提交改动面板、跨 worktree 文件重叠警告。

pub struct Overview {
    pub reading_repo: &'static str,
    pub worktree_count: fn(usize) -> String,
    /// 卡片列表底部:折叠着的 AI 临时 worktree
    pub ai_temp_show: fn(usize) -> String,
    pub ai_temp_hide: &'static str,
    pub unpushed: fn(usize) -> String,
    pub to_pull: fn(usize) -> String,
    pub terminal: &'static str,
    // 工作台列表(按紧急度分组的单行)
    /// 「需要你」分组标题
    pub group_needs_you: &'static str,
    /// 其余的分组标题
    pub group_others: &'static str,
    /// 折叠起来的干净、空闲 worktree
    pub folded: fn(usize) -> String,
    pub fold: &'static str,
    /// 主工作树的小标记
    pub main_tag: &'static str,
    /// 已合并进主分支(还有改动、或正选中着才会露出来)
    pub merged_cleanup: &'static str,
    /// 未提交的改动数(行内)
    pub changes_n: fn(usize) -> String,
    /// 和别的 worktree 同时在改:(对方名字, 另外还有几个, 文件数)
    pub same_files: fn(&str, usize, usize) -> String,
    /// claude 答完了、轮到你说话(不是卡住,不用红色)
    pub your_turn: &'static str,
    /// 行右上角的状态词:卡在合并冲突 / 等你授权 / 出错了 / AI 在干活
    pub st_conflict: &'static str,
    pub st_waiting: &'static str,
    pub st_error: &'static str,
    pub st_busy: &'static str,
    /// 同改(行内短写,详情在悬停提示)
    pub same_files_short: fn(usize) -> String,
    /// 悬停操作「用编辑器打开」的提示
    pub open_in_editor: &'static str,
    /// 悬停操作「创建 MR」的提示
    pub open_mr: &'static str,
    /// HEAD 游离(没检出分支)时代替分支名
    pub no_branch: &'static str,
    pub detached_tip: fn(&str) -> String,
    /// 顶部计数
    pub count_waiting: fn(usize) -> String,
    pub count_your_turn: fn(usize) -> String,
    pub count_same_files: fn(usize) -> String,
    pub count_dirty: fn(usize) -> String,
    /// 同时在改的文件列表(点行内「同改」展开)的标题
    pub same_files_title: fn(usize) -> String,

    // 卡片右键菜单
    pub m_push_sub: &'static str,
    pub m_pull: &'static str,
    pub m_pull_rebase: &'static str,
    pub m_push: &'static str,
    pub m_push_force: &'static str,
    pub m_create_mr: &'static str,
    pub m_commit_all: &'static str,
    pub m_amend: &'static str,
    pub m_rebase: &'static str,
    pub m_switch_branch: &'static str,
    pub m_new_branch: &'static str,
    pub m_new_worktree: &'static str,
    pub m_discard: &'static str,
    pub m_remove_worktree: &'static str,

    // 未提交改动面板
    /// 右面板「改动」上半的小标题(不带 worktree 名,面板本来就是这条线的)
    pub changes_heading: &'static str,
    /// 工作区干净时小标题行尾的灰字
    pub clean_short: &'static str,
    /// 「⋯」菜单的悬停说明
    pub more_actions: &'static str,
    pub stage_all: &'static str,
    pub unstage_all: &'static str,
    pub discard_all: &'static str,
    pub refreshing: &'static str,
    pub working_tree_clean: &'static str,
    pub staged: &'static str,
    pub changes: &'static str,
    pub commit_staged: fn(usize) -> String,
    /// 提交进行中(按钮原地显示)
    pub committing: &'static str,

    // 文件重叠
    pub collapse: &'static str,
    pub side_dirty: &'static str,
    pub side_committed: &'static str,
    pub compare: &'static str,
    pub more_hidden: fn(usize) -> String,
    /// 列举多个 worktree 名字时的分隔符
    pub list_sep: &'static str,
    // gtree-core `OverlapKind`
    pub kind_dirty_dirty: &'static str,
    pub kind_dirty_committed: &'static str,
    pub kind_committed_committed: &'static str,
}

pub const EN: Overview = Overview {
    reading_repo: "Reading repository…",
    worktree_count: |n| if n == 1 { "1 worktree".into() } else { format!("{n} worktrees") },
    ai_temp_show: |n| format!("{n} more temporary workspaces created by AI · Show"),
    ai_temp_hide: "Hide AI temporary workspaces",
    unpushed: |n| if n == 1 { "1 commit not pushed".into() } else { format!("{n} commits not pushed") },
    to_pull: |n| if n == 1 { "1 commit to pull".into() } else { format!("{n} commits to pull") },
    terminal: "Open AI terminal",
    group_needs_you: "Needs you",
    group_others: "Others",
    folded: |n| format!("▸ {n} more (no changes or merged)"),
    fold: "▾ Hide",
    main_tag: "main worktree",
    merged_cleanup: "Merged",
    changes_n: |n| format!("{n} uncommitted"),
    same_files: |who, more, n| {
        let who = if more > 0 { format!("{who} and {more} more") } else { who.to_string() };
        if n == 1 { format!("{who} is also editing this file") } else { format!("{who} is also editing these {n} files") }
    },
    your_turn: "Awaiting your reply",
    st_conflict: "Merge conflict",
    st_waiting: "Needs approval",
    st_error: "Stopped",
    st_busy: "AI working",
    same_files_short: |n| if n == 1 { "1 file also edited elsewhere".into() } else { format!("{n} files also edited elsewhere") },
    open_in_editor: "Open in editor",
    open_mr: "Create merge request",
    no_branch: "No branch",
    detached_tip: |c| format!("Not on any branch — checked out at commit {c}"),
    count_waiting: |n| format!("{n} need you"),
    count_your_turn: |n| format!("{n} awaiting your reply"),
    count_same_files: |n| format!("{n} editing the same files"),
    count_dirty: |n| format!("{n} uncommitted"),
    same_files_title: |n| if n == 1 { "1 file also edited elsewhere".into() } else { format!("{n} files also edited elsewhere") },
    m_push_sub: "Push…",
    m_pull: "Pull",
    m_pull_rebase: "Pull --rebase",
    m_push: "Push (sets upstream for new branches)",
    m_push_force: "Force Push (force-with-lease)",
    m_create_mr: "Create Merge Request (current branch → main)",
    m_commit_all: "Commit (stage all)",
    m_amend: "Amend Last Commit…",
    m_rebase: "Rebase Current Branch…",
    m_switch_branch: "Switch Branch…",
    m_new_branch: "New Branch…",
    m_new_worktree: "New Worktree…",
    m_discard: "Discard Uncommitted Changes…",
    m_remove_worktree: "Remove Worktree…",

    changes_heading: "Uncommitted",
    clean_short: "Clean",
    more_actions: "More",
    stage_all: "Stage all",
    unstage_all: "Unstage all",
    discard_all: "Discard all",
    refreshing: "Refreshing…",
    working_tree_clean: "Working tree clean",
    staged: "Staged",
    changes: "Changes",
    commit_staged: |n| format!("Commit staged ({n})"),
    committing: "Committing…",

    collapse: "Collapse",
    side_dirty: "uncommitted",
    side_committed: "committed",
    compare: "Compare",
    more_hidden: |n| format!("… {n} more not shown"),
    list_sep: ", ",
    kind_dirty_dirty: "neither has committed",
    kind_dirty_committed: "one has committed, one hasn't",
    kind_committed_committed: "both have committed",
};

pub const JA: Overview = Overview {
    reading_repo: "リポジトリを読み込み中…",
    worktree_count: |n| format!("{n} 個の worktree"),
    ai_temp_show: |n| format!("ほかに AI が作った一時ワークスペースが {n} 個 · 表示"),
    ai_temp_hide: "AI の一時ワークスペースを隠す",
    unpushed: |n| format!("未プッシュのコミット {n} 件"),
    to_pull: |n| format!("プル待ちのコミット {n} 件"),
    terminal: "AI ターミナルを開く",
    group_needs_you: "対応が必要",
    group_others: "その他",
    folded: |n| format!("▸ ほか {n} 個(変更なし・マージ済み)"),
    fold: "▾ 閉じる",
    main_tag: "メイン",
    merged_cleanup: "マージ済み",
    changes_n: |n| format!("未コミット {n} 件"),
    same_files: |who, more, n| {
        let who = if more > 0 { format!("{who} ほか {more} 個") } else { who.to_string() };
        format!("{who} でもこの {n} 件のファイルを変更中")
    },
    your_turn: "返信待ち",
    st_conflict: "コンフリクト",
    st_waiting: "承認待ち",
    st_error: "途中停止",
    st_busy: "AI 作業中",
    same_files_short: |n| format!("{n} 件のファイルを他でも変更中"),
    open_in_editor: "エディタで開く",
    open_mr: "マージリクエストを作成",
    no_branch: "ブランチなし",
    detached_tip: |c| format!("どのブランチにもいません(コミット {c} の状態)"),
    count_waiting: |n| format!("{n} 個が対応待ち"),
    count_your_turn: |n| format!("{n} 個が返信待ち"),
    count_same_files: |n| format!("{n} 個が同じファイルを変更中"),
    count_dirty: |n| format!("{n} 個が未コミット"),
    same_files_title: |n| format!("他でも変更中のファイル {n} 件"),
    m_push_sub: "プッシュ…",
    m_pull: "プル",
    m_pull_rebase: "プル (--rebase)",
    m_push: "プッシュ(新規ブランチは自動で -u)",
    m_push_force: "強制プッシュ (force-with-lease)",
    m_create_mr: "マージリクエストを作成(現在のブランチ → メイン)",
    m_commit_all: "コミット(すべてステージ)",
    m_amend: "直前のコミットを修正…",
    m_rebase: "現在のブランチをリベース…",
    m_switch_branch: "ブランチを切り替え…",
    m_new_branch: "新規ブランチ…",
    m_new_worktree: "新規 worktree…",
    m_discard: "未コミットの変更を破棄…",
    m_remove_worktree: "worktree を削除…",

    changes_heading: "未コミットの変更",
    clean_short: "変更なし",
    more_actions: "その他",
    stage_all: "すべてステージ",
    unstage_all: "すべて解除",
    discard_all: "すべて破棄",
    refreshing: "更新中…",
    working_tree_clean: "ワーキングツリーはクリーンです",
    staged: "ステージ済み",
    changes: "変更",
    commit_staged: |n| format!("ステージ済みをコミット({n})"),
    committing: "コミット中…",

    collapse: "閉じる",
    side_dirty: "未コミット",
    side_committed: "コミット済み",
    compare: "比較を見る",
    more_hidden: |n| format!("… ほか {n} 件は非表示"),
    list_sep: "、",
    kind_dirty_dirty: "どちらも未コミット",
    kind_dirty_committed: "片方はコミット済み、片方は未コミット",
    kind_committed_committed: "どちらもコミット済み",
};

pub const ZH: Overview = Overview {
    reading_repo: "正在读取仓库…",
    worktree_count: |n| format!("{n} 个 worktree"),
    ai_temp_show: |n| format!("另有 {n} 个 AI 建的临时工作区 · 显示"),
    ai_temp_hide: "收起 AI 临时工作区",
    unpushed: |n| format!("{n} 个提交未推送"),
    to_pull: |n| format!("{n} 个提交待拉取"),
    terminal: "打开 AI 终端",
    group_needs_you: "需要你",
    group_others: "其他",
    folded: |n| format!("▸ 另有 {n} 个(无改动或已合并)"),
    fold: "▾ 收起",
    main_tag: "主工作区",
    merged_cleanup: "已合并",
    changes_n: |n| format!("{n} 个文件未提交"),
    same_files: |who, more, n| {
        let who = if more > 0 { format!("{who} 等 {} 个 worktree", more + 1) } else { who.to_string() };
        format!("{who} 也在改这 {n} 个文件")
    },
    your_turn: "等你回复",
    st_conflict: "合并冲突",
    st_waiting: "等你授权",
    st_error: "中途停了",
    st_busy: "AI 在干活",
    same_files_short: |n| format!("{n} 个文件别处也在改"),
    open_in_editor: "用编辑器打开",
    open_mr: "创建 MR",
    no_branch: "没有分支",
    detached_tip: |c| format!("这个 worktree 没有切到任何分支,停在提交 {c} 上"),
    count_waiting: |n| format!("{n} 个等你处理"),
    count_your_turn: |n| format!("{n} 个等你回复"),
    count_same_files: |n| format!("{n} 个改了同样的文件"),
    count_dirty: |n| format!("{n} 个未提交"),
    same_files_title: |n| format!("{n} 个文件别处也在改"),
    m_push_sub: "Push…",
    m_pull: "Pull",
    m_pull_rebase: "Pull --rebase",
    m_push: "Push(新分支自动 -u)",
    m_push_force: "强制推送 (force-with-lease)",
    m_create_mr: "创建 Merge Request(当前分支 → 主分支)",
    m_commit_all: "Commit(暂存全部)",
    m_amend: "Amend 上次提交…",
    m_rebase: "Rebase 当前分支…",
    m_switch_branch: "切换分支…",
    m_new_branch: "新建分支…",
    m_new_worktree: "新建 worktree…",
    m_discard: "丢弃未提交改动…",
    m_remove_worktree: "删除 worktree…",

    changes_heading: "未提交改动",
    clean_short: "干净",
    more_actions: "更多",
    stage_all: "全部暂存",
    unstage_all: "全部取消",
    discard_all: "全部丢弃",
    refreshing: "刷新中…",
    working_tree_clean: "工作区干净",
    staged: "暂存区",
    changes: "更改",
    commit_staged: |n| format!("提交已暂存({n})"),
    committing: "正在提交…",

    collapse: "收起",
    side_dirty: "未提交",
    side_committed: "已提交",
    compare: "查看对比",
    more_hidden: |n| format!("… 还有 {n} 条未显示"),
    list_sep: "、",
    kind_dirty_dirty: "两边都没提交",
    kind_dirty_committed: "一边已提交、一边还没提交",
    kind_committed_committed: "两边都已提交",
};

impl Overview {
    /// gtree-core `OverlapKind::label()` 是中文的;界面上走这里。
    pub fn overlap_kind(&self, k: gtree_core::OverlapKind) -> &'static str {
        use gtree_core::OverlapKind as K;
        match k {
            K::DirtyDirty => self.kind_dirty_dirty,
            K::DirtyCommitted => self.kind_dirty_committed,
            K::CommittedCommitted => self.kind_committed_committed,
        }
    }
}
