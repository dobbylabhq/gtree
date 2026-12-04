use gpui::*;
use gtree_core::{BranchInfo, CommitNode, Repository, WorktreeInfo};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;


/// 活跃 workspace 自动拉取远程的间隔(类似 GitKraken 打开即拉取)。
const AUTO_FETCH_SECS: u64 = 180;
/// 「队友」单独的刷新间隔(窗口在前台时):只拉队友的进度,不拉代码,很轻
const TEAM_POLL_SECS: u64 = 30;
/// 自己改了文件后停顿这么久再推(连续保存只推一次)
const TEAM_PUBLISH_DEBOUNCE: Duration = Duration::from_secs(10);

/// 提交图每页加载的提交条数(滚到底部递增)。
const GRAPH_PAGE: usize = 200;

/// 计算 .git 关键文件的 mtime 签名(取最大 mtime,纳秒)。
/// 这些路径在任意 worktree 的 commit / checkout / stage / branch 操作后都会更新,
/// 因此签名变化即代表本地 git 状态可能已变。只 stat 少量已知路径,开销极小。
fn git_dir_signature(root: &std::path::Path) -> u128 {
    use std::time::UNIX_EPOCH;
    let git = root.join(".git");
    // 关键文件 / 目录:索引、HEAD、分支与远程 ref 目录、reflog、packed-refs、各 worktree 私有目录
    let mut candidates = vec![
        git.join("index"),
        git.join("HEAD"),
        git.join("ORIG_HEAD"),
        git.join("packed-refs"),
        git.join("refs/heads"),
        git.join("refs/remotes"),
        git.join("refs/tags"),
        git.join("logs/HEAD"),
        git.join("logs/refs"),
        git.join("worktrees"),
    ];
    // linked worktree 的 git 操作写在各自私有 gitdir(.git/worktrees/<name>/),
    // 不触主 .git 的 index/HEAD —— 必须逐个枚举,否则在 worktree 里
    // add / commit / pull / 解决冲突后界面永不刷新。logs/HEAD 覆盖该 worktree
    // 的一切 commit/checkout/pull/rebase;index 覆盖 stage;MERGE_HEAD/rebase-*
    // 覆盖冲突状态的进入与退出。
    if let Ok(entries) = std::fs::read_dir(git.join("worktrees")) {
        for e in entries.flatten() {
            let d = e.path();
            for f in [
                "index",
                "HEAD",
                "logs/HEAD",
                "MERGE_HEAD",
                "CHERRY_PICK_HEAD",
                "rebase-merge",
                "rebase-apply",
            ] {
                candidates.push(d.join(f));
            }
        }
    }
    let mut max: u128 = 0;
    for p in candidates {
        if let Ok(meta) = std::fs::metadata(&p) {
            if let Ok(m) = meta.modified() {
                if let Ok(d) = m.duration_since(UNIX_EPOCH) {
                    max = max.max(d.as_nanos());
                }
            }
        }
    }
    max
}

/// 仅针对分支 ref 的 mtime 签名(refs/heads + refs/remotes + packed-refs)。
/// 「已合并」试合并只依赖各分支 tip,与 index / 工作区无关;用它做缓存键,
/// 普通 stage / 改文件(refs 不变)时跳过逐分支 `git merge-tree`。
fn refs_signature(root: &std::path::Path) -> u128 {
    use std::time::UNIX_EPOCH;
    let git = root.join(".git");
    let mut max: u128 = 0;
    for p in [
        git.join("refs/heads"),
        git.join("refs/remotes"),
        git.join("packed-refs"),
    ] {
        if let Ok(meta) = std::fs::metadata(&p) {
            if let Ok(m) = meta.modified() {
                if let Ok(d) = m.duration_since(UNIX_EPOCH) {
                    max = max.max(d.as_nanos());
                }
            }
        }
    }
    max
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GitOp {
    Push,
    PushForce,
    PushBranch,
    PushTag,
    Pull,
    PullRebase,
    Fetch,
    /// push 源分支并打开托管平台「新建 MR/PR」页面(arg = 源分支,空 = 当前分支)
    CreateMr,
    Rebase,
    Merge,
    CherryPick,
    Commit,
    /// 只提交暂存区(工作台改动面板,message 由面板输入直接传入)
    CommitStaged,
    Amend,
    Discard,
    /// 丢弃单个文件的未提交改动(arg = 路径):已跟踪恢复到 HEAD,未跟踪删除
    DiscardFile,
    ResetSoft,
    ResetMixed,
    ResetHard,
    BranchNew,
    BranchSwitch,
    BranchDelete,
    WorktreeAdd,
    WorktreeRemove,
    StashPush,
    StashApply,
    StashPop,
    StashDrop,
    Revert,
    CreateBranchAt,
    AddTag,
    BranchDeleteRemote,
    BranchDeleteBoth,
    TagDelete,
    TagDeleteRemote,
    TagDeleteBoth,
    // ── 进行中操作(冲突)的中止 / 继续 ──
    MergeAbort,
    MergeContinue,
    RebaseAbort,
    RebaseContinue,
    CherryPickAbort,
    CherryPickContinue,
    /// 把普通文件夹变成 git 仓库(`git init`)
    Init,
    // ── 未提交改动 diff 里按块(hunk)操作:要操作的那一块放在 `RootView::hunk_pending`,不走 arg ──
    StageHunk,
    UnstageHunk,
    /// 撤销未暂存的一块(不可逆,二次确认;arg 只用来在确认框里写「哪个文件第几行」)
    DiscardHunk,
}

impl GitOp {
    /// 操作名(按界面语言,见 `i18n/workspace.rs`)。
    pub fn label(&self) -> &'static str {
        (crate::i18n::t().workspace.op_label)(*self)
    }

    /// 是否需要文本输入(决定是否弹输入框)。
    pub fn needs_input(&self) -> bool {
        matches!(
            self,
            GitOp::Commit
                | GitOp::Amend
                | GitOp::BranchNew
                | GitOp::WorktreeAdd
                | GitOp::ResetSoft
                | GitOp::ResetMixed
                | GitOp::ResetHard
                | GitOp::CreateBranchAt
                | GitOp::AddTag
        )
    }

    /// 是否需要二次确认(破坏性 / 危险操作)。
    pub fn needs_confirm(&self) -> bool {
        matches!(
            self,
            GitOp::WorktreeRemove
                | GitOp::PushForce
                | GitOp::Merge
                | GitOp::CherryPick
                | GitOp::Discard
                | GitOp::DiscardFile
                | GitOp::DiscardHunk
                | GitOp::ResetSoft
                | GitOp::ResetMixed
                | GitOp::ResetHard
                | GitOp::StashDrop
                | GitOp::Revert
                | GitOp::Rebase
                | GitOp::BranchDelete
                | GitOp::BranchDeleteRemote
                | GitOp::BranchDeleteBoth
                | GitOp::TagDelete
                | GitOp::TagDeleteRemote
                | GitOp::TagDeleteBoth
                | GitOp::MergeAbort
                | GitOp::RebaseAbort
                | GitOp::CherryPickAbort
        )
    }

    /// 是否从分支列表里选(切换/删除/rebase 目标),而非手输。
    /// Merge 不在此列:入口在 Graph 分支标签右键,目标随 RefMenu 直接带入。
    pub fn is_branch_pick(&self) -> bool {
        matches!(
            self,
            GitOp::BranchSwitch | GitOp::BranchDelete | GitOp::Rebase
        )
    }

    /// 输入框提示文案。
    pub fn input_hint(&self) -> &'static str {
        (crate::i18n::t().workspace.op_hint)(*self)
    }

    /// 二次确认弹窗的简短描述(`arg` 为已输入/选择的目标)。
    pub fn confirm_desc(&self, arg: &str) -> String {
        (crate::i18n::t().workspace.op_confirm)(*self, arg)
    }
}

pub struct WorkspaceState {
    pub repo: Option<Repository>,
    /// 是不是 git 仓库。⌘O 也能打开普通文件夹:那时只有一条线(文件夹本身),提交历史页和开始页给「创建 Git 仓库」
    pub is_git: bool,
    /// workspace 根(主仓库目录,稳定;repo_path 会随 worktree 切换变化)
    pub root: PathBuf,
    pub repo_path: PathBuf,
    pub worktrees: Vec<WorktreeInfo>,
    /// 各 worktree 的进行中状态(merge/rebase/cherry-pick 冲突),与 worktrees 对齐
    pub pending: Vec<Option<gtree_core::git_ops::PendingState>>,
    pub branches: Vec<BranchInfo>,
    pub active_worktree: usize,
    /// 跨 worktree 文件重叠(reload 后台顺路计算,按严重度排序)
    pub overlaps: Vec<gtree_core::OverlapEntry>,
    /// 已合并进主分支的引用(本地分支名 + origin/x):Graph chip / 侧边栏打「已合并」标识
    pub merged_refs: std::collections::HashSet<String>,
    /// 各 worktree 分支最新的 MR / PR(走用户本机的 glab / gh 查;没装、没登录就是空的)
    pub mrs: std::collections::HashMap<String, gtree_core::mr::MrInfo>,
    /// 上次查 MR 时的分支集合:worktree 增减、换分支了才重查(文件改动触发的 reload 不查)
    mrs_branches: Vec<String>,
    /// MR 正在查(一次要几秒,防重入)
    mrs_running: bool,
    /// 当前 worktree 的文件树(git 视角:已跟踪 + 未跟踪 + 被忽略的;被忽略的整个目录先只有一行,展开才读)
    pub files: Vec<gtree_core::FileNode>,
    /// 用户展开过的懒目录(被忽略的整目录,如 `node_modules`)。每次重建文件树都按它重读一层插回去
    files_lazy_open: std::collections::HashSet<String>,
    /// 文件树至少建好过一次。空仓库建出来就是空的,不能拿 `files.is_empty()` 判「还在加载」——
    /// 那样骨架条会一直呼吸,整窗按屏幕刷新率重画。
    pub files_loaded: bool,
    /// 折叠起来的目录路径。默认全部展开会在大仓库里一屏几万行,故默认折叠
    /// 顶层以外的目录 —— 但用户手动展开的要记住。
    pub files_collapsed: std::collections::HashSet<String>,
    /// 当前文件(主区域焦点块 / 最近用过的文档块里开着的那个,相对路径):文件树高亮它、「提交历史」读它的。
    /// 内容不在这里 —— 每个打开的文件一份 `FileBuffer`(见 `state/file_buffer.rs`)
    pub file_open: Option<String>,
    /// 用户给项目改的名字(账本里存着);None = 用文件夹名
    pub display_name: Option<String>,
    /// 文件页的「提交历史」开着:换文件时顺手读新文件的
    pub file_history_wanted: bool,
    /// (哪个文件, 动过它的提交,新的在前);读的过程中是 None
    pub file_history: Option<(String, Vec<gtree_core::git_ops::FileCommit>)>,
    /// 各 worktree 上 AI agent(Claude Code)的当前状态,按工作目录索引。
    /// 由 agent 的 hook 经 `gtree agent-event` 写盘,下面的轮询循环顺路读回。
    pub agents: std::collections::HashMap<PathBuf, gtree_core::AgentState>,
    /// 全部会话(不合并)。`agents` 每个 worktree 只留一个代表,状态栏要数「别处还开着几个」得看全的
    pub agent_sessions: Vec<gtree_core::AgentState>,
    /// Commit graph nodes loaded from the repo
    pub graph_nodes: Vec<CommitNode>,
    /// 提交图的逐行图形布局(泳道 + 连线),与 graph_nodes 对齐
    pub graph_rows: Vec<gtree_core::GraphRow>,
    /// 当前已加载的提交条数上限(分页:滚到底部递增)
    pub graph_limit: usize,
    /// 是否还有更多历史可加载(上次加载满额则可能还有)
    pub graph_has_more: bool,
    /// 正在加载下一页(防重入)
    pub graph_loading_more: bool,
    /// 手动勾选的分支(`graph_branch_mode == Manual` 时用;当前分支总会另外加上)
    pub graph_filter_branches: Vec<String>,
    /// 图上画哪些分支:自动挑 / 按勾选 / 全部(按项目记住手动和全部,见 `save_graph_branch_mode`)
    pub graph_branch_mode: GraphBranchMode,
    /// 自动模式这次打开算出来的结果:None = 还没算;Some(None) = 全部画得下;Some(Some(列表)) = 挑了这些。
    /// 同一次打开里不再重算(后台拉到新提交时图不会突然换一批分支),只补上当前分支
    pub graph_auto: Option<Option<Vec<String>>>,
    /// Graph 上显示 agent 泳道(最近 3 天的检查点,见 gtree-net 的 memory)
    pub graph_agent_lanes: bool,
    /// 当前 worktree 的 stash 栈(右侧抽屉用)
    pub stashes: Vec<gtree_core::git_ops::StashEntry>,
    pub stash_loading: bool,
    /// 当前 active worktree 的工作区状态(staged/unstaged/untracked,工作台改动面板用)
    pub status_entries: Vec<gtree_core::git_ops::StatusEntry>,
    pub status_loading: bool,
    /// 当前展开查看改动文件的 commit oid(全)
    pub commit_files_oid: Option<String>,
    /// 该 commit 相对其首个父的改动文件
    pub commit_files: Vec<gtree_core::FileDiff>,
    pub commit_files_loading: bool,
    /// 后台 git 操作进行中（worktree 列表 / 分支 / graph 加载）
    pub loading: bool,
    /// 一次性提示（如打开了非 git 文件夹），显示在状态栏
    pub notice: Option<String>,
    /// 最近打开过的 workspace(MRU,最新在前)
    pub recent: Vec<PathBuf>,

