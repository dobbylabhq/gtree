//! 左侧栏(macOS 原生 app 的布局,红绿灯落在它顶上):
//! - 视图导航:工作台 / Graph / Diff / 快照 / 文件 / AI;
//! - 项目:打开着的仓库,当前仓库展开成它的 worktree。点 worktree = 选中它,后面各视图
//!   都基于它;同时每行都挂着它的分支和里面 claude / 终端在干嘛,不用逐个切过去看。
//!
//! - 左下角:常驻的「设置」入口(齿轮 + 当前语言简写),点了开设置面板。
//!
//! 文件树不在这里 —— 它是跨视图的导航,放在主区域左侧(见 `views/file.rs`)。
use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_component::{h_flex, v_flex, ActiveTheme, Sizable};

use super::common::*;
use super::root::*;
use gtree_core::AgentPhase;

/// 侧栏里拖动的项目(拖动排序)。拖的时候跟着鼠标的是一份项目行的样子。
#[derive(Clone)]
pub(crate) struct ProjectDrag {
    ix: usize,
    name: SharedString,
}

impl Render for ProjectDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .h(px(PROJECT_ROW_H))
            .w(px(200.))
            .px_2()
            .gap_2()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .shadow_md()
            .text_sm()
            .text_color(theme.foreground)
            .opacity(0.92)
            .child(licon("folder").size_4().flex_none().text_color(theme.muted_foreground))
            .child(div().min_w_0().truncate().child(self.name.clone()))
    }
}

/// 侧栏里每个项目的开合(用户手动收起的那些)。按项目根记:以前只有一个「当前项目收没收起」的 bool,
/// 切项目时被重置成展开 —— 收起的项目从露出来的线点回来就整个摊开了(用户报过)。
/// 没记过的项目默认展开;只有点项目标题会改它。
/// 重启后也记得:收起的项目根存在 `~/.gtree/settings.json` 的 `collapsed_projects`(用户 2026-11-07 定),
/// 键是规范化后的真实路径(`worktree::canonical`),项目从侧栏关掉时顺手清掉。
#[derive(Default)]
pub(crate) struct ProjectFolds {
    collapsed: std::collections::HashSet<std::path::PathBuf>,
    /// 用户**看过它展开**的项目(点标题展开过、或者离开时它正展开着)。和「没记过、默认展开」分开:
    /// 从别的项目点它露出来的线切过去时,只有这些才展开,其余保持收起的样子(见 `open_peer_worktree`)
    expanded: std::collections::HashSet<std::path::PathBuf>,
}

/// worktree 行(和分组标题、队友那块)的左缩进:行内再加 8 的内边距,名字正好落在项目名的文字起点(项目行 8 + 图标 16 + 间隔 8),
/// 项目名和 worktree 名在同一条竖线上(用户要求过)。
pub(crate) const WT_INDENT: f32 = 24.;

/// `settings.json` 里记收起项目的键
const FOLDS_KEY: &str = "collapsed_projects";
/// `settings.json` 里记「用户展开过」的项目的键
const EXPANDED_KEY: &str = "expanded_projects";

impl ProjectFolds {
    /// 启动时从 `~/.gtree/settings.json` 读回;读不到 / 坏了就是空的(全部展开)
    pub(crate) fn load() -> Self {
        crate::prefs::path().map(|p| Self::load_at(&p)).unwrap_or_default()
    }

    fn load_at(p: &std::path::Path) -> Self {
        let read = |key: &str| -> std::collections::HashSet<std::path::PathBuf> {
            crate::prefs::get_at(p, key)
                .and_then(|v| match v {
                    serde_json::Value::Array(a) => Some(a),
                    _ => None,
                })
                .unwrap_or_default()
                .iter()
                .filter_map(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| gtree_core::worktree::canonical(std::path::Path::new(s)))
                .collect()
        };
        Self { collapsed: read(FOLDS_KEY), expanded: read(EXPANDED_KEY) }
    }

    fn save(&self) {
        if let Some(p) = crate::prefs::path() {
            self.save_at(&p);
        }
    }

    fn save_at(&self, p: &std::path::Path) {
        // 排个序再写:文件内容稳定,不会每次存都换顺序
        for (key, set) in [(FOLDS_KEY, &self.collapsed), (EXPANDED_KEY, &self.expanded)] {
            let mut v: Vec<String> = set.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            v.sort();
            crate::prefs::set_at(p, key, serde_json::Value::from(v));
        }
    }

    /// 项目根进来时一般已经是真实路径(`discover_workspace_root` 归一过);改动时再归一一次兜底。
    /// 渲染里的 `is_collapsed` 每帧都调,不碰文件系统,只按原样查
    fn key(root: &std::path::Path) -> std::path::PathBuf {
        gtree_core::worktree::canonical(root)
    }

    pub(crate) fn is_collapsed(&self, root: &std::path::Path) -> bool {
        self.collapsed.contains(root)
    }

    /// 点了当前项目的标题:收起 ↔ 展开。返回点完后是不是收起着
    pub(crate) fn toggle(&mut self, root: &std::path::Path) -> bool {
        let collapsed = self.toggle_mem(root);
        self.save();
        collapsed
    }

    fn toggle_mem(&mut self, root: &std::path::Path) -> bool {
        let k = Self::key(root);
        if self.collapsed.remove(&k) {
            self.expanded.insert(k.clone());
        } else {
            self.collapsed.insert(k.clone());
            self.expanded.remove(&k);
        }
        self.collapsed.contains(&k)
    }

    pub(crate) fn expand(&mut self, root: &std::path::Path) {
        if self.expand_mem(root) {
            self.save();
        }
    }

    /// 只改内存(测试用它,免得写到真 HOME 的 settings.json)。返回原来是不是收着
    fn expand_mem(&mut self, root: &std::path::Path) -> bool {
        let k = Self::key(root);
        let added = self.expanded.insert(k.clone());
        self.collapsed.remove(&k) || added
    }

    /// 记成收起(点了别的项目里露出来的线切过去时:它在侧栏里本来就是收着的样子,保持原样)
    pub(crate) fn collapse(&mut self, root: &std::path::Path) {
        if self.collapse_mem(root) {
            self.save();
        }
    }

    /// 只改内存。返回记录变没变
    fn collapse_mem(&mut self, root: &std::path::Path) -> bool {
        let k = Self::key(root);
        let removed = self.expanded.remove(&k);
        self.collapsed.insert(k) || removed
    }

