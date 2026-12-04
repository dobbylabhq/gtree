use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::notification::{Notification, NotificationType};
use gpui_component::scroll::ScrollableElement;

use gpui_component::{h_flex, v_flex, ActiveTheme, WindowExt};

use crate::state::workspace::{GitOp, WorkspaceState};
use super::diff_view::*;
use super::common::{
    licon,
    section_header,
};


// 右键菜单 Git 操作 action:携带 worktree 索引 + 操作类型。
// 无需输入的(push/pull/fetch)直接执行;需输入的弹输入框。
#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = gtree, no_json)]
pub struct GitMenu {
    pub idx: usize,
    pub op: GitOp,
}

// Cmd/Ctrl+F:聚焦 Graph 搜索框。
#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = gtree, no_json)]
pub struct FocusGraphSearch;

// Cmd/Ctrl+Shift+F:全局搜索(跨文件内容)。
#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = gtree, no_json)]
pub struct GlobalFind;

// Cmd/Ctrl+G:下一个搜索命中;加 Shift 为上一个。
#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = gtree, no_json)]
pub struct FindNext;

#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = gtree, no_json)]
pub struct FindPrev;

// Cmd/Ctrl+P:快速跳转文件(模糊搜索)。
#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = gtree, no_json)]
pub struct QuickOpen;

// Cmd/Ctrl+Shift+P:命令面板(同一个浮层,输入框以 `>` 开头 = 找命令,删掉 `>` 就回到找文件,同 VSCode)。
#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = gtree, no_json)]
pub struct CommandPalette;

// Cmd/Ctrl+C:复制 Diff 内容中当前选中的行(仅在 diff 内容区有焦点时触发)。
#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = gtree, no_json)]
pub struct CopyDiffSelection;

/// Graph 中对某个 commit 的右键操作。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CommitKind {
    CopyHash,
    CreateBranch,
    AddTag,
    CherryPick,
    Revert,
    ResetSoft,
    ResetMixed,
    ResetHard,
    RebaseOnto,
}

#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = gtree, no_json)]
pub struct CommitMenu {
    /// 在哪个 worktree 上执行(当前 active worktree)
    pub wt: usize,
    /// 目标 commit 完整 oid
    pub oid: String,
    pub kind: CommitKind,
}

/// 对某个分支/tag 标签的右键操作。`name` 已是裸名(远程分支已去掉 origin/ 前缀)。
#[derive(Action, Clone, PartialEq, Eq)]
#[action(namespace = gtree, no_json)]
pub struct RefMenu {
    pub wt: usize,
    pub name: String,
    pub op: GitOp,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Overview,
    Graph,
    Diff,
    Snapshot,
    Chat,
    /// 协作:所有项目 / worktree / agent 的关系图,任意 worktree 可直接开工
    Network,
}

impl ActiveTab {
    /// 和 `--tab` 参数、「记住上次的页面」共用的名字。
    pub fn key(self) -> &'static str {
        match self {
            ActiveTab::Overview => "overview",
            ActiveTab::Graph => "graph",
            ActiveTab::Diff => "diff",
            ActiveTab::Snapshot => "snapshot",
            ActiveTab::Chat => "ai",
            ActiveTab::Network => "network",
        }
    }

    pub fn from_key(k: &str) -> Option<Self> {
        Some(match k {
            // 工作台取消了(方案 D 第 5 步):上次停在那里的,落到当前 worktree 的主页
            "overview" => ActiveTab::Chat,
            "graph" => ActiveTab::Graph,
            "diff" => ActiveTab::Diff,
            // AI 每一轮挪进了 AI 视图右面板的「改动」标签(方案 D 第 3 步);整页时间线只剩「旧版快照」返回用
            "snapshot" | "timeline" => ActiveTab::Chat,
            "ai" => ActiveTab::Chat,
            "network" | "inbox" => ActiveTab::Network,
            // 文件不再是单独一页:在这条线的主页里分到右边打开
            "file" => ActiveTab::Chat,
            _ => return None,
        })
    }

    /// 属于侧栏的「改动」(分段:AI 改动 / 提交历史 / 对比)。
    pub fn is_changes(self) -> bool {
        matches!(self, ActiveTab::Snapshot | ActiveTab::Graph | ActiveTab::Diff)
    }

    /// 侧栏上对应的那一项(「改动」的三段都算 Graph 那一项;文件预览不在侧栏上)。
    pub fn nav_group(self) -> Self {
        if self.is_changes() { ActiveTab::Graph } else { self }
    }
}

/// Graph 高级筛选:提交时间段。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GraphTimeFilter {
    All,
    Day,
    Week,
    Month,
    Quarter,
}

/// 顶部工具条高度(侧栏顶行、文件面板标题栏、主区工具条三者同高,底边线连成一条)。
/// 红绿灯放在 y=14、高 12,正好在这一条里垂直居中。
pub(crate) const TAB_BAR_H: Pixels = px(40.);

/// 前进 / 后退记的一个位置:哪个仓库、哪个 worktree、哪个视图;在文件页时还有哪个文件、哪一行。
#[derive(Clone, PartialEq)]
pub(crate) struct NavPoint {
    pub ws: std::path::PathBuf,
    pub worktree: usize,
    pub tab: ActiveTab,
    /// 文件页打开的文件(别的视图是 None)
    pub file: Option<String>,
    /// 跳到定义前后记下的行(0 起);渲染时自动比对的位置不带行
    pub line: Option<usize>,
}

impl NavPoint {
    /// 是不是同一个地方(不看行):渲染时比对「位置变了没有」用,同一文件里光标移动不算新的一步。
    pub(crate) fn same_place(&self, o: &NavPoint) -> bool {
        self.ws == o.ws && self.worktree == o.worktree && self.tab == o.tab && self.file == o.file
    }
}

impl GraphTimeFilter {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            GraphTimeFilter::All => crate::i18n::t().graph.tf_all,
            GraphTimeFilter::Day => crate::i18n::t().graph.tf_day,
            GraphTimeFilter::Week => crate::i18n::t().graph.tf_week,
            GraphTimeFilter::Month => crate::i18n::t().graph.tf_month,
            GraphTimeFilter::Quarter => crate::i18n::t().graph.tf_quarter,
        }
    }
    /// 截止到「现在往前」的秒数;None=不限。
    pub(crate) fn window_secs(&self) -> Option<i64> {
        match self {
            GraphTimeFilter::All => None,
            GraphTimeFilter::Day => Some(86_400),
            GraphTimeFilter::Week => Some(7 * 86_400),
            GraphTimeFilter::Month => Some(30 * 86_400),
            GraphTimeFilter::Quarter => Some(90 * 86_400),
        }
    }
    pub(crate) fn all() -> [GraphTimeFilter; 5] {
        [
            GraphTimeFilter::All,
            GraphTimeFilter::Day,
            GraphTimeFilter::Week,
            GraphTimeFilter::Month,
            GraphTimeFilter::Quarter,
        ]
    }
}

pub struct RootView {
    /// 已打开的多个 workspace(tab),`workspace` 始终 == workspaces[active_ws]
    pub workspaces: Vec<Entity<WorkspaceState>>,
    pub active_ws: usize,
    pub workspace: Entity<WorkspaceState>,
    pub active_tab: ActiveTab,
    /// Cmd+P 快速跳转面板是否打开
    pub(crate) quick_open: bool,
    /// 快速跳转的查询输入
    pub(crate) quick_input: Entity<InputState>,
    /// 结果列表中高亮的行(上下键移动)
    pub(crate) quick_cursor: usize,
    /// 打开浮层时当前文件编辑器的位置:(标签, 选区, 滚动)。`:` `@` 模式预览时会挪它,esc 关掉时还原
    pub(crate) quick_origin: Option<(super::file_tab::TabKey, std::ops::Range<usize>, Point<Pixels>)>,
    /// `#` 模式的结果缓存:(查询, 索引版本) 没变就不再排一遍(每帧都会画浮层)
    /// 当前 workspace notify 过几次(`on_workspace_changed` 里加一):按 workspace 数据缓存的东西拿它判过期
    pub(crate) ws_gen: u64,
    /// 提交图的逐行数据缓存(见 `graph_view::GraphItemsKey`)
    pub(crate) graph_items_cache: std::cell::RefCell<Option<(super::graph_view::GraphItemsKey, std::rc::Rc<Vec<super::graph_view::GraphRowItem>>)>>,
    pub(crate) quick_cache: std::cell::RefCell<Option<(String, Option<std::time::Instant>, Vec<super::quick_open::Hit>)>>,
    /// 文件模式的结果缓存:(键, 命中, 候选总数),键没变就不再对全部文件排一遍
    pub(crate) quick_files_cache: std::cell::RefCell<Option<(super::quick_open::QuickFilesKey, Vec<super::quick_open::Hit>, usize)>>,
    /// `:` 行号模式:当前文件的行数,按 (buffer, 读盘次数, 改动次数) 缓存
    pub(crate) quick_lines_cache: std::cell::Cell<Option<((EntityId, u64, u64), usize)>>,
    /// 每个 worktree 最近打开的文件(⌘P 空输入时排最前)
    pub(crate) file_mru: std::collections::HashMap<std::path::PathBuf, Vec<String>>,
    /// ⌘D / ⌘⇧L 正在做选区(按帧推进,见 views/editor_cmds.rs)
    pub(crate) occ_busy: bool,
    /// 文件树要滚到的那一行(面包屑点了目录 / 文件)
    pub(crate) tree_reveal: std::cell::RefCell<Option<String>>,
    /// 左侧文件面板是否展开。收起后不占任何宽度,只在 TabBar 最左留一个展开按钮
    pub(crate) files_panel: super::slide::Slide,
    /// 右面板的宽度(拖左边那条线改,跨启动记住;双击回到 `FILES_PANEL_W`)
    pub(crate) files_panel_w: f32,
    /// 正在拖右面板左边那条线
    pub(crate) files_panel_dragging: bool,
    /// Diff / 改动 / AI 每一轮 内容区左边的文件列表(收起后只剩一条窄栏,给代码让地方;跨启动记住)
    pub(crate) diff_files_panel: super::slide::Slide,
    /// 右面板停在「文件」还是「改动」
    pub(crate) right_tab: RightTab,
    /// 内置的 iOS 模拟器(右面板「模拟器」标签,见 `sim_panel`)
    pub(crate) sim: super::sim_panel::SimState,
    /// 主区域分屏:每条 worktree 自己的分法(每块一排标签;见 views/panes.rs)。记进 `~/.gtree/layouts.json`
    pub(crate) main_layouts: std::collections::HashMap<std::path::PathBuf, super::panes::PaneLayout>,
    /// 上次写进文件的布局(没变就不写)
    pub(crate) layouts_saved: String,
    /// 拖标签 / 文件时的落点(哪一块、哪个区)
    pub(crate) drop_hint: Option<(super::panes::PaneId, super::panes::Zone)>,
    /// 落点是「终端块的中间、拖的是文件树里的文件」:放下 = 在终端光标处插入路径(同 VS Code)
    pub(crate) drop_insert: bool,
    /// 打开文件时新分出来的文档块占多少(终端那块占 `split_ratio`)
    pub(crate) split_ratio: f32,
    /// 分屏容器上一帧的位置大小(判断放不放得下两块、文档块窄不窄)
    pub(crate) split_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// 正在拖分隔条(期间终端按住尺寸,松手再发)
    pub(crate) split_dragging: bool,
    /// 「在新窗口打开」的窗口们:(绝对路径, 窗口, 它用的内容 (worktree, 相对路径)),已经开着就拿到前面
    pub(crate) file_windows: Vec<(std::path::PathBuf, AnyWindowHandle, Option<super::file_tab::BufKey>)>,
    /// 下一次渲染时把焦点给焦点块里的文档(刚打开、⌘⌥→)
    pub(crate) doc_focus_pending: bool,
    /// 「未提交改动」那块窄(文件列表让位)
    pub(crate) doc_narrow: bool,
    /// 主区域里的文件标签,按 (worktree, 哪一块, 相对路径):每个一份自己的编辑器(见 views/file_tab.rs)
    pub(crate) file_tabs: std::collections::HashMap<super::file_tab::TabKey, super::file_tab::FileTab>,
    /// 刚打开、标签还没建出来(下一帧渲染时建)的文件:建好后把键盘给它、选中这里
    pub(crate) file_open_pending: Option<(super::file_tab::TabKey, Option<(usize, Option<(usize, usize)>)>)>,
    /// 打开着的文件的内容,按 (worktree, 相对路径):开在几处都共享这一份
    pub(crate) file_buffers: std::collections::HashMap<super::file_tab::BufKey, Entity<crate::state::file_buffer::FileBuffer>>,
    /// 文件树里正在就地新建 / 重命名的那一行(见 views/file_ops.rs)
    pub(crate) tree_edit: Option<super::file_ops::TreeEdit>,
    /// 各 worktree 上次看到的 HEAD(短 oid):变了(提交、切分支、拉取…)就让打开着的文件重读 HEAD 版本、
    /// 重算改动竖条(`sync_gutter_heads`)
    pub(crate) gutter_heads: std::collections::HashMap<std::path::PathBuf, String>,
    /// 点了编辑器行号旁的改动标记:弹出的那一块旧内容(见 views/git_gutter.rs)
    pub(crate) hunk_peek: Option<super::git_gutter::HunkPeek>,
    /// 文件树的滚动;打开文件(快速跳转、搜索结果…)后滚到那一行
    pub(crate) file_tree_scroll: UniformListScrollHandle,
    /// 文件树已经定位过的文件。和打开的文件不同 = 还没滚过去;在树里点的那行直接记上,不滚
    pub(crate) file_tree_revealed: std::cell::RefCell<Option<String>>,
    /// 文件树自己的焦点(点树里的行时拿到):焦点在树上时 F2 / ↩ 就地重命名选中行(见 views/file_ops.rs)
    pub(crate) file_tree_focus: FocusHandle,
    /// 树里点选的那一行 + 点它时打开着的文件。打开的文件后来换了(⌘P、点标签…)就当没选,高亮回到打开的文件
    pub(crate) tree_selected: Option<(String, Option<String>)>,
    /// 这次就地重命名是从树上按键开始的:取消 / 改完把焦点还给树
    pub(crate) tree_refocus: bool,
    /// 左侧栏(视图导航 + 项目)是否展开
    pub(crate) sidebar: super::slide::Slide,
    /// 侧栏里用户手动收起了哪些项目(按项目根记,不按「当前项目」记一个 bool):
    /// 切到别的项目再从露出来的线 / 待处理 / ⌘P 切回来,收起状态照旧(见 `sidebar::ProjectFolds`)
    pub(crate) project_folds: super::sidebar::ProjectFolds,
    /// 侧栏几个能收起的块的开合动画(目标值跟各自的 bool 走):当前项目的 worktree 列表、「已合并 · N」、
    /// 「AI 临时工作区 · N」、开始页「看是哪些」展开的同改清单
    pub(crate) project_reveal: super::slide::Reveal,
    /// 当前项目收起时露出来的「在用的线」(和 `project_reveal` 反着开合)
    pub(crate) project_inuse_reveal: super::slide::Reveal,
    pub(crate) merged_reveal: super::slide::Reveal,
    pub(crate) ai_temp_reveal: super::slide::Reveal,
    pub(crate) overlap_reveal: super::slide::Reveal,
    /// 侧栏一条线开着 ≥2 个 agent 时下面的子行(按 worktree 记开合,见 `agent_rows.rs`)
    pub(crate) agent_rows: super::agent_rows::AgentRows,
    pub(crate) agent_rows_animating: bool,
    /// 侧栏项目列表的滚动:展开着的项目标题滚出顶部时吸顶(`render_sidebar`)
    pub(crate) sidebar_scroll: ScrollHandle,
    /// 右面板标签栏(文件 / 改动 / 搜索 / 模拟器)的横向滚动:面板窄时标签自己滚,右边的按钮不被挤
    pub(crate) right_tabs_scroll: ScrollHandle,
    /// (上次选中的是第几个标签, 还要再滚几帧):选中的标签换了就把它滚进视野,见 `render_file_panel`
    pub(crate) right_tabs_reveal: std::cell::Cell<(u8, u8)>,
    /// AI 工具临时建的 worktree(侧栏一组、工作台卡片)展开着
    pub(crate) ai_temp_open: bool,
    /// 布局改版(方案 D)后给老用户弹一次「东西挪到哪了」:还没弹过且以前用过(偏好里有上次的页面)
    pub(crate) layout_hint_pending: bool,
    /// 侧栏「已合并 · N」折叠组展开没有(默认收着)
    pub(crate) merged_open: bool,
    /// 侧栏「队友」一节里点了「开启」、正在看确认说明
    pub(crate) team_confirm: bool,
    /// 前进 / 后退。位置在渲染时比对记录(见 `track_nav`),不用在每个改视图的地方埋点
    pub(crate) nav_back: Vec<NavPoint>,
    pub(crate) nav_fwd: Vec<NavPoint>,
    pub(crate) nav_last: Option<NavPoint>,
    /// 顶部空白处按下了左键,鼠标一动就开始拖窗口(见 `drag_region`)
    pub(crate) title_drag: std::rc::Rc<std::cell::Cell<bool>>,
    /// 跳到定义:每个 worktree 一份按名字的符号索引(`views/code_nav.rs`)
    pub(crate) code_indexes: std::collections::HashMap<std::path::PathBuf, super::code_nav::WtIndex>,
    /// 编辑器的定义提供者和这里共享的状态(现在打开的文件、上一次查到的候选)
    pub(crate) code_nav: super::code_nav::SharedNav,
    /// 同名定义不止一处时的选择框
    pub(crate) def_picker: Option<super::code_nav::DefPicker>,
    /// 内嵌终端里 ⌘ 点了图片路径 /「[Image #N]」弹出的预览(`views/image_preview.rs`)
    pub(crate) image_preview: Option<super::image_preview::ImagePreview>,
    /// 按住 ⌘ 悬停图片路径时浮在鼠标旁边的小预览
    pub(crate) image_hover: Option<super::image_preview::HoverPreview>,
    pub(crate) image_preview_focus: FocusHandle,
    pub(crate) def_picker_focus: FocusHandle,
    /// 新打开的 Markdown 看源码还是预览(默认看预览;切过一次,之后新开的都按那次的选择)
    pub(crate) md_source: bool,
    /// 侧栏正在改名的项目:(第几个项目, 输入框, 它的订阅)
    pub(crate) project_rename: Option<(usize, Entity<InputState>, Subscription)>,
    /// 文件页右边的「提交历史」栏
    pub(crate) file_history_panel: super::slide::Slide,
    pub(crate) file_history_scroll: UniformListScrollHandle,
    /// 跨文件搜索(右面板「搜索」标签,⌘⇧F)的搜索框
    pub(crate) global_find_input: Entity<InputState>,
    /// 全局搜索的「文件范围」输入框(`*.rs  !tests`)
    pub(crate) global_find_files: Entity<InputState>,
    /// 全局搜索的结果、选项与列表状态(见 views/find.rs)
    pub(crate) gfind: super::find::FindState,
    /// AI tab 的内嵌终端,每个 worktree 一个(见 views/ai_terminal.rs)
    pub(crate) ai_terminals: std::collections::HashMap<std::path::PathBuf, super::ai_terminal::WtTerminals>,
    /// 终端里的查找条(⌘F,见 views/term_find.rs);同时只开一个
    pub(crate) term_find: Option<super::term_find::TermFind>,
    /// 下一次渲染时把焦点给终端(刚起、切回 AI tab、续接之后)
    pub(crate) ai_focus_pending: bool,
    /// 分屏块标签条的横向滚动:每块一个句柄 + 上次滚进可见区的「(选中项, 标签数, 块宽)」+ 还要再滚几帧(换了才滚,不跟用户手动滚动抢)
    pub(crate) pane_tab_scroll: std::collections::HashMap<(std::path::PathBuf, u32), (gpui::ScrollHandle, Option<(usize, usize, u32)>, u8)>,
    /// ⌘T 的「开哪个 agent」选择框:Some(高亮的那一项)。没装 Codex 时 ⌘T 直接开 Claude Code,不弹
    pub(crate) agent_picker: Option<usize>,
    pub(crate) agent_picker_focus: FocusHandle,
    /// 左下角「端口」浮层(`views/ports.rs`)
    pub(crate) ports: super::ports::PortsState,
    pub(crate) ports_focus: FocusHandle,
    /// AI 标签条上「+」的位置(上一帧画出来的),⌘T 的选择框贴着它弹出
    pub(crate) new_btn_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// 开始页:每条线和主分支比的结果(后台算,见 `start_page::line_vs`)与正在算的
    pub(crate) line_vs: super::start_page::LineVs,
    pub(crate) line_vs_pending: std::collections::HashSet<std::path::PathBuf>,
    /// 开始页:这条线是不是「变基后和远端分叉、远端的改动本地都有」(和 `line_vs` 一起算)
    pub(crate) line_rewritten: std::collections::HashMap<std::path::PathBuf, bool>,
    /// 正在跑的 git 操作,按 worktree 路径记(切走再切回来仍显示「正在拉取…」;同一条线跑着时按钮禁用防重复点)
    pub(crate) git_busy: std::collections::HashMap<std::path::PathBuf, GitOp>,
    /// git 已经跑完、等这次重载把新状态读回来的(读回来才清 `git_busy`:按钮别先变回「拉取」、下一帧整行才消失)
    pub(crate) git_settling: std::collections::HashSet<std::path::PathBuf>,
    /// 每个终端 tab 上次查「看过了没」的时间(`agent::mark_seen` 限频)
    pub(crate) seen_checked: std::collections::HashMap<String, std::time::Instant>,
    /// 双击了历史里的这个会话:回放读完就直接续接(见 `resume_history_on_load`)
    pub(crate) resume_on_load: Option<String>,
    /// 回放历史用的只显示终端:(session id, 视图)。离开回放时丢掉
    pub(crate) replay_term: Option<(String, Entity<gpui_term::TerminalView>)>,
    /// AI tab 左侧的历史会话列表 + 只读回放
    pub(crate) history: Entity<crate::state::history::HistoryState>,
    /// 上次用来过滤历史会话的 worktree 路径;变了才重新刷新(见 `sync_history_roots`)
    pub(crate) history_roots: Vec<std::path::PathBuf>,
    pub(crate) history_scroll: UniformListScrollHandle,
    /// 时间线 tab 左侧的轮次列表
    pub(crate) timeline_scroll: UniformListScrollHandle,
    /// 时间线是否也列出没改文件的轮次(纯问答)。默认不列
    pub(crate) timeline_show_qa: bool,
    /// 右面板「改动」下半「AI 每一轮」收起来了(只在面板底部留一行标题)。跨启动记住
    pub(crate) turns_collapsed: bool,
    /// 一轮详情里 AI 的回复:默认只露 4 行,展开 / 收起是阻尼动画(换一轮就收回去)
    pub(crate) turn_reply: super::slide::Slide,
    /// 回复全文排出来有多高(透明 canvas 量的),展开动画按它走
    pub(crate) turn_reply_h: std::rc::Rc<std::cell::Cell<f32>>,
    /// 右面板「AI 每一轮」的开合动画(open = 展开;目标值跟 `turns_collapsed` 走)
    pub(crate) turns_panel: super::slide::Slide,
    /// 「改动」标签整块多高、上半「未提交改动」多高(都是量的):算「AI 每一轮」展开时该占多高,开合动画按它插值
    pub(crate) turns_open_h: std::rc::Rc<std::cell::Cell<f32>>,
    pub(crate) turns_top_h: std::rc::Rc<std::cell::Cell<f32>>,
    /// 历史对话弹窗里的搜索框
    pub(crate) history_search: Entity<InputState>,
    /// ⌘Y 的历史对话弹窗开着没有
    pub(crate) history_modal: bool,
    /// 历史浮层里高亮的会话
    pub(crate) history_sel: Option<String>,
    /// ⌘Y 会话列表的行缓存(历史变了就清,见 `chat::SessionRowsCache`)
    pub(crate) history_rows_cache: std::cell::RefCell<super::chat::SessionRowsCache>,
    /// ⌘Y 浮层只看当前 worktree(跨启动记住)
    pub(crate) history_only_wt: bool,
    /// 协作视图的数据(所有项目、依赖、agent 之间的往来)
    pub(crate) network: Entity<crate::state::network::NetworkState>,
    /// 协作图上选中的 worktree(底部浮出输入框)
    pub(crate) net_selected: Option<std::path::PathBuf>,
    pub(crate) net_input: Entity<InputState>,
    pub(crate) net_error: Option<String>,
    /// 协作图上展开了全部 worktree 的项目(默认只显示几个)
    pub(crate) net_expanded: std::collections::HashSet<std::path::PathBuf>,