    // ── 自动拉取(仅 active workspace)──
    /// 是否为当前激活的 workspace tab(只有它会定时 fetch)
    pub active: bool,
    /// 自动拉取循环是否已启动(避免重复 spawn)
    auto_fetch_started: bool,
    /// 正在 fetch(状态栏展示「拉取中」)
    pub fetching: bool,
    /// 上次成功拉取远程的时间(unix 秒),状态栏展示「上次更新」
    pub last_fetch_at: Option<i64>,
    /// 队友:见 [`TeamView`];每次拉取后刷新
    pub team: TeamView,
    /// 自己有改动、还没推给队友:最后一次改动的时间(停顿够久再推)
    team_dirty_at: Option<std::time::Instant>,
    /// 正在推 / 拉队友的(防重入)
    team_busy: bool,
    /// 本地 git 变更监听是否已启动
    git_watch_started: bool,
    /// 上次见到的 .git 关键文件 mtime 签名(变化即说明有本地 commit/checkout/stage)
    last_git_sig: u128,
    /// 上次计算「已合并」时的 refs 签名;只在分支 ref 变动时才重跑试合并,
    /// 普通的 stage/工作区改动(refs 不变)直接复用缓存,避免无谓地逐分支起子进程。
    merged_refs_sig: u128,
    /// 「已合并 / 重叠」正在后台算。同一时间只跑一轮:几百个分支的仓库一轮要逐个起
    /// merge-tree,算得比刷新慢;不拦的话自动拉取、文件变化每触发一次就叠一轮,
    /// 实测叠到几十轮并发,系统负载上百,连终端里的 claude 都起不来
    merge_state_running: bool,
    /// 算的期间又有刷新:这轮算完再补一轮(只补一次,不排队)
    merge_state_again: bool,
    /// 工作区文件监听攒下的改动路径:notify 线程往里放(先扔掉 `.git` / 构建产物目录),
    /// 轮询循环每 1.5s 取走一批,按 .gitignore 过滤、按 worktree 归位后只刷新受影响的那几条(见 `fs_filter`)。
    fs_events: Arc<Mutex<FsEvents>>,
    /// 各 worktree 的忽略规则,跨批次复用;`.git` 变了(全量刷新)时清掉
    ignore_cache: Arc<Mutex<gtree_core::fs_filter::IgnoreCache>>,
    /// 重叠检测的中间结果(各 worktree 的未暂存文件、分支间已提交文件),只改了一条时只重读那一条
    overlap_cache: Arc<Mutex<gtree_core::overlap::OverlapCache>>,
    /// 「只刷新受影响 worktree」正在后台跑;期间又来的记进 `light_pending`,跑完补一轮
    light_running: bool,
    light_pending: std::collections::BTreeSet<PathBuf>,
    /// 工作区文件监听句柄。RecommendedWatcher 一旦 drop 监听即停,必须持有。
    _fs_watcher: Option<notify::RecommendedWatcher>,
    /// 除项目根以外另外监听的目录:项目根外面的 linked worktree(根里面的随根一起递归监听)
    fs_watched: Vec<PathBuf>,

    // ── Diff 对比状态 ──
    /// 左/右对比端：rev（分支名 / oid）+ 展示标签
    pub diff_left_rev: String,
    pub diff_left_label: String,
    pub diff_right_rev: String,
    pub diff_right_label: String,
    /// 变更文件列表（含行级 hunk）
    pub diff_files: Vec<gtree_core::FileDiff>,
    /// 两端实际解析到的具体提交短 oid（diff 的真实对象）
    pub diff_left_oid: String,
    pub diff_right_oid: String,
    /// 文件数被截断（差异过大）
    pub diff_truncated: bool,
    /// 当前选中的文件索引
    pub diff_selected: Option<usize>,
    pub diff_loading: bool,
    /// 重算后按路径自动选中的文件(从 Graph 跳转来时定位)
    pub diff_pending_select: Option<String>,
    /// 启动时恢复上次选中的 worktree:worktree 列表是异步读的,读到后再切过去(见 `open_projects`)
    pub pending_worktree: Option<PathBuf>,
    /// 锁定模式:从「查看某 commit / 工作区改动 / 重叠对比」进入时为 true,
    /// 此时 Diff 顶部不显示 base/compare 选择器(直接看 diff),只留「自定义对比」入口;
    /// 手动点 Diff tab 时为 false,显示选择器供自由对比。
    pub diff_locked: bool,
    /// 正在看的是哪个 worktree 的未提交改动(`show_working_diff` 设,看别的对比时为 None)。
    /// 按块暂存在这个目录上做:切了 worktree 也不会打到别的线上
    pub diff_working_dir: Option<PathBuf>,
    /// 这批 diff 是原地刷新出来的(按块 / 按文件暂存之后):内容区不跳回选中文件,对回刷新前的位置
    pub diff_keep_scroll: bool,
    /// 原地刷新完成的次数(按块操作的「进行中」等它变了才收)
    pub diff_refresh_gen: u64,

    // ── 快照时间线(当前 active worktree)──
    pub snapshots: Vec<gtree_core::Snapshot>,
    /// 正在查看的轮次(展示「该轮相对上一轮」的改动)
    pub snap_inspect: usize,
    /// true=查看「当前实时工作区 vs 最近一轮」,false=查看某一轮
    pub snap_inspect_current: bool,
    pub snap_files: Vec<gtree_core::FileDiff>,
    pub snap_selected: Option<usize>,
    pub snap_loading: bool,

    // ── 时间线(当前 active worktree 上 agent 的每一轮,来自账本)──
    // 选中一轮时,它的改动放进上面的 snap_files / snap_selected,复用 Diff 的文件列表与内容
    /// 最近在前
    pub turns: Vec<gtree_net::memory::Turn>,
    pub turn_selected: Option<usize>,
    /// 首次读账本完成前
    pub turns_loading: bool,
    /// 选中那一轮的改动读不出来的原因(检查点已清理等)
    pub turn_error: Option<String>,
    /// 「恢复到这一轮」点过一次,等第二次确认(按下时记下是哪一轮)
    pub turn_restore_armed: Option<i64>,
    /// 改看旧版快照(gtree snapshot 记下的那 5 轮)
    pub timeline_legacy: bool,
    /// 时间线 tab 可见:只有这时才轮询账本
    timeline_active: bool,
    timeline_polling: bool,
    turns_sig: (i64, i64),
}

/// 监听回调攒下的一批改动路径。
#[derive(Default)]
struct FsEvents {
    paths: std::collections::HashSet<PathBuf>,
    /// 一批里攒得太多(装依赖、解压之类):不逐个判了,所有 worktree 都轻量刷一遍
    overflow: bool,
}

/// 一批最多攒这么多条不同路径,再多就算 overflow
const FS_EVENTS_MAX: usize = 20_000;

/// 拿刷新后的那条 worktree 只更新「未提交改动」那几项。HEAD、分支、ahead/behind 留着列表里的 ——
/// 轻量刷新期间要是跑完了一次全量刷新,那边的才是新的。
fn patch_changes(dst: &mut WorktreeInfo, src: &WorktreeInfo) {
    dst.is_dirty = src.is_dirty;
    dst.change_count = src.change_count;
    dst.lines_added = src.lines_added;
    dst.lines_removed = src.lines_removed;
    dst.new_files = src.new_files;
    dst.changed_files = src.changed_files;
}

/// diff 列表里有几个文件:按路径去重。未提交改动里部分暂存的文件有两条(已暂存 / 未暂存),只算一个;
/// 「未提交改动 N」标签、改动列表头「N 个文件」都用它,别各数各的(数条目会多算)。
/// 改名在 diff 里拆成「删旧 + 增新」(`--no-renames`),按两个路径算。
pub fn diff_file_count(files: &[gtree_core::FileDiff]) -> usize {
    distinct_paths(files.iter().map(|f| f.path.as_str()))
}

/// 去重后的路径数。手里不是 `FileDiff`(如过滤后的文件列表行)时用它,口径同 [`diff_file_count`]。
pub fn distinct_paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> usize {
    paths.into_iter().collect::<std::collections::HashSet<_>>().len()
}

impl WorkspaceState {
    /// 当前 diff 涉及几个文件(见 [`diff_file_count`])。
    pub fn diff_file_count(&self) -> usize {
        diff_file_count(&self.diff_files)
    }

    pub fn new(repo_path: PathBuf, cx: &mut Context<Self>) -> Self {
        // 归一化到 workspace 根（容忍传入子目录 / worktree 目录）
        let root = gtree_core::worktree::discover_workspace_root(&repo_path)
            .unwrap_or_else(|_| repo_path.clone());

        let is_git = gtree_core::worktree::is_git_repo(&root);
        let mut state = Self {
            repo: None,
            is_git,
            root: root.clone(),
            repo_path: root.clone(),
            worktrees: vec![],
            pending: vec![],
            branches: vec![],
            active_worktree: 0,
            overlaps: vec![],
            merged_refs: std::collections::HashSet::new(),
            mrs: std::collections::HashMap::new(),
            mrs_branches: Vec::new(),
            mrs_running: false,
            files: vec![],
            files_loaded: false,
            files_collapsed: std::collections::HashSet::new(),
            files_lazy_open: std::collections::HashSet::new(),
            file_open: None,
            display_name: None,
            file_history_wanted: false,
            file_history: None,
            agents: std::collections::HashMap::new(),
            agent_sessions: Vec::new(),
            graph_nodes: vec![],
            graph_rows: vec![],
            graph_limit: GRAPH_PAGE,
            graph_has_more: false,
            graph_loading_more: false,
            graph_filter_branches: vec![],
            graph_branch_mode: GraphBranchMode::Auto,
            graph_auto: None,
            graph_agent_lanes: true,
            stashes: vec![],
            stash_loading: false,
            status_entries: vec![],
            status_loading: false,
            commit_files_oid: None,
            commit_files: vec![],
            commit_files_loading: false,
            loading: false,
            notice: None,
            recent: crate::recent::load(),
            active: false,
            auto_fetch_started: false,
            fetching: false,
            last_fetch_at: None,
            team: TeamView::default(),
            team_dirty_at: None,
            team_busy: false,
            git_watch_started: false,
            last_git_sig: 0,
            merged_refs_sig: 0,
            merge_state_running: false,
            merge_state_again: false,
            fs_events: Arc::new(Mutex::new(FsEvents::default())),
            ignore_cache: Arc::new(Mutex::new(Default::default())),
            overlap_cache: Arc::new(Mutex::new(Default::default())),
            light_running: false,
            light_pending: Default::default(),
            _fs_watcher: None,
            fs_watched: Vec::new(),
            diff_left_rev: String::new(),
            diff_left_label: String::new(),
            diff_right_rev: String::new(),
            diff_right_label: String::new(),
            diff_files: vec![],
            diff_left_oid: String::new(),
            diff_right_oid: String::new(),
            diff_truncated: false,
            diff_selected: None,
            diff_pending_select: None,
            pending_worktree: None,
            diff_locked: false,
            diff_working_dir: None,
            diff_keep_scroll: false,
            diff_refresh_gen: 0,
            diff_loading: false,
            snapshots: vec![],
            snap_inspect: 0,
            snap_inspect_current: false,
            snap_files: vec![],
            snap_selected: None,
            snap_loading: false,
            turns: vec![],
            turn_selected: None,
            turns_loading: true,
            turn_error: None,
            turn_restore_armed: None,
            timeline_legacy: false,
            timeline_active: false,
            timeline_polling: false,
            turns_sig: (-1, -1),
        };
        state.load_graph_branch_mode();

        match Repository::open(&root) {
            Ok(repo) => {
                state.repo = Some(repo);
                state.start_git(cx);
            }
            Err(e) => {
                // 还不是 git 仓库的普通文件夹(⌘O 也能打开):照样刷新(只有一条线)、照样监听文件变化;
                // 用户点「创建 Git 仓库」之后,下一次刷新发现变成了仓库,再补上 git 那一套(见 `start_git`)
                tracing::debug!("not a git repo at {:?}: {}", root, e);
                state.reload(cx);
                // 文件监听 + 轮询循环不依赖仓库:改了文件要刷新文件树,里面 AI 的状态也靠它更新
                state.git_watch_started = true;
                state.start_fs_watch();
                state.start_git_watch_loop(cx);
            }
        }

        state
    }

    /// 全量重载：worktree 列表 + 分支 + graph。
    /// 重 git 操作（尤其每个 worktree 的 is_dirty 工作树扫描）放到后台线程，
    /// 完成后写回 Entity 并 notify，全程不阻塞 UI 渲染。
    /// 打开的是 git 仓库后才启动的一套:登记最近打开 / 项目账本、读一遍、git 监听、自动拉取、队友同步。
    /// 构造时是仓库就调;普通文件夹点了「创建 Git 仓库」之后,刷新时发现变成了仓库再调(`repo` 那时才有)。
    fn start_git(&mut self, cx: &mut Context<Self>) {
        crate::recent::add(&self.root.clone());
        self.recent = crate::recent::load();
        // 登记进跨项目账本(协作视图、给 agent 的 MCP 都从这里知道有哪些项目),顺带读回改过的显示名
        let reg = self.root.clone();
        cx.spawn(async move |this, cx| {
            let name = cx
                .background_executor()
                .spawn(async move {
                    let l = gtree_net::ledger::Ledger::open_default().ok()?;
                    let _ = l.upsert_project(&reg);
                    l.project_name(&reg)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if name.as_deref().is_some_and(|n| n != this.folder_name()) {
                    this.display_name = name;
                    cx.notify();
                }
            });
        })
        .detach();
        self.reload(cx);
        // 本地 git 监听 + 自动拉取循环对所有打开的 workspace 都启动(不止 active),
        // 否则后台 tab 的本地 commit / checkout / 远程更新都看不到,切回去才发现是旧状态。
        // 监听只 stat 几个文件,开销极小;auto-fetch 内部仍按 active 决定是否发网络请求。
        self.last_git_sig = git_dir_signature(&self.root);
        // 普通文件夹那会儿已经起过监听(见构造函数),别再起一份
        if !self.git_watch_started {
            self.git_watch_started = true;
            self.start_fs_watch();
            self.start_git_watch_loop(cx);
        }
        self.auto_fetch_started = true;
        self.start_auto_fetch_loop(cx);
        self.start_team_loop(cx);
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_inner(false, cx);
    }