    /// 离开这个项目时它正展开着:记成「用户展开过」,从别处点它的线切回来照样展开
    pub(crate) fn remember_open(&mut self, root: &std::path::Path) {
        if self.remember_open_mem(root) {
            self.save();
        }
    }

    fn remember_open_mem(&mut self, root: &std::path::Path) -> bool {
        let k = Self::key(root);
        !self.collapsed.contains(&k) && self.expanded.insert(k)
    }

    /// 用户展开过这个项目(见 [`ProjectFolds::expanded`])
    pub(crate) fn was_opened(&self, root: &std::path::Path) -> bool {
        self.expanded.contains(&Self::key(root))
    }

    /// 项目从侧栏关掉了:它的开合记录也不留(再打开时默认展开)
    pub(crate) fn forget(&mut self, root: &std::path::Path) {
        let k = Self::key(root);
        if self.collapsed.remove(&k) | self.expanded.remove(&k) {
            self.save();
        }
    }
}

/// 收起的项目下这条线露不露出来:开着终端、AI 在跑 / 在等你的露;`selected` 为真(当前项目里选中的那条)也露
fn shows_when_collapsed(term: bool, agent: Option<AgentPhase>, selected: bool) -> bool {
    term || selected || agent.is_some_and(|p| p.is_busy() || p.needs_attention())
}

/// 侧栏最底部设置入口那一条的高度
const SETTINGS_ENTRY_H: Pixels = px(36.);

/// 一个 worktree 在侧栏里的样子
struct WtRow {
    ix: usize,
    path: std::path::PathBuf,
    /// AI 工具临时建的(归进折叠组)
    temp: bool,
    name: String,
    branch: String,
    active: bool,
    /// 里面的 claude 在干嘛(hook 上报);没有会话但开着内嵌终端时是 None + `term`
    agent: Option<AgentPhase>,
    term: bool,
    /// 每个跑着 agent 的终端标签(按标签顺序):≥2 个时下面出子行 / 速览行行尾出小圆点(`agent_rows.rs`)
    agents: Vec<super::ai_terminal::TabAgent>,
    /// 工作台挪过来的事实(没有任务图标时行尾显示一个):和别处同改的文件数、没提交的文件数
    overlap: usize,
    changes: u32,
    /// 未提交的行数和其中的新文件数(行尾写「+24 −3」)
    added: u32,
    removed: u32,
    new_files: u32,
    /// 改到的文件数(新目录按里面的文件逐个算)
    files: u32,
    /// 分支已合并、没在用 → 收进「已合并 · N」
    merged: bool,
    is_main: bool,
    /// 这条分支最新的 MR(分支那一行行尾的图标)
    mr: Option<gtree_core::mr::MrInfo>,
    /// 这条线有 gtree 模拟器开着:第二行分支名后面的「· 小手机 iPhone 16」(Agent 在动时是深青的动作)
    sim: Option<super::sim_panel::SimBadge>,
    /// 这条线的 agent 被迫停下(额度用完、断网……):行尾图标、第二行换成那一句(见 `views/stopped.rs`)
    stop: Option<gtree_core::Interruption>,
}

impl RootView {
    /// 一个项目的全部 worktree 在侧栏里的样子(按 git 的顺序)。
    fn wt_rows(&self, ws: &crate::state::workspace::WorkspaceState, cx: &App) -> Vec<WtRow> {
        ws.worktrees
            .iter()
            .enumerate()
            .map(|(ix, w)| {
                let (agent, term) = self.wt_agent_in(ws, &w.path, cx);
                let overlap = super::overview::same_files_of(&ws.overlaps, &w.name).map(|(_, _, n)| n).unwrap_or(0);
                let active = ix == ws.active_worktree;
                // 已合并的线:只收「没在用」的(有 agent / 终端开着的照常露在外面)。
                // **选中不算「在用」**:以前选中的也被挪出去,点「已合并」里的一条,它就跳到上面的列表里、
                // 离开了刚点的位置(用户报过)。现在选中的留在组里;组收着时它单独露在组标题下面(见下)。
                // 合没合以平台上的 MR 为准(squash 合并、还没拉取时 git 看不出来),其次才是 git 的判断
                let mr_merged = ws.mrs.get(&w.branch).is_some_and(|m| m.state == gtree_core::mr::MrState::Merged);
                let merged = !w.is_main
                    && !w.is_detached
                    && (ws.merged_refs.contains(&w.branch) || mr_merged)
                    && agent.is_none()
                    && !term;
                WtRow {
                    ix,
                    path: w.path.clone(),
                    temp: w.is_ai_temp(),
                    name: w.name.clone(),
                    // 普通文件夹(还不是 git 仓库)没有分支:第二行说清楚,别留一行空白
                    branch: if ws.is_git { w.branch.clone() } else { crate::i18n::t().sidebar.not_git.to_string() },
                    active,
                    agent,
                    term,
                    agents: self.tab_agents(&w.path, &ws.agent_sessions, cx),
                    overlap,
                    changes: w.change_count,
                    added: w.lines_added,
                    removed: w.lines_removed,
                    new_files: w.new_files,
                    files: w.changed_files.max(w.change_count),
                    merged,
                    is_main: w.is_main,
                    mr: (!w.is_main).then(|| ws.mrs.get(&w.branch).cloned()).flatten(),
                    sim: self.sim.supported.then(|| self.sim.badges.get(&w.path).cloned()).flatten(),
                    stop: (agent == Some(gtree_core::AgentPhase::Error))
                        .then(|| ws.agent_of(&w.path).and_then(|(_, st)| st.interruption.clone()))
                        .flatten(),
                }
            })
            .collect()
    }