    /// 关系图缩放:None = 自动适应宽度(放得下就 100%),Some = 用户手动调过
    pub(crate) net_zoom: Option<f32>,
    /// 上一帧实际用的倍率(含自动适应算出来的),键盘缩放从它出发
    pub(crate) net_zoom_now: f32,
    /// 关系图的滚动位置;按住拖动平移时记下(按下的位置, 当时的滚动偏移)
    pub(crate) net_board_scroll: ScrollHandle,
    pub(crate) net_pan: Option<(Point<Pixels>, Point<Pixels>)>,
    /// 待处理页关系图视口上一帧的位置大小(算「放进窗口」和缩放锚点用)
    pub(crate) net_view_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// 协作页:展开了「所有项目和它们的关系」(关系图 + AI 往来),本次运行内记住
    pub(crate) net_graph_open: bool,
    /// 所有项目里各 worktree 的 AI 状态(`agent_watch.rs` 每 2 秒扫):系统通知、侧栏「待处理」的数字
    pub(crate) agent_watch: std::collections::HashMap<std::path::PathBuf, super::agent_watch::Watched>,
    /// 扫过至少一轮(第一轮只记下来,不补发启动前就在等的通知)
    pub(crate) agent_watch_ready: bool,
    /// `agent_watch` 的键规范化之后 → 原键(扫描时在后台算好;协作视图拿写法不同的路径查时用)
    pub(crate) agent_watch_canon: std::collections::HashMap<std::path::PathBuf, std::path::PathBuf>,
    /// 上次退出时开着的 AI 标签,启动后第一帧接回(见 `session_restore`)
    pub(crate) sessions_to_restore: super::session_restore::Saved,
    /// 已经接回过了(之后才开始记新的,别把还没用的记录盖掉)
    pub(crate) sessions_restored: bool,
    /// 最近一次写进 `~/.gtree/sessions.json` 的(没变不写)
    pub(crate) sessions_saved: Option<super::session_restore::Saved>,
    /// `agent_watch` 每轮按标签标记留的 hook 状态(会话恢复用,免得再读一遍文件)
    pub(crate) tab_sessions: std::collections::HashMap<String, gtree_core::AgentState>,
    /// 续接的会话 id → 标题(标题里拿不到话题的 agent 的标签名用,后台查好存这里,见 `refresh_tab_names`)
    pub(crate) resumed_titles: std::collections::HashMap<String, String>,
    /// 正在后台查 `resumed_titles`(一次只跑一个)
    pub(crate) resumed_titles_busy: bool,
    /// 每个 worktree 上次发通知的时间(同一条线 10 秒内不连响)
    pub(crate) notified_at: std::collections::HashMap<std::path::PathBuf, i64>,
    /// 被迫停下的会话发过哪些通知:(worktree, 中断时刻) 停下时那条、(worktree, -恢复时刻) 额度恢复那条(见 `views/stopped.rs`)
    pub(crate) stop_notified: std::collections::HashSet<(std::path::PathBuf, i64)>,
    /// 唯一的定时器:定在最早的「额度恢复」时刻(没有等恢复的会话就没有它)。(定在哪一刻, 任务)
    pub(crate) stop_timer: Option<(i64, gpui::Task<()>)>,
    /// 「改动」上次停在哪一段;None = 还没进过(第一次进按连没连上 Claude Code 决定)
    pub(crate) changes_seg: Option<ActiveTab>,
    /// 待处理里点过「知道了」的条目(键里带着时间 / 两边状态,情况变了会重新出现)
    pub(crate) net_dismissed: std::collections::HashSet<String>,
    /// 待处理事情列表:键盘焦点、选中第几行、每行能做什么(渲染时记下)、展开着的那条回答
    pub(crate) net_focus: FocusHandle,
    /// 待处理键盘选中的那一行(按行的 key 记,不按第几行 —— 列表每隔几秒刷新、顺序会变,
    /// 按下标记会让框跳到别的行上)
    pub(crate) net_cursor: Option<String>,
    pub(crate) net_rows: std::cell::RefCell<Vec<super::network::NetRow>>,
    pub(crate) net_answer_open: Option<i64>,
    /// 打开某个项目后要切到的 worktree(列表加载好再切)
    pub(crate) pending_worktree: Option<std::path::PathBuf>,
    /// `gtree <文件>` / Finder 打开 / 终端里 ⌘ 点:切到那条线之后要在主区域打开的文件(见 views/open_paths.rs)
    pub(crate) pending_open: Option<super::open_paths::PendingOpen>,
    /// Diff 对比端选择器搜索框
    pub(crate) diff_search: Entity<InputState>,
    /// Diff / 快照文件列表过滤框(按文件名/路径过滤)
    pub(crate) diff_file_search: Entity<InputState>,
    /// Diff 内容字符级选择:锚点 (行 index, 行内字节偏移)(按下处)
    pub(crate) diff_sel_anchor: Option<(usize, usize)>,
    /// Diff 内容字符级选择:焦点 (行 index, 行内字节偏移)(拖动/Shift 扩展处)
    pub(crate) diff_sel_focus: Option<(usize, usize)>,
    /// Diff 内容区焦点(让 Cmd+C 复制选中行有 dispatch 入口)
    pub(crate) diff_content_focus: FocusHandle,
    /// 选择面板开关:Some(true)=左侧, Some(false)=右侧, None=关闭
    pub(crate) diff_picker: Option<bool>,
    /// 选择向导第 1 步选中的 worktree 索引;None=仍在第 1 步(选 worktree)
    pub(crate) diff_picker_wt: Option<usize>,
    // ── 各滚动区域的句柄(用于显示滚动条)──
    pub(crate) graph_scroll: UniformListScrollHandle,
    pub(crate) graph_filter_branch_scroll: UniformListScrollHandle,
    pub(crate) diff_files_scroll: UniformListScrollHandle,
    pub(crate) diff_lines_scroll: UniformListScrollHandle,
    pub(crate) diff_branch_scroll: UniformListScrollHandle,
    pub(crate) picker_wt_scroll: ScrollHandle,
    /// Git 操作输入弹窗:Some((worktree 索引, 操作))
    /// (worktree 索引, 操作, 关联的 commit oid——CreateBranchAt/AddTag 在此提交上操作)
    pub(crate) git_prompt: Option<(usize, GitOp, Option<String>)>,
    pub(crate) git_prompt_input: Entity<InputState>,
    /// 分支选择弹窗是否显示远程分支
    pub(crate) git_prompt_show_remote: bool,
    /// 二次确认弹窗:Some((worktree 索引, 操作, 已输入/选择的参数))
    pub(crate) git_confirm: Option<(usize, GitOp, String, Option<String>)>,
    /// 顶部 ＋ 的"打开/最近"下拉是否展开
    pub(crate) open_menu: bool,
    /// 状态栏「别处开着的 AI」展开的是第几组(见 `status_bar::render_ai_elsewhere_menu`)
    pub(crate) ai_elsewhere_menu: Option<usize>,
    /// Clone 仓库弹窗(输入 URL,复用 git_prompt_input)
    pub(crate) clone_prompt: bool,
    /// clone 进行中:Some(url)(顶部浮动横幅显示进度)
    pub(crate) cloning: Option<String>,
    /// 工作台改动面板:提交信息输入(「提交已暂存」用)
    /// 提交信息:多行,随内容变高(1–4 行),再多就在框里滚动。别再高了 —— 6 行时把上面的文件列表挤没了(用户报过)
    pub(crate) commit_msg_input: Entity<gpui_component::input::TextareaState>,
    /// 工作台改动面板文件列表滚动句柄
    pub(crate) status_scroll: UniformListScrollHandle,
    // ── Graph 搜索 / 高级筛选 ──
    /// 快速搜索框(匹配 message / oid / 作者 / 分支标签)
    pub(crate) graph_search: Entity<InputState>,
    /// 提交人筛选输入
    pub(crate) graph_author: Entity<InputState>,
    /// 高级筛选面板是否展开
    pub(crate) graph_filter_open: bool,
    /// 分支筛选下拉是否展开
    pub(crate) graph_branch_pick: bool,
    /// 时间段筛选
    pub(crate) graph_time_filter: GraphTimeFilter,
    /// 时间段下拉是否展开
    pub(crate) graph_time_pick: bool,
    /// 当前定位到第几个匹配(上/下一个导航)
    pub(crate) graph_match_cursor: usize,
    /// 是否在 Graph 行内显示 tag 标签(工具栏开关;tag 多的仓库可关掉降噪)
    pub(crate) graph_show_tags: bool,
    /// 是否隐藏已合并进主分支的分支标签(工具栏开关;默认显示并带「已合并」徽标)
    pub(crate) graph_hide_merged: bool,
    // ── Graph commit 展开抽屉 ──
    /// 当前展开的 commit 索引(底部抽屉显示其改动文件)
    pub(crate) graph_expanded: Option<usize>,
    /// 文件视图:true=目录树, false=平铺列表
    pub(crate) graph_file_tree: bool,
    /// 抽屉里完整提交信息是否展开(头部按钮切换;默认收起,只在有正文时显示按钮)
    pub(crate) graph_drawer_msg_open: bool,
    /// 抽屉展开进度 0.0~1.0(阻尼插值,开合双向动画)
    pub(crate) graph_drawer_progress: f32,
    /// 动画目标(0=收起,1=展开)
    pub(crate) graph_drawer_target: f32,
    /// 动画循环是否在运行(防重入)
    pub(crate) graph_drawer_animating: bool,
    pub(crate) graph_drawer_scroll: UniformListScrollHandle,
    // ── Graph 右侧 Stash 抽屉(挤压 graph,横向阻尼动画;切 tab 隐藏)──
    pub(crate) graph_stash_open: bool,
    pub(crate) graph_stash_progress: f32,
    pub(crate) graph_stash_target: f32,
    pub(crate) graph_stash_animating: bool,
    pub(crate) graph_stash_scroll: UniformListScrollHandle,
    /// 抽屉中选中预览 diff 的文件(commit_files 索引);None=显示文件列表
    pub(crate) graph_drawer_file: Option<usize>,
    /// 根焦点句柄(让全局快捷键 Cmd+F 有 dispatch 入口)
    pub(crate) focus_handle: FocusHandle,
    /// 二次确认弹窗焦点(支持回车确认 / Esc 取消)
    pub(crate) confirm_focus: FocusHandle,
    /// Diff 文件列表:true=目录树, false=平铺
    pub(crate) diff_file_tree: bool,
    /// Diff 内容区里显示全文的文件(按 `FileDiff::key`);其余只看变更
    pub(crate) diff_full_files: std::collections::HashSet<String>,
    /// 收起来只剩标题的文件(按 `FileDiff::key`)
    pub(crate) diff_hidden_files: std::collections::HashSet<String>,
    /// 当前 Diff / 快照内容区展开后的行(见 `RootView::diff_rows`)
    pub(crate) diff_lines_cache: std::cell::RefCell<Option<DiffLinesCache>>,
    /// 按块操作前记下的视口位置,刷新后对回去(见 `RootView::remember_hunk_anchor`)
    pub(crate) diff_anchor: std::cell::RefCell<Option<DiffAnchor>>,
    /// 等着执行(撤销要先确认)的按块操作
    pub(crate) hunk_pending: Option<HunkPending>,
    /// 正在跑的按块操作:(文件键, 第几块, 开始时 `diff_refresh_gen`)—— 刷新出新 diff 之前那一块显示「进行中」
    pub(crate) hunk_busy: Option<(String, u32, u64)>,
    /// Diff 树中已折叠的目录完整路径
    pub(crate) diff_collapsed: std::collections::HashSet<String>,
    /// 切到 Graph 时定位到当前 worktree 分支(一次性)
    pub(crate) graph_locate_head: std::cell::Cell<bool>,
    /// 工作台顶部重叠警告条是否展开为列表
    pub(crate) overlap_expanded: bool,
    /// 工作台里干净又空闲的 worktree 展开着(默认折起来)
    pub(crate) ov_quiet_open: bool,
    pub(crate) _subs: Vec<Subscription>,
    /// 对当前 active workspace 的订阅。它的后台刷新(自动 fetch、文件监听、
    /// agent 状态轮询)不伴随用户交互,不订阅就只能等下次因别的原因重绘时才更新。
    /// 切 workspace tab 时要换成新 entity,故单独存一份而不是塞进 `_subs`。
    pub(crate) _ws_sub: Option<Subscription>,
    /// 侧栏 / 主内容区 / 文件面板的缓存区块,以及让它们跟上数据的订阅(见 `views/section.rs`)
    pub(crate) sections: super::section::Sections,
    /// 输入框占位文字是按哪种语言设的。切换语言后渲染时发现不一致就统一重设
    /// (`InputState` 的占位文字是建的时候给定的,不会跟着 `t()` 变)
    pub(crate) placeholder_lang: crate::i18n::Lang,
}