    /// 静默重载(不显示 loading,用于自动拉取后刷新分支/ahead-behind,避免界面闪烁)。
    fn reload_silent(&mut self, cx: &mut Context<Self>) {
        self.reload_inner(true, cx);
    }

    fn reload_inner(&mut self, silent: bool, cx: &mut Context<Self>) {
        // 活动 worktree 目录可能已被删除(如刚删掉当前查看的那个),此时 repo_path 悬空。
        // 先同步夹紧回主仓库根,否则下面用 repo_path 读 status 会打不开目录。
        if !self.repo_path.exists() {
            self.repo_path = self.root.clone();
            self.active_worktree = 0;
        }
        // worktree 列表 / 分支 / graph 都是 workspace 全局数据,锚定到稳定的主仓库根 root
        // (主工作树不会被 `worktree remove` 删掉);唯有 active worktree 的 status 用 repo_path。
        // 若锚到 repo_path,一旦删掉当前 worktree 就会 gix 打不开 → 全部 unwrap_or_default 清空,
        // 表现为「删一个 worktree 却整棵列表消失」。
        let root = self.root.clone();
        let status_path = self.repo_path.clone();
        let limit = self.graph_limit;
        let tips = self.graph_tips();
        // 这趟会重算 worktree 列表,但 active 索引不变,拿现有的 HEAD 已足够
        let head_oid = self.active_head_oid();
        let agent_since = self.agent_since();
        if !silent {
            self.loading = true;
            cx.notify();
        }

        cx.spawn(async move |this, cx| {
            // ── 第 1 趟:快数据(graph / branches / worktrees / status)──
            // 这些用 gix 在进程内算,廉价。先算完立刻写回,视图瞬间响应,
            // 不被下面的「已合并 / 重叠」(逐分支起 git 子进程,可达数秒)拖住。
            let (is_git, worktrees, pending, branches, nodes, rows, status) = cx
                .background_executor()
                .spawn(async move {
                    // 还不是 git 仓库的普通文件夹:只有一条线(就是它自己),没有分支 / 提交 / 改动。
                    // 每次刷新都重新判断 —— 用户点了「创建 Git 仓库」之后,下一次刷新就是普通的 git 项目
                    let is_git = gtree_core::worktree::is_git_repo(&root);
                    if !is_git {
                        let wt = vec![gtree_core::worktree::plain_folder(&root)];
                        return (false, wt, vec![Default::default()], vec![], (vec![], None), vec![], vec![]);
                    }
                    let worktrees =
                        gtree_core::worktree::list_worktrees(&root).unwrap_or_default();
                    // 各 worktree 的进行中状态(merge/rebase/cherry-pick 冲突)
                    let pending: Vec<_> = worktrees
                        .iter()
                        .map(|w| gtree_core::git_ops::pending_state(&w.path))
                        .collect();
                    let branches = gtree_core::branch::list_branches(&root).unwrap_or_default();
                    let (nodes, rows, auto) =
                        load_graph_tips(&root, limit, &tips, &branches, &worktrees, head_oid.as_deref(), agent_since);
                    // active worktree 的暂存/未暂存状态(工作台改动面板)
                    let status = gtree_core::git_ops::status_entries(&status_path);
                    (true, worktrees, pending, branches, (nodes, auto), rows, status)
                })
                .await;
            let (nodes, auto) = nodes;

            this.update(cx, |this, cx| {
                // 普通文件夹刚变成仓库(点了「创建 Git 仓库」):补上仓库句柄和 git 那一套
                let became_git = is_git && this.repo.is_none();
                this.is_git = is_git;
                if became_git {
                    if let Ok(repo) = Repository::open(&this.root) {
                        this.repo = Some(repo);
                        this.start_git(cx);
                    }
                }
                // 按目录找回当前选中的那条(列表增删了,下标会变)
                if let Some(ix) = worktrees.iter().position(|w| w.path == this.repo_path) {
                    this.active_worktree = ix;
                }
                this.worktrees = worktrees;
                this.sync_fs_watch();
                this.pending = pending;
                this.branches = branches;
                this.status_entries = status;
                // 文件树跟着一起建 —— status 刚好是新鲜的,标记不会滞后。
                // (此前只挂在 reload_status 上,而它只在切 worktree / 提交后才跑,
                //  启动时压根不触发,文件树就一直是空的)
                this.reload_files(cx);
                if auto.is_some() {
                    this.graph_auto = auto;
                }
                this.graph_has_more = nodes.len() >= limit;
                this.graph_nodes = nodes;
                this.graph_rows = rows;
                this.loading = false;
                // worktree 可能被删除,夹紧 active 索引并同步 repo_path
                if this.active_worktree >= this.worktrees.len() {
                    this.active_worktree = 0;
                    if let Some(w) = this.worktrees.first() {
                        this.repo_path = w.path.clone();
                    }
                }
                tracing::debug!(
                    "reload(fast) done: {} worktrees, {} branches, {} commits (path={:?})",
                    this.worktrees.len(),
                    this.branches.len(),
                    this.graph_nodes.len(),
                    this.repo_path,
                );
                cx.notify();
                // 恢复上次选中的 worktree(只在第一次读到列表时;那条 worktree 已经删了就留在主工作区)
                if let Some(want) = this.pending_worktree.take() {
                    // 记下的可能是另一种写法(旧版本没归一、经符号链接):按真实路径比
                    let want = gtree_core::worktree::canonical(&want);
                    if let Some(ix) = this.worktrees.iter().position(|w| w.path == want || gtree_core::worktree::canonical(&w.path) == want) {
                        this.switch_worktree(ix, cx);
                    }
                }
                // 第 2 趟:慢数据(已合并角标 + 跨 worktree 重叠)单独后台算,晚半拍 patch。
                this.reload_merge_state(cx);
                if this.mr_branches() != this.mrs_branches {
                    this.reload_mrs(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// 要查 MR 的分支:除主分支、detached 以外的 worktree 分支(排好序,用来比较「变没变」)。
    fn mr_branches(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .worktrees
            .iter()
            .filter(|w| !w.is_main && !w.is_detached && !w.branch.is_empty())
            .map(|w| w.branch.clone())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// 后台查一遍各分支的 MR(走网络,几秒)。启动、分支集合变了、每次自动拉取后各查一次。
    pub fn reload_mrs(&mut self, cx: &mut Context<Self>) {
        if self.mrs_running || self.repo.is_none() {
            return;
        }
        let branches = self.mr_branches();
        self.mrs_branches = branches.clone();
        if branches.is_empty() {
            self.mrs.clear();
            return;
        }
        self.mrs_running = true;
        let dir = self.root.clone();
        cx.spawn(async move |this, cx| {
            let mrs = cx
                .background_executor()
                .spawn(async move {
                    let mrs = gtree_core::mr::lookup(&dir, &branches);
                    // 平台上已合并的也存一份给 hook:squash 合并后 git 常认不出,界面的「已合并」却以 MR 为准,
                    // 不存的话侧栏明明标着已合并,Agent 新建 worktree 时 gtree 却说没有能复用的(用户报过)
                    if !mrs.is_empty() {
                        let merged: Vec<String> = mrs
                            .iter()
                            .filter(|(_, m)| m.state == gtree_core::mr::MrState::Merged)
                            .map(|(b, _)| b.clone())
                            .collect();
                        gtree_core::worktree::write_mr_merged_cache(&dir, &merged);
                    }
                    mrs
                })
                .await;
            this.update(cx, |this, cx| {
                this.mrs_running = false;
                // 一个都没查到可能是网络 / 登录一时出错:别把之前查到的清掉
                if !mrs.is_empty() || this.mrs.is_empty() {
                    this.mrs = mrs;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 慢数据补算:跨 worktree 重叠 + 「已合并」试合并。逐分支起 `git merge-tree`
    /// 子进程,可达数秒,故与主 reload 解耦、单独后台跑,算完 patch 角标。
    /// 「已合并」只依赖分支 ref,签名不变时直接复用缓存,跳过试合并。
    fn reload_merge_state(&mut self, cx: &mut Context<Self>) {
        if self.merge_state_running {
            self.merge_state_again = true;
            return;
        }
        self.merge_state_running = true;
        let path = self.repo_path.clone();
        let worktrees = self.worktrees.clone();
        let refs_sig = refs_signature(&self.root);
        // 首次 merged_refs_sig=0,与真实 refs 签名必不相等 → 第一趟一定会算。
        let need_merged = refs_sig != self.merged_refs_sig;
        let cache = self.overlap_cache.clone();

        cx.spawn(async move |this, cx| {
            let (overlaps, merged) = cx
                .background_executor()
                .spawn(async move {
                    // 全量:各 worktree 的未暂存文件都重读;分支间已提交的文件按 tip 缓存,ref 没动就复用
                    let overlaps = {
                        let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
                        gtree_core::overlap::detect_overlaps_cached(&worktrees, &mut cache, None)
                    };
                    let merged = need_merged.then(|| {
                        let refs = gtree_core::git_ops::merged_refs(&path);
                        // 存一份给 hook:agent 开会话时据此知道哪些 worktree 可以复用(见 worktree::reusable)
                        gtree_core::worktree::write_merged_cache(&path, &refs);
                        refs.into_iter().collect::<std::collections::HashSet<String>>()
                    });
                    (overlaps, merged)
                })
                .await;

            this.update(cx, |this, cx| {
                this.merge_state_running = false;
                this.overlaps = overlaps;
                if let Some(merged) = merged {
                    this.merged_refs = merged;
                    this.merged_refs_sig = refs_sig;
                }
                if std::mem::take(&mut this.merge_state_again) {
                    this.reload_merge_state(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 仅重载 graph（切换 worktree 时用）。同一 workspace 内 worktree 列表与分支
    /// 不变，只有 HEAD 对应的提交图变化，因此无需重算 5 个 worktree 的 dirty。
    /// agent 泳道收哪段时间以来的检查点:最近 3 天(更早的会话不占泳道);关掉开关 = None。
    fn agent_since(&self) -> Option<i64> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.graph_agent_lanes.then_some(now - 3 * 86_400)
    }

    /// 开关 agent 泳道,重新加载分支图。
    pub fn set_agent_lanes(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.graph_agent_lanes != on {
            self.graph_agent_lanes = on;
            self.reload_graph(cx);
        }
    }

    fn reload_graph(&mut self, cx: &mut Context<Self>) {
        let path = self.repo_path.clone();
        let limit = self.graph_limit;
        let tips = self.graph_tips();
        let (all, wts) = (self.branches.clone(), self.worktrees.clone());
        // 当前 worktree 的 HEAD 必须在图里 —— 否则切过去看到的是一张没有自己的图
        let head_oid = self.active_head_oid();
        let agent_since = self.agent_since();
        self.loading = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let (nodes, rows, auto) = cx
                .background_executor()
                .spawn(async move { load_graph_tips(&path, limit, &tips, &all, &wts, head_oid.as_deref(), agent_since) })
                .await;

            this.update(cx, |this, cx| {
                if auto.is_some() {
                    this.graph_auto = auto;
                }
                this.graph_has_more = nodes.len() >= limit;
                this.graph_nodes = nodes;
                this.graph_rows = rows;
                this.loading = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 加载下一页(更老的提交)。滚动到接近底部时调用,limit 递增后整体重算布局。
    pub fn load_more_graph(&mut self, cx: &mut Context<Self>) {
        if self.graph_loading_more || !self.graph_has_more {
            return;
        }
        self.graph_loading_more = true;
        let new_limit = self.graph_limit + GRAPH_PAGE;
        let path = self.repo_path.clone();
        let tips = self.graph_tips();
        let (all, wts) = (self.branches.clone(), self.worktrees.clone());
        let head_oid = self.active_head_oid();
        let agent_since = self.agent_since();

        cx.spawn(async move |this, cx| {
            let (nodes, rows, _) = cx
                .background_executor()
                .spawn(async move { load_graph_tips(&path, new_limit, &tips, &all, &wts, head_oid.as_deref(), agent_since) })
                .await;

            this.update(cx, |this, cx| {
                this.graph_has_more = nodes.len() >= new_limit;
                this.graph_limit = new_limit;
                this.graph_nodes = nodes;
                this.graph_rows = rows;
                this.graph_loading_more = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 勾 / 取消勾某个分支。自动 / 全部模式下勾一下就转成手动,起点是此刻图上显示的那些。当前分支取消不了。
    pub fn toggle_graph_branch_filter(&mut self, branch: String, cx: &mut Context<Self>) {
        if self.current_branch().as_deref() == Some(branch.as_str()) {
            return;
        }
        if self.graph_branch_mode != GraphBranchMode::Manual {
            self.graph_filter_branches = match self.graph_branch_mode {
                GraphBranchMode::All => self.branch_choices().into_iter().map(|b| b.name).collect(),
                _ => self.graph_shown().unwrap_or_else(|| self.branch_choices().into_iter().map(|b| b.name).collect()),
            };
            self.graph_branch_mode = GraphBranchMode::Manual;
        }
        if let Some(pos) = self.graph_filter_branches.iter().position(|b| b == &branch) {
            self.graph_filter_branches.remove(pos);
        } else {
            self.graph_filter_branches.push(branch);
        }
        self.save_graph_branch_mode();
        self.graph_limit = GRAPH_PAGE;
        self.reload_graph(cx);
    }

    /// 换模式:自动(重新挑一次)/ 全部。
    pub fn set_graph_branch_mode(&mut self, mode: GraphBranchMode, cx: &mut Context<Self>) {
        self.graph_branch_mode = mode;
        if mode == GraphBranchMode::Auto {
            self.graph_auto = None;
        }
        self.save_graph_branch_mode();
        self.graph_limit = GRAPH_PAGE;
        self.reload_graph(cx);
    }

    /// 「清除筛选」:回到自动。
    pub fn clear_graph_branch_filter(&mut self, cx: &mut Context<Self>) {
        if self.graph_branch_mode == GraphBranchMode::Auto {
            return;
        }
        self.set_graph_branch_mode(GraphBranchMode::Auto, cx);
    }

    /// 当前 worktree 签出的分支(detached 时 None)。
    pub fn current_branch(&self) -> Option<String> {
        self.active_worktree_info().filter(|w| !w.is_detached && !w.branch.is_empty()).map(|w| w.branch.clone())
    }

    /// 用户认得的分支列表:本地分支 + 没有同名本地分支的远程分支,各自按最近提交排(本地在前)。
    pub fn branch_choices(&self) -> Vec<BranchInfo> {
        let local: std::collections::HashSet<&str> = self.branches.iter().filter(|b| !b.is_remote).map(|b| b.name.as_str()).collect();
        self.branches
            .iter()
            .filter(|b| !b.is_remote || !b.name.strip_prefix("origin/").is_some_and(|n| local.contains(n)))
            .filter(|b| !b.name.ends_with("/HEAD"))
            .cloned()
            .collect()
    }

    /// 图上此刻画了哪些分支(按用户认得的名字,去掉跟着本地分支一起画的 origin/…);None = 全部。
    pub fn graph_shown(&self) -> Option<Vec<String>> {
        let list = match (self.graph_branch_mode, &self.graph_auto) {
            (GraphBranchMode::All, _) | (GraphBranchMode::Auto, None | Some(None)) => return None,
            (GraphBranchMode::Auto, Some(Some(v))) => v.clone(),
            (GraphBranchMode::Manual, _) => self.graph_filter_branches.clone(),
        };
        let mut out: Vec<String> = Vec::new();
        for b in self.current_branch().into_iter().chain(list) {
            let local_twin = b.strip_prefix("origin/").is_some_and(|n| self.branches.iter().any(|x| !x.is_remote && x.name == n));
            if !local_twin && !out.contains(&b) {
                out.push(b);
            }
        }
        Some(out)
    }

    /// 这次加载用哪些分支当起点。
    fn graph_tips(&self) -> GraphTips {
        let cur = self.current_branch();
        let with_cur = |v: &[String]| {
            let mut v = v.to_vec();
            if let Some(c) = &cur {
                if !v.contains(c) {
                    v.insert(0, c.clone());
                }
            }
            v
        };
        match (self.graph_branch_mode, &self.graph_auto) {
            (GraphBranchMode::All, _) | (GraphBranchMode::Auto, Some(None)) => GraphTips::Fixed(vec![]),
            (GraphBranchMode::Manual, _) => GraphTips::Fixed(with_cur(&self.graph_filter_branches)),
            (GraphBranchMode::Auto, Some(Some(v))) => GraphTips::Fixed(with_cur(v)),
            (GraphBranchMode::Auto, None) => GraphTips::Auto {
                current: cur,
                ai_wts: self
                    .agents
                    .iter()
                    .filter(|(_, a)| matches!(a.phase, gtree_core::AgentPhase::Working | gtree_core::AgentPhase::Waiting | gtree_core::AgentPhase::Tool))
                    .map(|(p, _)| p.clone())
                    .collect(),
            },
        }
    }

    /// 按项目记住手动勾选 / 全部(`~/.gtree/settings.json` 的 `graph_branches`);自动是默认,不记。
    fn save_graph_branch_mode(&self) {
        let Some(p) = crate::prefs::path() else { return };
        let mut map = crate::prefs::get_at(&p, GRAPH_BRANCHES_KEY).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let key = self.root.to_string_lossy().to_string();
        match self.graph_branch_mode {
            GraphBranchMode::Auto => {
                map.remove(&key);
            }
            GraphBranchMode::All => {
                map.insert(key, serde_json::json!({ "mode": "all" }));
            }
            GraphBranchMode::Manual => {
                map.insert(key, serde_json::json!({ "mode": "manual", "branches": self.graph_filter_branches }));
            }
        }
        crate::prefs::set_at(&p, GRAPH_BRANCHES_KEY, serde_json::Value::Object(map));
    }

    /// 读回这个项目记住的模式(建 workspace 时调)。
    fn load_graph_branch_mode(&mut self) {
        let Some(p) = crate::prefs::path() else { return };
        let Some(v) = crate::prefs::get_at(&p, GRAPH_BRANCHES_KEY).and_then(|m| m.get(self.root.to_string_lossy().as_ref()).cloned()) else {
            return;
        };
        match v.get("mode").and_then(|m| m.as_str()) {
            Some("all") => self.graph_branch_mode = GraphBranchMode::All,
            Some("manual") => {
                self.graph_branch_mode = GraphBranchMode::Manual;
                self.graph_filter_branches = v
                    .get("branches")
                    .and_then(|b| b.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
            }
            _ => {}
        }
    }

    /// 加载某 commit 相对其首个父的改动文件(展开查看用)。
    pub fn load_commit_files(&mut self, oid: String, parent: Option<String>, cx: &mut Context<Self>) {
        // 已是当前展开的 commit 则不重复加载
        if self.commit_files_oid.as_deref() == Some(oid.as_str()) {
            return;
        }
        let root = self.repo_path.clone();
        self.commit_files_oid = Some(oid.clone());
        self.commit_files = vec![];
        self.commit_files_loading = true;
        cx.notify();

        let oid_for_diff = oid.clone();
        cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async move {
                    match parent {
                        // diff(父, 本提交) = 本提交引入的改动
                        Some(p) => gtree_core::diff::compute_ref_diff(&root, &p, &oid_for_diff)
                            .map(|r| r.files)
                            .unwrap_or_default(),
                        // 根提交(无父):暂不展示文件
                        None => vec![],
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                // 仅当仍是当前展开的 commit 时写回(避免快速切换错位)
                if this.commit_files_oid.as_deref() == Some(oid.as_str()) {
                    this.commit_files = files;
                    this.commit_files_loading = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn clear_commit_files(&mut self, cx: &mut Context<Self>) {
        self.commit_files_oid = None;
        self.commit_files = vec![];
        self.commit_files_loading = false;
        cx.notify();
    }

    /// 后台加载当前 worktree 的 stash 栈。
    pub fn reload_stashes(&mut self, cx: &mut Context<Self>) {
        let dir = self.repo_path.clone();
        self.stash_loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_executor()
                .spawn(async move { gtree_core::git_ops::stash_list(&dir) })
                .await;
            this.update(cx, |this, cx| {
                this.stashes = list;
                this.stash_loading = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 后台刷新当前 worktree 的暂存/未暂存状态(工作台改动面板)。
    pub fn reload_status(&mut self, cx: &mut Context<Self>) {
        let dir = self.repo_path.clone();
        self.status_loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let entries = cx
                .background_executor()
                .spawn(async move { gtree_core::git_ops::status_entries(&dir) })
                .await;
            this.update(cx, |this, cx| {
                this.status_entries = entries;
                this.status_loading = false;
                // 文件树的状态标记来自 status,两者必须同步刷新,否则树上的
                // 黄点会停留在上一次的样子
                this.reload_files(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 暂存 / 取消暂存单个文件,完成后刷新状态列表。
    /// (工作区文件数可能很多,git 操作放后台;.git 监听会随后静默刷新计数)
    pub fn toggle_stage(&mut self, path: String, stage: bool, cx: &mut Context<Self>) {
        let dir = self.repo_path.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    if stage {
                        gtree_core::git_ops::stage_file(&dir, &path)
                    } else {
                        gtree_core::git_ops::unstage_file(&dir, &path)
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                if !res.ok {
                    let w = &crate::i18n::t().workspace;
                    this.notice =
                        Some((if stage { w.stage_failed } else { w.unstage_failed })(&res.summary()));
                }
                this.reload_status(cx);
                // 主区域开着未提交改动的 diff:文件从「未暂存」挪到「已暂存」,跟着刷新(不跳)
                this.refresh_working_diff(cx);
            })
            .ok();
        })
        .detach();
    }

    /// 全部暂存 / 全部取消暂存。
    pub fn stage_all(&mut self, stage: bool, cx: &mut Context<Self>) {
        let dir = self.repo_path.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    if stage {
                        gtree_core::git_ops::stage_all(&dir)
                    } else {
                        gtree_core::git_ops::unstage_all(&dir)
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                if !res.ok {
                    let w = &crate::i18n::t().workspace;
                    this.notice =
                        Some((if stage { w.stage_all_failed } else { w.unstage_all_failed })(&res.summary()));
                }
                this.reload_status(cx);
                this.refresh_working_diff(cx);
            })
            .ok();
        })
        .detach();
    }

    pub fn switch_worktree(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.worktrees.len() && index != self.active_worktree {
            self.active_worktree = index;
            self.repo_path = self.worktrees[index].path.clone();
            // 快照按 worktree 维护,切换后失效,待进入快照 tab 重载
            self.snapshots.clear();
            self.snap_files.clear();
            self.snap_selected = None;
            self.snap_inspect = 0;
            self.turns.clear();
            self.turn_selected = None;
            self.turns_loading = true;
            self.turns_sig = (-1, -1);
            if self.timeline_active {
                self.reload_timeline(cx);
            }
            // 只重载提交图，worktree 列表/分支保持不变 → 切换快且不阻塞
            self.reload_graph(cx);
            // 改动面板跟随 active worktree
            self.reload_status(cx);
        }
    }

    /// 当前 worktree 的 HEAD 短 oid,供 graph 加载时保证它必定进图。
    fn active_head_oid(&self) -> Option<String> {
        self.active_worktree_info()
            .map(|w| w.head.clone())
            .filter(|h| !h.is_empty())
    }

    pub fn active_worktree_info(&self) -> Option<&WorktreeInfo> {
        self.worktrees.get(self.active_worktree)
    }

    /// workspace 展示名(根目录最后一级)。
    /// 项目的显示名:用户改过就用改的,否则是文件夹名。
    pub fn root_name(&self) -> String {
        self.display_name.clone().unwrap_or_else(|| self.folder_name())
    }

    pub fn folder_name(&self) -> String {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| self.root.to_string_lossy().to_string())
    }

    /// 改项目显示名(存进账本,别处 —— 待处理、通知、告诉 agent 的项目名 —— 一起变)。空 = 恢复文件夹名。
    pub fn rename(&mut self, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        self.display_name = (!name.is_empty() && name != self.folder_name()).then(|| name.clone());
        cx.notify();
        let root = self.root.clone();
        cx.background_executor()
            .spawn(async move {
                if let Ok(l) = gtree_net::ledger::Ledger::open_default() {
                    if let Err(e) = l.rename_project(&root, &name) {
                        tracing::warn!("改项目名失败: {e:#}");
                    }
                }
            })
            .detach();
    }

    // Git 操作的编排在 RootView::run_git_op(需 window 弹 toast)。

    // ───────────────────────── 跨 worktree 重叠 ─────────────────────────

    /// 某 worktree 涉及的重叠条数(卡片角标用)。
    /// 换上这个项目最新的 agent 会话状态。状态文件由 RootView 常驻的 `agent_watch` 在后台统一扫
    /// (所有项目一份,签名没变就不解析),扫完按项目分发到这里 —— 以前每个 workspace 自己在主线程
    /// 1.5 秒 stat 一次、10 秒解析一次,和 agent_watch、手机服务各扫各的。没变就不重画。
    pub fn set_agent_sessions(&mut self, mut sessions: Vec<gtree_core::AgentState>, cx: &mut Context<Self>) {
        sessions.sort_by(|a, b| a.session.cmp(&b.session));
        let same = |a: &gtree_core::AgentState, b: &gtree_core::AgentState| {
            a.session == b.session
                && a.updated_at == b.updated_at
                && a.phase == b.phase
                && a.detail == b.detail
                && a.tab == b.tab
                && a.workdir == b.workdir
        };
        if sessions.len() == self.agent_sessions.len() && sessions.iter().zip(&self.agent_sessions).all(|(a, b)| same(a, b)) {
            return;
        }
        self.agents = gtree_core::agent::by_worktree(sessions.clone());
        self.agent_sessions = sessions;
        cx.notify();
    }

    /// 某个 worktree 上的 agent 状态(已按失联降级)。
    pub fn agent_of(&self, path: &std::path::Path) -> Option<(gtree_core::AgentPhase, &gtree_core::AgentState)> {
        let st = self.agents.get(path)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        Some((st.effective_phase(now), st))
    }

    /// 重新加载当前 worktree 的文件树。跑 `git ls-files` 会起子进程,放后台。
    pub fn reload_files(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.active_worktree_info() else {
            return;
        };
        let dir = w.path.clone();
        let status = self.status_entries.clone();
        let overlaps: std::collections::HashSet<String> =
            self.overlaps.iter().map(|o| o.path.clone()).collect();
        let lazy_open = self.files_lazy_open.clone();
        cx.spawn(async move |this, cx| {
            let nodes = cx
                .background_executor()
                .spawn(async move {
                    let nodes = gtree_core::filetree::build(&dir, &status, &overlaps).unwrap_or_default();
                    expand_lazy(&dir, nodes, &lazy_open)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // 首次构建:默认只展开顶层。全展开在稍大的仓库里就是一屏几千行,
                // 找东西反而更难。之后用户自己的展开/折叠选择一律保留。
                if this.files.is_empty() && this.files_collapsed.is_empty() {
                    this.files_collapsed = nodes
                        .iter()
                        .filter(|n| n.is_dir && n.depth > 0)
                        .map(|n| n.path.clone())
                        .collect();
                }
                // 还没读过的懒目录(target、node_modules…)一律折着:展开它要先读一层
                for n in nodes.iter().filter(|n| n.lazy) {
                    this.files_collapsed.insert(n.path.clone());
                }
                this.files = nodes;
                this.files_loaded = true;
                cx.notify();
            });
        })
        .detach();
    }

    /// 展开/折叠一个目录。没读过的懒目录(被忽略的整目录)先在后台读一层,读到再展开。
    pub fn toggle_dir(&mut self, path: String, cx: &mut Context<Self>) {
        let lazy = self.files.iter().any(|n| n.lazy && n.path == path);
        if lazy {
            let Some(w) = self.active_worktree_info() else {
                return;
            };
            let dir = w.path.clone();
            self.files_lazy_open.insert(path.clone());
            let open = self.files_lazy_open.clone();
            // 复制一份去读,读的那一会儿树照常显示
            let nodes = self.files.clone();
            cx.spawn(async move |this, cx| {
                let nodes = cx
                    .background_executor()
                    .spawn(async move { expand_lazy(&dir, nodes, &open) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    // 新读出来的子目录也是懒的,折着
                    for n in nodes.iter().filter(|n| n.lazy) {
                        this.files_collapsed.insert(n.path.clone());
                    }
                    this.files_collapsed.remove(&path);
                    this.files = nodes;
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        if !self.files_collapsed.remove(&path) {
            self.files_collapsed.insert(path);
        }
        cx.notify();
    }

    /// 文件树「全部收起」:每个目录都折起来(连同展开过的懒目录 / 被忽略的目录),只剩顶层一列。
    /// 懒目录读出来的子项留在树里(只是被折着),下次再展开不用重读;打开着的文件不动。
    pub fn collapse_all_dirs(&mut self, cx: &mut Context<Self>) {
        self.files_collapsed = self.files.iter().filter(|n| n.is_dir).map(|n| n.path.clone()).collect();
        cx.notify();
    }

    /// 树里有没有展开着的目录 —— 决定标签栏那个按钮是「全部收起」还是「全部展开」。
    pub fn any_dir_expanded(&self) -> bool {
        self.files.iter().any(|n| n.is_dir && !self.files_collapsed.contains(&n.path))
    }

    /// 文件树「全部展开」:只展开 git 管着的目录(被忽略的 node_modules / dist 之类照旧折着、不去读),
    /// 最多 [`EXPAND_ALL_LIMIT`] 个(按树的顺序取前面的),免得大仓库一下几万行。算折叠集放后台。
    pub fn expand_all_dirs(&mut self, cx: &mut Context<Self>) {
        let nodes: Vec<(String, bool, bool)> = self.files.iter().filter(|n| n.is_dir).map(|n| (n.path.clone(), n.ignored, n.lazy)).collect();
        cx.spawn(async move |this, cx| {
            let collapsed = cx.background_executor().spawn(async move { expand_all_collapsed(nodes, EXPAND_ALL_LIMIT) }).await;
            let _ = this.update(cx, |this, cx| {
                this.files_collapsed = collapsed;
                cx.notify();
            });
        })
        .detach();
    }

    /// 文件树里定位得到它:把它所在的各级目录都展开(从快速跳转、搜索结果打开时多半是折着的)。
    pub fn reveal_file(&mut self, rel: &str, cx: &mut Context<Self>) {
        let mut cur = rel;
        while let Some(cut) = cur.rfind('/') {
            cur = &cur[..cut];
            self.files_collapsed.remove(cur);
        }
        cx.notify();
    }

    /// 当前文件换了(打开、点了别的文件标签、焦点换到别的块)。「提交历史」开着就读新文件的。
    pub fn set_current_file(&mut self, rel: Option<String>, cx: &mut Context<Self>) {
        if self.file_open == rel {
            return;
        }
        self.file_open = rel.clone();
        if self.file_history.as_ref().is_some_and(|(p, _)| Some(p) != rel.as_ref()) {
            self.file_history = None;
        }
        if self.file_history_wanted {
            self.load_file_history(cx);
        }
        cx.notify();
    }

    /// 文件页「提交历史」开 / 关。开的时候读当前文件的。
    pub fn set_file_history_wanted(&mut self, on: bool, cx: &mut Context<Self>) {
        self.file_history_wanted = on;
        if on {
            self.load_file_history(cx);
        }
        cx.notify();
    }

    /// 后台读当前文件的提交历史(`git log --follow`)。已经读好的不重读。
    fn load_file_history(&mut self, cx: &mut Context<Self>) {
        let (Some(rel), Some(dir)) = (self.file_open.clone(), self.active_worktree_info().map(|w| w.path.clone())) else {
            return;
        };
        if self.file_history.as_ref().is_some_and(|(p, _)| *p == rel) {
            return;
        }
        self.file_history = None;
        cx.spawn(async move |this, cx| {
            let rel2 = rel.clone();
            let list = cx
                .background_executor()
                .spawn(async move { gtree_core::git_ops::file_history(&dir, &rel2, 200) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // 期间换了文件:过期的丢掉
                if this.file_open.as_deref() == Some(rel.as_str()) {
                    this.file_history = Some((rel, list));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ───────────────────────── 自动拉取 ─────────────────────────

    /// 标记本 workspace 是否为当前激活 tab。激活时:立即拉取一次 + 启动定时拉取循环。
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        let was = self.active;
        self.active = active;
        // 监听/拉取循环已在 new() 中对所有 workspace 启动;切到某 tab 时再立即
        // 拉取 + 刷新一次,让切换感觉即时(后台 tab 平时只跑本地监听、不发网络请求)。
        if active && !was {
            self.auto_fetch_now(cx);
        }
    }

    /// 监听本地 git 变更:每 ~1.5s 比对 .git 关键文件 mtime,变化(本地 commit /
    /// checkout / stage / branch 操作)即静默重载,使「未提交 / 未推送」近实时更新。
    /// 只 stat 少量文件,开销极小;重的 status 扫描仅在确有变化时才跑一次。
    fn start_git_watch_loop(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
                let go = this.update(cx, |this, cx| {
                    // 不再按 active 门控:后台 tab 同样需要反映本地 git 变更。
                    // 两个触发源:① .git 关键文件 mtime 变化(commit/checkout/stage/远程);
                    // ② 工作区文件监听攒下的改动路径(改代码/加未跟踪文件,不动 .git)。
                    let sig = git_dir_signature(&this.root);
                    let git_changed = sig != this.last_git_sig;
                    let (paths, overflow) = {
                        let mut ev = this.fs_events.lock().unwrap_or_else(|e| e.into_inner());
                        (std::mem::take(&mut ev.paths), std::mem::take(&mut ev.overflow))
                    };
                    let wt_dirty = overflow || !paths.is_empty();
                    if git_changed || (wt_dirty && !this.is_git) {
                        // `.git` 变了(commit / checkout / stage / fetch):worktree 列表、分支、提交图都可能变,全量刷新。
                        // 忽略规则也作废(换分支会换掉 .gitignore、`info/exclude` 可能改了)。
                        // 普通文件夹没有 git 可跑,刷新本来就轻,照旧整个刷
                        this.last_git_sig = sig;
                        this.ignore_cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
                        this.reload_silent(cx);
                    } else if overflow {
                        let all: Vec<PathBuf> = this.worktrees.iter().map(|w| w.path.clone()).collect();
                        this.refresh_worktrees(all, cx);
                    } else if !paths.is_empty() {
                        // 只改了工作区文件:按 .gitignore 过滤、按 worktree 归位,只刷新受影响的那几条
                        this.route_fs_events(paths.into_iter().collect(), cx);
                    }
                    if (git_changed || wt_dirty) && this.team.enabled {
                        this.team_dirty_at = Some(std::time::Instant::now());
                    }
                    // 开着「让队友看到」:自己改完停顿一会儿就推,不等定时拉取
                    if this.team_dirty_at.is_some_and(|t| t.elapsed() >= TEAM_PUBLISH_DEBOUNCE) {
                        this.team_dirty_at = None;
                        this.refresh_team(cx);
                    }
                    // agent 状态不在这里读:RootView 的 agent_watch 统一扫,扫完调 `set_agent_sessions`
                });
                if go.is_err() {
                    break; // workspace 已关闭
                }
            }
        })
        .detach();
    }

    /// 启动工作区文件监听(notify / FSEvents)。回调只把改动路径攒进 `fs_events`,
    /// 实际刷新交给上面的轮询循环统一节流(1.5s 合并多次保存),避免连写文件时狂刷。
    /// 噪声目录(.git 由 git 轮询负责,target / node_modules 是构建产物)在回调里直接扔掉,
    /// 其余的到轮询循环里再按 .gitignore 判(见 `route_fs_events`)。
    fn start_fs_watch(&mut self) {
        use notify::{Event, RecursiveMode, Watcher};
        let events = self.fs_events.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            let Ok(ev) = res else { return };
            let mut keep = ev.paths.into_iter().filter(|p| !gtree_core::fs_filter::obviously_noise(p)).peekable();
            if keep.peek().is_none() {
                return;
            }
            let mut g = events.lock().unwrap_or_else(|e| e.into_inner());
            for p in keep {
                if g.paths.len() >= FS_EVENTS_MAX {
                    g.overflow = true;
                    g.paths.clear();
                }
                if !g.overflow {
                    g.paths.insert(p);
                }
            }
        });
        match watcher {
            Ok(mut w) => {
                if let Err(e) = w.watch(&self.root, RecursiveMode::Recursive) {
                    tracing::warn!("fs watch 启动失败 {:?}: {}", self.root, e);
                } else {
                    self._fs_watcher = Some(w);
                }
            }
            Err(e) => tracing::warn!("创建文件监听器失败: {}", e),
        }
    }

    /// 项目根外面的 linked worktree 也要监听(根里面的随根递归监听):不然在那边改文件,
    /// 侧栏的「+N −M」要等到 commit / stage 才动。worktree 列表变了(全量刷新后)对一遍。
    fn sync_fs_watch(&mut self) {
        use notify::{RecursiveMode, Watcher};
        let Some(w) = self._fs_watcher.as_mut() else { return };
        let root = gtree_core::worktree::canonical(&self.root);
        let want: Vec<PathBuf> = self
            .worktrees
            .iter()
            .map(|w| gtree_core::worktree::canonical(&w.path))
            .filter(|p| !p.starts_with(&root) && p.is_dir())
            .collect();
        for p in self.fs_watched.iter().filter(|p| !want.contains(p)) {
            let _ = w.unwatch(p);
        }
        self.fs_watched.retain(|p| want.contains(p));
        for p in want {
            if self.fs_watched.contains(&p) {
                continue;
            }
            match w.watch(&p, RecursiveMode::Recursive) {
                Ok(()) => self.fs_watched.push(p),
                Err(e) => tracing::warn!("fs watch 启动失败 {:?}: {}", p, e),
            }
        }
    }

    /// 一批工作区改动路径(`.git` 没动):后台按 .gitignore 过滤、按 worktree 归位,
    /// 再只刷新受影响的那几条(`refresh_worktrees`)。全被忽略就什么都不做。
    fn route_fs_events(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let wts: Vec<PathBuf> = self.worktrees.iter().map(|w| w.path.clone()).collect();
        if wts.is_empty() {
            return;
        }
        let cache = self.ignore_cache.clone();
        let active = self.repo_path.clone();
        // 文件树里展开着的「被忽略的整目录」(懒加载的):里面的变化 git 不管,但展开着就得跟着变
        let lazy_open: Vec<PathBuf> = self.files_lazy_open.iter().map(PathBuf::from).collect();
        cx.spawn(async move |this, cx| {
            let n = paths.len();
            let (hit, lazy_hit) = cx
                .background_executor()
                .spawn(async move {
                    // 事件路径是真实路径(FSEvents 给的是 /private/var/…),worktree 路径按 git 记的写法,先归一再比
                    let canon: Vec<PathBuf> = wts.iter().map(|p| gtree_core::worktree::canonical(p)).collect();
                    let active_ix = wts.iter().position(|w| *w == active);
                    let lazy_hit = !lazy_open.is_empty()
                        && paths.iter().filter_map(|p| gtree_core::fs_filter::route(p, &canon)).any(|(i, rel)| {
                            Some(i) == active_ix && lazy_open.iter().any(|d| rel.starts_with(d))
                        });
                    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
                    let ix = gtree_core::fs_filter::affected(&paths, &canon, &mut cache);
                    (ix.into_iter().map(|i| wts[i].clone()).collect::<Vec<_>>(), lazy_hit)
                })
                .await;
            tracing::debug!("fs events: {n} paths -> {} worktrees to refresh", hit.len());
            let _ = this.update(cx, |this, cx| {
                if lazy_hit && !hit.contains(&this.repo_path) {
                    this.reload_files(cx);
                }
                if !hit.is_empty() {
                    this.refresh_worktrees(hit, cx);
                }
            });
        })
        .detach();
    }

    /// 轻量刷新:只重算这几条 worktree 的未提交改动(`git status` + 数行),是当前那条的话再刷工作台状态和文件树,
    /// 重叠只重读这几条的未暂存文件。worktree 列表、分支、提交图不动 —— 那些只在 `.git` 变了时才会变。
    fn refresh_worktrees(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.light_running {
            self.light_pending.extend(paths);
            return;
        }
        let targets: Vec<WorktreeInfo> = self.worktrees.iter().filter(|w| paths.contains(&w.path)).cloned().collect();
        if targets.is_empty() {
            return;
        }
        self.light_running = true;
        let active = self.repo_path.clone();
        let need_status = targets.iter().any(|w| w.path == active);
        let mut all = self.worktrees.clone();
        let cache = self.overlap_cache.clone();
        cx.spawn(async move |this, cx| {
            let (fresh, status, overlaps) = cx
                .background_executor()
                .spawn(async move {
                    let fresh: Vec<WorktreeInfo> = targets
                        .into_iter()
                        .map(|mut w| {
                            gtree_core::worktree::refresh_changes(&mut w);
                            w
                        })
                        .collect();
                    let status = need_status.then(|| gtree_core::git_ops::status_entries(&active));
                    for w in all.iter_mut() {
                        if let Some(f) = fresh.iter().find(|f| f.path == w.path) {
                            patch_changes(w, f);
                        }
                    }
                    let stale: std::collections::HashSet<PathBuf> = fresh.iter().map(|w| w.path.clone()).collect();
                    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
                    let overlaps = gtree_core::overlap::detect_overlaps_cached(&all, &mut cache, Some(&stale));
                    (fresh, status, overlaps)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.light_running = false;
                for w in this.worktrees.iter_mut() {
                    if let Some(f) = fresh.iter().find(|f| f.path == w.path) {
                        patch_changes(w, f);
                    }
                }
                this.overlaps = overlaps;
                // 期间切了 worktree 的话这份 status 不是当前那条的,不用
                if let Some(status) = status.filter(|_| fresh.iter().any(|f| f.path == this.repo_path)) {
                    this.status_entries = status;
                    this.reload_files(cx);
                }
                tracing::debug!("light refresh done: {} worktrees", fresh.len());
                cx.notify();
                let again = std::mem::take(&mut this.light_pending);
                if !again.is_empty() {
                    this.refresh_worktrees(again.into_iter().collect(), cx);
                }
            });
        })
        .detach();
    }

    /// 后台 fetch 一次(--all --prune),成功且有更新则静默刷新分支与 ahead/behind。
    pub fn auto_fetch_now(&mut self, cx: &mut Context<Self>) {
        if self.fetching || self.repo.is_none() {
            return;
        }
        let dir = self.root.clone();
        self.fetching = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let (res, team) = cx
                .background_executor()
                .spawn(async move {
                    let res = gtree_core::git_ops::fetch(&dir);
                    // 队友可见:开着的话先把自己各 worktree 进行中的推上去(人手改的也算,不只 AI 那一轮),
                    // 再拉队友的。单人仓库什么都不做
                    let team = load_team(&dir);
                    (res, team)
                })
                .await;
            this.update(cx, |this, cx| {
                this.fetching = false;
                this.apply_team(team);
                // MR 在平台上合了 / 新建了,本地 ref 不一定变:每次拉取顺带重查
                this.reload_mrs(cx);
                if res.ok {
                    // 记录本次成功拉取时间(无论是否有新内容,都已与远程同步检查过)
                    use std::time::{SystemTime, UNIX_EPOCH};
                    this.last_fetch_at = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs() as i64)
                        .ok();
                }
                // git fetch 无更新时输出为空;有「From ...」输出说明拉到了新引用
                if res.ok && !res.output.trim().is_empty() {
                    this.notice = Some(crate::i18n::t().workspace.auto_pulled.into());
                    this.reload_silent(cx);
                } else {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// 换上新拉到的「队友」;有新留言就发系统通知(人在别处时也知道有人找)。
    fn apply_team(&mut self, team: TeamView) {
        for m in team.inbox.iter().filter(|m| !self.team.inbox.iter().any(|o| o.id == m.id)) {
            let t = &crate::i18n::t().network;
            crate::notify::waiting(&(t.msg_notify_title)(&m.from_name), &m.text, &self.root);
        }
        self.team = team;
    }

    /// 处理完一条留言(转给了 AI / 知道了):先从界面上拿掉,远端那条在后台删。
    pub fn finish_team_message(&mut self, id: String, how: &'static str, cx: &mut Context<Self>) {
        self.team.inbox.retain(|m| m.id != id);
        cx.notify();
        let dir = self.root.clone();
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = gtree_net::team::finish_message(&dir, &id, how, gtree_net::ledger::now_secs()) {
                    tracing::debug!("删掉已处理的留言失败(下次拉取再删): {e}");
                }
            })
            .detach();
    }

    /// 本人看过「有人用过你的身份」的提醒。
    pub fn dismiss_squatted(&mut self, cx: &mut Context<Self>) {
        gtree_net::team::dismiss_squatted(&self.root);
        self.team.squatted = None;
        cx.notify();
    }

    /// 用户确认「是本人,换了电脑」:改记新的身份,马上重新拉一次(之前没收的这下收得到了)。
    pub fn accept_teammate_identity(&mut self, seen: gtree_net::team_crypto::PublicIdentity, cx: &mut Context<Self>) {
        gtree_net::team_crypto::accept_identity(&seen);
        self.team.changed.retain(|(_, s)| s.who != seen.who);
        cx.notify();
        self.refresh_team(cx);
    }

    /// 只刷新「队友」(推自己的、拉队友的),不拉代码。单人仓库什么都不做。
    pub fn refresh_team(&mut self, cx: &mut Context<Self>) {
        if self.team_busy {
            return;
        }
        self.team_busy = true;
        let dir = self.root.clone();
        cx.spawn(async move |this, cx| {
            let team = cx.background_executor().spawn(async move { load_team(&dir) }).await;
            this.update(cx, |this, cx| {
                this.team_busy = false;
                this.apply_team(team);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 打开 / 关掉「让队友看到我正在改的代码」。关掉时撤回已推上去的(走网络,放后台);完了立即拉一次。
    pub fn set_team_sharing(&mut self, on: bool, cx: &mut Context<Self>) {
        let dir = self.root.clone();
        self.team.enabled = on;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { gtree_net::team::set_sharing(&dir, on) }).await;
            if let Err(e) = res {
                tracing::warn!("切换队友可见失败: {e}");
            }
            this.update(cx, |this, cx| this.auto_fetch_now(cx)).ok();
        })
        .detach();
    }

    /// 定时拉取循环:每隔 AUTO_FETCH_SECS 秒,若仍是激活 tab 则 fetch 一次。
    /// Entity 被释放(workspace tab 关闭)时 update 返回 Err,循环退出。
    fn start_auto_fetch_loop(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // 每 AUTO_FETCH_SECS(180s)一个 tick:active tab 每 tick 都拉;后台 tab
            // 每 BG_FETCH_EVERY 个 tick 才拉一次(节流,避免多 tab 同时打网络请求),
            // 这样后台 tab 的「落后/未拉取」状态也会自动更新,只是间隔更长。
            const BG_FETCH_EVERY: u64 = 3; // 后台 ≈ 9 分钟
            let mut tick: u64 = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(AUTO_FETCH_SECS))
                    .await;
                tick += 1;
                let go = this.update(cx, |this, cx| {
                    if this.active || tick % BG_FETCH_EVERY == 0 {
                        this.auto_fetch_now(cx);
                    }
                });
                if go.is_err() {
                    break; // workspace 已关闭
                }
            }
        })
        .detach();
    }

    /// 「队友」的刷新循环:窗口在前台、多人仓库时每 TEAM_POLL_SECS 秒推一次自己的、拉一次队友的,
    /// 不用等 3 分钟一次的拉取,也不用用户去点「拉取」。只动 `refs/gtree/*`,不拉代码。
    fn start_team_loop(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(TEAM_POLL_SECS)).await;
            let go = this.update(cx, |this, cx| {
                if this.active && this.team.multi_person {
                    this.refresh_team(cx);
                }
            });
            if go.is_err() {
                break; // workspace 已关闭
            }
        })
        .detach();
    }

    // ───────────────────────── 时间线(agent 的每一轮)─────────────────────────

    /// 进出时间线 tab。可见时立刻读一次账本,之后每 3 秒看一眼签名,有新轮次才重读。
    pub fn set_timeline_active(&mut self, on: bool, cx: &mut Context<Self>) {
        self.timeline_active = on;
        if !on {
            return;
        }
        if self.timeline_legacy {
            self.ensure_snapshots(cx);
        } else {
            self.reload_timeline(cx);
        }
        if self.timeline_polling {
            return;
        }
        self.timeline_polling = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
            let keep = this
                .update(cx, |this, cx| {
                    if !this.timeline_active {
                        this.timeline_polling = false;
                        return false;
                    }
                    if !this.timeline_legacy {
                        this.reload_timeline(cx);
                    }
                    true
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        })
        .detach();
    }

    /// 切换「agent 时间线 / 旧版快照」。两边共用 snap_files,切过去重新装。
    pub fn set_timeline_legacy(&mut self, legacy: bool, cx: &mut Context<Self>) {
        if self.timeline_legacy == legacy {
            return;
        }
        self.timeline_legacy = legacy;
        self.snap_files.clear();
        self.snap_selected = None;
        if legacy {
            self.reload_snapshots(cx);
        } else if let Some(i) = self.turn_selected {
            self.select_turn(i, cx);
        }
        cx.notify();
    }

    /// 读账本里当前 worktree 的轮次。签名没变就什么也不做(轮询每拍都会调)。
    pub fn reload_timeline(&mut self, cx: &mut Context<Self>) {
        let path = self.repo_path.clone();
        let known = self.turns_sig;
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_executor()
                .spawn({
                    let path = path.clone();
                    async move {
                        let l = gtree_net::ledger::Ledger::open_default().ok()?;
                        let sig = l.turns_signature(&path).ok()?;
                        if sig == known {
                            return None;
                        }
                        Some((sig, l.turns_for_workdir(&path, 500).ok()?))
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // 读的过程中切了 worktree:这份是上一个的
                if this.repo_path != path {
                    return;
                }
                let first = this.turns_loading;
                this.turns_loading = false;
                let Some((sig, turns)) = got else {
                    if first {
                        cx.notify();
                    }
                    return;
                };
                let was = this.turn_selected.and_then(|i| this.turns.get(i)).map(|t| t.id);
                this.turns_sig = sig;
                this.turns = turns;
                // 选中项按 id 跟住(新轮次插在最前,下标会变);原来没选就选最近一个改了文件的
                // (纯问答的轮次右边是空的,一进来就看到空白像是坏了)
                match was.and_then(|id| this.turns.iter().position(|t| t.id == id)) {
                    Some(i) => this.turn_selected = Some(i),
                    None if !this.turns.is_empty() => {
                        let i = this.turns.iter().position(|t| !t.checkpoint.is_empty()).unwrap_or(0);
                        this.select_turn(i, cx)
                    }
                    None => {
                        this.turn_selected = None;
                        this.snap_files.clear();
                        this.snap_selected = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 选中一轮:读它的检查点相对上一个检查点(或当时的 HEAD)的改动。
    pub fn select_turn(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(turn) = self.turns.get(i) else { return };
        let (id, ckpt) = (turn.id, turn.checkpoint.clone());
        self.turn_selected = Some(i);
        self.turn_restore_armed = None;
        self.turn_error = None;
        self.snap_files.clear();
        self.snap_selected = None;
        if ckpt.is_empty() {
            // 这一轮没改文件,没打检查点
            self.snap_loading = false;
            cx.notify();
            return;
        }
        self.snap_loading = true;
        cx.notify();
        let path = self.repo_path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { gtree_core::diff::compute_ref_diff(&path, &format!("{ckpt}^"), &ckpt) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // 读的过程中点了别的轮次:只认还选着的那个
                if this.turn_selected.and_then(|i| this.turns.get(i)).map(|t| t.id) != Some(id) {
                    return;
                }
                this.snap_loading = false;
                match result {
                    Ok(r) => {
                        this.snap_selected = (!r.files.is_empty()).then_some(0);
                        this.snap_files = r.files;
                    }
                    Err(_) => this.turn_error = Some(crate::i18n::t().workspace.checkpoint_expired.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 「恢复到这一轮」:第一次点只是待确认(4 秒内再点一次才动手),
    /// 确认后把这一轮动过的文件写回那一轮结束时的样子。
    pub fn restore_turn(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(turn) = self.turns.get(i) else { return };
        let id = turn.id;
        if self.turn_restore_armed != Some(id) {
            self.turn_restore_armed = Some(id);
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
                let _ = this.update(cx, |this, cx| {
                    if this.turn_restore_armed == Some(id) {
                        this.turn_restore_armed = None;
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        }
        self.turn_restore_armed = None;
        let (path, ckpt, files) = (self.repo_path.clone(), turn.checkpoint.clone(), turn.files.clone());
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { gtree_net::memory::restore(&path, &ckpt, &files) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.notice = Some(match result {
                    Ok(n) => (crate::i18n::t().workspace.restored_turn)(n),
                    Err(e) => (crate::i18n::t().workspace.restore_failed)(&e.to_string()),
                });
                this.reload_status(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ───────────────────────── 快照时间线 ─────────────────────────

    /// 进入快照 tab 时调用:首次加载当前 worktree 的快照。
    pub fn ensure_snapshots(&mut self, cx: &mut Context<Self>) {
        if self.snapshots.is_empty() && !self.snap_loading {
            self.reload_snapshots(cx);
        }
    }

    /// 后台加载快照列表,并默认查看最后一轮(相对上一轮的改动)。
    pub fn reload_snapshots(&mut self, cx: &mut Context<Self>) {
        let path = self.repo_path.clone();
        self.snap_loading = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let (snaps, files, inspect) = cx
                .background_executor()
                .spawn(async move {
                    let snaps = gtree_core::snapshot::list(&path).unwrap_or_default();
                    let n = snaps.len();
                    let inspect = n.saturating_sub(1);
                    let files = if n >= 2 {
                        gtree_core::snapshot::diff_rounds(&path, inspect - 1, inspect)
                            .unwrap_or_default()
                    } else {
                        vec![]
                    };
                    (snaps, files, inspect)
                })
                .await;

            this.update(cx, |this, cx| {
                this.snap_inspect = inspect;
                this.snap_inspect_current = false;
                this.snap_selected = if files.is_empty() { None } else { Some(0) };
                this.snap_files = files;
                this.snapshots = snaps;
                this.snap_loading = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 查看「当前实时工作区」相对**所选轮次**的改动(回滚后确认现状用)。
    /// 回滚成功时应为空 diff(工作区与该轮一致)。
    pub fn inspect_current(&mut self, cx: &mut Context<Self>) {
        let n = self.snapshots.len();
        if n == 0 {
            return;
        }
        self.snap_inspect_current = true;
        let path = self.repo_path.clone();
        let baseline = self.snap_inspect.min(n - 1);
        self.snap_loading = true;
        self.snap_selected = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async move {
                    gtree_core::snapshot::diff_round_vs_worktree(&path, baseline)
                        .unwrap_or_default()
                })
                .await;
            this.update(cx, |this, cx| {
                this.snap_selected = if files.is_empty() { None } else { Some(0) };
                this.snap_files = files;
                this.snap_loading = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 查看某一轮(展示它相对上一轮的改动)。
    pub fn inspect_snapshot(&mut self, round: usize, cx: &mut Context<Self>) {
        if round >= self.snapshots.len() {
            return;
        }
        self.snap_inspect_current = false;
        self.snap_inspect = round;
        let path = self.repo_path.clone();
        let left = round.saturating_sub(1);
        let right = round;
        self.snap_loading = true;
        self.snap_selected = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async move {
                    if right == left {
                        vec![]
                    } else {
                        gtree_core::snapshot::diff_rounds(&path, left, right).unwrap_or_default()
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                this.snap_selected = if files.is_empty() { None } else { Some(0) };
                this.snap_files = files;
                this.snap_loading = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn select_snap_file(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.snap_files.len() {
            self.snap_selected = Some(idx);
            cx.notify();
        }
    }

    /// 把单个文件回滚到第 round 轮的内容,然后刷新「当前」视图。
    pub fn rollback_snapshot_file(&mut self, round: usize, path: String, cx: &mut Context<Self>) {
        let repo_path = self.repo_path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    gtree_core::snapshot::restore_file(&repo_path, round, &path).map(|_| path)
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(p) => {
                        this.notice = Some((crate::i18n::t().workspace.rolled_back_file)(&p, round + 1));
                        this.snap_inspect = round;
                        this.reload(cx);
                        this.inspect_current(cx);
                    }
                    Err(e) => {
                        this.notice = Some((crate::i18n::t().workspace.rollback_file_failed)(&crate::i18n::core_message(&e.to_string())));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// 回滚工作区到某一轮快照,然后重载数据。
    pub fn rollback_snapshot(&mut self, round: usize, cx: &mut Context<Self>) {
        let path = self.repo_path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { gtree_core::snapshot::restore(&path, round) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(n) => {
                        this.notice = Some((crate::i18n::t().workspace.rolled_back_round)(round + 1, n));
                        // 以该轮为基准切到「当前」视图:回滚成功则应显示无差异
                        this.snap_inspect = round;
                        this.reload(cx);
                        this.inspect_current(cx);
                    }
                    Err(e) => {
                        this.notice = Some((crate::i18n::t().workspace.rollback_failed)(&e.to_string()));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    // ───────────────────────── Diff ─────────────────────────

    /// 把 WorktreeInfo 转成对比目标 (rev, label)。
    pub fn worktree_target(w: &WorktreeInfo) -> (String, String) {
        let rev = if w.branch.starts_with('(') || w.branch == "HEAD" {
            w.head.clone()
        } else {
            w.branch.clone()
        };
        (rev, format!("{}  ⎇ {}", w.name, w.branch))
    }

    /// 切到 Diff tab 时调用：填默认两端并触发首次计算。
    ///
    /// 默认回答「我这条线相对主分支改了什么」:从 = 主分支,到 = 当前 worktree。
    /// 当前就在主分支上时,从 = 另一个(非 AI 临时的)worktree。别默认「列表里的下一个」——
    /// 那常是 AI 临时 worktree 或同一个分支,一打开就是「0 个文件变更」。
    pub fn ensure_diff(&mut self, cx: &mut Context<Self>) {
        let active = self.worktrees.get(self.active_worktree).cloned();
        if self.diff_right_rev.is_empty() {
            if let Some(w) = &active {
                let (r, l) = Self::worktree_target(w);
                self.diff_right_rev = r;
                self.diff_right_label = l;
            }
        }
        if self.diff_left_rev.is_empty() {
            if let Some(w) = &active {
                let main = self.main_branch_name();
                let on_main = main.as_deref().is_some_and(|m| w.branch == m || format!("origin/{}", w.branch) == m);
                let other = self.worktrees.iter().enumerate().find(|(i, o)| *i != self.active_worktree && !o.is_ai_temp());
                let target = match (main, other) {
                    (Some(m), _) if !on_main => Some((m.clone(), format!("⎇ {m}"))),
                    (_, Some((_, o))) => Some(Self::worktree_target(o)),
                    (Some(m), None) => Some((m.clone(), format!("⎇ {m}"))),
                    (None, None) => None,
                };
                if let Some((r, l)) = target {
                    self.diff_left_rev = r;
                    self.diff_left_label = l;
                }
            }
        }
        if self.diff_files.is_empty()
            && !self.diff_loading
            && !self.diff_left_rev.is_empty()
            && !self.diff_right_rev.is_empty()
        {
            self.recompute_diff(cx);
        }
    }

    /// 主分支名:本地有 main / master 用本地的,否则用远程的 origin/main / origin/master。
    /// 只看已经读出来的分支列表,不起 git 子进程(这在主线程上调)。
    pub fn main_branch_name(&self) -> Option<String> {
        let has = |n: &str, remote: bool| self.branches.iter().any(|b| b.name == n && b.is_remote == remote);
        ["main", "master"]
            .into_iter()
            .find(|n| has(n, false))
            .map(str::to_string)
            .or_else(|| ["origin/main", "origin/master"].into_iter().find(|n| has(n, true)).map(str::to_string))
    }

    /// 设置某一端的对比目标（left=true 为左侧），并重算。
    pub fn set_diff_target(
        &mut self,
        left: bool,
        rev: String,
        label: String,
        cx: &mut Context<Self>,
    ) {
        if left {
            self.diff_left_rev = rev;
            self.diff_left_label = label;
        } else {
            self.diff_right_rev = rev;
            self.diff_right_label = label;
        }
        self.recompute_diff(cx);
    }

    pub fn select_diff_file(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.diff_files.len() {
            self.diff_selected = Some(idx);
            cx.notify();
        }
    }

    /// 后台计算左右两端 rev 的树差异。
    /// 在 Diff tab 展示某 commit 相对其首个父的改动(从 Graph 跳转用)。
    /// `select` 为跳转后要定位的文件路径。
    pub fn show_commit_diff(
        &mut self,
        oid: String,
        parent: Option<String>,
        select: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let short: String = oid.chars().take(7).collect();
        self.diff_right_rev = oid.clone();
        self.diff_right_label = format!("commit {short}");
        match parent {
            Some(p) if !p.is_empty() => {
                self.diff_left_rev = p;
                self.diff_left_label = crate::i18n::t().workspace.diff_parent.into();
            }
            _ => {
                // 根提交:与自身比 → 空 diff
                self.diff_left_rev = oid.clone();
                self.diff_left_label = crate::i18n::t().workspace.diff_root_commit.into();
            }
        }
        self.diff_pending_select = select;
        self.diff_locked = true; // 查看 commit:直接看 diff,不显示分支选择器
        self.recompute_diff(cx);
    }

    /// 在 Diff tab 展示任意两端 rev 的对比(重叠条目「查看对比」跳转用),
    /// 并按 `select` 路径定位文件。
    pub fn show_pair_diff(
        &mut self,
        left: (String, String),
        right: (String, String),
        select: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.diff_left_rev = left.0;
        self.diff_left_label = left.1;
        self.diff_right_rev = right.0;
        self.diff_right_label = right.1;
        self.diff_pending_select = select;
        self.diff_locked = true; // 指定两端对比:直接看,不显示选择器
        self.recompute_diff(cx);
    }

    /// 在 Diff tab 展示当前 worktree 未提交改动(工作区 vs HEAD)。
    pub fn show_working_diff(&mut self, select: Option<String>, cx: &mut Context<Self>) {
        self.diff_left_rev = "HEAD".into();
        self.diff_left_label = "HEAD".into();
        self.diff_right_rev = String::new(); // 标记:工作区,不走 rev pair
        self.diff_right_label = crate::i18n::t().workspace.diff_working_tree.into();
        self.diff_pending_select = select;
        self.diff_locked = true; // 查看工作区改动:直接看,不显示选择器
        let root = self.repo_path.clone();
        self.diff_working_dir = Some(root.clone());
        self.diff_keep_scroll = false;
        self.diff_loading = true;
        self.diff_selected = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    gtree_core::diff::compute_worktree_diff(&root).unwrap_or_default()
                })
                .await;
            this.update(cx, |this, cx| {
                // `select` 可以是路径,也可以是 `FileDiff::key`(右面板「暂存区」里点的,要选已暂存的那份)
                this.diff_selected = if let Some(p) = this.diff_pending_select.take() {
                    result.files.iter().position(|f| f.key() == p).or_else(|| result.files.iter().position(|f| f.path == p))
                } else if result.files.is_empty() {
                    None
                } else {
                    Some(0)
                };
                this.diff_files = result.files;
                this.diff_left_oid = result.left_oid;
                this.diff_right_oid = result.right_oid;
                this.diff_truncated = result.truncated;
                this.diff_loading = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 原地刷新正在看的未提交改动(按块 / 按文件暂存、撤销之后):选中的文件不变,内容区不跳(`diff_keep_scroll`)。
    /// 没在看未提交改动就什么都不做。
    pub fn refresh_working_diff(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.diff_working_dir.clone() else { return };
        if !self.diff_right_rev.is_empty() {
            return;
        }
        let selected = self.diff_selected.and_then(|i| self.diff_files.get(i)).map(|f| f.key());
        cx.spawn(async move |this, cx| {
            let d = dir.clone();
            let result = cx
                .background_executor()
                .spawn(async move { gtree_core::diff::compute_worktree_diff(&d).unwrap_or_default() })
                .await;
            this.update(cx, |this, cx| {
                // 算的期间换去看别的了:作废
                if this.diff_working_dir.as_ref() != Some(&dir) || !this.diff_right_rev.is_empty() {
                    return;
                }
                this.diff_selected = selected
                    .and_then(|k| result.files.iter().position(|f| f.key() == k))
                    .or(if result.files.is_empty() { None } else { Some(0) });
                this.diff_files = result.files;
                this.diff_truncated = result.truncated;
                this.diff_keep_scroll = true;
                this.diff_refresh_gen += 1;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn recompute_diff(&mut self, cx: &mut Context<Self>) {
        if self.diff_left_rev.is_empty() || self.diff_right_rev.is_empty() {
            return;
        }
        self.diff_working_dir = None;
        self.diff_keep_scroll = false;
        let root = self.repo_path.clone();
        let left = self.diff_left_rev.clone();
        let right = self.diff_right_rev.clone();
        self.diff_loading = true;
        self.diff_selected = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    gtree_core::diff::compute_ref_diff(&root, &left, &right).unwrap_or_default()
                })
                .await;

            this.update(cx, |this, cx| {
                // 从 Graph 跳转来时按路径定位文件,否则默认第一个
                this.diff_selected = if let Some(p) = this.diff_pending_select.take() {
                    result.files.iter().position(|f| f.path == p).or(if result.files.is_empty() { None } else { Some(0) })
                } else if result.files.is_empty() {
                    None
                } else {
                    Some(0)
                };
                this.diff_files = result.files;
                this.diff_left_oid = result.left_oid;
                this.diff_right_oid = result.right_oid;
                this.diff_truncated = result.truncated;
                this.diff_loading = false;
                tracing::debug!(
                    "diff computed: {} files ({}..{}){}",
                    this.diff_files.len(),
                    this.diff_left_oid,
                    this.diff_right_oid,
                    if this.diff_truncated { " [truncated]" } else { "" },
                );
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// 「队友」一节要的东西(gtree-net 的 team)。
#[derive(Default, Clone)]
pub struct TeamView {
    /// 最近 30 天有别人提交过 —— 不是的话侧栏不出现「队友」
    pub multi_person: bool,
    /// 我开了「让队友看到我正在改的代码」
    pub enabled: bool,
    /// 开着但没能分享出去的原因(没邮箱、没远端、推送失败)—— 要说出来,不然用户以为在分享
    pub share_error: Option<gtree_net::team::ShareError>,
    /// 关掉了、但上次没撤回干净(会在每次拉取时重试)
    pub withdraw_pending: bool,
    pub teammates: Vec<gtree_net::team::Teammate>,
    /// 我正在改的和队友正在改的撞上了(开着才算;改到同一处的在前)
    pub collisions: Vec<gtree_net::team::Collision>,
    /// 队友发给我、还没处理的留言(早的在前)
    pub inbox: Vec<gtree_net::team::TeamMessage>,
    /// 开了「队友」的人的名字(没开时也知道:界面说「小王已开启」用)
    pub enabled_names: Vec<String>,
    /// AI 在等谁的回复(wait_reply 进行中)
    pub waiting: Vec<String>,
    /// 最近自动交给 AI 的回复:(名字, 原文, 时间) —— 回复不经确认就进了 AI,给人留个能回看的地方
    pub replies: Vec<(String, String, i64)>,
    /// 有人用过「我」的邮箱注册了不是这台电脑钥匙的身份(被抢注 / 换过电脑):那个身份的指纹
    pub squatted: Option<String>,
    /// 身份变了、等用户确认的队友:(记住的, 现在看到的)。确认之前不收这个人的任何东西
    pub changed: Vec<(gtree_net::team_crypto::PublicIdentity, gtree_net::team_crypto::PublicIdentity)>,
}

/// 后台跑:开着就推自己的,多人仓库就拉队友的。要走网络。
fn load_team(root: &std::path::Path) -> TeamView {
    use gtree_net::team;
    let enabled = team::sharing_enabled(root);
    let multi_person = enabled || team::has_recent_others(root);
    if !multi_person {
        return TeamView::default();
    }
    let share_error = if enabled { team::publish_all(root).err() } else { None };
    if let Err(e) = team::fetch(root) {
        tracing::debug!("拉取队友的改动失败: {e}");
    }
    // 关掉时没撤回干净的,每次拉取再试一次
    let withdraw_pending = team::withdraw_pending(root) && !team::withdraw_all(root);
    let teammates = team::teammates(root, gtree_net::ledger::now_secs());
    // 只有开着才给 agent 提醒、才算撞车:没开时只露名字(双方都开才互相看得见)
    let collisions = if enabled {
        team::write_cache(root, &teammates);
        team::collisions(root, &teammates)
    } else {
        team::write_cache(root, &[]);
        Vec::new()
    };
    let mut inbox = if enabled { team::inbox(root) } else { Vec::new() };
    // 对方回我发过去的那条留言(编号对得上):不用本人确认,直接排进当初发问的那个 AI 的留言箱(它下一步看到)。
    // 那个会话正在 wait_reply 等着的,让它自己拿,别送两遍;找不到发问的会话就留在「待处理」给人看
    let now = gtree_net::ledger::now_secs();
    // 还活着的会话(agent 状态文件里有、没过时):发问的会话已经结束的,回复留在「待处理」给人看
    let alive: std::collections::HashSet<String> = gtree_net::look::common_dir(root)
        .map(|c| gtree_core::agent::load_sessions(&c).into_iter().filter(|a| !a.is_stale(now)).map(|a| a.session).collect())
        .unwrap_or_default();
    inbox.retain(|m| {
        let Some(session) = team::reply_to_mine(root, m).filter(|s| !s.is_empty()) else { return true };
        if !alive.contains(&session) {
            return true;
        }
        // 那个会话正在 wait_reply 等着(标记还作数):让它自己拿,别送两遍
        if team::waiting_marker(root, &session).is_some_and(|p| team::waiting_valid(&p, now).is_some()) {
            return false;
        }
        let Ok(l) = gtree_net::ledger::Ledger::open_default() else { return true };
        let queued = l.start_link(
            gtree_net::ledger::LinkAction::Tell,
            gtree_net::ledger::LinkStatus::Pending,
            &gtree_net::ledger::NewLink {
                from_session: format!("{}{}", gtree_net::guard::TEAM_FROM, m.from_name),
                from_workdir: root.to_path_buf(),
                to_session: session,
                to_workdir: root.to_path_buf(),
                question: team::reply_for_agent(m),
            },
        );
        if queued.is_ok() {
            team::mark_answered(root, m, "auto", now);
            let _ = team::finish_message(root, &m.id, "delivered", now);
            false
        } else {
            true
        }
    });
    // 要本人确认的留言:告诉这个仓库里正在用的 AI「谁给你留了话、多少字」(不给原文),由它问用户、
    // 用户同意后经 read_message(挂确认框)取原文 —— 人在 Claude Code 里就能处理,不用切到 gtree。
    // 每条只通知一次;没有在跑的 AI 就只留在「待处理」 + 系统通知
    if !inbox.is_empty() {
        let noticed: std::collections::HashSet<String> =
            team::read_log(root).into_iter().filter(|(_, st, _)| st.starts_with("noticed")).map(|(id, _, _)| id).collect();
        let target = gtree_net::look::common_dir(root).and_then(|c| {
            let mut s: Vec<gtree_core::AgentState> = gtree_core::agent::load_sessions(&c)
                .into_iter()
                // 10 分钟内有动静的才算「正在用」(终端关了、没发 SessionEnd 的空闲会话别发)
                .filter(|a| now.saturating_sub(a.updated_at) <= 600 && !a.session.is_empty() && !gtree_core::worktree::is_ai_temp_path(&a.workdir))
                .collect();
            s.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
            s.into_iter().next()
        });
        if let (Some(a), Ok(l)) = (target, gtree_net::ledger::Ledger::open_default()) {
            for m in inbox.iter().filter(|m| !noticed.contains(&m.id)) {
                let ok = l.start_link(
                    gtree_net::ledger::LinkAction::Tell,
                    gtree_net::ledger::LinkStatus::Pending,
                    &gtree_net::ledger::NewLink {
                        from_session: format!("{}{}", gtree_net::guard::TEAM_NOTICE, m.from_name),
                        from_workdir: root.to_path_buf(),
                        to_session: a.session.clone(),
                        to_workdir: a.workdir.clone(),
                        question: team::notice_for_agent(m),
                    },
                );
                if let Ok(lid) = ok {
                    // 记下通知的编号:留言在「待处理」里处理掉时撤回它
                    team::log_stage(root, &m.id, &format!("noticed:{lid}"), now);
                }
            }
        }
    }
    // 链路计时:第一次在这台电脑上看到这条留言
    if !inbox.is_empty() {
        let seen = team::read_log(root);
        let now = gtree_net::ledger::now_secs();
        for m in &inbox {
            if !seen.iter().any(|(id, st, _)| *id == m.id && st == "received") {
                team::log_stage(root, &m.id, "received", now);
            }
        }
    }
    let changed = team::changed_identities(root);
    let enabled_names = team::known_teammates(root).into_iter().map(|p| team::clean(&p.name, 40, false)).collect();
    let squatted = team::squatted(root);
    let waiting = team::waiting_for(root, now);
    let replies = team::recent_replies(root, 3);
    TeamView { multi_person, enabled, share_error, withdraw_pending, teammates, collisions, inbox, enabled_names, squatted, changed, waiting, replies }
}

/// 文件页直接显示成图的扩展名(gpui 解得开的那些)。
pub fn is_image(rel: &str) -> bool {
    let ext = rel.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" | "tif" | "tiff")
}

/// 把用户展开过的懒目录各读一层插回文件树(子目录里展开过的也一层层读)。
/// 只读树里确实存在的那些 —— 切了 worktree、目录没了的就不读。
fn expand_lazy(
    dir: &std::path::Path,
    mut nodes: Vec<gtree_core::FileNode>,
    open: &std::collections::HashSet<String>,
) -> Vec<gtree_core::FileNode> {
    use gtree_core::filetree::{list_dir, splice};
    let mut kids: std::collections::HashMap<String, Vec<gtree_core::FileNode>> = Default::default();
    // 一轮读一层:读出来的子目录要是也展开过,下一轮再读它
    loop {
        let todo: Vec<(String, usize)> = nodes
            .iter()
            .filter(|n| n.lazy && open.contains(&n.path) && !kids.contains_key(&n.path))
            .map(|n| (n.path.clone(), n.depth + 1))
            .collect();
        if todo.is_empty() {
            return nodes;
        }
        for (p, d) in todo {
            kids.insert(p.clone(), list_dir(dir, &p, d));
        }
        nodes = splice(nodes, &kids);
    }
}

/// 「全部展开」一次最多展开几个目录(超了只展开树里排在前面的)。
pub const EXPAND_ALL_LIMIT: usize = 2000;

/// 「全部展开」后的折叠集。`dirs` 是树里的目录,按树的顺序:(路径, 被忽略, 懒目录)。
/// 被忽略的 / 没读过的懒目录一律折着;其余按顺序展开前 `limit` 个,后面的折着。
fn expand_all_collapsed(dirs: Vec<(String, bool, bool)>, limit: usize) -> std::collections::HashSet<String> {
    let mut opened = 0;
    dirs.into_iter()
        .filter_map(|(path, ignored, lazy)| {
            if ignored || lazy || opened >= limit {
                return Some(path);
            }
            opened += 1;
            None
        })
        .collect()
}

#[cfg(test)]
mod diff_file_count_tests {
    use super::diff_file_count;
    use gtree_core::{ChangeStatus, DiffSide, FileDiff};

    fn f(path: &str, status: ChangeStatus, side: Option<DiffSide>) -> FileDiff {
        FileDiff { path: path.into(), status, hunks: vec![], insertions: 1, deletions: 0, binary: false, old_text: None, side }
    }

    #[test]
    fn 部分暂存只算一次_改名新增删除各自计数() {
        use ChangeStatus::*;
        use DiffSide::*;
        let files = vec![
            // 部分暂存:已暂存 / 未暂存各一条,同一个文件
            f("src/a.rs", Modified, Some(Staged)),
            f("src/a.rs", Modified, Some(Unstaged)),
            // 新文件
            f("new.txt", Added, Some(Unstaged)),
            // 删除
            f("gone.txt", Deleted, Some(Staged)),
        ];
        assert_eq!(files.len(), 4);
        assert_eq!(diff_file_count(&files), 3);

        // 改名(--no-renames 拆成删旧 + 增新):两个路径
        let renamed = vec![f("old.rs", Deleted, Some(Staged)), f("new.rs", Added, Some(Staged))];
        assert_eq!(diff_file_count(&renamed), 2);

        // 提交之间的对比没有 side,条目数就是文件数
        let plain = vec![f("x", Modified, None), f("y", Added, None)];
        assert_eq!(diff_file_count(&plain), 2);
        assert_eq!(diff_file_count(&[]), 0);
    }
}

#[cfg(test)]
mod expand_all_tests {
    use super::expand_all_collapsed;

    #[test]
    fn 全部展开_被忽略的不展开_超上限的折着() {
        let d = |p: &str, ignored: bool, lazy: bool| (p.to_string(), ignored, lazy);
        let dirs = vec![d("a", false, false), d("a/b", false, false), d("node_modules", true, true), d("dist", true, false), d("z", false, false)];
        let c = expand_all_collapsed(dirs.clone(), 10);
        assert!(c.contains("node_modules") && c.contains("dist"));
        assert!(!c.contains("a") && !c.contains("a/b") && !c.contains("z"));
        let c = expand_all_collapsed(dirs, 2);
        assert!(!c.contains("a") && !c.contains("a/b"));
        assert!(c.contains("z"), "超过上限的按树的顺序折着");
    }
}


const GRAPH_BRANCHES_KEY: &str = "graph_branches";

/// 提交图画哪些分支。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphBranchMode {
    /// 画得下就全画,画不下自动挑一部分(默认)
    Auto,
    /// 按用户勾选
    Manual,
    /// 全部分支(画不下的线只留圆点)
    All,
}

/// 一次加载的起点:固定的一组分支(空 = 全部),或者这次要自动挑。
#[derive(Clone)]
pub(crate) enum GraphTips {
    Fixed(Vec<String>),
    Auto { current: Option<String>, ai_wts: Vec<PathBuf> },
}

/// 自动挑选时最多看多久以内有提交的分支:更老的不拿来凑满,线少一点也比塞进老分支强。
const AUTO_RECENT_SECS: i64 = 30 * 86_400;

/// 在后台跑:按起点加载提交图。自动模式返回挑的结果(第三项为 Some)。
fn load_graph_tips(
    root: &PathBuf,
    limit: usize,
    tips: &GraphTips,
    branches: &[BranchInfo],
    worktrees: &[WorktreeInfo],
    head_oid: Option<&str>,
    agent_since: Option<i64>,
) -> (Vec<CommitNode>, Vec<gtree_core::GraphRow>, Option<Option<Vec<String>>>) {
    match tips {
        GraphTips::Fixed(list) => {
            let nodes = gtree_core::graph::load_graph_filtered(root, limit, list, head_oid, agent_since).unwrap_or_default();
            let rows = gtree_core::graph::layout(&nodes);
            (nodes, rows, None)
        }
        GraphTips::Auto { current, ai_wts } => {
            let priority = auto_priority(current.as_deref(), &gtree_core::git_ops::default_branch(root), ai_wts, worktrees, branches);
            let all: Vec<String> = branches.iter().map(|b| b.name.clone()).collect();
            match gtree_core::graph::load_graph_auto(root, limit, &priority, &all, head_oid, agent_since, gtree_core::graph::MAX_LANES) {
                Ok(g) => (g.nodes, g.rows, Some(g.shown)),
                Err(_) => (vec![], vec![], None),
            }
        }
    }
}

/// 自动挑选的优先顺序:当前分支 → 主分支 → 有 AI 在干活的 worktree 的分支 → 其余 worktree 的分支 → 最近 30 天有提交的(新的在前)。
/// 本地和同名远程分支算一个(画的时候会一起画),只有远程的写 `origin/…`。
fn auto_priority(current: Option<&str>, main: &str, ai_wts: &[PathBuf], worktrees: &[WorktreeInfo], branches: &[BranchInfo]) -> Vec<String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let local: std::collections::HashSet<&str> = branches.iter().filter(|b| !b.is_remote).map(|b| b.name.as_str()).collect();
    let exists = |n: &str| branches.iter().any(|b| b.name == n);
    let mut out: Vec<String> = Vec::new();
    let push = |n: &str, out: &mut Vec<String>| {
        let n = if local.contains(n) || !exists(&format!("origin/{n}")) { n.to_string() } else { format!("origin/{n}") };
        if exists(&n) && !out.contains(&n) {
            out.push(n);
        }
    };
    if let Some(c) = current {
        push(c, &mut out);
    }
    push(main, &mut out);
    let wt_branch = |w: &WorktreeInfo| (!w.is_detached && !w.branch.is_empty()).then(|| w.branch.clone());
    for w in worktrees.iter().filter(|w| ai_wts.iter().any(|p| p == &w.path)) {
        if let Some(b) = wt_branch(w) {
            push(&b, &mut out);
        }
    }
    for w in worktrees {
        if let Some(b) = wt_branch(w) {
            push(&b, &mut out);
        }
    }
    let mut recent: Vec<&BranchInfo> = branches
        .iter()
        .filter(|b| now - b.time <= AUTO_RECENT_SECS && !b.name.ends_with("/HEAD"))
        .filter(|b| !b.is_remote || !b.name.strip_prefix("origin/").is_some_and(|n| local.contains(n)))
        .collect();
    recent.sort_by_key(|b| std::cmp::Reverse(b.time));
    for b in recent {
        push(&b.name, &mut out);
    }
    out
}