    /// 收起的项目里仍然露出来的线:有终端 tab 开着的、AI 在跑 / 在等你的。在等你的排最前,其次在跑的,
    /// 然后是开着但闲着的;其余(闲着没开的、已合并的、选中但没开 tab 的)才是「收起」真正藏起来的。
    /// 这些行是「一眼看谁在忙」,不是可选中的列表:选中态不在这里表达(选中的那条带灰底夹在一排项目名之间,
    /// 看着像项目被选中了 —— 用户报过)。
    ///
    /// `keep_selected`(当前项目):选中的那条就算闲着也露出来 —— 从待处理 / 搜索 / ⌘P 跳到一条闲着的线时,
    /// 别为了让它看得见把整个项目展开(用户手动收起的要保持),也别让它藏着;选别的线后它自然又藏回去。
    fn in_use_rows(&self, ws: &crate::state::workspace::WorkspaceState, keep_selected: bool, cx: &App) -> Vec<WtRow> {
        let mut rows: Vec<WtRow> = self
            .wt_rows(ws, cx)
            .into_iter()
            .filter(|r| shows_when_collapsed(r.term, r.agent, r.active && keep_selected))
            .collect();
        rows.sort_by_key(|r| match r.agent {
            Some(p) if p.needs_attention() => 0,
            Some(p) if p.is_busy() => 1,
            _ => 2,
        });
        rows
    }

    /// 点了别的项目里露出来的线:切到那个项目、选中它;有任务在跑或在等你的直接进对话(同 `open_worktree_task`)。
    /// 那个项目保持收起的样子:点的是一条线、不是项目标题,别把它的整列 worktree 摊开(用户报过:别的项目没手动收起过时
    /// 记的是「展开」,切过去就整个展开了)。要看整列点项目标题。
    fn open_peer_worktree(&mut self, ws_ix: usize, path: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.get(ws_ix).cloned() else { return };
        let (root, phase, session) = {
            let ws = ws.read(cx);
            let (phase, _) = self.wt_agent_in(ws, &path, cx);
            let session = ws.agent_of(&path).map(|(_, st)| st.session.clone()).unwrap_or_default();
            (ws.root.clone(), phase, session)
        };
        if !self.project_folds.was_opened(&root) {
            self.project_folds.collapse(&root);
        }
        let busy = phase.is_some_and(|p| p.is_busy() || p.needs_attention());
        if busy {
            self.jump_to_session(path, Some(root), Some(session), window, cx);
        } else {
            self.jump_to(path, Some(root), None, window, cx);
        }
    }

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ports_entry = self.render_ports_entry(cx);
        let theme = cx.theme();
        let (sidebar_bg, fg, muted, border, accent, danger) = (
            theme.sidebar,
            theme.sidebar_foreground,
            theme.muted_foreground,
            theme.sidebar_border,
            theme.sidebar_accent,
            theme.danger,
        );
        // 拖动排序的落点线(和 AI 标签拖动排序一致)
        let primary = theme.primary;
        let update_pending = super::settings::update_pending(cx);
        let active_tab = self.active_tab;
        let t = crate::i18n::t();
        let (c, sb) = (&t.common, &t.sidebar);

        let ws = self.workspace.read(cx);
        let rows = self.wt_rows(ws, cx);
        let loading = ws.loading;
        let wt_count = rows.len();
        // 收起时仍露出来的线:当前项目的(含选中的那条)和别的项目的,都先算好(渲染行时要 &mut cx)
        let inuse_active = self.in_use_rows(ws, true, cx);
        let inuse_peer: Vec<Vec<WtRow>> = self
            .workspaces
            .iter()
            .enumerate()
            .map(|(i, w)| if i == self.active_ws { Vec::new() } else { self.in_use_rows(w.read(cx), false, cx) })
            .collect();
        // 「待处理」的数字:所有项目(不只是打开的)里在等你 / 出错了的。只数这两类 ——
        // 撞车、没动静会持续很久,算进来角标就常年是红的
        let inbox_count = self.inbox_count(cx);

        // 项目:名字。在等你 / 在跑的线在收起的项目下也照样露出来(方案 A),标题上不用再挂红点
        let projects: Vec<(usize, String)> = self.workspaces.iter().enumerate().map(|(i, w)| (i, w.read(cx).root_name())).collect();

