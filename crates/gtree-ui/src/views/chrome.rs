//! 窗口外框:透明标题栏下的拖动区、「侧栏 / 后退 / 前进」按钮、主区顶部工具条,
//! 以及前进后退的历史。
//!
//! 标题栏是透明的(见 `app.rs`),红绿灯直接落在侧栏顶上 —— macOS 原生 app 的布局。
//! 代价是窗口拖动得自己做:顶部那一条空白处按下左键、鼠标一动就交给系统拖。
use gpui::prelude::*;
use gpui::*;
use gpui_component::{h_flex, ActiveTheme};

use super::common::*;
use super::root::*;
use crate::state::workspace::GitOp;

/// 红绿灯占的宽度(三个灯 + 左右留白),第一列的标题栏要让出来。
const TRAFFIC_LIGHTS_W: Pixels = px(76.);
/// 窗口控件一组的宽度:红绿灯 + 三个按钮(各 24)
const WINDOW_CONTROLS_W: f32 = 76. + 3. * 24. + 3. * 2.;

/// 某列顶行的左边距:左边离窗口左边 `left`,至少留 `min`;离得不够远就让出窗口控件那块。
pub(crate) fn lead_pad(left: f32, min: f32) -> f32 {
    (WINDOW_CONTROLS_W + 8. - left).max(min)
}
/// 前进 / 后退最多记多少步
const NAV_MAX: usize = 50;

impl RootView {
    /// 把一块区域变成窗口拖动区:按下后一动鼠标就开始拖,双击按系统设置缩放 / 最小化。
    /// 区域里的按钮照常可点 —— 点击不移动鼠标,不会触发拖动。
    pub(crate) fn drag_region(&self, id: impl Into<ElementId>, el: Div) -> Stateful<Div> {
        let (down, up, moving) = (self.title_drag.clone(), self.title_drag.clone(), self.title_drag.clone());
        el.id(id)
            .on_mouse_down(MouseButton::Left, move |_, _, _| down.set(true))
            .on_mouse_up(MouseButton::Left, move |_, _, _| up.set(false))
            .on_mouse_move(move |_, window, _| {
                if moving.replace(false) {
                    window.start_window_move();
                }
            })
            .on_click(|ev, window, _| {
                if ev.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
    }

    /// 红绿灯让位 + 「侧栏 / 后退 / 前进」三个按钮。固定浮在窗口左上角,不随列移动;
    /// 各列顶行用 `lead_pad` 给它让位(开合动画中途也不会叠在一起)。
    pub(crate) fn render_window_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, accent) = (theme.foreground, theme.muted_foreground, theme.accent);
        let dim = muted.opacity(0.4);
        let btn = move |id: &'static str, icon: &'static str, enabled: bool| {
            div()
                .id(id)
                // 挡住鼠标:别让点按钮冒泡到顶栏(顶栏双击 = 放大窗口、按住 = 拖窗口)
                .occlude()
                .flex_none()
                .p_1()
                .rounded_md()
                .text_color(if enabled { muted } else { dim })
                .when(enabled, |d| d.cursor_pointer().hover(move |s| s.bg(accent).text_color(fg)))
                .child(licon(icon).size_4())
        };
        h_flex()
            .flex_none()
            .h(TAB_BAR_H)
            .gap_0p5()
            .items_center()
            .child(div().w(TRAFFIC_LIGHTS_W).flex_none())
            .child(
                btn("toggle-sidebar", "panel-left", true)
                    .on_click(cx.listener(|this, _, _w, cx| this.toggle_slide(|v| &mut v.sidebar, cx))),
            )
            .child(
                btn("nav-back", "arrow-left", !self.nav_back.is_empty())
                    .on_click(cx.listener(|this, _, _w, cx| this.nav_go(true, cx))),
            )
            .child(
                btn("nav-fwd", "arrow-right", !self.nav_fwd.is_empty())
                    .on_click(cx.listener(|this, _, _w, cx| this.nav_go(false, cx))),
            )
    }