impl RootView {
    pub fn new(
        workspace: Option<Entity<WorkspaceState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let history = cx.new(|_| crate::state::history::HistoryState::new());
        let ph = &crate::i18n::t().root;
        let net_input = cx.new(|cx| InputState::new(window, cx).placeholder(ph.ph_net_input));
        let quick_input = cx.new(|cx| InputState::new(window, cx).placeholder(ph.ph_quick_open));
        // 跳到定义:每个文件标签的编辑器各有一个定义提供者,共享这一份(见 views/file_tab.rs)
        let code_nav: super::code_nav::SharedNav = Default::default();
        let global_find_input = cx.new(|cx| InputState::new(window, cx).placeholder(ph.ph_global_find));
        let global_find_files = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t().find.ph_files));
        let diff_search = cx.new(|cx| InputState::new(window, cx).placeholder(ph.ph_diff_branch));
        let diff_file_search = cx.new(|cx| InputState::new(window, cx).placeholder(ph.ph_diff_file));
        let history_search = cx.new(|cx| InputState::new(window, cx).placeholder(ph.ph_history));
        let git_prompt_input = cx.new(|cx| InputState::new(window, cx));
        let graph_search = cx.new(|cx| InputState::new(window, cx).placeholder(ph.ph_graph_search));
        let graph_author = cx.new(|cx| InputState::new(window, cx).placeholder(ph.ph_graph_author));
        let commit_msg_input =
            cx.new(|cx| gpui_component::input::TextareaState::new(window, cx).auto_grow(1, 4).placeholder(ph.ph_commit_msg));
        // 调试版截图验收用:GTREE_DEBUG_COMMIT_MSG=<文字> 预先填进提交信息框(看它随内容变高)
        if let Some(v) = cfg!(debug_assertions).then(|| std::env::var("GTREE_DEBUG_COMMIT_MSG").ok()).flatten() {
            commit_msg_input.update(cx, |s, cx| s.set_value(v.replace("\\n", "\n"), window, cx));
        }
        let subs = vec![
            // 退出时记一次(选中的 worktree 换了不会触发上面那几处)
            cx.on_app_quit(|this, cx| {
                this.save_open_projects(cx);
                async {}
            }),
            // 历史列表与回放是后台读完才回来的:history 里的 notify 只通知它自己的观察者,
            // 不显式 observe 的话 RootView 永远不重绘
            // 双击历史会话时等的就是这里:回放读完才知道能不能续接
            cx.observe_in(&history, window, |this, _h, window, cx| {
                this.history_rows_cache.borrow_mut().clear();
                this.resume_if_loaded(window, cx);
                // 弹窗开着时列表才读回来(或搜索结果换了):还没选中的,替它选上第一条
                this.history_autoselect(cx);
                cx.notify();
            }),
            // 历史对话搜索:输入即搜(内存子串匹配,毫秒级)
            // ↩ 继续这个会话、⌘↩ 只看(历史弹窗里)
            cx.subscribe_in(&history_search, window, |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let q = input.read(cx).value().to_string();
                    this.history_sel = None;
                    this.history.update(cx, |h, cx| h.search(q, cx));
                }
                InputEvent::PressEnter { secondary, .. } if this.history_modal => this.history_confirm(*secondary, window, cx),
                _ => {}
            }),
            // 全局搜索:输入即搜。git grep 要起子进程(实测 100~400ms),停顿一下再发起;
            // ↩ 打开选中的那条(结果还没跟上时立刻搜)
            cx.subscribe(&global_find_input, |this, _i, ev: &InputEvent, cx| match ev {
                InputEvent::Change => this.schedule_global_find(cx),
                InputEvent::PressEnter { .. } => this.global_find_enter(cx),
                _ => {}
            }),
            cx.subscribe(&global_find_files, |this, _i, ev: &InputEvent, cx| match ev {
                InputEvent::Change => this.schedule_global_find(cx),
                InputEvent::PressEnter { .. } => this.global_find_enter(cx),
                _ => {}
            }),
            // 协作视图的输入框:↩ 新开会话,⌘↩ 问它的 agent
            cx.subscribe_in(&net_input, window, |this, _i, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary, .. } = ev {
                    this.net_submit(*secondary, window, cx);
                }
            }),
            // 输入变了就把光标拉回第一条,否则会停在旧结果的位置上
            cx.subscribe_in(&quick_input, window, |this, _input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => this.palette_changed(window, cx),
                InputEvent::PressEnter { .. } => this.quick_open_confirm(window, cx),
                _ => {}
            }),
            cx.subscribe(&diff_search, |_this, _input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            // 文件过滤框:输入变化即重渲染列表
            cx.subscribe(&diff_file_search, |_this, _input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            // 输入框回车 = 确认提交(clone 弹窗复用该输入框,回车 = 选目录并 clone)
            cx.subscribe_in(&git_prompt_input, window, |this, _input, ev: &InputEvent, window, cx| {
                match ev {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => {
                        if this.clone_prompt {
                            this.submit_clone(window, cx);
                        } else {
                            this.submit_git_prompt(window, cx);
                        }
                    }
                    _ => {}
                }
            }),
            // 搜索框:输入变化重置游标;回车跳下一个匹配(Shift+回车上一个)
            cx.subscribe(&graph_search, |this, _input, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    this.graph_match_cursor = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { shift, .. } => {
                    this.graph_nav_match(if *shift { -1 } else { 1 }, cx);
                }
                _ => {}
            }),
            cx.subscribe(&graph_author, |_this, _input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            // 提交信息输入:变化即重渲染(「提交已暂存」按钮的可用态跟随输入)
            cx.subscribe(&commit_msg_input, |_this, _input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        // 有初始仓库 → 首个 workspace 即激活 tab:立即拉取 + 启动定时拉取;
        // 无(从 Dock/Finder 启动等)→ 欢迎页:tabs 为空,workspace 字段放一个
        // 惰性占位 Entity(repo=None、永不 set_active,不跑任何 git/定时任务),
        // 使所有 `self.workspace` 读取点无需改成 Option —— 欢迎页不渲染那些路径。
        let (workspaces, workspace) = match workspace {
            Some(ws) => {
                ws.update(cx, |w, cx| w.set_active(true, cx));
                (vec![ws.clone()], ws)
            }
            None => (
                Vec::new(),
                cx.new(|cx| WorkspaceState::new(std::path::PathBuf::new(), cx)),
            ),
        };
        // 聚焦 root,让全局快捷键(Cmd+F)有 dispatch 入口
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let confirm_focus = cx.focus_handle();
        let diff_content_focus = cx.focus_handle();
        let ws_sub = cx.observe(&workspace, Self::on_workspace_changed);
        // 盯着所有项目里 AI 会话的状态:系统通知、侧栏「待处理」的数字
        Self::start_agent_watch(window, cx);
        Self::start_port_watch(window, cx);
        // 上次退出时开着的 AI 标签原位接回(等这一帧建完再起终端)
        cx.defer_in(window, |this, window, cx| this.restore_sessions(window, cx));
        Self::start_remote_service(window, cx);
        crate::agent_args::init(window, cx);
        Self::start_sim_watch(cx);

        // 侧栏项目的开合重启后照旧(`~/.gtree/settings.json`);启动时的当前项目收着就直接按收起画,不走动画
        let project_folds = super::sidebar::ProjectFolds::load();
        let start_collapsed = project_folds.is_collapsed(&workspace.read(cx).root);
        let sessions_to_restore = super::session_restore::load();

        Self {
            confirm_focus,
            diff_file_search,
            diff_sel_anchor: None,
            diff_sel_focus: None,
            diff_content_focus,
            diff_file_tree: true,
            diff_full_files: Default::default(),
            diff_hidden_files: Default::default(),
            diff_lines_cache: std::cell::RefCell::new(None),
            diff_anchor: std::cell::RefCell::new(None),
            hunk_pending: None,
            hunk_busy: None,
            diff_collapsed: std::collections::HashSet::new(),
            workspaces,
            active_ws: 0,
            workspace,
            history,
            history_roots: Vec::new(),
            history_scroll: UniformListScrollHandle::new(),
            timeline_scroll: UniformListScrollHandle::new(),
            timeline_show_qa: false,
            turns_collapsed: crate::prefs::get_i64(super::snapshot::TURNS_COLLAPSED_KEY) == Some(1),
            turn_reply: super::slide::Slide::new(false),
            turn_reply_h: Default::default(),
            turns_panel: super::slide::Slide::new(crate::prefs::get_i64(super::snapshot::TURNS_COLLAPSED_KEY) != Some(1)),
            turns_open_h: Default::default(),
            turns_top_h: Default::default(),
            history_search,
            // 调试版截图验收用:GTREE_DEBUG_HISTORY_OPEN=1 启动就打开历史弹窗(配 --tab ai)
            history_modal: cfg!(debug_assertions) && std::env::var_os("GTREE_DEBUG_HISTORY_OPEN").is_some(),
            history_sel: None,
            history_rows_cache: Default::default(),
            history_only_wt: crate::prefs::get_i64("history.only_worktree") == Some(1),
            network: cx.new(|_| crate::state::network::NetworkState::new()),
            net_selected: None,
            net_input,
            net_error: None,
            net_expanded: Default::default(),
            net_zoom: None,
            net_zoom_now: 1.,
            net_board_scroll: ScrollHandle::new(),
            net_pan: None,
            net_view_bounds: Default::default(),
            // 调试版截图验收用:GTREE_DEBUG_GRAPH_OPEN=1 进来就展开关系图
            net_graph_open: cfg!(debug_assertions) && std::env::var_os("GTREE_DEBUG_GRAPH_OPEN").is_some(),
            agent_watch: Default::default(),
            agent_watch_ready: false,
            agent_watch_canon: Default::default(),
            notified_at: Default::default(),
            stop_notified: Default::default(),
            stop_timer: None,
            changes_seg: None,
            net_dismissed: Default::default(),
            net_focus: cx.focus_handle(),
            net_cursor: None,
            net_rows: Default::default(),
            net_answer_open: None,
            pending_worktree: None,
            pending_open: None,
            quick_open: false,
            quick_input,
            quick_cursor: 0,
            quick_origin: None,
            quick_cache: Default::default(),
            ws_gen: 0,
            graph_items_cache: Default::default(),
            quick_files_cache: Default::default(),
            quick_lines_cache: Default::default(),
            file_mru: Default::default(),
            occ_busy: false,
            tree_reveal: Default::default(),
            code_indexes: Default::default(),
            code_nav,
            def_picker: None,
            image_preview: None,
            image_hover: None,
            image_preview_focus: cx.focus_handle(),
            def_picker_focus: cx.focus_handle(),
            md_source: false,
            project_rename: None,
            file_history_panel: super::slide::Slide::new(false),
            file_history_scroll: UniformListScrollHandle::new(),
            global_find_input,
            global_find_files,
            gfind: Default::default(),
            // 开 / 关跨启动记住;第一次默认开着
            diff_files_panel: super::slide::Slide::new(crate::prefs::get_i64(super::diff_view::DIFF_FILES_HIDDEN_KEY) != Some(1)),
            files_panel_w: crate::prefs::get_i64(FILES_PANEL_W_KEY).map(|w| clamp_files_panel_w(w as f32)).unwrap_or(FILES_PANEL_W),
            files_panel_dragging: false,
            files_panel: super::slide::Slide::new(
                crate::prefs::get_i64(FILES_PANEL_KEY) != Some(0)
                    || (cfg!(debug_assertions) && std::env::var_os("GTREE_DEBUG_RIGHT_TAB").is_some()),
            ),
            // 调试版截图验收用:GTREE_DEBUG_RIGHT_TAB=changes 启动就停在「改动」标签
            main_layouts: super::panes::load_layouts(&super::session_restore::tab_ids(&sessions_to_restore)),
            sessions_to_restore,
            sessions_restored: false,
            sessions_saved: None,
            tab_sessions: Default::default(),
            resumed_titles: Default::default(),
            resumed_titles_busy: false,
            layouts_saved: String::new(),
            drop_hint: None,
            drop_insert: false,
            file_windows: Vec::new(),
            split_ratio: super::panes::ratio_from_permille(crate::prefs::get_i64(super::panes::SPLIT_RATIO_KEY)),
            split_bounds: Default::default(),
            split_dragging: false,
            doc_focus_pending: false,
            doc_narrow: false,
            file_tabs: Default::default(),
            file_open_pending: None,
            file_buffers: Default::default(),
            gutter_heads: Default::default(),
            tree_edit: None,
            hunk_peek: None,
            right_tab: if crate::prefs::get_str(RIGHT_TAB_KEY).as_deref() == Some("changes")
                || (cfg!(debug_assertions) && std::env::var("GTREE_DEBUG_RIGHT_TAB").is_ok_and(|v| v == "changes"))
            {
                RightTab::Changes
            } else if crate::prefs::get_str(RIGHT_TAB_KEY).as_deref() == Some("ports") {
                RightTab::Ports
            } else if crate::prefs::get_str(RIGHT_TAB_KEY).as_deref() == Some("sim") {
                // 这条 worktree 没有模拟器时右面板按「文件」显示(见 render_file_panel)
                RightTab::Sim
            } else {
                RightTab::Files
            },
            sim: Default::default(),
            file_tree_scroll: UniformListScrollHandle::new(),
            file_tree_revealed: Default::default(),
            file_tree_focus: cx.focus_handle(),
            tree_selected: None,
            tree_refocus: false,
            sidebar: super::slide::Slide::new(true),
            project_folds,
            project_reveal: super::slide::Reveal::new(!start_collapsed),
            project_inuse_reveal: super::slide::Reveal::new(start_collapsed),
            merged_reveal: super::slide::Reveal::new(false),
            ai_temp_reveal: super::slide::Reveal::new(false),
            overlap_reveal: super::slide::Reveal::new(false),
            agent_rows: Default::default(),
            agent_rows_animating: false,
            sidebar_scroll: ScrollHandle::new(),
            right_tabs_scroll: ScrollHandle::new(),
            right_tabs_reveal: std::cell::Cell::new((0, 0)),
            ai_temp_open: false,
            merged_open: false,
            // 调试版不弹(截图用的调试版和日常用的 Dev 版共用一份偏好,弹过就记下了)
            layout_hint_pending: !cfg!(debug_assertions)
                && crate::prefs::get_i64(LAYOUT_HINT_KEY).is_none()
                && crate::prefs::get_str(super::chrome::LAST_TAB_KEY).is_some(),
            team_confirm: false,
            nav_back: vec![],
            nav_fwd: vec![],
            nav_last: None,
            title_drag: Default::default(),
            ai_terminals: Default::default(),
            term_find: None,
            ai_focus_pending: false,
            pane_tab_scroll: Default::default(),
            resume_on_load: None,
            // 调试版截图验收用:GTREE_DEBUG_AGENT_PICKER=1 启动就弹出 ⌘T 的选择框
            agent_picker: (cfg!(debug_assertions) && std::env::var_os("GTREE_DEBUG_AGENT_PICKER").is_some()).then_some(0),
            agent_picker_focus: cx.focus_handle(),
            ports: Default::default(),
            ports_focus: cx.focus_handle(),
            new_btn_bounds: Default::default(),
            seen_checked: Default::default(),
            line_vs: Default::default(),
            line_rewritten: Default::default(),
            line_vs_pending: Default::default(),
            git_busy: Default::default(),
            git_settling: Default::default(),
            replay_term: None,
            diff_search,
            diff_picker: None,
            diff_picker_wt: None,
            graph_scroll: UniformListScrollHandle::new(),
            graph_filter_branch_scroll: UniformListScrollHandle::new(),
            diff_files_scroll: UniformListScrollHandle::new(),
            diff_lines_scroll: UniformListScrollHandle::new(),
            diff_branch_scroll: UniformListScrollHandle::new(),
            picker_wt_scroll: ScrollHandle::new(),
            git_prompt: None,
            git_prompt_input,
            git_prompt_show_remote: false,
            git_confirm: None,
            open_menu: false,
            ai_elsewhere_menu: None,
            clone_prompt: false,
            cloning: None,
            commit_msg_input,
            status_scroll: UniformListScrollHandle::new(),
            graph_search,
            graph_author,
            graph_filter_open: false,
            graph_branch_pick: false,
            graph_time_filter: GraphTimeFilter::All,
            graph_time_pick: false,
            graph_match_cursor: 0,
            graph_show_tags: true,
            graph_hide_merged: false,
            graph_expanded: None,
            graph_file_tree: true,
            graph_drawer_msg_open: false,
            graph_drawer_progress: 0.0,
            graph_drawer_target: 0.0,
            graph_drawer_animating: false,
            graph_drawer_scroll: UniformListScrollHandle::new(),
            graph_stash_open: false,
            graph_stash_progress: 0.0,
            graph_stash_target: 0.0,
            graph_stash_animating: false,
            graph_stash_scroll: UniformListScrollHandle::new(),
            graph_drawer_file: None,
            focus_handle,
            graph_locate_head: std::cell::Cell::new(false),
            overlap_expanded: false,
            ov_quiet_open: false,
            _subs: subs,
            _ws_sub: Some(ws_sub),
            sections: Default::default(),
            active_tab: ActiveTab::Chat,
            placeholder_lang: crate::i18n::lang(),
        }
    }

    /// 切换语言后,把各输入框的占位文字换成新语言的。
    fn sync_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = crate::i18n::lang();
        if self.placeholder_lang == lang {
            return;
        }
        self.placeholder_lang = lang;
        let ph = &crate::i18n::t().root;
        for (input, text) in [
            (&self.net_input, ph.ph_net_input),
            (&self.quick_input, ph.ph_quick_open),
            (&self.global_find_input, ph.ph_global_find),
            (&self.global_find_files, crate::i18n::t().find.ph_files),
            (&self.diff_search, ph.ph_diff_branch),
            (&self.diff_file_search, ph.ph_diff_file),
            (&self.history_search, ph.ph_history),
            (&self.graph_search, ph.ph_graph_search),
            (&self.graph_author, ph.ph_graph_author),
        ] {
            input.update(cx, |s, cx| s.set_placeholder(text, window, cx));
        }
        self.commit_msg_input.update(cx, |s, cx| s.set_placeholder(ph.ph_commit_msg, window, cx));
        // 设置里「启动参数」的输入框是全局的(`agent_args.rs`),按注册表动态刷新占位文字
        if let Some(i) = cx.try_global::<crate::agent_args::AgentArgsInputs>() {
            let entries: Vec<(&'static str, Entity<gpui_component::input::InputState>)> =
                i.inputs.iter().map(|(id, input)| (*id, input.clone())).collect();
            for (agent_id, input) in entries {
                let text = crate::agent_args::placeholder(agent_id);
                input.update(cx, |s, cx| s.set_placeholder(text, window, cx));
            }
        }
    }

    // 弹出系统目录选择器，选中后作为新 workspace 打开。
    pub(crate) fn open_folder_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::i18n::t().root.open_repo_prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(selected))) = paths.await {
                if let Some(folder) = selected.into_iter().next() {
                    this.update_in(cx, |this, window, cx| {
                        this.open_workspace(folder, window, cx);
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// 打开 Clone 弹窗(输入仓库 URL;确认后再选父目录)。
    pub(crate) fn open_clone_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = false;
        self.clone_prompt = true;
        self.git_prompt_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        let h = self.git_prompt_input.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// Clone 弹窗确认:取 URL → 系统目录选择器选父目录 → 后台 clone →
    /// 完成 toast + 自动打开为 workspace。
    fn submit_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.git_prompt_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            return; // 空 URL 保持弹窗
        }
        self.clone_prompt = false;
        cx.notify();
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::i18n::t().root.clone_parent_prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(selected))) = paths.await else {
                return; // 取消选择 → 放弃 clone
            };
            let Some(parent) = selected.into_iter().next() else {
                return;
            };
            // 标记进行中(顶部浮动横幅)
            this.update(cx, |this, cx| {
                this.cloning = Some(url.clone());
                cx.notify();
            })
            .ok();
            let clone_url = url.clone();
            let (res, target) = cx
                .background_executor()
                .spawn(async move { gtree_core::git_ops::clone(&clone_url, &parent) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.cloning = None;
                if res.ok {
                    window.push_notification(
                        Notification::new()
                            .with_type(NotificationType::Success)
                            .title(crate::i18n::t().root.clone_done)
                            .message(target.to_string_lossy().to_string()),
                        cx,
                    );
                    this.open_workspace(target, window, cx);
                } else {
                    window.push_notification(
                        super::common::git_error_notification((crate::i18n::t().root.clone_failed)(&url), &res.output),
                        cx,
                    );
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Clone 弹窗:输入仓库 URL。
    fn render_clone_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.clone_prompt {
            return None;
        }
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent, primary) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.secondary,
            theme.accent,
            theme.primary,
        );
        Some(
            div()
                .id("clone-prompt-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000066))
                .occlude()
                .child(
                    v_flex()
                        .w(px(480.))
                        .bg(secondary)
                        .rounded_lg()
                        .border_1()
                        .border_color(border)
                        .p_4()
                        .gap_3()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .text_color(fg)
                                .child(licon("cloud-download").size_4().flex_none())
                                .child(crate::i18n::t().root.clone_title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(crate::i18n::t().root.clone_hint),
                        )
                        .child(Input::new(&self.git_prompt_input))
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    div()
                                        .id("clone-cancel")
                                        .px_3()
                                        .py_1()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(border)
                                        .text_sm()
                                        .text_color(fg)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(accent))
                                        .child(crate::i18n::t().common.cancel)
                                        .on_click(cx.listener(|this, _ev, _window, cx| {
                                            this.clone_prompt = false;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("clone-ok")
                                        .px_3()
                                        .py_1()
                                        .rounded_md()
                                        .bg(primary)
                                        .text_sm()
                                        .text_color(theme.primary_foreground)
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.9))
                                        .child(crate::i18n::t().root.clone_submit)
                                        .on_click(cx.listener(|this, _ev, window, cx| {
                                            this.submit_clone(window, cx);
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// clone 进行中:顶部居中浮动横幅。
    fn render_cloning_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let url = self.cloning.clone()?;
        let theme = cx.theme();
        Some(
            div()
                .absolute()
                .top(px(44.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    h_flex()
                        .px_3()
                        .py_1p5()
                        .gap_2()
                        .items_center()
                        .rounded_lg()
                        .bg(theme.secondary)
                        .border_1()
                        .border_color(theme.border)
                        .shadow_lg()
                        .text_sm()
                        .text_color(theme.foreground)
                        .child(
                            licon("loader-circle")
                                .size_3p5()
                                .text_color(theme.primary)
                                .flex_none(),
                        )
                        .child((crate::i18n::t().root.cloning)(&url)),
                )
                .into_any_element(),
        )
    }

    /// 打开一个文件夹为 workspace:已打开则切到对应 tab,否则新建 tab。
    /// 不是 git 仓库 → toast 提示,不开 tab。
    pub(crate) fn open_workspace(
        &mut self,
        folder: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 归一到 workspace 根;还不是 git 仓库的普通文件夹也能打开(提交历史页 / 开始页再给「创建 Git 仓库」)
        let root = match gtree_core::worktree::discover_workspace_root(&folder) {
            Ok(r) => r,
            Err(_) if folder.is_dir() => gtree_core::worktree::canonical(&folder),
            Err(_) => {
                window.push_notification(
                    Notification::new()
                        .with_type(NotificationType::Warning)
                        .title(crate::i18n::t().root.not_git_repo)
                        .message(folder.to_string_lossy().to_string()),
                    cx,
                );
                return;
            }
        };
        // 已打开?切过去
        if let Some(i) = self
            .workspaces
            .iter()
            .position(|w| w.read(cx).root == root)
        {
            self.switch_ws(i, cx);
            return;
        }
        let ws = cx.new(|cx| WorkspaceState::new(root.clone(), cx));
        // 协作视图的项目列表来自账本,而登记是异步的:登记完再让它刷新,
        // 否则开着协作视图加项目,要切走再切回来才看得到
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move {
                    if let Ok(l) = gtree_net::ledger::Ledger::open_default() {
                        let _ = l.upsert_project(&root);
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| this.network.update(cx, |n, cx| n.projects_changed(cx)));
        })
        .detach();
        self.workspaces.push(ws.clone());
        self.active_ws = self.workspaces.len() - 1;
        self.workspace = ws;
        self.reset_transient();
        self.sync_active_ws(cx);
        cx.notify();
    }

    pub(crate) fn switch_ws(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.workspaces.len() && i != self.active_ws {
            // 离开时它正展开着:记成「用户展开过」,从别的项目点它露出来的线切回来照样展开(见 `open_peer_worktree`)
            if !self.project_collapsed(cx) {
                let root = self.workspace.read(cx).root.clone();
                self.project_folds.remember_open(&root);
            }
            self.active_ws = i;
            self.workspace = self.workspaces[i].clone();
            self.reset_transient();
            self.sync_active_ws(cx);
            cx.notify();
        }
    }

    /// 关闭一个 workspace tab(仅移出列表,不删除磁盘 worktree;
    /// 关掉最后一个 → 回欢迎页)。
    pub(crate) fn close_ws(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.workspaces.len() {
            return;
        }
        let removed = self.workspaces.remove(i);
        // 项目从侧栏移除:它的开合记录一起清掉(再打开时默认展开)
        let root = removed.read(cx).root.clone();
        self.project_folds.forget(&root);
        // 停掉被关 tab 的自动拉取/git 监听
        removed.update(cx, |ws, cx| ws.set_active(false, cx));
        if self.workspaces.is_empty() {
            // 回欢迎页:字段保留已停用的 entity 作占位(欢迎页不读它)
            self.active_ws = 0;
            self.workspace = removed;
            self.reset_transient();
            self.save_open_projects(cx);
            cx.notify();
            return;
        }
        if self.active_ws >= self.workspaces.len() {
            self.active_ws = self.workspaces.len() - 1;
        } else if i < self.active_ws {
            self.active_ws -= 1;
        }
        self.workspace = self.workspaces[self.active_ws].clone();
        self.reset_transient();
        self.sync_active_ws(cx);
        cx.notify();
    }

    /// 侧栏里把第 `from` 个项目拖到第 `to` 个的位置(拖动排序)。顺序跟着「打开的项目」一起记下,下次启动照这个顺序恢复。
    pub(crate) fn move_ws(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let n = self.workspaces.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let active = self.workspaces[self.active_ws].clone();
        let ws = self.workspaces.remove(from);
        self.workspaces.insert(to, ws);
        // 当前项目跟着实体走,不跟着下标走
        self.active_ws = self.workspaces.iter().position(|w| *w == active).unwrap_or(0);
        // 正在改名的那个按下标记的:顺序一变就收掉,免得改到别的项目头上
        self.project_rename = None;
        self.save_open_projects(cx);
        cx.notify();
    }

    /// 记下打开着哪些项目、停在哪个、各自选中的 worktree —— 下次打开 gtree 照原样恢复(`open_projects`)。
    /// 开 / 关 / 切项目时和退出时各记一次。
    pub(crate) fn save_open_projects(&self, cx: &App) {
        let projects = self
            .workspaces
            .iter()
            .map(|w| {
                let w = w.read(cx);
                let wt = w.worktrees.get(w.active_worktree).map(|t| t.path.clone()).unwrap_or_else(|| w.repo_path.clone());
                (w.root.clone(), wt)
            })
            .collect();
        crate::open_projects::save(&crate::open_projects::OpenProjects { projects, active: self.active_ws });
    }

    /// 当前项目在侧栏里是不是收起着
    pub(crate) fn project_collapsed(&self, cx: &App) -> bool {
        self.project_folds.is_collapsed(&self.workspace.read(cx).root)
    }

    /// 同步各 workspace 的激活状态:仅 active_ws 为激活(触发其定时拉取)。
    fn sync_active_ws(&mut self, cx: &mut Context<Self>) {
        self.save_open_projects(cx);
        // 换了项目:开合照这个项目自己记下的(切项目不是「收起 / 展开」这个动作,不走动画、也不改它)。
        // 以前这里一律摊开,于是收起的项目从露出来的线点回来就整个展开了(用户报过)
        let open = !self.project_collapsed(cx);
        tracing::info!(active = self.active_ws, open, "sidebar: switched project, fold kept");
        self.project_reveal = super::slide::Reveal::new(open);
        self.project_inuse_reveal = super::slide::Reveal::new(!open);
        let active = self.active_ws;
        let timeline = self.timeline_visible();
        for (i, w) in self.workspaces.iter().enumerate() {
            w.update(cx, |ws, cx| {
                ws.set_active(i == active, cx);
                ws.set_timeline_active(timeline && i == active, cx);
            });
        }
        // 换了 entity,订阅要跟着换 —— 否则新 tab 的后台刷新推不动界面
        self._ws_sub = Some(cx.observe(&self.workspace, Self::on_workspace_changed));
        // 历史会话按仓库过滤:换了仓库,正在看的回放作废,列表重取
        self.history.update(cx, |h, cx| h.close(cx));
        self.sync_history_roots(cx);
    }

    fn on_workspace_changed(&mut self, ws: Entity<WorkspaceState>, cx: &mut Context<Self>) {
        self.ws_gen = self.ws_gen.wrapping_add(1);
        self.sync_history_roots(cx);
        self.sync_gutter_heads(cx);
        // 直接进 Diff(启动参数、上次停在这)时 worktree 还没读出来,切 tab 那一下填不了默认两端;
        // 读出来以后补一次,别让人对着两个「点击选择」
        let w = ws.read(cx);
        // git 操作跑完后的那次重载读完了:清掉「正在…」
        if !w.loading && !self.git_settling.is_empty() {
            for k in self.git_settling.drain() {
                self.git_busy.remove(&k);
            }
        }
        if self.active_tab == ActiveTab::Diff && w.diff_left_rev.is_empty() && w.diff_right_rev.is_empty() && !w.worktrees.is_empty() {
            cx.defer(move |cx| ws.update(cx, |ws, cx| ws.ensure_diff(cx)));
        }
        cx.notify();
    }

    /// git 操作跑完:先标成「等重载」,重载读回新状态时(`on_workspace_changed`)再清掉进行中;
    /// 万一没等到(重载失败等),3 秒后兜底清掉,按钮不会一直转。
    fn settle_git_busy(&mut self, key: std::path::PathBuf, cx: &mut Context<Self>) {
        self.git_settling.insert(key.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                if this.git_settling.remove(&key) {
                    this.git_busy.remove(&key);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 某个 worktree 的 HEAD 变了(在 gtree 里提交、切分支、拉取,或外面的 git 操作后 .git 监听触发的重载):
    /// 那条线上打开着的文件重读 HEAD 版本(没改过的连磁盘一起重读)、重算改动竖条。挂在 workspace 的每次通知上、按 HEAD 比较,
    /// 不另起轮询;只动打开着的文件(`file_buffers` 里的)。第一次见到的 worktree 只记下,不刷 —— 文件载入时已经读过 HEAD。
    pub(crate) fn sync_gutter_heads(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        if ws.worktrees.is_empty() {
            return;
        }
        let mut changed: Vec<std::path::PathBuf> = Vec::new();
        for w in &ws.worktrees {
            match self.gutter_heads.get(&w.path) {
                Some(h) if *h == w.head => {}
                Some(_) => {
                    changed.push(w.path.clone());
                    self.gutter_heads.insert(w.path.clone(), w.head.clone());
                }
                None => {
                    self.gutter_heads.insert(w.path.clone(), w.head.clone());
                }
            }
        }
        if changed.is_empty() {
            return;
        }
        let bufs: Vec<_> = self.file_buffers.iter().filter(|(k, _)| changed.contains(&k.0)).map(|(_, b)| b.clone()).collect();
        tracing::info!(worktrees = changed.len(), files = bufs.len(), "gutter: HEAD changed, reload HEAD text");
        for b in bufs {
            // 没改过的整份重读(切分支 / 拉取时磁盘内容也变了,读盘会顺带重读 HEAD);
            // 手上有没存的修改的只重读 HEAD —— 别让「文件在新分支上不存在」之类把它换成报错页
            b.update(cx, |b, cx| if b.edited { b.refresh_changes(std::time::Duration::ZERO, true, cx) } else { b.load(cx) });
        }
    }

    /// 当前 workspace 的全部 worktree 路径(历史会话按它们过滤)。
    fn history_roots_now(&self, cx: &App) -> Vec<std::path::PathBuf> {
        self.workspace.read(cx).worktrees.iter().map(|w| w.path.clone()).collect()
    }

    /// worktree 路径集合变了才刷新历史会话。
    ///
    /// 不能只在某个时机刷一次:worktree 列表是异步加载的,早了只拿到一部分,
    /// 列表就停在「按部分路径过滤」的状态(实测 63 个 session 只列出 9 个)。
    /// 挂在 workspace 的每次通知上、按集合比较:加载完成、增删 worktree 都能跟上;
    /// 首次跟上的同时也就把索引预热了,不用等用户点进 AI tab。
    fn sync_history_roots(&mut self, cx: &mut Context<Self>) {
        let roots = self.history_roots_now(cx);
        if roots.is_empty() || roots == self.history_roots {
            return;
        }
        self.refresh_history_with(roots, cx);
    }

    /// 强制增量刷新(进入 AI tab 时:让刚结束的会话出现在列表里)。
    pub(crate) fn refresh_history(&mut self, cx: &mut Context<Self>) {
        let roots = self.history_roots_now(cx);
        if !roots.is_empty() {
            self.refresh_history_with(roots, cx);
        }
    }

    fn refresh_history_with(&mut self, roots: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.history_roots = roots.clone();
        self.history.update(cx, |h, cx| h.refresh(roots, cx));
    }

    /// 切换 workspace 时清理与具体 workspace 绑定的瞬时 UI 状态。
    fn reset_transient(&mut self) {
        self.git_prompt = None;
        self.git_confirm = None;
        self.diff_picker = None;
        self.diff_picker_wt = None;
        // 切换 workspace 时收起 commit 展开抽屉
        self.graph_expanded = None;
        self.graph_drawer_progress = 0.0;
        self.graph_drawer_target = 0.0;
    }

    /// 处理右键菜单的 git 操作。流程:先收集参数(分支选择 / 输入框),
    /// 再对需要确认的操作弹二次确认,最后执行。
    pub(crate) fn handle_git_menu(&mut self, idx: usize, op: GitOp, window: &mut Window, cx: &mut Context<Self>) {
        self.open_git_op(idx, op, None, window, cx);
    }

    /// 启动一个 git 操作流程(可携带关联 commit oid,用于 commit 右键的建分支/打 tag)。
    fn open_git_op(
        &mut self,
        idx: usize,
        op: GitOp,
        commit: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if op.is_branch_pick() {
            self.git_prompt = Some((idx, op, commit));
            cx.notify();
        } else if op.needs_input() {
            self.git_prompt = Some((idx, op, commit));
            self.git_prompt_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            let h = self.git_prompt_input.read(cx).focus_handle(cx);
            window.focus(&h, cx);
            cx.notify();
        } else {
            self.request_git_op(idx, op, String::new(), commit, window, cx);
        }
    }

    /// 处理 Graph 中对某个 commit 的右键操作。
    fn handle_commit_menu(&mut self, a: &CommitMenu, window: &mut Window, cx: &mut Context<Self>) {
        let oid = a.oid.clone();
        let wt = a.wt;
        match a.kind {
            CommitKind::CopyHash => {
                cx.write_to_clipboard(ClipboardItem::new_string(oid.clone()));
                let short: String = oid.chars().take(9).collect();
                window.push_notification(
                    Notification::new()
                        .with_type(NotificationType::Success)
                        .title(crate::i18n::t().root.copied_hash)
                        .message(short),
                    cx,
                );
            }
            // 建分支 / 打 tag:弹输入框(名字),commit 作为目标提交
            CommitKind::CreateBranch => {
                self.open_git_op(wt, GitOp::CreateBranchAt, Some(oid), window, cx)
            }
            CommitKind::AddTag => self.open_git_op(wt, GitOp::AddTag, Some(oid), window, cx),
            // cherry-pick / revert / rebase / reset:arg = 目标 oid,危险操作走二次确认
            CommitKind::CherryPick => {
                self.request_git_op(wt, GitOp::CherryPick, oid, None, window, cx)
            }
            CommitKind::Revert => {
                self.request_git_op(wt, GitOp::Revert, oid, None, window, cx)
            }
            CommitKind::RebaseOnto => {
                self.request_git_op(wt, GitOp::Rebase, oid, None, window, cx)
            }
            CommitKind::ResetSoft => {
                self.request_git_op(wt, GitOp::ResetSoft, oid, None, window, cx)
            }
            CommitKind::ResetMixed => {
                self.request_git_op(wt, GitOp::ResetMixed, oid, None, window, cx)
            }
            CommitKind::ResetHard => {
                self.request_git_op(wt, GitOp::ResetHard, oid, None, window, cx)
            }
        }
    }

    /// 参数齐备后:需要确认的弹二次确认,否则直接执行。
    pub(crate) fn request_git_op(
        &mut self,
        idx: usize,
        op: GitOp,
        arg: String,
        commit: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 调试版验收用:GTREE_DEBUG_AUTOCONFIRM=1 跳过二次确认直接执行(配合 GTREE_DEBUG_START_ACTS 测开始页的按钮)
        let auto = cfg!(debug_assertions) && std::env::var("GTREE_DEBUG_AUTOCONFIRM").is_ok();
        if op.needs_confirm() && !auto {
            self.git_confirm = Some((idx, op, arg, commit));
            window.focus(&self.confirm_focus, cx); // 支持回车确认 / Esc 取消
            cx.notify();
        } else {
            self.run_git_op(idx, op, arg, commit, window, cx);
        }
    }

    /// 确认输入弹窗:取输入值,危险操作转二次确认,否则执行。
    fn submit_git_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((idx, op, commit)) = self.git_prompt.take() {
            let value = self.git_prompt_input.read(cx).value().trim().to_string();
            // Amend 允许空输入(= 保留原提交信息);其余操作空输入保持弹窗
            if value.is_empty() && op != GitOp::Amend {
                self.git_prompt = Some((idx, op, commit));
                return;
            }
            self.request_git_op(idx, op, value, commit, window, cx);
            cx.notify();
        }
    }

    /// 在第 idx 个 worktree 上执行 git 操作,完成后弹 toast(成功绿/失败红,失败不自动消失、
    /// 显示完整 git 输出),并重载 workspace。
    pub(crate) fn run_git_op(
        &mut self,
        idx: usize,
        op: GitOp,
        arg: String,
        commit: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 创建 MR 走独立流程(push + 推导链接 + 打开浏览器),不走通用 toast 编排
        if op == GitOp::CreateMr {
            self.create_mr_flow(idx, arg, window, cx);
            return;
        }
        // 按块暂存 / 撤销:要操作的那一块在 hunk_pending 里,结果不弹成功通知(那一块挪走就是反馈)
        if matches!(op, GitOp::StageHunk | GitOp::UnstageHunk | GitOp::DiscardHunk) {
            self.run_hunk_op(op, window, cx);
            return;
        }
        let ws = self.workspace.read(cx);
        let Some(wt) = ws.worktrees.get(idx) else {
            return;
        };
        let name = wt.name.clone();
        // worktree 增删都以主工作树(第一个)为基准:
        // - 删除:在主工作树目录执行,target = 该 worktree 路径
        // - 新建:目标目录名会用基准目录名作前缀,必须用主工作树,
        //   否则在派生 worktree 上新建会把前缀不断叠加(repo-a → repo-a-b)
        let main = || {
            ws.worktrees
                .first()
                .map(|w| w.path.clone())
                .unwrap_or_else(|| wt.path.clone())
        };
        let (dir, arg) = match op {
            GitOp::WorktreeRemove => (main(), wt.path.to_string_lossy().to_string()),
            GitOp::WorktreeAdd => (main(), arg),
            _ => (wt.path.clone(), arg),
        };
        let commit = commit.unwrap_or_default();
        let workspace = self.workspace.clone();
        // 进行中:按 worktree 记,开始页 / 提交按钮原地变「正在…」并禁用;同一条线已有操作在跑就不再起第二个
        let busy_key = wt.path.clone();
        if self.git_busy.contains_key(&busy_key) {
            return;
        }
        self.git_busy.insert(busy_key.clone(), op);
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    use gtree_core::git_ops as g;
                    match op {
                        GitOp::Push => g::push(&dir),
                        GitOp::PushForce => g::push_force(&dir),
                        GitOp::PushBranch => g::push_branch(&dir, &arg),
                        GitOp::PushTag => g::push_tag(&dir, &arg),
                        GitOp::Pull => g::pull(&dir),
                        GitOp::PullRebase => g::pull_rebase(&dir),
                        GitOp::Fetch => g::fetch(&dir),
                        // 已在 run_git_op 开头拦截
                        GitOp::CreateMr | GitOp::StageHunk | GitOp::UnstageHunk | GitOp::DiscardHunk => unreachable!(),
                        GitOp::Rebase => g::rebase(&dir, &arg),
                        GitOp::Merge => g::merge(&dir, &arg),
                        GitOp::CherryPick => g::cherry_pick(&dir, &arg),
                        GitOp::Commit => g::commit_all(&dir, &arg),
                        GitOp::CommitStaged => g::commit_staged(&dir, &arg),
                        GitOp::Amend => g::commit_amend(&dir, &arg),
                        GitOp::Discard => g::discard_all(&dir),
                        GitOp::DiscardFile => g::discard_file(&dir, &arg),
                        GitOp::ResetSoft => g::reset(&dir, "soft", &arg),
                        GitOp::ResetMixed => g::reset(&dir, "mixed", &arg),
                        GitOp::ResetHard => g::reset(&dir, "hard", &arg),
                        GitOp::Revert => g::revert(&dir, &arg),
                        // 建分支/打 tag:arg=名字,commit=目标提交 oid
                        GitOp::CreateBranchAt => g::branch_create_at(&dir, &arg, &commit),
                        GitOp::AddTag => g::tag_create(&dir, &arg, &commit),
                        GitOp::BranchNew => g::branch_create(&dir, &arg),
                        GitOp::BranchSwitch => g::branch_switch(&dir, &arg),
                        GitOp::BranchDelete => g::branch_delete(&dir, &arg),
                        GitOp::BranchDeleteRemote => g::branch_delete_remote(&dir, &arg),
                        GitOp::BranchDeleteBoth => g::branch_delete_both(&dir, &arg),
                        GitOp::TagDelete => g::tag_delete(&dir, &arg),
                        GitOp::TagDeleteRemote => g::tag_delete_remote(&dir, &arg),
                        GitOp::TagDeleteBoth => g::tag_delete_both(&dir, &arg),
                        GitOp::WorktreeAdd => g::worktree_add(&dir, &arg),
                        GitOp::WorktreeRemove => g::worktree_remove(&dir, &arg),
                        GitOp::StashPush => g::stash_push(&dir, &arg, true, false),
                        GitOp::StashApply => g::stash_apply(&dir, &arg),
                        GitOp::StashPop => g::stash_pop(&dir, &arg),
                        GitOp::StashDrop => g::stash_drop(&dir, &arg),
                        GitOp::MergeAbort => g::merge_abort(&dir),
                        GitOp::MergeContinue => g::merge_continue(&dir),
                        GitOp::RebaseAbort => g::rebase_abort(&dir),
                        GitOp::RebaseContinue => g::rebase_continue(&dir),
                        GitOp::CherryPickAbort => g::cherry_pick_abort(&dir),
                        GitOp::CherryPickContinue => g::cherry_pick_continue(&dir),
                        GitOp::Init => g::init(&dir),
                    }
                })
                .await;

            this.update_in(cx, |this, window, cx| {
                // 进行中的状态等下面的重载读回新状态再清(on_workspace_changed),界面一次性变过去
                this.settle_git_busy(busy_key.clone(), cx);
                // 推送 / 拉取 / 变基等改变了和主分支的差距:开始页那块标成过期重算(旧结果先留着显示,不闪「检查中」)
                this.forget_line_vs();
                // 拉取 / 提交 / 推送等都会改变「我正在改的」和队友的:顺带刷新「队友」,不用等下一轮定时拉取
                if res.ok {
                    this.workspace.update(cx, |ws, cx| ws.refresh_team(cx));
                }
                // 提交已暂存成功 → 清空改动面板的提交信息输入
                if op == GitOp::CommitStaged && res.ok {
                    this.commit_msg_input
                        .update(cx, |s, cx| s.set_value("", window, cx));
                }
                let title = format!("[{name}] {}", op.label());
                let note = if res.ok {
                    // 成功:输出只有几行就直接放;长的(拉取的文件统计)只放末行,全文进限高可滚动的小块
                    let out = res.output.trim();
                    let n = Notification::new().with_type(NotificationType::Success).title(title);
                    if out.is_empty() {
                        n.message(crate::i18n::t().root.op_done)
                    } else if out.lines().count() <= 3 {
                        n.message(out.to_string())
                    } else {
                        super::common::with_git_output(n.message(super::common::git_success_summary(out)), out, None)
                    }
                } else {
                    // 失败:红色 + 不自动消失;一句人话 + 限高可滚动的完整输出,点击复制完整输出(见 common::git_error_notification)
                    super::common::git_error_notification(title, &res.output)
                };
                window.push_notification(note, cx);
                workspace.update(cx, |ws, cx| {
                    ws.reload(cx);
                    // 主区域开着未提交改动的 diff:丢弃 / 提交之后跟着原地刷新
                    if matches!(op, GitOp::Discard | GitOp::DiscardFile | GitOp::CommitStaged | GitOp::Commit | GitOp::Amend) {
                        ws.refresh_working_diff(cx);
                    }
                    // stash 操作后刷新栈
                    if matches!(
                        op,
                        GitOp::StashPush | GitOp::StashApply | GitOp::StashPop | GitOp::StashDrop
                    ) {
                        ws.reload_stashes(cx);
                    }
                });
            })
            .ok();
        })
        .detach();
    }

    /// 创建 MR:后台 push 源分支(空 = 该 worktree 当前分支)→ 推导平台「新建 MR」
    /// 链接 → 浏览器打开;toast 展示链接(点击复制)。
    pub(crate) fn create_mr_flow(
        &mut self,
        idx: usize,
        source: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws = self.workspace.read(cx);
        let Some(wt) = ws.worktrees.get(idx) else {
            return;
        };
        let dir = wt.path.clone();
        let name = wt.name.clone();
        let workspace = self.workspace.clone();
        // 进行中(同 run_git_op):按 worktree 记,开始页的按钮原地转圈
        let busy_key = dir.clone();
        if self.git_busy.contains_key(&busy_key) {
            return;
        }
        self.git_busy.insert(busy_key.clone(), GitOp::CreateMr);
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { gtree_core::git_ops::prepare_mr(&dir, &source) })
                .await;

            this.update_in(cx, |this, window, cx| {
                this.git_busy.remove(&busy_key);
                cx.notify();
                match res {
                    Ok(mr) => {
                        cx.open_url(&mr.url);
                        let url = mr.url.clone();
                        let body = format!("{}\n{}", crate::i18n::t().root.mr_opened, mr.url);
                        let n = Notification::new()
                            .with_type(NotificationType::Success)
                            .title((crate::i18n::t().root.mr_created)(&name, &mr.source, &mr.target))
                            .message(body);
                        // push 的输出可能很长:放进限高可滚动的小块,别撑高通知
                        let n = if mr.push_output.trim().is_empty() {
                            n
                        } else {
                            super::common::with_git_output(n, &mr.push_output, None)
                        };
                        window.push_notification(
                            n
                                .on_click(move |_ev, _window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        url.clone(),
                                    ));
                                }),
                            cx,
                        );
                        // push 改变了远程 ref,刷新 ahead/behind 与图
                        workspace.update(cx, |ws, cx| ws.reload(cx));
                    }
                    Err(e) => {
                        // 多行的是 push 失败带出的 git 输出:一句人话 + 限高可滚动的原文
                        let n = if e.contains('\n') {
                            super::common::git_error_notification((crate::i18n::t().root.mr_failed)(&name), &e)
                        } else {
                            Notification::new()
                                .with_type(NotificationType::Error)
                                .title((crate::i18n::t().root.mr_failed)(&name))
                                .message(crate::i18n::core_message(&e))
                                .autohide(false)
                        };
                        window.push_notification(n, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }





    /// 「打开仓库」菜单的点击遮罩(点空白处关闭)。菜单本体挂在侧栏「项目」标题下
    /// (`render_open_menu_panel`),用 deferred 画在遮罩之上。
    fn render_open_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.open_menu {
            return None;
        }
        Some(
            div()
                .id("open-menu-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.open_menu = false;
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// 「打开仓库」菜单:打开文件夹 + Clone + 最近(未打开的)仓库。
    pub(crate) fn render_open_menu_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.secondary,
            theme.accent,
        );
        // 已打开的 workspace 根集合
        let open_roots: std::collections::HashSet<std::path::PathBuf> =
            self.workspaces.iter().map(|w| w.read(cx).root.clone()).collect();
        let recent: Vec<(String, std::path::PathBuf)> = crate::recent::load()
            .into_iter()
            .filter(|p| !open_roots.contains(p))
            .take(8)
            .map(|p| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| p.to_string_lossy().to_string());
                (name, p)
            })
            .collect();

        let item = |id: ElementId, label: String, icon: &'static str| {
            h_flex()
                .id(id)
                .w_full()
                .px_3()
                .py_1p5()
                .gap_2()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(accent))
                .child(licon(icon).size_3p5().text_color(muted).flex_none())
                .child(div().flex_1().min_w_0().text_sm().text_color(fg).truncate().child(label))
        };

        v_flex()
                        .id("open-menu")
                        .occlude()
                        .mt_1()
                        .w(px(280.))
                        .bg(secondary)
                        .rounded_lg()
                        .border_1()
                        .border_color(border)
                        .shadow_lg()
                        .p_1()
                        .gap_px()
                        .child(item("om-open".into(), crate::i18n::t().root.open_folder.to_string(), "folder-open").on_click(
                            cx.listener(|this, _ev, window, cx| {
                                this.open_menu = false;
                                this.open_folder_picker(window, cx);
                            }),
                        ))
                        .child(item("om-clone".into(), crate::i18n::t().root.clone_repo.to_string(), "cloud-download").on_click(
                            cx.listener(|this, _ev, window, cx| {
                                this.open_clone_prompt(window, cx);
                            }),
                        ))
                        .when(!recent.is_empty(), |this| {
                            this.child(section_header(crate::i18n::t().root.recent, muted))
                        })
                        .children(recent.into_iter().map(|(name, path)| {
                            let id: ElementId =
                                SharedString::from(format!("om-{}", path.to_string_lossy())).into();
                            item(id, name, "clock").on_click(cx.listener(move |this, _ev, window, cx| {
                                this.open_menu = false;
                                this.open_workspace(path.clone(), window, cx);
                            }))
                        }))
                        .into_any_element()
    }

    // ───────────────────────── 欢迎页 ─────────────────────────
    /// 无任何打开的 workspace 时的空状态:打开文件夹 + 最近打开列表。
    /// 最近列表 ≤12 项(MAX_RECENT),数据量固定且小,普通 children 即可。
    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.secondary,
            theme.accent,
        );
        let recent: Vec<(String, String, std::path::PathBuf)> = crate::recent::load()
            .into_iter()
            .take(8)
            .map(|p| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| p.to_string_lossy().to_string());
                let dir = p.to_string_lossy().to_string();
                (name, dir, p)
            })
            .collect();

        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_6()
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(fg)
                            .child("gtree"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(crate::i18n::t().root.welcome_tagline),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        h_flex()
                            .id("welcome-open")
                            .px_4()
                            .py_2()
                            .gap_2()
                            .items_center()
                            .rounded_lg()
                            .border_1()
                            .border_color(border)
                            .bg(secondary)
                            .cursor_pointer()
                            .hover(|s| s.bg(accent))
                            .child(licon("folder-open").size_4().text_color(fg).flex_none())
                            .child(div().text_sm().text_color(fg).child(crate::i18n::t().root.open_folder))
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.open_folder_picker(window, cx);
                            })),
                    )
                    .child(
                        h_flex()
                            .id("welcome-clone")
                            .px_4()
                            .py_2()
                            .gap_2()
                            .items_center()
                            .rounded_lg()
                            .border_1()
                            .border_color(border)
                            .bg(secondary)
                            .cursor_pointer()
                            .hover(|s| s.bg(accent))
                            .child(licon("cloud-download").size_4().text_color(fg).flex_none())
                            .child(div().text_sm().text_color(fg).child(crate::i18n::t().root.clone_repo))
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                this.open_clone_prompt(window, cx);
                            })),
                    ),
            )
            .when(!recent.is_empty(), |v| {
                v.child(
                    v_flex()
                        .w(px(420.))
                        .gap_1()
                        .child(
                            div()
                                .px_2()
                                .text_xs()
                                .text_color(muted)
                                .child(crate::i18n::t().root.recent_opened),
                        )
                        .children(recent.into_iter().map(|(name, dir, path)| {
                            let id: ElementId = SharedString::from(format!(
                                "welcome-{}",
                                path.to_string_lossy()
                            ))
                            .into();
                            h_flex()
                                .id(id)
                                .w_full()
                                .px_3()
                                .py_2()
                                .gap_3()
                                .items_center()
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|s| s.bg(accent))
                                .child(div().text_sm().text_color(fg).child(name))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(muted)
                                        .truncate()
                                        .child(dir),
                                )
                                .on_click(cx.listener(move |this, _ev, window, cx| {
                                    this.open_workspace(path.clone(), window, cx);
                                }))
                        })),
                )
            })
    }

    // ───────────────────────── 跨 worktree 重叠预警 ─────────────────────────











    /// AI tab 左侧选会话:`Some` 回放那个历史 session(只读),`None` 回到实时终端。
    /// `from_search`:从搜索结果点进来的,回放终端里搜同样的词、定位到第一处,
    /// 查找栏在几处之间跳。
    pub(crate) fn select_history(
        &mut self,
        summary: Option<gtree_core::SessionSummary>,
        from_search: bool,
        cx: &mut Context<Self>,
    ) {
        // 换了会话(或回到实时):旧的回放终端作废,下次渲染按新内容重建
        self.replay_term = None;
        self.history.update(cx, |h, cx| match summary {
            Some(s) => h.open(s, from_search, cx),
            None => h.close(cx),
        });
        cx.notify();
    }

    /// 回放头部的「继续」按钮能不能按:已经开在某个标签里(按了切过去),或者能续接。
    pub(crate) fn replay_resume(&self, cx: &App) -> Result<(), String> {
        let id = self.history.read(cx).transcript.as_ref().map(|t| t.summary.session_id.clone());
        if id.is_some_and(|id| self.session_tab(&id, cx).is_some()) {
            return Ok(());
        }
        self.resume_target(cx).map(|_| ())
    }

    /// 回放中的历史会话能不能接着聊。Ok = (新标签放进哪个 worktree 的下标, 在哪个目录里续接),
    /// Err = 不能的原因(显示在「只读」的悬停提示里;空 = 没在回放)。
    /// 已经开在 gtree 某个标签里的不走这里(`continue_history` 直接切过去)。
    pub(crate) fn resume_target(&self, cx: &App) -> Result<(usize, std::path::PathBuf), String> {
        let hist = self.history.read(cx);
        let Some(t) = hist.transcript.as_ref() else {
            return Err(String::new());
        };
        let t_ = crate::i18n::t();
        if t.loading || t.error.is_some() {
            return Err(t_.root.resume_not_loaded.into());
        }
        let s = &t.summary;
        // 两个进程往同一个会话里写会交错:正被别处(别的终端、`claude -p`、别的 gtree)占着的只能只看
        let (open, elsewhere) = self.session_places(cx);
        if elsewhere.contains(&s.session_id) && !open.contains(&s.session_id) {
            return Err(if s.headless { t_.root.resume_headless_running } else { t_.root.resume_elsewhere }.into());
        }
        let Some(last) = s.last_cwd.as_ref() else {
            return Err(t_.root.resume_no_cwd.into());
        };
        // 在会话**开的**目录里续接(Claude Code 按它存记录);认不出时退回最后所在的目录
        let dir = s.start_cwd.clone().unwrap_or_else(|| last.clone());
        if !dir.is_dir() {
            return Err(t_.root.resume_dir_gone.into());
        }
        let ws = self.workspace.read(cx);
        // 新标签放进哪个 worktree:先看开的目录,不在本仓库(从上级目录开的)就看最后所在的目录。
        // 会话可能停在 worktree 的子目录里:取包含它的最深那个;两边都规范化再比(/tmp → /private/tmp 这类)
        let canon = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let deepest = |p: &std::path::Path| {
            let p = canon(p);
            ws.worktrees
                .iter()
                .enumerate()
                .filter(|(_, w)| p.starts_with(canon(&w.path)))
                .max_by_key(|(_, w)| w.path.components().count())
                .map(|(i, _)| i)
        };
        let ix = deepest(&dir).or_else(|| deepest(last)).ok_or(t_.root.resume_wt_gone)?;
        Ok((ix, dir))
    }

    // ───────── ⌘Y 历史对话浮层 ─────────

    /// 打开历史浮层(只在 AI 视图)。光标给搜索框、保留上次的搜索词;默认高亮最近一条
    /// 不是当前标签页、也不是开在别处的会话 —— 打开历史多半是想找「之前那个」。不读任何会话。
    pub(crate) fn open_history_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab != ActiveTab::Chat || self.history_modal {
            return;
        }
        self.history_modal = true;
        self.history_sel = None;
        // 「当前 worktree」跟着眼下的 worktree 走(上次打开后可能切过)
        self.sync_history_filter(cx);
        self.refresh_history(cx);
        self.history_autoselect(cx);
        let (open, elsewhere) = self.session_places(cx);
        tracing::info!("history-modal open: sel={:?} open={open:?} elsewhere={elsewhere:?}", self.history_sel);
        let h = self.history_search.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// 关掉浮层(esc / ⌘W / 点外面 / ⌘Y),焦点还给终端。「只看」开着的回放不动。
    pub(crate) fn close_history_modal(&mut self, cx: &mut Context<Self>) {
        if !self.history_modal {
            return;
        }
        self.history_modal = false;
        self.history_sel = None;
        self.ai_focus_pending = true;
        cx.notify();
    }

    /// ⌘Y 浮层的「当前 worktree」开关(按钮 / ⌘E)。
    pub(crate) fn toggle_history_only_wt(&mut self, cx: &mut Context<Self>) {
        self.history_only_wt = !self.history_only_wt;
        crate::prefs::set_i64("history.only_worktree", self.history_only_wt as i64);
        self.sync_history_filter(cx);
        // 高亮的那条可能被筛掉了:换成筛完的第一条
        self.history_autoselect(cx);
        cx.notify();
    }

    /// ⌘Y 浮层按 Agent 筛选(None = 全部)。
    pub(crate) fn set_history_agent_filter(&mut self, agent: Option<gtree_core::claude_sessions::Agent>, cx: &mut Context<Self>) {
        self.history.update(cx, |h, cx| h.set_agent_filter(agent, cx));
        self.history_autoselect(cx);
        cx.notify();
    }

    fn sync_history_filter(&mut self, cx: &mut Context<Self>) {
        let wt = self
            .history_only_wt
            .then(|| self.workspace.read(cx).active_worktree_info().map(|w| w.path.clone()))
            .flatten();
        self.history.update(cx, |h, cx| h.set_only(wt, cx));
    }

    /// 浮层开着、还没高亮任何一条(或高亮的已经不在列表里)时,高亮第一条能接着聊的。
    pub(crate) fn history_autoselect(&mut self, cx: &mut Context<Self>) {
        if !self.history_modal {
            return;
        }
        let ids = super::chat::visible_ids(self.history.read(cx));
        if self.history_sel.as_ref().is_some_and(|s| ids.contains(s)) {
            return;
        }
        let (open, elsewhere) = self.session_places(cx);
        let busy: std::collections::HashSet<String> = open.into_iter().chain(elsewhere).collect();
        if let Some(id) = ids.iter().find(|id| !busy.contains(*id)).or(ids.first()).cloned() {
            self.history_select(id, cx);
        }
    }

    /// 高亮一条并滚到看得见。
    pub(crate) fn history_select(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(row) = super::chat::row_of(self.history.read(cx), &id) {
            self.history_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        self.history_sel = Some(id);
        cx.notify();
    }

    /// 鼠标悬停:只移高亮,不滚动。
    pub(crate) fn history_hover(&mut self, id: String, cx: &mut Context<Self>) {
        if self.history_sel.as_ref() != Some(&id) {
            self.history_sel = Some(id);
            cx.notify();
        }
    }

    /// 读一个会话的回放(只看 / 续接前都要)。
    fn history_preview(&mut self, id: &str, cx: &mut Context<Self>) {
        let hist = self.history.read(cx);
        if hist.transcript.as_ref().is_some_and(|t| t.summary.session_id == id) {
            return;
        }
        let searching = !hist.query.trim().is_empty();
        if let Some(s) = super::chat::summary_for(hist, id) {
            self.select_history(Some(s), searching, cx);
        }
    }

    /// ↑↓:在浮层列表里移动高亮。
    pub(crate) fn history_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        let ids = super::chat::visible_ids(self.history.read(cx));
        if ids.is_empty() {
            return;
        }
        let cur = self.history_sel.as_ref().and_then(|s| ids.iter().position(|i| i == s));
        let next = match cur {
            Some(i) => (i as isize + delta).clamp(0, ids.len() as isize - 1) as usize,
            None => 0,
        };
        self.history_select(ids[next].clone(), cx);
    }

    /// ↩ / 单击 = 继续这个会话(已开在某个标签页里就切过去;开在别处的只能只看);
    /// ⌘↩ / 行尾「只看」= 关掉浮层,在主区域打开只读回放(从搜索打开的带上搜索词、定位到命中)。
    pub(crate) fn history_confirm(&mut self, view_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.history_sel.clone() else { return };
        self.history_preview(&id, cx);
        self.history_modal = false;
        self.history_sel = None;
        let elsewhere = self.session_places(cx).1.contains(&id);
        tracing::info!("history-confirm: {id} view_only={view_only} elsewhere={elsewhere}");
        // 浮层不画了,焦点不能留在它的搜索框上(快捷键无处可派,再按 ⌘Y 都出不来):交给焦点块 ——
        // 回放时是根视图,续接时是新标签的终端(见 panes 里 `ai_focus_pending` 的处理)
        self.ai_focus_pending = true;
        if !view_only && !elsewhere {
            self.resume_history_on_load(id, window, cx);
        }
        cx.notify();
    }

    /// 双击历史会话 = 「继续这个会话」。第一下单击已经开始读回放,能不能续接(在哪个 worktree、
    /// 是不是开在别的终端里)要读完才知道,所以先记下、读完再接;不能续接的就停在回放上(显示「只读」及原因)。
    pub(crate) fn resume_history_on_load(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        // 从弹窗里双击 / ↩ 的:弹窗关掉,不能续接的就停在主区域的回放上
        self.history_modal = false;
        self.history_sel = None;
        self.resume_on_load = Some(id);
        self.resume_if_loaded(window, cx);
    }

    fn resume_if_loaded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.resume_on_load.as_deref() else { return };
        let state = self.history.read(cx).transcript.as_ref().map(|t| (t.summary.session_id == id, t.loading));
        match state {
            Some((true, true)) => {} // 还在读
            Some((true, false)) => {
                self.resume_on_load = None;
                self.continue_history(window, cx);
            }
            _ => self.resume_on_load = None, // 已经换成别的会话 / 关了回放
        }
    }

    /// 在会话所在 worktree 的终端里 `claude --resume <id>` 接着聊,切过去并聚焦终端。
    /// 它要是已经开在 gtree 的某个终端 tab 里了,就切到**那个 worktree 的那个 tab**(不一定是当前 tab,
    /// 会话也可能后来换了目录、不在 `resume_target` 算出的那个 worktree 里)。
    pub(crate) fn continue_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, agent)) = self.history.read(cx).transcript.as_ref().map(|t| (t.summary.session_id.clone(), t.summary.agent)) else {
            return;
        };
        if let Some((wt, tab)) = self.session_tab(&id, cx) {
            // 已经开在某个标签里(可能在别的 worktree):切过去,不再开第二个 `--resume`
            tracing::info!("history-continue: {id} already open in {} tab {tab}", wt.display());
            if let Some(i) = self.workspace.read(cx).worktrees.iter().position(|w| w.path == wt) {
                self.workspace.update(cx, |ws, cx| ws.switch_worktree(i, cx));
            }
            // 用 reveal_term:当前终端本来就是它、焦点却在别的块时,只改 `active` 焦点过不去
            self.reveal_term(&wt, tab);
        } else {
            match self.resume_target(cx) {
                Ok((ix, dir)) => {
                    let wt = self.workspace.read(cx).worktrees[ix].path.clone();
                    tracing::info!("history-continue: resume {id} in {} (worktree {})", dir.display(), wt.display());
                    self.spawn_resume(&wt, &dir, agent, &id, window, cx);
                    self.workspace.update(cx, |ws, cx| ws.switch_worktree(ix, cx));
                }
                Err(why) => {
                    tracing::info!("history-continue: {id} can't resume: {why}");
                    self.ai_focus_pending = true;
                    // 接不了:停在回放上(头部「只读」),并说一声为什么 —— 按了 ↩ 却什么都没开,用户会以为没点上
                    if !why.is_empty() {
                        window.push_notification(Notification::new().with_type(NotificationType::Warning).message(why), cx);
                    }
                    cx.notify();
                    return;
                }
            }
        }
        self.ai_focus_pending = true;
        // 回到实时视图:清掉回放、展开的工具详情、定位记录
        self.select_history(None, false, cx);
    }

    // Git 操作输入弹窗(需要输入参数的操作)。
    fn render_git_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (idx, op, _commit) = self.git_prompt.clone()?;
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent, primary) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.secondary,
            theme.accent,
            theme.primary,
        );
        let wt_name = self
            .workspace
            .read(cx)
            .worktrees
            .get(idx)
            .map(|w| w.name.clone())
            .unwrap_or_default();

        let header = div()
            .text_color(fg)
            .child(format!("{} · [{}]", op.label(), wt_name));
        let cancel_btn = div()
            .id("git-prompt-cancel")
            .px_3()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(border)
            .text_sm()
            .text_color(fg)
            .cursor_pointer()
            .hover(|s| s.bg(accent))
            .child(crate::i18n::t().common.cancel)
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.git_prompt = None;
                cx.notify();
            }));

        let card = if op.is_branch_pick() {
            // 分支选择模式:搜索 + 显示远程开关 + 分支列表
            let show_remote = self.git_prompt_show_remote;
            let q = self
                .git_prompt_input
                .read(cx)
                .value()
                .to_string()
                .to_lowercase();
            let branches: Vec<(String, bool)> = self
                .workspace
                .read(cx)
                .branches
                .iter()
                .filter(|b| show_remote || !b.is_remote)
                .map(|b| (b.name.clone(), b.is_remote))
                .filter(|(n, _)| q.is_empty() || n.to_lowercase().contains(&q))
                .collect();

            v_flex()
                .w(px(460.))
                .h(px(480.))
                .bg(secondary)
                .rounded_lg()
                .border_1()
                .border_color(border)
                .p_4()
                .gap_3()
                .child(header)
                .child(Input::new(&self.git_prompt_input))
                .child(
                    h_flex()
                        .id("git-prompt-remote")
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .text_color(muted)
                        .cursor_pointer()
                        .child(if show_remote { "☑" } else { "☐" })
                        .child(crate::i18n::t().root.show_remote_branches)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.git_prompt_show_remote = !this.git_prompt_show_remote;
                            cx.notify();
                        })),
                )
                .child(
                    div().relative().flex_1().min_h_0().child(
                        uniform_list("git-prompt-branches", branches.len(), {
                            let view = cx.entity();
                            move |range, _window, _cx| {
                                let view = view.clone();
                                range
                                    .map(|i| {
                                        let (name, is_remote) = branches[i].clone();
                                        let n = name.clone();
                                        let view = view.clone();
                                        h_flex()
                                            .id(("gp-br", i))
                                            .w_full()
                                            .h(px(30.))
                                            .px_2()
                                            .gap_2()
                                            .items_center()
                                            .rounded_md()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(accent))
                                            .child(licon("git-branch").size_3().text_color(muted).flex_none())
                                            .child(div().flex_1().min_w_0().text_sm().text_color(fg).truncate().child(name))
                                            .when(is_remote, |t| {
                                                t.child(div().text_xs().text_color(muted).child("remote"))
                                            })
                                            .on_click(move |_ev, window, cx| {
                                                let n = n.clone();
                                                view.update(cx, |this, cx| {
                                                    this.git_prompt = None;
                                                    this.request_git_op(idx, op, n, None, window, cx);
                                                });
                                            })
                                    })
                                    .collect()
                            }
                        })
                        .track_scroll(&self.diff_branch_scroll)
                        .size_full(),
                    )
                    .vertical_scrollbar(&self.diff_branch_scroll),
                )
                .child(h_flex().justify_end().child(cancel_btn))
        } else {
            // 文本输入模式
            let ok_btn = div()
                .id("git-prompt-ok")
                .px_3()
                .py_1()
                .rounded_md()
                .bg(primary)
                .text_sm()
                .text_color(theme.primary_foreground)
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .child(crate::i18n::t().root.ok)
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.submit_git_prompt(window, cx);
                }));
            v_flex()
                .w(px(440.))
                .bg(secondary)
                .rounded_lg()
                .border_1()
                .border_color(border)
                .p_4()
                .gap_3()
                .child(header)
                .child(div().text_xs().text_color(muted).child(op.input_hint()))
                .child(Input::new(&self.git_prompt_input))
                .child(h_flex().justify_end().gap_2().child(cancel_btn).child(ok_btn))
        };

        Some(
            div()
                .id("git-prompt-backdrop")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000066))
                // 拦截鼠标命中,避免点击/hover 透到下层
                .occlude()
                .child(card)
                .into_any_element(),
        )
    }

    // 破坏性操作二次确认弹窗。
    fn render_git_confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (idx, op, arg, commit) = self.git_confirm.clone()?;
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.secondary,
            theme.accent,
        );
        // 删除 / 丢弃这类不可逆操作的确认按钮:组件库的 danger 底色(按钮底色照组件库的规矩,见 tokens.rs)
        let (danger, danger_fg) = (theme.danger, theme.danger_foreground);
        let wt_name = self
            .workspace
            .read(cx)
            .worktrees
            .get(idx)
            .map(|w| w.name.clone())
            .unwrap_or_default();
        // 简短描述(reset 含目标 + 模式风险;push -f / 删除 worktree 等)
        let message = format!("[{wt_name}]  {}", op.confirm_desc(&arg));
        let rt = &crate::i18n::t().root;
        let ok_label = match op {
            GitOp::WorktreeRemove => rt.confirm_delete,
            GitOp::PushForce => rt.force_push,
            GitOp::ResetHard => rt.confirm_reset_hard,
            GitOp::ResetSoft | GitOp::ResetMixed => rt.confirm_reset,
            _ => rt.confirm,
        };
        let confirm_arg = arg;
        let confirm_commit = commit;

        Some(
            div()
                .id("git-confirm-backdrop")
                .track_focus(&self.confirm_focus)
                // 回车确认 / Esc 取消
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    match ev.keystroke.key.as_str() {
                        "enter" => {
                            if let Some((idx, op, arg, commit)) = this.git_confirm.take() {
                                this.run_git_op(idx, op, arg, commit, window, cx);
                            }
                        }
                        "escape" => {
                            this.git_confirm = None;
                            cx.notify();
                        }
                        _ => {}
                    }
                }))
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000066))
                .occlude()
                .child(
                    v_flex()
                        .w(px(420.))
                        .bg(secondary)
                        .rounded_lg()
                        .border_1()
                        .border_color(border)
                        .p_4()
                        .gap_3()
                        .child(h_flex().gap_1p5().items_center().text_color(fg).child(licon("triangle-alert").size_4().flex_none()).child(op.label()))
                        .child(div().text_sm().text_color(muted).child(message))
                        .child(
                            h_flex()
                                .justify_end()
                                .gap_2()
                                .child(
                                    div()
                                        .id("git-confirm-cancel")
                                        .px_3()
                                        .py_1()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(border)
                                        .text_sm()
                                        .text_color(fg)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(accent))
                                        .child(crate::i18n::t().common.cancel)
                                        .on_click(cx.listener(|this, _ev, _window, cx| {
                                            this.git_confirm = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("git-confirm-ok")
                                        .px_3()
                                        .py_1()
                                        .rounded_md()
                                        .bg(danger)
                                        .text_sm()
                                        .text_color(danger_fg)
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.9))
                                        .child(ok_label)
                                        .on_click(cx.listener(move |this, _ev, window, cx| {
                                            this.git_confirm = None;
                                            this.run_git_op(idx, op, confirm_arg.clone(), confirm_commit.clone(), window, cx);
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

}

impl RootView {
    /// 主内容区(按当前视图),画在缓存区块 `SectionKind::Main` 里。
    pub(crate) fn render_main_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.active_tab {
            ActiveTab::Overview => self.render_overview(cx).into_any_element(),
            ActiveTab::Graph => self.render_graph(cx).into_any_element(),
            ActiveTab::Diff => self.render_diff(cx).into_any_element(),
            ActiveTab::Snapshot => self.render_snapshot(cx).into_any_element(),
            ActiveTab::Network => {
                // 网格排几列要按实际可用宽度算(侧栏、右边往来栏要扣掉)
                let side = 240. * self.sidebar.progress();
                let avail = f32::from(window.viewport_size().width) - side;
                self.render_network(avail, window, cx)
            }
            // 这条线的主页:分屏的几块,每块自己一排标签(终端 / 文件 / 改动),头部顶在窗口最上面(见 views/panes.rs)
            ActiveTab::Chat => self.render_panes(window, cx),
        }
    }
}

impl Render for RootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 布局改版后只弹一次:工作台去哪了、改动在哪(新用户本来就是新布局,不弹)
        if self.layout_hint_pending && !self.workspaces.is_empty() && !super::onboarding::active(cx) {
            self.layout_hint_pending = false;
            crate::prefs::set_i64(LAYOUT_HINT_KEY, 1);
            let n = Notification::new().message(crate::i18n::t().common.layout_hint).autohide(false);
            window.push_notification(n, cx);
        }
        // 首次启动引导完全盖住时不建主界面:引导里的动图播放器每帧 notify 都会把 RootView
        // 一起标脏,这时只画背板 + 卡片(十几个元素),而不是整个 app(见 views/onboarding.rs)
        if super::onboarding::covers_main(cx) {
            let theme = cx.theme();
            let (bg, fg) = (theme.background, theme.foreground);
            return div()
                .size_full()
                .relative()
                .bg(bg)
                .text_color(fg)
                .children(super::onboarding::render(window, cx))
                // 标题栏透明后拖窗口靠自己(见 CLAUDE.md),引导盖住了主界面的拖动区,补一条
                .child(self.drag_region("onboarding-drag", div().absolute().top_0().left_0().right_0().h(TAB_BAR_H)))
                .children(super::settings::render(self.settings_team_rows(cx), window, cx));
        }
        self.sync_placeholders(window, cx);
        self.begin_sections_frame();
        // 协作视图里「在别的项目开工」:那个项目的 worktree 列表加载好了就切过去
        if self.pending_worktree.is_some() {
            self.apply_pending_worktree(cx);
        }
        if self.pending_open.is_some() {
            self.apply_pending_open(cx);
        }
        let theme = cx.theme();
        let bg = theme.background;
        let fg = theme.foreground;


        // 无任何打开的 workspace → 欢迎页(顶部只有 ＋,不渲染 sidebar/TabBar/状态栏,
        // 也不读 self.workspace 占位 entity)
        let welcome = self.workspaces.is_empty();
        if !welcome {
            self.track_nav(cx);
        }

        // 主体:欢迎页 / Sidebar + TabBar + MainContent
        let body: AnyElement = if welcome {
            // 标题栏透明了,顶上留一条能拖窗口的空白(红绿灯也在这一条里)
            v_flex()
                .size_full()
                .child(self.drag_region("welcome-drag", h_flex().w_full().h(TAB_BAR_H).flex_none()))
                .child(div().flex_1().min_h_0().child(self.render_welcome(cx)))
                .into_any_element()
        } else {
            // 主内容区、侧栏、文件面板都是缓存区块:别处(终端输出、另一块里的转圈)让窗口出帧时原样复用(见 views/section.rs)
            let main_content = self.section_element(super::section::SectionKind::Main, cx);
            // 注意:gpui-component 的 h_flex() 自带 items_center,会让子元素按内容
            // 高度垂直居中而非撑满。这里显式 items_stretch + 子元素 h_full,确保
            // 右侧列填满整行高度,否则 TabBar 会浮到垂直中间、内容区拿不到高度。
            // 红绿灯和「侧栏 / 后退 / 前进」固定浮在左上角(`render_window_controls`),
            // 不跟着列走;每列顶行按自己的左边离窗口左边多远,留出够用的左边距。
            // 按「当前这一帧」的位置算,侧栏 / 文件面板开合动画的每一帧都不会压到它们
            let is_net = matches!(self.active_tab, ActiveTab::Network);
            let is_chat = matches!(self.active_tab, ActiveTab::Chat);
            // 文件面板在最右边,只在工作台 / AI / 文件预览里有 —— 每个视图最多「导航侧栏 + 一个面板」两栏
            // (「改动」左边已经有自己的文件列表,待处理是全宽的关系图)
            let files_open = self.files_panel.shown() && self.files_panel_applies();
            // 侧栏子行(一条线里几个 agent)的开合目标跟着这一帧的标签状态走
            if self.sidebar.shown() {
                self.sync_agent_rows(cx);
            }
            let side_now = 240. * self.sidebar.progress();
            let toolbar_pad = super::chrome::lead_pad(side_now, 8.);
            let sidebar_el = self.sidebar.shown().then(|| self.section_element(super::section::SectionKind::Sidebar, cx));
            // 拖右面板的线拖到窗口外松手收不到 drop:没有拖动了就当拖完(各个 tab 都有右面板,不能只靠分屏那边收尾)
            if self.files_panel_dragging && !cx.has_active_drag() {
                self.end_files_panel_drag(cx);
            }
            let files_el = files_open.then(|| self.section_element(super::section::SectionKind::Files, cx));
            h_flex()
                .relative()
                .items_stretch()
                .size_full()
                .when_some(sidebar_el, |t, el| t.child(self.sidebar.clip(240., true, el)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(
                            h_flex()
                                .items_stretch()
                                .flex_1()
                                .min_h_0()
                                // 文件树是**跨 tab 的导航**,与「工具条 + 内容」这一整列平级、通顶到底,
                                // 而不是挂在某个 tab 的内容区里。在右边:内容贴左排版、裁剪框从右往左长
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .h_full()
                                        .min_w_0()
                                        // 这条线的主页没有全局工具条:每块有自己的标签栏,顶在这一行(见 views/panes.rs)
                                        .when(!is_chat, |c| c.child(self.render_toolbar(toolbar_pad, cx)))
                                        // 内容区:外层只占位,内容绝对定位铺满。绝对定位的子树不参与父级的
                                        // 尺寸计算,只在父级尺寸定下来之后按确定的宽高布局一次。
                                        //
                                        // 为什么要这样:GPUI 的截断文字(`truncate`)把**最后一次测量**的结果
                                        // 存起来用于绘制,而布局引擎会先用各种试探宽度测几轮、最终那轮可能
                                        // 命中缓存不再测 —— 于是画出来的是某次窄试探的「…」,哪怕实际宽度
                                        // 足够。外层结构一变,试探顺序就变,坏的地方跟着换(见 CLAUDE.md)。
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_h_0()
                                                .min_w_0()
                                                .relative()
                                                .child(div().absolute().inset_0().child(main_content)),
                                        ),
                                )
                                .when_some(files_el, |t, el| t.child(self.render_files_panel_frame(el, cx)))
                                // 拖右面板左边的线:面板宽 = 这一行的右边缘 - 鼠标位置
                                .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<FilesPanelDrag>, _w, cx| {
                                    let b = ev.bounds;
                                    let w = clamp_files_panel_w(f32::from(b.origin.x + b.size.width - ev.event.position.x))
                                        .min((f32::from(b.size.width) - 320.).max(FILES_PANEL_MIN_W));
                                    if !this.files_panel_dragging {
                                        this.files_panel_dragging = true;
                                        this.begin_split_drag(cx);
                                    }
                                    if (w - this.files_panel_w).abs() >= 0.5 {
                                        this.files_panel_w = w;
                                        cx.notify();
                                    }
                                }))
                                .on_drop(cx.listener(|this, _: &FilesPanelDrag, _w, cx| this.end_files_panel_drag(cx))),
                        )
                        .when(!is_net, |t| t.child(self.render_status_bar(cx))),
                )
                .child(self.drag_region("window-controls", div().absolute().top_0().left_0()).child(self.render_window_controls(cx)))
                .into_any_element()
        };

        // 转圈覆盖层:主体(各缓存区块)之后建,知道这一帧放进去了哪些区块(见 views/tick.rs)
        let spin_overlay = self.spin_overlay_element(window, cx);
        let onboarding_layer = super::onboarding::render(window, cx);
        let onboarding_on = onboarding_layer.is_some();
        let root = v_flex();
        let root = self.editor_cmd_actions(root, cx);
        let root = self.file_ops_actions(root, cx);
        let root = self.git_gutter_actions(root, cx);
        self.view_actions(root, cx)
            .track_focus(&self.focus_handle)
            .key_context("gtree")
            // 待处理页:焦点不在任何别的地方时按 ↓ / ↑,进入事情列表、选中第一行(切到这一页时不抢焦点)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.active_tab == ActiveTab::Network
                    && matches!(ev.keystroke.key.as_str(), "down" | "up")
                    && this.focus_handle.is_focused(window)
                    && !this.net_rows.borrow().is_empty()
                {
                    window.focus(&this.net_focus, cx);
                    this.net_cursor = this.net_rows.borrow().first().map(|r| r.key.clone());
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .size_full()
            .bg(bg)
            .text_color(fg)
            // 右键菜单 Git 操作的 action 处理(从工作台 worktree 卡片派发上来)
            .on_action(cx.listener(|this, a: &GitMenu, window, cx| {
                this.handle_git_menu(a.idx, a.op, window, cx);
            }))
            // Cmd/Ctrl+P:快速跳转文件
            .on_action(cx.listener(|this, _: &QuickOpen, window, cx| {
                this.toggle_quick_open(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CommandPalette, window, cx| {
                this.toggle_command_palette(window, cx);
            }))
            // Cmd/Ctrl+F:**按当前视图分派**。在「文件」里搜的当然是文件内容 ——
            // 以前无条件切到 Graph,人在看文件时按一下就被弹走了。
            .on_action(cx.listener(|this, _: &FocusGraphSearch, window, cx| {
                // 焦点在终端(或它的查找框)里:搜终端的内容(含回滚),不是把人弹到 Graph
                if this.term_find_from_shortcut(window, cx) {
                    return;
                }
                // 编辑器有焦点时 Cmd+F 根本到不了这里(它自己的绑定更内层,优先);
                // 走到这里说明焦点在别处(比如刚点了文件树):把焦点给编辑器,打开它的搜索
                if let Some(e) = this.cur_editor(cx) {
                    let h = e.read(cx).focus_handle(cx);
                    window.focus(&h, cx);
                    window.defer(cx, |window, cx| {
                        window.dispatch_action(Box::new(gpui_component::input::Search), cx);
                    });
                    return;
                }
                this.active_tab = ActiveTab::Graph;
                let h = this.graph_search.read(cx).focus_handle(cx);
                window.focus(&h, cx);
                cx.notify();
            }))
            // Cmd/Ctrl+Shift+F:全局搜索
            .on_action(cx.listener(|this, _: &GlobalFind, window, cx| {
                this.toggle_global_find(window, cx);
            }))
            // Cmd/Ctrl+G:在命中间前后跳。哪个搜索开着就管哪个。
            .on_action(cx.listener(|this, _: &FindNext, _w, cx| this.find_step(1, cx)))
            .on_action(cx.listener(|this, _: &FindPrev, _w, cx| this.find_step(-1, cx)))
            // Cmd/Ctrl+C:复制 Diff 内容中选中的行
            .on_action(cx.listener(|this, _: &CopyDiffSelection, window, cx| {
                this.copy_diff_selection(window, cx);
            }))
            // Graph commit 右键操作
            .on_action(cx.listener(|this, a: &CommitMenu, window, cx| {
                this.handle_commit_menu(a, window, cx);
            }))
            // 分支/tag 标签右键操作
            .on_action(cx.listener(|this, a: &RefMenu, window, cx| {
                this.request_git_op(a.wt, a.op, a.name.clone(), None, window, cx);
            }))
            .child(body)
            .child(spin_overlay)
            // 浮层:＋ 下拉 / git 输入弹窗 / clone 弹窗与进度 / 二次确认 + 弹窗层 + 通知 toast
            .children(self.render_open_menu(cx))
            .children(self.render_ai_elsewhere_backdrop(cx))
            .children(self.render_git_prompt(cx))
            .children(self.render_clone_prompt(cx))
            .children(self.render_cloning_banner(cx))
            .children(self.render_git_confirm(cx))
            // 别的 agent 请你批准的委派(开标签 / 发话)
            .children(self.render_rpc_cards(cx))
            // 「换谁接着做?」:挂着的那个终端不在眼前时浮在右下角
            .children(self.render_handoff_floating(cx))
            // 首次启动引导(进入 / 退出动画期间叠在主界面上;完全盖住后走 render 开头的分支)
            .children(onboarding_layer)
            .when(onboarding_on, |d| {
                d.child(self.drag_region("onboarding-drag", div().absolute().top_0().left_0().right_0().h(TAB_BAR_H)))
            })
            // 设置面板(全局一份,盖在当前窗口上;引导里按 ⌘, 也要能打开,所以排在引导之上)
            .children(super::settings::render(self.settings_team_rows(cx), window, cx))
            // 快速跳转浮层要盖在所有内容之上,但排在 dialog/notification 之前 ——
            // 弹窗和 toast 仍应压过它
            .when(self.quick_open && !welcome, |d| {
                d.child(self.render_quick_open(cx))
            })
            .when(self.agent_picker.is_some() && !welcome, |d| {
                d.child(self.render_agent_picker(cx))
            })
            .when(self.def_picker.is_some() && !welcome, |d| {
                d.child(self.render_def_picker(cx))
            })
            .when(self.sim.picker.is_some() && !welcome, |d| {
                d.child(self.render_sim_picker(cx))
            })
            .when(!welcome, |d| d.children(self.render_ports_panel(cx)))
            .when(self.image_preview.is_some() && !welcome, |d| {
                d.child(self.render_image_preview(window, cx))
            })
            .when(self.image_hover.is_some() && self.image_preview.is_none() && !welcome, |d| {
                d.child(self.render_image_hover(cx))
            })

    }
}

/// 右面板显示哪个标签。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RightTab {
    /// 文件树
    Files,
    /// 这条线的未提交改动(暂存 / 提交)
    Changes,
    /// 跨文件搜索(⌘⇧F),同 VS Code 侧栏的搜索
    Search,
    /// 这条 worktree 的 iOS 模拟器(本机装了 Xcode、有设备或是 iOS 项目时才有这个标签)
    Sim,
    /// 这条线开着的端口,按开它的终端标签分组(有端口时才有这个标签,见 `views/ports.rs`)
    Ports,
}

/// 偏好里的键:布局改版的说明弹过了没有。
const LAYOUT_HINT_KEY: &str = "layout_d_hint";

/// 偏好里的键:右面板停在哪个标签(跨启动记住)。
const RIGHT_TAB_KEY: &str = "right_tab";

/// 偏好里的键:文件面板开着没有(跨启动记住)。
const FILES_PANEL_KEY: &str = "files_panel_open";
/// 文件面板默认宽度。
const FILES_PANEL_W: f32 = 300.;
/// 偏好里的键:文件面板拖过之后的宽度。
const FILES_PANEL_W_KEY: &str = "files_panel_width";
/// 右面板最窄 / 最宽(再窄标签栏右边的按钮挤不下;再宽主区域太窄)
const FILES_PANEL_MIN_W: f32 = 260.;
const FILES_PANEL_MAX_W: f32 = 720.;
/// 分隔线可拖的热区宽度(看得见的只有 1px)
const FILES_PANEL_HIT: f32 = 8.;

fn clamp_files_panel_w(w: f32) -> f32 {
    w.clamp(FILES_PANEL_MIN_W, FILES_PANEL_MAX_W)
}

/// 拖右面板左边那条线(拖动时的标记类型)
#[derive(Clone)]
pub(crate) struct FilesPanelDrag;

impl RootView {
    /// 设置「队友」页要的:各打开项目里最近 30 天有别人提交的(和侧栏「队友」一节同一份状态)。面板没开时不算。
    pub(crate) fn settings_team_rows(&self, cx: &App) -> Vec<super::settings::TeamRow> {
        if !super::settings::is_open(cx) {
            return vec![];
        }
        self.workspaces
            .iter()
            .filter_map(|ws| {
                let w = ws.read(cx);
                w.team.multi_person.then(|| super::settings::TeamRow {
                    ws: ws.clone(),
                    root: w.root.clone(),
                    name: w.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    enabled: w.team.enabled,
                    others: w.team.enabled_names.clone(),
                    error: w.team.share_error,
                })
            })
            .collect()
    }

    /// AI 每一轮看得见吗:旧的整页时间线,或右面板停在「改动」标签(下半是每一轮)。只在看得见时轮询账本。
    pub(crate) fn timeline_visible(&self) -> bool {
        self.active_tab == ActiveTab::Snapshot
            || (self.files_panel_applies() && self.files_panel.open && self.right_tab == RightTab::Changes)
    }

    /// 让当前项目的时间线轮询跟着「看不看得见」走(切视图、开合面板、换标签之后调)。
    pub(crate) fn sync_timeline(&mut self, cx: &mut Context<Self>) {
        let on = self.timeline_visible();
        self.workspace.update(cx, |ws, cx| ws.set_timeline_active(on, cx));
    }

    /// 在主区域右边打开这条线的未提交改动(工作区 vs HEAD),`select` 是要先选中的文件。
    /// 终端留在左边;× / esc / ⌘W 关掉(见 views/panes.rs)。
    pub(crate) fn open_changes(&mut self, select: Option<String>, cx: &mut Context<Self>) {
        self.workspace.update(cx, |ws, cx| ws.show_working_diff(select, cx));
        self.open_doc(super::panes::DocItem::Changes, cx);
    }

    pub(crate) fn close_changes(&mut self, cx: &mut Context<Self>) {
        if self.changes_showing(cx) {
            self.close_doc_item(&super::panes::DocItem::Changes, cx);
        }
    }

    /// 主区域右边现在是不是未提交改动的 diff(按当前 worktree 的布局算)。
    pub(crate) fn changes_showing(&self, cx: &App) -> bool {
        self.doc_visible(&super::panes::DocItem::Changes, cx)
    }

    /// 点了右面板里的某一轮:在主区域右边打开它的详情。
    pub(crate) fn open_turn(&mut self, cx: &mut Context<Self>) {
        self.turn_reply = super::slide::Slide::new(false);
        self.open_doc(super::panes::DocItem::Turn, cx);
    }

    /// 当前视图有没有文件面板(工作台 / AI / 文件预览)。
    pub(crate) fn files_panel_applies(&self) -> bool {
        matches!(self.active_tab, ActiveTab::Overview | ActiveTab::Chat)
    }

    /// 切到右面板的某个标签(⇧⌘E / ⌃⇧G / 点标签 / 开始页「看改动」),面板收着就打开。记住。
    pub(crate) fn show_right_tab(&mut self, tab: RightTab, cx: &mut Context<Self>) {
        self.right_tab = tab;
        crate::prefs::set_str(
            RIGHT_TAB_KEY,
            match tab {
                RightTab::Files => "files",
                RightTab::Changes => "changes",
                RightTab::Search => "search",
                RightTab::Sim => "sim",
                RightTab::Ports => "ports",
            },
        );
        if !self.files_panel.open {
            self.set_files_panel(true, cx);
        }
        self.sync_timeline(cx);
        self.sync_sim_screen(cx);
        cx.notify();
    }

    /// 开 / 关文件面板(按钮、⌥⌘B),并记住。
    pub(crate) fn set_files_panel(&mut self, open: bool, cx: &mut Context<Self>) {
        crate::prefs::set_i64(FILES_PANEL_KEY, open as i64);
        self.slide_to(|v| &mut v.files_panel, open, cx);
        self.sync_timeline(cx);
        self.sync_sim_screen(cx);
    }
}

// ───────────────────────── helpers ─────────────────────────





impl IntoElement for SelectableLine {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for SelectableLine {
    type RequestLayoutState = ShapedLine;
    type PrepaintState = (ShapedLine, Hitbox);

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ShapedLine) {
        // 宽度就是文字的实宽、不收缩:长行把所在的 uniform_list 撑宽,由它横向滚动
        // (`ListHorizontalSizingBehavior::Unconstrained`);行比视口短时撑满剩余宽度,
        // 跨行选区的「到行尾」高亮才能铺到右边。高度撑满行。
        let font_size = rems(0.75).to_pixels(window.rem_size()); // text_xs
        let run = TextRun {
            len: self.text.len(),
            font: font(self.mono.clone()),
            color: self.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(self.text.clone(), font_size, &[run], None);
        let width = shaped.width;
        let mut style = Style::default();
        style.flex_grow = 1.0;
        style.flex_shrink = 0.0;
        style.size.width = width.into();
        style.min_size.width = width.into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), shaped)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaped: &mut ShapedLine,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        (shaped.clone(), hitbox)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut ShapedLine,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (shaped, hitbox) = prepaint;
        // 选区高亮(文本下层)+ 文本,统一裁剪到 bounds:超长行不溢出面板
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some((s, e)) = self.sel {
                let x0 = shaped.x_for_index(s);
                let x1 = if self.to_eol {
                    bounds.size.width
                } else {
                    shaped.x_for_index(e)
                };
                if x1 > x0 {
                    let hl = Bounds::new(
                        point(bounds.origin.x + x0, bounds.origin.y),
                        size(x1 - x0, bounds.size.height),
                    );
                    window.paint_quad(fill(hl, self.sel_bg));
                }
            }
            let _ = shaped.paint(bounds.origin, bounds.size.height, TextAlign::Left, None, window, cx);
        });

        // 鼠标:按下设锚点 + 聚焦(让 ⌘C 生效);拖动扩展焦点。x → 字节偏移。
        let row = self.row;
        let origin_x = bounds.origin.x;
        let view = self.view.clone();
        let focus = self.focus.clone();
        let shaped_down = shaped.clone();
        let hb_down = hitbox.clone();
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
            if !phase.bubble() || ev.button != MouseButton::Left || !hb_down.is_hovered(window) {
                return;
            }
            let col = shaped_down.closest_index_for_x(ev.position.x - origin_x);
            let shift = ev.modifiers.shift;
            window.focus(&focus, cx);
            view.update(cx, |this, cx| {
                if shift && this.diff_sel_anchor.is_some() {
                    this.diff_sel_focus = Some((row, col));
                } else {
                    this.diff_sel_anchor = Some((row, col));
                    this.diff_sel_focus = Some((row, col));
                }
                cx.notify();
            });
        });
        let view_m = self.view.clone();
        let shaped_move = shaped.clone();
        let hb_move = hitbox.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if !phase.bubble() || !ev.dragging() || !hb_move.is_hovered(window) {
                return;
            }
            let col = shaped_move.closest_index_for_x(ev.position.x - origin_x);
            view_m.update(cx, |this, cx| {
                if this.diff_sel_anchor.is_some() && this.diff_sel_focus != Some((row, col)) {
                    this.diff_sel_focus = Some((row, col));
                    cx.notify();
                }
            });
        });
    }
}