        let nav = |id: &'static str, icon: &'static str, label: &'static str, tab: ActiveTab, badge: usize, cx: &mut Context<Self>| {
            // 「改动」的三段都算这一项选中
            let on = active_tab.nav_group() == tab.nav_group();
            h_flex()
                .id(id)
                .h(px(30.))
                .px_2()
                .gap_2p5()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .text_color(fg)
                .when(on, |d| d.bg(accent))
                .when(!on, |d| d.hover(move |s| s.bg(accent)))
                .child(licon(icon).size_4().flex_none().text_color(if on { fg } else { muted }))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .when(badge > 0, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .min_w(px(18.))
                            .h(px(18.))
                            .px_1()
                            .rounded_full()
                            .bg(danger)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(white())
                            .child(badge.to_string()),
                    )
                })
                .on_click(cx.listener(move |this, _, _w, cx| {
                    if tab.is_changes() {
                        this.show_changes(cx);
                    } else {
                        this.set_tab(tab, cx);
                    }
                }))
        };

        let collapsed = self.project_collapsed(cx);
        let active_ws = self.active_ws;
        let on_inbox = active_tab == ActiveTab::Network;
        // 项目标题行。滚动时展开着的那个要吸顶(下面另画一份),所以抽成函数
        let renaming = self.project_rename.as_ref().map(|(i, input, _)| (*i, input.clone()));
        let view = cx.entity();
        let project_row = |id: &'static str, i: usize, name: String, cx: &mut Context<Self>| {
            let is_active = i == active_ws;
            // 改名中:名字那一格换成输入框(吸顶那份照常显示名字,免得两个输入框抢焦点)
            let editing = renaming.as_ref().filter(|(r, _)| *r == i && id == "project").map(|(_, input)| input.clone());
            let renamed = self.workspaces.get(i).is_some_and(|w| w.read(cx).display_name.is_some());
            let view = view.clone();
            let drag = ProjectDrag { ix: i, name: name.clone().into() };
            h_flex()
                .id((id, i))
                .group("project")
                // 拖动排序:拖到另一个项目上就插到它的位置。往下拖时线画在它下面、往上拖画在上面 —— 落点在哪一眼看得出
                .when(editing.is_none(), |d| d.on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone())))
                .drag_over::<ProjectDrag>(move |s, d, _, _| {
                    if d.ix == i {
                        s
                    } else if d.ix < i {
                        s.border_b_2().border_color(primary)
                    } else {
                        s.border_t_2().border_color(primary)
                    }
                })
                .on_drop(cx.listener(move |this, d: &ProjectDrag, _w, cx| this.move_ws(d.ix, i, cx)))
                // 行数多到超出侧栏高度时,纵向 flex 会把行压扁、上下叠在一起 —— 不许压
                .flex_none()
                .h(px(PROJECT_ROW_H))
                .px_2()
                .gap_2()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .text_color(fg)
                .hover(move |s| s.bg(accent))
                .child(
                    licon(if is_active && !collapsed { "folder-open" } else { "folder" })
                        .size_4()
                        .flex_none()
                        .text_color(muted),
                )
                .child(match editing {
                    Some(input) => div()
                        .flex_1()
                        .min_w_0()
                        // 输入框里点击 / 选字别冒泡成「点了项目行」
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| {
                            if ev.keystroke.key == "escape" {
                                cx.stop_propagation();
                                this.finish_project_rename(false, cx);
                            }
                        }))
                        .child(Input::new(&input).xsmall())
                        .into_any_element(),
                    None => div().flex_1().min_w_0().truncate().child(name).into_any_element(),
                })
                // 关闭只是移出列表,不动磁盘
                .child(
                    div()
                        .id((if id == "project" { "project-close" } else { "project-close-sticky" }, i))
                        .flex_none()
                        .invisible()
                        .group_hover("project", |s| s.visible())
                        .p_0p5()
                        .rounded_sm()
                        .text_color(muted)
                        .hover(move |s| s.text_color(fg))
                        .child(licon("x").size_3())
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            cx.stop_propagation();
                            this.close_ws(i, cx);
                        })),
                )
                .on_click(cx.listener(move |this, _, _w, cx| {
                    if this.active_ws == i {
                        let root = this.workspace.read(cx).root.clone();
                        let open = !this.project_folds.toggle(&root);
                        this.slide_to(|t| &mut t.project_reveal.slide, open, cx);
                        // 收起时在用的线换个框露出来(两个框一收一放,总高度平滑过渡)
                        this.slide_to(|t| &mut t.project_inuse_reveal.slide, !open, cx);
                    } else {
                        // 点的是别的项目的标题(它在这儿总是收着的样子):这一下就是「打开它」,记成展开再切过去。
                        // 点它露出来的线、从待处理 / ⌘P 切过去则不改它的开合(`switch_ws` 照记下的来)
                        if let Some(w) = this.workspaces.get(i) {
                            let root = w.read(cx).root.clone();
                            this.project_folds.expand(&root);
                        }
                        this.switch_ws(i, cx);
                    }
                    cx.notify();
                }))
                .context_menu(move |menu, window, _cx| {
                    let t = &crate::i18n::t().sidebar;
                    let (v1, v2) = (view.clone(), view.clone());
                    let _ = window;
                    let menu = menu.item(PopupMenuItem::new(t.rename_project).icon(licon("pencil-line")).on_click(move |_, w, cx| {
                        v1.update(cx, |this, cx| this.start_project_rename(i, w, cx));
                    }));
                    if renamed {
                        menu.item(PopupMenuItem::new(t.rename_reset).icon(licon("undo-2")).on_click(move |_, _w, cx| {
                            v2.update(cx, |this, cx| {
                                if let Some(ws) = this.workspaces.get(i).cloned() {
                                    ws.update(cx, |ws, cx| ws.rename(String::new(), cx));
                                }
                                cx.notify();
                            });
                        }))
                    } else {
                        menu
                    }
                })
        };
        // 列表的每一行都是滚动容器的直接子元素:吸顶要按 `ScrollHandle::bounds_for_item` 知道
        // 展开着的项目标题、以及它这一段之后的第一行在哪
        let mut list: Vec<AnyElement> = Vec::new();
        // (展开着的项目标题是第几行, 它这一段之后的第一行是第几行, 名字)
        let mut open_section: Option<(usize, usize, usize, String)> = None;
        for (i, name) in projects {
            let is_active = i == active_ws;
            let header_ix = list.len();
            list.push(project_row("project", i, name.clone(), cx).into_any_element());
            if !is_active {
                // 别的项目(收着):在用的线照样露出来,点了切过去
                if let Some(rows) = inuse_peer.get(i) {
                    list.extend(rows.iter().map(|r| self.wt_row(r, on_inbox, 0, Some(i), true, cx)));
                }
                continue;
            }
            // 当前项目收起后(含收起动画中):只露在用的线,样子和别的项目的一样
            if !self.project_inuse_reveal.hidden() {
                let rows: Vec<AnyElement> = inuse_active.iter().map(|r| self.wt_row(r, on_inbox, wt_count, None, true, cx)).collect();
                list.extend(self.project_inuse_reveal.wrap_rows(rows));
            }
            // 收起 / 展开有动画(`Reveal`):这一段的内容整个包进一个随进度变高的裁剪框
            if self.project_reveal.hidden() {
                continue;
            }
            let mut section: Vec<AnyElement> = Vec::new();
            // 第一次打开、worktree 还没读出来:骨架占位,不留一片空白
            if rows.is_empty() && loading {
                section.push(div().ml(px(WT_INDENT)).px_2().child(skeleton_list(4, 44., true, false)).into_any_element());
            }
            // AI 工具临时建的 worktree 收成一组放最后,默认折叠(选中的那个在里面时自动展开)
            let temps: Vec<&WtRow> = rows.iter().filter(|r| r.temp).collect();
            let temp_open = self.ai_temp_open || temps.iter().any(|r| r.active);
            let temp_attention = temps.iter().any(|r| r.agent.is_some_and(|p| p.needs_attention()));
            // 已合并、没在用的线也收成一组(放在普通的线后面),默认折叠
            let merged: Vec<&WtRow> = rows.iter().filter(|r| !r.temp && r.merged).collect();
            for r in rows.iter().filter(|r| !r.temp && !r.merged) {
                section.push(self.wt_row(r, on_inbox, wt_count, None, false, cx));
            }
            if !merged.is_empty() {
                section.push(
                    group_header("wt-merged", (crate::i18n::t().sidebar.merged_group)(merged.len()), self.merged_open, false, muted, accent, danger, cx, |this, cx| {
                        this.merged_open = !this.merged_open;
                        let open = this.merged_open;
                        this.slide_to(|t| &mut t.merged_reveal.slide, open, cx);
                    })
                    .into_any_element(),
                );
                // 组收着时,选中的那条不跟着收:单独露在组标题下面(收起动画途中也是,别让它先被收进去再冒出来)
                let peek = !self.merged_open;
                if !self.merged_reveal.hidden() {
                    let rows: Vec<AnyElement> = merged
                        .iter()
                        .filter(|r| !(peek && r.active))
                        .map(|r| self.wt_row(r, on_inbox, wt_count, None, false, cx))
                        .collect();
                    section.extend(self.merged_reveal.wrap_rows(rows));
                }
                if peek {
                    for r in merged.iter().filter(|r| r.active) {
                        section.push(self.wt_row(r, on_inbox, wt_count, None, false, cx));
                    }
                }
            }
            if !temps.is_empty() {
                section.push(ai_temp_header(temps.len(), temp_open, temp_attention, muted, accent, danger, cx).into_any_element());
                // 选中的那个在里面时直接摊开(不走动画);其余跟着「AI 临时工作区」的开合
                let forced = temps.iter().any(|r| r.active);
                if forced || !self.ai_temp_reveal.hidden() {
                    let rows: Vec<AnyElement> = temps.iter().map(|r| self.wt_row(r, on_inbox, wt_count, None, false, cx)).collect();
                    if forced {
                        section.push(v_flex().w_full().gap_px().children(rows).into_any_element());
                    } else {
                        section.extend(self.ai_temp_reveal.wrap_rows(rows));
                    }
                }
            }
            // 队友(多人仓库才有):放在这个项目的最后
            section.extend(self.render_team_section(cx).map(|e| e.into_any_element()));
            // 包成一块:吸顶按「这一段之后的第一行」算位置,包起来以后就是标题的下一项
            list.extend(self.project_reveal.wrap_rows(section));

            open_section = Some((header_ix, list.len(), i, name));
        }
        // 吸顶:展开着的项目标题滚出顶部后,顶上一直浮着它(点它照样收起);它这一段的末尾顶上来时往上推走。
        // 位置用上一帧的布局算(滚动会触发重绘,够及时)
        let sticky = open_section.and_then(|(h, next, i, name)| {
            let sc = &self.sidebar_scroll;
            let top = sc.bounds().top();
            let header = sc.bounds_for_item(h)?;
            if header.top() - top >= px(0.) {
                return None;
            }
            // 这一段的下沿:之后第一行的上沿;后面没有了就是最后一行的下沿
            let end = match sc.bounds_for_item(next) {
                Some(b) => b.top(),
                None => sc.bounds_for_item(next.checked_sub(1)?)?.bottom(),
            } - top;
            let shift = (f32::from(end) - PROJECT_ROW_H).min(0.);
            Some(
                div()
                    .absolute()
                    .top(px(shift))
                    .left_0()
                    .right_0()
                    .px_2()
                    .bg(sidebar_bg)
                    .child(project_row("project-sticky", i, name, cx))
                    // 下面滚过去的行里的转圈由覆盖层画在最上面,这一块要标出来,别画到吸顶标题上(见 views/tick.rs)
                    .child(super::tick::occluder())
                    .into_any_element(),
            )
        });

        v_flex()
            .w(px(240.))
            .h_full()
            .flex_none()
            .bg(sidebar_bg)
            .text_color(fg)
            .border_r_1()
            .border_color(border)
            // 顶行留空:红绿灯和三个按钮浮在窗口左上角(`render_window_controls`)
            .child(self.drag_region("sidebar-drag", h_flex().w_full().h(TAB_BAR_H).flex_none()))
            .child(
                v_flex()
                    .px_2()
                    .pt_2()
                    .gap_px()
                    // 2 项(方案 D):有没有要我处理的(跨项目)/ 整个仓库的提交历史。
                    // 每条线的主页(对话 / 开始页)就是下面项目树里选中的那一行,⌘2;文件、改动在右面板
                    .child(nav("nav-network", "inbox", c.tab_network, ActiveTab::Network, inbox_count, cx))
                    .child(nav("nav-changes", "git-compare", c.tab_changes, ActiveTab::Graph, 0, cx))
            )
            .child(
                h_flex()
                    .mt_5()
                    .px_4()
                    .pb_1()
                    .items_center()
                    .child(div().flex_1().text_xs().text_color(muted).child(sb.projects))
                    .child(
                        div()
                            .id("project-add")
                            .p_0p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_color(muted)
                            .hover(move |s| s.bg(accent).text_color(fg))
                            .child(licon("plus").size_3p5())
                            .tooltip(|window, cx| {
                                gpui_component::tooltip::Tooltip::new(crate::i18n::t().sidebar.add_project).build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.open_menu = !this.open_menu;
                                cx.notify();
                            })),
                    ),
            )
            // 「打开仓库」菜单:挂在标题下面,画在点击遮罩之上
            .when(self.open_menu, |d| {
                d.child(
                    div()
                        .h_0()
                        .px_2()
                        .child(deferred(anchored().child(self.render_open_menu_panel(cx))).with_priority(1)),
                )
            })
            // 项目列表 + 浮在它底部的「有新版本」卡片
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(
                        div()
                            .id("projects")
                            .size_full()
                            .px_2()
                            .pb_2()
                            .flex()
                            .flex_col()
                            .gap_px()
                            .overflow_y_scroll()
                            .track_scroll(&self.sidebar_scroll)
                            // 给卡片垫底,最后几行能滚到卡片上方
                            .when_some(card_reserve(cx), |d, h| d.pb(h))
                            // 每行都不许被压扁(纵向 flex 超高时默认会按比例压,见 CLAUDE.md)
                            .children(list.into_iter().map(|e| div().flex_none().child(e))),
                    )
                    .children(sticky)
                    // 同一个位置一次只放一张:更新 > 统计告知 > 移到应用程序,前一张处理完后一张再出来;
                    // 首次启动引导开着时都先不出(引导关闭后自然露出)
                    .children(
                        (!super::onboarding::active(cx))
                            .then(|| {
                                super::update_card::render(cx)
                                    .or_else(|| super::privacy_card::render(cx))
                                    .or_else(|| super::move_card::render(cx))
                            })
                            .flatten(),
                    ),
            )
            // 左下角常驻的设置入口。放在项目列表容器之外:上面两张卡片是在列表容器里
            // absolute 贴底的,自然浮在入口之上,不会盖住它
            .child(
                h_flex().flex_none().h(SETTINGS_ENTRY_H).px_2().items_center().justify_between()
                .child(
                    h_flex()
                        .id("sidebar-settings")
                        .h(px(26.))
                        .px_2()
                        .gap_1p5()
                        .items_center()
                        .rounded_md()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(muted)
                        .hover(move |s| s.bg(accent).text_color(fg))
                        .child(licon("settings").size_3p5().flex_none())
                        .child(div().flex_none().whitespace_nowrap().child(crate::i18n::lang().short_name()))
                        // 有新版本待装(卡片关掉了也算)或得先移到应用程序:跟一个灰色「新版本」小标签,
                        // 和设置左栏「关于」上的是同一种;点开直接到「关于」
                        .when(update_pending, |d| d.child(super::settings::new_version_pill(cx)))
                        .tooltip(move |window, cx| {
                            let s = &crate::i18n::t().sidebar;
                            let tip = if update_pending { s.settings_update_tip } else { s.settings_tip };
                            gpui_component::tooltip::Tooltip::new(tip).build(window, cx)
                        })
                        .on_click(move |_, _, cx| {
                            if update_pending {
                                super::settings::open_at(super::settings::Section::About, cx)
                            } else {
                                super::settings::open(cx)
                            }
                        }),
                )
                // 右边是「端口」入口(项目里没有开着的端口时不出现,见 `views/ports.rs`)
                .children(ports_entry),
            )
    }
}