    /// 主区顶部工具条:当前 worktree(你在看的是谁)+ 右侧全局 Fetch。
    /// `lead_pad`:左边距,给左上角的窗口控件让位(见 `lead_pad`)。
    pub(crate) fn render_toolbar(&self, lead_pad: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let is_ai = matches!(self.active_tab, ActiveTab::Chat);
        let is_net = matches!(self.active_tab, ActiveTab::Network);
        let ws = self.workspace.read(cx);
        let fetching = ws.fetching;
        let (wt_name, branch) = ws
            .active_worktree_info()
            .map(|w| (w.name.clone(), w.branch.clone()))
            .unwrap_or_default();
        // 这条线的主页(AI)不画这条工具条:每块有自己的标签栏(见 views/panes.rs)
        let theme = cx.theme();
        let (border, fg, muted, accent) = (theme.border, theme.foreground, theme.muted_foreground, theme.accent);

        let bar = h_flex()
            .w_full()
            .h(TAB_BAR_H)
            .flex_none()
            .pr_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .pl(px(lead_pad))
            .when(is_net, |t| t.child(self.render_network_title(cx)))
            .when(self.active_tab.is_changes(), |t| t.child(self.render_changes_segments(cx)))
            .when(!is_ai && !is_net, |t| {
                t.child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .pl_1()
                        .child(div().flex_none().text_sm().text_color(fg).child(wt_name))
                        .child(div().flex_1().min_w_0().text_sm().text_color(muted).truncate().child(branch)),
                )
            })
            // 全局 Fetch(所有 worktree 共享一个 .git,fetch 是仓库级操作);AI tab 里让位给
            // claude 的按钮,其他视图都在
            .when(!is_ai && !is_net, |t| t.child(
                h_flex()
                    .id("global-fetch")
                    .occlude()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .rounded_md()
                    .text_sm()
                    .text_color(muted)
                    .when(!fetching, |s| s.cursor_pointer().hover(|s| s.bg(accent).text_color(fg)))
                    .child(licon("refresh-cw").size_3p5().flex_none())
                    .child(if fetching { crate::i18n::t().status.fetching } else { crate::i18n::t().status.fetch })
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        if this.workspace.read(cx).fetching {
                            return;
                        }
                        let wt = this.workspace.read(cx).active_worktree;
                        this.request_git_op(wt, GitOp::Fetch, String::new(), None, window, cx);
                    })),
            ))
            // 右面板收起后的展开入口:钉在最右(面板开着时标题栏里的收起按钮也在这个位置)。
            // 开着、收着都是和左上角侧栏按钮对称的 `panel-right` —— 面板里有「文件 / 改动」两个标签,
            // 用文件夹图标会让人以为只有文件(用户提过)
            .when(!self.files_panel.open && self.files_panel_applies(), |t| {
                t.child(
                    panel_btn("files-expand", "panel-right", Some(crate::i18n::t().status.expand_files_panel), cx)
                        .ml_1()
                        .on_click(cx.listener(|this, _, _w, cx| this.set_files_panel(true, cx))),
                )
            });
        self.drag_region("toolbar-drag", bar)
    }

    /// 「改动」的分段:AI 改动 / 提交历史 / 对比。顺序固定,不随默认选哪段变。
    fn render_changes_segments(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, sel_bg, hover) = (theme.foreground, theme.muted_foreground, theme.border, theme.background, theme.accent);
        let c = &crate::i18n::t().common;
        let active = self.active_tab;
        h_flex()
            .flex_none()
            .p_0p5()
            .gap_0p5()
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(theme.muted)
            .children([(ActiveTab::Graph, c.tab_graph), (ActiveTab::Diff, c.tab_diff)].into_iter().map(
                move |(tab, label)| {
                    let on = tab == active;
                    div()
                        .id(SharedString::from(format!("changes-seg-{}", tab.key())))
                        .occlude()
                        .flex_none()
                        .px_2p5()
                        .py_0p5()
                        .rounded_sm()
                        .text_sm()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .text_color(if on { fg } else { muted })
                        .when(on, |d| d.bg(sel_bg).shadow_xs())
                        .when(!on, |d| d.hover(move |s| s.bg(hover).text_color(fg)))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _w, cx| this.set_tab(tab, cx)))
                },
            ))
    }

    /// 切换视图。各视图进出时要顺手做的事都在这里(侧栏导航、前进后退共用)。
    pub(crate) fn set_tab(&mut self, tab: ActiveTab, cx: &mut Context<Self>) {
        // 工作台取消了(方案 D 第 5 步):还有地方要去工作台的,一律去当前 worktree 的主页。
        // 工作台的代码先留一个版本,确认没人要再删
        let tab = if tab == ActiveTab::Overview { ActiveTab::Chat } else { tab };
        // 协作视图只在可见时定时刷新(要跑所有项目的 git)
        let was_net = matches!(self.active_tab, ActiveTab::Network);
        let is_net = matches!(tab, ActiveTab::Network);
        if was_net != is_net {
            self.network_visibility(is_net, cx);
        }
        if tab.is_changes() {
            self.changes_seg = Some(tab);
        }
        // 下次打开回到这一页
        if tab != self.active_tab {
            crate::prefs::set_str(LAST_TAB_KEY, tab.key());
        }
        self.active_tab = tab;
        if matches!(tab, ActiveTab::Diff) {
            // 手动点 Diff = 自由对比模式,显示 base/compare 选择器
            self.workspace.update(cx, |ws, cx| {
                ws.diff_locked = false;
                ws.ensure_diff(cx);
            });
        }
        // 时间线只在可见时轮询账本
        // 时间线只在看得见时轮询账本(旧的整页时间线,或右面板「改动」标签)
        self.sync_timeline(cx);
        if matches!(tab, ActiveTab::Chat) {
            // 增量刷新,首次之后只读新增内容;也让刚结束的会话出现在列表里
            self.refresh_history(cx);
            // 切回来时把键盘交给终端
            self.ai_focus_pending = true;
        }
        if matches!(tab, ActiveTab::Graph) {
            // 进入 Graph:定位到当前 worktree 所在分支的 HEAD
            self.graph_locate_head.set(true);
        } else {
            // 离开 Graph:隐藏右侧 Stash 抽屉
            self.close_stash_drawer(cx);
        }
        cx.notify();
    }

    pub(crate) fn nav_point(&self, cx: &App) -> NavPoint {
        let ws = self.workspace.read(cx);
        let file = self.current_file_key(cx).map(|k| k.2);
        NavPoint { ws: ws.root.clone(), worktree: ws.active_worktree, tab: self.active_tab, file, line: None }
    }

    /// 每次渲染比对一下「现在在哪」,变了就把上一个位置压进后退栈。
    /// 不在每个改视图 / 切 worktree 的地方埋点 —— 那样的地方有十几个,漏一个就不准。
    pub(crate) fn track_nav(&mut self, cx: &App) {
        // ⌘P 空输入时的「最近打开」:当前文件标签一换就记一笔(每个 worktree 一份)
        if let Some(k) = self.current_file_key(cx) {
            crate::editor_ops::mru_touch(self.file_mru.entry(k.0.clone()).or_default(), &k.2);
        }
        let cur = self.nav_point(cx);
        if self.nav_last.as_ref().is_some_and(|l| l.same_place(&cur)) {
            return;
        }
        if let Some(prev) = self.nav_last.replace(cur) {
            self.nav_back.push(prev);
            if self.nav_back.len() > NAV_MAX {
                self.nav_back.remove(0);
            }
            self.nav_fwd.clear();
        }
    }

    /// 后退(`back`)或前进一步。目标仓库已经关掉了就跳过它。
    pub(crate) fn nav_go(&mut self, back: bool, cx: &mut Context<Self>) {
        loop {
            let target = if back { self.nav_back.pop() } else { self.nav_fwd.pop() };
            let Some(target) = target else { return };
            let Some(ix) = self.workspaces.iter().position(|w| w.read(cx).root == target.ws) else {
                continue;
            };
            let cur = self.nav_here(cx);
            if back { self.nav_fwd.push(cur) } else { self.nav_back.push(cur) }
            self.switch_ws(ix, cx);
            self.workspace.update(cx, |ws, cx| {
                if target.worktree != ws.active_worktree && target.worktree < ws.worktrees.len() {
                    ws.switch_worktree(target.worktree, cx);
                }
            });
            self.set_tab(target.tab, cx);
            // 文件:在右边的文档块里回到那个文件、那一行(跳到定义前记下的;只把光标放回行首,不选中)
            if let Some(f) = target.file.clone() {
                self.open_file_in_main(f, target.line.map(|l| (l, Some((0, 0)))), cx);
            }
            // 落地后的位置就是目标本身:记成「上一个」,渲染时不会再被当成新的一步压栈
            let mut here = self.nav_point(cx);
            here.line = target.line;
            self.nav_last = Some(here);
            return;
        }
    }
}