// ───────────────────────── 提交图绘制 ─────────────────────────















impl RootView {
    /// 右面板外框:按进度裁剪的面板 + 左边缘一条可拖的线(悬停 / 拖动时加深,双击回到默认宽度)。
    fn render_files_panel_frame(&self, el: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let hot = cx.theme().muted_foreground.opacity(0.5);
        let dragging = self.files_panel_dragging;
        let handle = div()
            .id("files-panel-resize")
            // 挡住鼠标:按在线上是拖它,不是点到面板 / 终端,也不是拖窗口
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-(FILES_PANEL_HIT / 2.)))
            .w(px(FILES_PANEL_HIT))
            .flex()
            .justify_center()
            .cursor_col_resize()
            .group("files-panel-resize")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_drag(FilesPanelDrag, |_, _, _, cx| cx.new(|_| EmptyView))
            .on_click(cx.listener(|this, ev: &ClickEvent, _w, cx| {
                if ev.click_count() == 2 {
                    this.files_panel_w = FILES_PANEL_W;
                    crate::prefs::set_i64(FILES_PANEL_W_KEY, FILES_PANEL_W as i64);
                    cx.notify();
                }
            }))
            .child(
                div()
                    .h_full()
                    .w(px(1.))
                    .bg(if dragging { hot } else { gpui::transparent_black() })
                    .group_hover("files-panel-resize", move |s| s.bg(hot)),
            );
        div()
            .relative()
            .flex_none()
            .h_full()
            .child(self.files_panel.clip(self.files_panel_w, false, el))
            // 收起动画途中不给拖
            .when(self.files_panel.progress() > 0.999, |d| d.child(handle))
            .into_any_element()
    }

    /// 松手(或拖到窗口外、render 里发现没有拖动了):放开终端的尺寸、记下宽度。
    pub(crate) fn end_files_panel_drag(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.files_panel_dragging) {
            return;
        }
        self.end_split_drag(cx);
        crate::prefs::set_i64(FILES_PANEL_W_KEY, self.files_panel_w.round() as i64);
        cx.notify();
    }
}