/// 项目标题行的高度(吸顶那份按它算被推走多少)
const PROJECT_ROW_H: f32 = 30.;

/// 底部卡片(与 `render` 里同样的优先级)要垫多高,让项目列表最后几行能滚到卡片上方。
fn card_reserve(cx: &App) -> Option<Pixels> {
    if super::update_card::visible(cx) {
        Some(super::update_card::CARD_RESERVE)
    } else if super::privacy_card::visible(cx) {
        Some(super::privacy_card::CARD_RESERVE)
    } else if super::move_card::visible(cx) {
        Some(super::move_card::CARD_RESERVE)
    } else {
        None
    }
}

/// 侧栏里「AI 临时工作区 · N」那一行:点了展开 / 收起。收着时里面有在等你的,挂红点。
/// 侧栏里可折叠的一组(已合并 · N 等):和「AI 临时工作区」同样子。
#[allow(clippy::too_many_arguments)]
fn group_header(
    id: &'static str,
    label: String,
    open: bool,
    attention: bool,
    muted: Hsla,
    accent: Hsla,
    danger: Hsla,
    cx: &mut Context<RootView>,
    toggle: fn(&mut RootView, &mut Context<RootView>),
) -> impl IntoElement {
    h_flex()
        .id(id)
        .flex_none()
        .ml(px(WT_INDENT))
        .h(px(26.))
        .px_2()
        .gap_1()
        .items_center()
        .rounded_md()
        .cursor_pointer()
        .text_xs()
        .text_color(muted)
        .hover(move |s| s.bg(accent))
        .child(licon(if open { "chevron-down" } else { "chevron-right" }).size_3().flex_none())
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when(attention && !open, |d| d.child(div().size_1p5().flex_none().rounded_full().bg(danger)))
        .on_click(cx.listener(move |this, _, _w, cx| {
            toggle(this, cx);
            cx.notify();
        }))
}