/// 偏好里记「上次停在哪一页」的键(下次打开回到那里)。
pub(crate) const LAST_TAB_KEY: &str = "last_tab";

// ───────────────────────── 视图级快捷键 ─────────────────────────
// 应用级的(退出、隐藏、最小化)在 app.rs;这些要动 RootView 的状态,挂在根节点上。
actions!(
    gtree,
    [CloseActive, NewAgentSession, ToggleHistory, ToggleFiles, ShowFilesTab, ShowChangesTab, CollapseAllFolders, ExpandAllFolders, OpenRepo, CloneRepo, ToggleSidebar, NavBack, NavForward, ShowNetwork, ShowOverview, ShowChanges, ShowGraph, ShowDiff, ShowSnapshot, ShowFile, ShowAi, SaveFile, NetZoomIn, NetZoomOut, NetZoomFit, TogglePreview, OpenPlugins, SplitRight, SplitDown, FocusPaneLeft, FocusPaneRight, FocusPaneUp, FocusPaneDown, MaximizePane, ApproveCard, DeclineCard]
);

impl RootView {
    /// 把视图级快捷键的处理挂到根节点上。
    pub(crate) fn view_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(|this, _: &CloseActive, window, cx| this.close_active(window, cx)))
            // 委派请求卡片:⌘↩ 批准、⌘. 拒绝(没有卡片时放行给别处)
            .on_action(cx.listener(|this, _: &ApproveCard, window, cx| {
                if !this.rpc_key_decide(true, window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &DeclineCard, window, cx| {
                if !this.rpc_key_decide(false, window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &NewAgentSession, window, cx| this.open_agent_picker(window, cx)))
            // 历史对话弹窗:只在 AI 视图里,再按一次关掉
            .on_action(cx.listener(|this, _: &ToggleHistory, window, cx| {
                if this.history_modal {
                    this.close_history_modal(cx);
                } else {
                    this.open_history_modal(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenRepo, window, cx| this.open_folder_picker(window, cx)))
            // 插件提供的命令(⌘⇧P 里找得到)
            .on_action(cx.listener(|this, _: &TogglePreview, _w, cx| this.toggle_md_preview(cx)))
            .on_action(cx.listener(|_this, _: &OpenPlugins, _w, cx| {
                // 设置面板是全局浮层,聚焦要等这一轮动作分发完
                cx.defer(|cx| super::settings::open_at(super::settings::Section::Plugins, cx));
            }))
            .on_action(cx.listener(|this, _: &CloneRepo, window, cx| this.open_clone_prompt(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _w, cx| this.toggle_slide(|v| &mut v.sidebar, cx)))
            // 右面板切到「文件」/「改动」(面板收着就打开);只在有右面板的视图里起作用
            .on_action(cx.listener(|this, _: &ShowFilesTab, _w, cx| {
                if this.files_panel_applies() {
                    this.show_right_tab(super::root::RightTab::Files, cx);
                }
            }))
            // 文件树全部收起(面板收着 / 停在别的标签时先切到「文件」,收起的结果看得见)
            .on_action(cx.listener(|this, _: &CollapseAllFolders, _w, cx| {
                if this.files_panel_applies() {
                    this.show_right_tab(super::root::RightTab::Files, cx);
                    this.collapse_file_tree(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ExpandAllFolders, _w, cx| {
                if this.files_panel_applies() {
                    this.show_right_tab(super::root::RightTab::Files, cx);
                    this.expand_file_tree(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ShowChangesTab, _w, cx| {
                if this.files_panel_applies() {
                    this.show_right_tab(super::root::RightTab::Changes, cx);
                }
            }))
            // 只在有文件面板的视图里起作用
            .on_action(cx.listener(|this, _: &ToggleFiles, _w, cx| {
                if this.files_panel_applies() {
                    let open = !this.files_panel.open;
                    this.set_files_panel(open, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NavBack, _w, cx| this.nav_go(true, cx)))
            .on_action(cx.listener(|this, _: &NavForward, _w, cx| this.nav_go(false, cx)))
            // 鼠标侧键(后退 / 前进),macOS 的滑动手势也走这里
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _w, cx| this.nav_go(true, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, _w, cx| this.nav_go(false, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowNetwork, _w, cx| this.show_tab(ActiveTab::Network, cx)))
            // ⌘2 = 当前 worktree 的主页(原工作台的位置);⌘4(原 AI)留一个版本做别名
            .on_action(cx.listener(|this, _: &ShowOverview, _w, cx| this.show_tab(ActiveTab::Chat, cx)))
            .on_action(cx.listener(|this, _: &ShowChanges, _w, cx| {
                if !this.workspaces.is_empty() {
                    this.show_changes(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ShowGraph, _w, cx| this.show_tab(ActiveTab::Graph, cx)))
            .on_action(cx.listener(|this, _: &ShowDiff, _w, cx| this.show_tab(ActiveTab::Diff, cx)))
            // 菜单「AI 改动」:AI 每一轮在 AI 视图右面板的「改动」标签里
            .on_action(cx.listener(|this, _: &ShowSnapshot, _w, cx| {
                if !this.workspaces.is_empty() {
                    this.set_tab(ActiveTab::Chat, cx);
                    this.show_right_tab(super::root::RightTab::Changes, cx);
                }
            }))
            // 文件不再是单独一页:回到这条线的主页,上次看的文件开在右边
            .on_action(cx.listener(|this, _: &ShowFile, _w, cx| {
                if this.workspaces.is_empty() {
                    return;
                }
                let last = this.workspace.read(cx).file_open.clone().or_else(|| match this.pane_layout(cx).and_then(|l| l.last_doc.clone()) {
                    Some(super::panes::DocItem::File { rel }) => Some(rel),
                    _ => None,
                });
                match last {
                    Some(f) => this.open_file_in_main(f, None, cx),
                    None => this.show_tab(ActiveTab::Chat, cx),
                }
            }))
            // 主区域分屏(只在这条线的主页里起作用,见 views/panes.rs)
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| this.split_pane(super::panes::Side::Right, window, cx)))
            .on_action(cx.listener(|this, _: &SplitDown, window, cx| this.split_pane(super::panes::Side::Bottom, window, cx)))
            .on_action(cx.listener(|this, _: &FocusPaneLeft, window, cx| this.focus_pane_dir(super::panes::Side::Left, window, cx)))
            .on_action(cx.listener(|this, _: &FocusPaneRight, window, cx| this.focus_pane_dir(super::panes::Side::Right, window, cx)))
            .on_action(cx.listener(|this, _: &FocusPaneUp, window, cx| this.focus_pane_dir(super::panes::Side::Top, window, cx)))
            .on_action(cx.listener(|this, _: &FocusPaneDown, window, cx| this.focus_pane_dir(super::panes::Side::Bottom, window, cx)))
            .on_action(cx.listener(|this, _: &MaximizePane, window, cx| this.toggle_max_pane(window, cx)))
            .on_action(cx.listener(|this, _: &ShowAi, _w, cx| this.show_tab(ActiveTab::Chat, cx)))
            .on_action(cx.listener(|this, _: &SaveFile, _w, cx| {
                this.save_file(false, cx);
            }))
            .on_action(cx.listener(|this, _: &NetZoomIn, _w, cx| this.net_zoom_key(Some(1.2), cx)))
            .on_action(cx.listener(|this, _: &NetZoomOut, _w, cx| this.net_zoom_key(Some(1. / 1.2), cx)))
            .on_action(cx.listener(|this, _: &NetZoomFit, _w, cx| this.net_zoom_key(None, cx)))
    }

    /// 侧栏「提交历史」/ ⌘3:回到上次停的那一段(提交历史 / 对比),第一次是提交历史。
    /// AI 每一轮不在这里了,在 AI 视图右面板的「改动」标签。
    pub(crate) fn show_changes(&mut self, cx: &mut Context<Self>) {
        let seg = self.changes_seg.filter(|t| matches!(t, ActiveTab::Graph | ActiveTab::Diff)).unwrap_or(ActiveTab::Graph);
        self.set_tab(seg, cx);
    }

    /// ⌘1…⌘4 切视图(欢迎页没有视图可切)
    fn show_tab(&mut self, tab: ActiveTab, cx: &mut Context<Self>) {
        if !self.workspaces.is_empty() {
            self.set_tab(tab, cx);
        }
    }

    /// ⌘W:关掉「当前最上面那一层」—— 弹窗、浮层、菜单、抽屉、历史回放、AI 视图的当前 tab,
    /// 一次一层;什么都没开着才关窗口(关窗不退出,终端照常跑,点 Dock 图标原样回来)。
    /// 和浏览器 / 编辑器里 ⌘W 先关标签再关窗口是一个手感。
    fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_component::WindowExt as _;
        if window.has_active_dialog(cx) {
            window.close_dialog(cx);
        } else if self.image_preview.is_some() {
            self.close_image_preview(cx);
        } else if self.def_picker.is_some() {
            self.close_def_picker(window, cx);
        } else if self.sim.picker.is_some() {
            self.close_sim_picker(window, cx);
        } else if self.project_rename.is_some() {
            self.finish_project_rename(false, cx);
        } else if self.git_confirm.is_some() {
            self.git_confirm = None;
        } else if self.git_prompt.is_some() {
            self.git_prompt = None;
        } else if self.clone_prompt {
            self.clone_prompt = false;
        } else if self.quick_open {
            self.close_quick_open(window, cx);
        } else if self.search_showing() {
            // 搜索在右面板里,⌘W 不关它;焦点在搜索框时退回到主区
            self.leave_search(window, cx);
        } else if self.open_menu {
            self.open_menu = false;
        } else if self.graph_stash_open {
            self.close_stash_drawer(cx);
        } else if self.agent_picker.is_some() {
            self.close_agent_picker(cx);
        } else if self.history_modal {
            self.close_history_modal(cx);
        } else if self.active_tab == ActiveTab::Chat && self.close_pane_tab(window, cx) {
            // 这条线的主页:关焦点块的当前标签(终端 / 文件 / 改动),块空了就收起(见 views/panes.rs)
        } else {
            window.remove_window();
            return;
        }
        cx.notify();
    }
}