impl RootView {
    /// 侧栏的一行 worktree:名字 + 分支(有 gtree 模拟器开着时分支名后面跟「· 小手机 机型」,Agent 3 秒内动过时那一段是
    /// 深青的动作 —— 见 `sim_panel::line_badges`),行尾**只放一个**标记 —— 有任务是状态图标(转圈 / 铃铛 …),
    /// 没有任务时同改是琥珀 △、有没提交的文件是灰色数字(工作台挪过来的事实,悬停有说明)。右键是 Git 菜单。
    /// `peer`:这条线属于别的(收着的)项目时是那个项目的下标 —— 点了先切项目,没有右键菜单。
    /// `peek`:收起的项目下露出来的「在用的线」—— 调淡(选中的那条除外),缩进和展开时一样(点了不跳)。
    fn wt_row(&self, r: &WtRow, on_inbox: bool, wt_count: usize, peer: Option<usize>, peek: bool, cx: &mut Context<Self>) -> AnyElement {
        use gpui_component::menu::ContextMenuExt;
        let theme = cx.theme();
        let (fg, muted, accent) = (theme.sidebar_foreground, theme.muted_foreground, theme.sidebar_accent);
        let ix = r.ix;
        // 元素 id:别的项目里的线和当前项目的错开
        let key = peer.map_or(ix, |p| (p + 1) * 4096 + ix);
        let is_main = r.is_main;
        let path = r.path.clone();
        // 当前项目收起时,选中的那条也是作为露出来的行画的 —— 照样画选中底色,不然侧栏里看不出自己在哪条线上
        // (用户报过)。别的项目里露出来的线不会是当前选中的
        let selected = r.active && !on_inbox && peer.is_none();
        // 选中的那条哪怕露在收起的项目里,样子也和展开时一样(不调淡、行尾和下面的会话子行照常)
        let peek = peek && !selected;
        let t = &crate::i18n::t().ai;
        // 一条线 ≥2 个 agent:状态放在下面的子行,行尾回到改动数 / 同改。收起项目下露出来的线也一样列子行
        // (以前只给一个图标 + 小圆点,看不出哪几个在跑,用户报过)
        let many = super::agent_rows::has_sub_rows(r.agents.len());
        let now = super::stopped::now();
        let head: Option<AnyElement> = if many {
            None
        } else if let Some(i) = &r.stop {
            Some(super::stopped::status_icon(("wt-agent", key), i, now, true))
        } else {
            super::common::agent_status_icon_for(
                ("wt-agent", key),
                r.agent,
                r.term,
                r.agents.first().map(|a| a.agent),
                muted,
                true,
            )
        };
        let status: Option<AnyElement> = head.or_else(|| {
            if r.overlap > 0 {
                let tip = (t.st_overlap)(r.overlap);
                Some(
                    super::common::hover_pad(div().id(("wt-overlap", key)))
                        .flex_none()
                        .child(licon("triangle-alert").size_3p5().text_color(super::tokens::warn()))
                        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        .into_any_element(),
                )
            } else if r.changes > 0 {
                // 「+24 −3」:一眼知道是没提交的改动、改了多少(单一个文件数看不出是什么)。加减号都用灰色 ——
                // 绿只给「已暂存」。一行没变(只改了文件模式)时退回「1 个文件」
                let c = &crate::i18n::t().common;
                let delta = super::common::line_delta(r.added, r.removed);
                let tip = (c.lines_tip)(r.files as usize, r.new_files as usize, &delta);
                let label = if delta.is_empty() { (c.files_short)(r.files as usize) } else { delta };
                Some(
                    super::common::hover_pad(div().id(("wt-changes", key)))
                        .flex_none()
                        .max_w(px(64.))
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(label)
                        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        .into_any_element(),
                )
            } else {
                None
            }
        });
        // 第二行:平时是分支名;一个 agent 被迫停下时换成「额度用完 · 5:00 恢复」(几个 agent 时写在各自的子行上)
        let (line2, line2_color) = match (&r.stop, many) {
            (Some(i), false) => (super::stopped::subtitle(i, now), super::stopped::color(i, now)),
            _ => (r.branch.clone(), muted),
        };
        let row = v_flex()
            .id(("worktree", key))
            .flex_none()
            // 露出来的在用的线:文字落在项目名文字之后(项目行是图标 + 名字),一眼看出是下一级;调淡,不和列表抢
            // 露出来的线和展开时同一个缩进:以前多缩进一截(26),点了切过去、项目按展开画,名字往左跳 8px(用户报过)
            .ml(px(WT_INDENT))
            .px_2()
            .py_1()
            .gap_0p5()
            .rounded_md()
            .cursor_pointer()
            .when(peek, |d| d.opacity(0.8))
            // 「待处理」不分线:这时 worktree 没被用上,不显示选中底色(侧栏只亮「待处理」一项);
            // 收起的项目下露出来的线也不亮 —— 那是速览,不是可选中的列表
            .when(selected, |d| d.bg(accent))
            .when(!selected, |d| d.hover(move |s| s.bg(accent)))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().text_sm().text_color(fg).truncate().child(r.name.clone()))
                    .children(status),
            )
            .child(match &r.sim {
                None => h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().text_xs().text_color(line2_color).truncate().child(line2.clone()))
                    .children(r.mr.as_ref().and_then(|mr| super::common::mr_badge(("wt-mr", key), mr, cx))),
                // 有模拟器开着:分支名和这一段分开截(窄的时候先截分支名)。分支名 `flex_1` 占满,这一段固定贴右
                // (MR 徽标仍在最后)—— 位置不随分支名长短飘;小手机图标本身就是分隔,不再加「·」
                Some(sim) => {
                    let ts = &crate::i18n::t().sidebar;
                    let (color, text, tip) = match &sim.acting {
                        Some(a) => (super::tokens::ai(), a.clone(), (ts.sim_tip_acting)(a)),
                        None => (muted, sim.label.clone(), (ts.sim_tip_idle)(&sim.models)),
                    };
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .items_center()
                                .child(div().flex_1().min_w_0().text_color(line2_color).truncate().child(line2.clone()))
                                .child(
                                    h_flex()
                                        .id(("wt-sim", key))
                                        .flex_none()
                                        .max_w(px(140.))
                                        .gap_0p5()
                                        .items_center()
                                        .text_color(color)
                                        .child(licon("smartphone").size(px(12.)).flex_none())
                                        .child(div().min_w_0().truncate().child(text))
                                        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)),
                                ),
                        )
                        .children(r.mr.as_ref().and_then(|mr| super::common::mr_badge(("wt-mr", key), mr, cx)))
                }
            })
            .children(self.render_sub_rows(&r.path, key, selected, cx))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if let Some(p) = peer {
                    this.open_peer_worktree(p, path.clone(), window, cx);
                    return;
                }
                // 有任务(转圈 / 铃铛):不管在哪一页,点它就是去看那个对话 —— 用户看到图标才点的
                if this.open_worktree_task(ix, window, cx) {
                    return;
                }
                this.workspace.update(cx, |ws, cx| ws.switch_worktree(ix, cx));
                // 双击:直接进 Graph 并定位到这个 worktree 的分支
                if ev.click_count() >= 2 {
                    this.set_tab(ActiveTab::Graph, cx);
                } else {
                    // 闲着的线:不管在哪一页,点了就去它的主页 —— AI 视图里没有会话时是它的开始页
                    // (状况 + 下一步 + 新开会话),不再自动起 claude
                    this.select_history(None, false, cx);
                    this.set_tab(ActiveTab::Chat, cx);
                }
                cx.notify();
            }));
        // 右键:和工作台同一份 Git 菜单(推拉、提交、切分支、删 worktree …);别的项目里的线没有(菜单按当前项目算)
        if peer.is_some() {
            row.into_any_element()
        } else {
            row.context_menu(move |menu, window, cx| super::overview::wt_git_menu(menu, ix, wt_count, is_main, window, cx)).into_any_element()
        }
    }
}

fn ai_temp_header(n: usize, open: bool, attention: bool, muted: Hsla, accent: Hsla, danger: Hsla, cx: &mut Context<RootView>) -> impl IntoElement {
    h_flex()
        .id("wt-ai-temp")
        .flex_none()
        .ml(px(WT_INDENT))
        .h(px(26.))
        .px_2()
        .gap_1()
        .items_center()
        .rounded_md()
        .cursor_pointer()
        .text_xs()
        .text_color(muted)
        .hover(move |s| s.bg(accent))
        .child(licon(if open { "chevron-down" } else { "chevron-right" }).size_3().flex_none())
        .child(div().flex_1().min_w_0().truncate().child((crate::i18n::t().sidebar.ai_temp)(n)))
        .when(attention && !open, |d| d.child(div().size_1p5().flex_none().rounded_full().bg(danger)))
        .on_click(cx.listener(move |this, _, _w, cx| {
            this.ai_temp_open = !open;
            let to = this.ai_temp_open;
            this.slide_to(|t| &mut t.ai_temp_reveal.slide, to, cx);
        }))
}

impl RootView {
    /// 侧栏项目改名:名字那一格换成输入框,全选好等着打字。↩ / 点别处保存,esc 取消。
    pub(crate) fn start_project_rename(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.get(i) else { return };
        let name = ws.read(cx).root_name();
        let ph = crate::i18n::t().sidebar.rename_placeholder;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph).default_value(name));
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        let sub = cx.subscribe_in(&input, window, |this, _i, ev: &InputEvent, _w, cx| match ev {
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.finish_project_rename(true, cx),
            _ => {}
        });
        self.project_rename = Some((i, input, sub));
        cx.notify();
    }

    /// 结束改名;`save` 为假是 esc 取消。
    pub(crate) fn finish_project_rename(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some((i, input, _sub)) = self.project_rename.take() else { return };
        if save {
            let name = input.read(cx).value().to_string();
            if let Some(ws) = self.workspaces.get(i).cloned() {
                if ws.read(cx).root_name() != name.trim() {
                    ws.update(cx, |ws, cx| ws.rename(name, cx));
                    // 待处理里的项目名来自账本:写完了让它重读
                    self.network.update(cx, |n, cx| n.projects_changed(cx));
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod fold_tests {
    use super::{shows_when_collapsed, ProjectFolds};
    use gtree_core::AgentPhase;
    use std::path::{Path, PathBuf};

    /// 测试用的临时目录(gtree-ui 不依赖 tempfile)
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gtree-folds-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// 收起 gtree → 切到 nsh → 从 gtree 露出来的线(或待处理 / ⌘P)切回来:切项目不碰开合,gtree 仍收着
    #[test]
    fn switching_projects_keeps_manual_fold() {
        let (gtree, nsh) = (Path::new("/r/gtree"), Path::new("/r/nsh"));
        let mut f = ProjectFolds::default();
        assert!(!f.is_collapsed(gtree), "没记过的默认展开");
        assert!(f.toggle_mem(gtree), "点标题收起");
        // 切到 nsh、再切回来:`switch_ws` 只读不写
        assert!(!f.is_collapsed(nsh));
        assert!(f.is_collapsed(gtree));
        // nsh 自己的开合互不影响
        assert!(f.toggle_mem(nsh));
        assert!(f.is_collapsed(gtree));
        assert!(!f.toggle_mem(gtree), "再点标题展开");
        assert!(f.is_collapsed(nsh));
        // 点别的项目的标题 = 打开它
        f.expand_mem(nsh);
        assert!(!f.is_collapsed(nsh));
    }

    /// 点别的项目露出来的线切过去:没展开过的保持收起;离开时正展开着的(用户在看整列)切回来照样展开
    #[test]
    fn peer_click_keeps_unopened_projects_collapsed() {
        let (gtree, nsh) = (Path::new("/r/gtree"), Path::new("/r/nsh"));
        let mut f = ProjectFolds::default();
        // nsh 从没展开过:点它的线 → 记成收起
        assert!(!f.was_opened(nsh));
        f.collapse_mem(nsh);
        assert!(f.is_collapsed(nsh));
        // gtree 正展开着、切走:记成展开过;再从它露出来的线切回来不收起
        assert!(f.remember_open_mem(gtree));
        assert!(f.was_opened(gtree) && !f.is_collapsed(gtree));
        // 收着的项目离开时不记成展开过
        assert!(!f.remember_open_mem(nsh));
        // 点标题收起 = 不再算展开过;点标题展开 = 算
        assert!(f.toggle_mem(gtree));
        assert!(!f.was_opened(gtree));
        assert!(!f.toggle_mem(nsh));
        assert!(f.was_opened(nsh));
    }

    /// 重启后也记得:存进 settings.json 再读回,其余设置不被抹掉;没文件 / 坏值都当全部展开
    #[test]
    fn folds_persist_across_restart() {
        let dir = scratch("persist");
        let file = dir.join(".gtree").join("settings.json");
        assert!(ProjectFolds::load_at(&file).collapsed.is_empty(), "没文件 = 全部展开");
        crate::prefs::set_at(&file, "language", serde_json::Value::from("ja"));

        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let (a, b) = (gtree_core::worktree::canonical(&a), gtree_core::worktree::canonical(&b));
        let mut f = ProjectFolds::default();
        assert!(f.toggle_mem(&a));
        assert!(f.toggle_mem(&b));
        f.save_at(&file);

        let g = ProjectFolds::load_at(&file);
        assert!(g.is_collapsed(&a) && g.is_collapsed(&b));
        assert_eq!(crate::prefs::get_at(&file, "language"), Some(serde_json::Value::from("ja")), "别的键原样保留");

        // 展开一个再存:读回来只剩另一个
        let mut g = g;
        assert!(!g.toggle_mem(&b));
        g.save_at(&file);
        let h = ProjectFolds::load_at(&file);
        assert!(h.is_collapsed(&a) && !h.is_collapsed(&b));

        // 值坏了(不是数组)= 全部展开,不 panic
        crate::prefs::set_at(&file, super::FOLDS_KEY, serde_json::Value::from(3));
        assert!(ProjectFolds::load_at(&file).collapsed.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 同一个项目根的不同写法(`..`、多余的 `/`、符号链接)记成同一项:收起 / 读回 / 关项目都对得上
    #[test]
    fn folds_key_is_canonical_root() {
        let dir = scratch("canon");
        let real = dir.join("repo");
        std::fs::create_dir_all(real.join("sub")).unwrap();
        let canon = gtree_core::worktree::canonical(&real);
        let link = dir.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let mut f = ProjectFolds::default();
        assert!(f.toggle_mem(&real.join("sub").join("..")), "带 .. 的写法收起");
        assert!(f.is_collapsed(&canon), "按真实路径查得到");
        #[cfg(unix)]
        {
            // 从符号链接那个写法再点一次 = 同一个项目,展开
            assert!(!f.toggle_mem(&link));
            assert!(f.collapsed.is_empty());
        }

        // 文件里存的是旧写法(带 `//`):读回时也归一
        let file = dir.join("settings.json");
        let odd = format!("{}//repo", dir.display());
        crate::prefs::set_at(&file, super::FOLDS_KEY, serde_json::json!([odd]));
        let mut g = ProjectFolds::load_at(&file);
        assert!(g.is_collapsed(&canon));
        // 关掉项目:按任何写法都清得掉
        assert!(g.expand_mem(&real.join("sub").join("..")));
        assert!(g.collapsed.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 收起视图:在用的线露;闲着的只有选中时露(选中项总看得见),选别的以后又藏回去
    #[test]
    fn collapsed_view_shows_selected_idle_line() {
        assert!(shows_when_collapsed(true, None, false));
        assert!(shows_when_collapsed(false, Some(AgentPhase::Working), false));
        assert!(!shows_when_collapsed(false, None, false));
        assert!(shows_when_collapsed(false, None, true));
    }
}
