//! 主区域分屏:这条线的主页(AI 视图)分成最多 4 块,每块自己一排标签(终端 / 文件 / 改动 / 某一轮混放)。
//!
//! - 每块的标签栏就是它的头部,顶在窗口最上面那一行的几块各自当标题栏用(拖窗口、红绿灯让位),所有块的头部一样高、对齐;
//!   全局的「历史对话」、右面板的展开按钮放在右上角那块的头部。
//! - 打开文件 / 未提交改动 / 某一轮详情:进焦点块(它是文档块的话)或最近用过的文档块,作为新标签;都没有才分到焦点块右边
//!   (太窄或满 4 块就作为标签加进焦点块)。文件可以开很多个、同一个文件可以开在几块里(内容共享,见 `file_tab.rs`)。
//! - ⌘\ 在文件上 = 新块里再开一份同一个文件;关掉有没存修改的文件先问(`change_layout_guarded`)。
//! - 拖标签(或从文件树、改动列表拖文件)到某块:边缘 = 在那一边分出一块放过去,中间 = 并进那块的标签组;拖动时画半透明落点。
//! - ⌘\ 向右分、⌘⇧\ 向下分、⌘⌥方向键切焦点、⌘⇧↩ 最大化 / 还原、⌘W 关焦点块的当前标签(块空了就收起)。
//! - 终端归 `WtTerminals` 所有,块里只记 id:标签在块之间挪,终端本身不重建;收起一块时它的终端并到旁边那块,不结束进程。
//! - 布局按 worktree 记在 `RootView::main_layouts`,写进 `~/.gtree/layouts.json`;模型在 `layout.rs`(纯数据,有单元测试)。
//!
//! 其余视图(提交历史、对比、待处理)仍是整页。
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::*;
use gpui_component::menu::ContextMenuExt as _;
use gpui_component::{h_flex, v_flex, ActiveTheme, WindowExt as _};

use super::common::*;
use super::root::*;

mod layout;
pub(crate) use layout::*;
// gpui 也有一个 `Axis`:明确用布局模型的
use layout::Axis;

/// 拖分隔条时的载荷:拖的是哪一刀(拖动本身不画东西,分隔条和两边的大小跟着鼠标走)。
#[derive(Clone, Copy)]
pub(crate) struct SplitDrag {
    id: PaneId,
}

/// 拖标签的载荷(终端 / 文档),跟手的预览显示标题。
#[derive(Clone)]
pub(crate) struct PaneTabDrag {
    wt: PathBuf,
    tab: PaneTab,
    label: SharedString,
    /// 从哪一块拖出来的(同一个文件可能开在几块里)
    from: PaneId,
}

/// 从文件树 / 改动列表拖文件的载荷。
#[derive(Clone)]
pub(crate) struct FileRowDrag {
    pub wt: PathBuf,
    pub rel: String,
}

fn drag_pill(label: SharedString, icon: &'static str, cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .h(px(28.))
        .max_w(px(240.))
        .px_2p5()
        .gap_1p5()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary)
        .text_xs()
        .text_color(theme.foreground)
        .opacity(0.9)
        .child(licon(icon).size_3p5().flex_none().text_color(theme.muted_foreground))
        .child(div().min_w_0().truncate().child(label))
}

impl Render for PaneTabDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let icon = if matches!(self.tab, PaneTab::Term(_)) { "square-terminal" } else { "file" };
        drag_pill(self.label.clone(), icon, cx)
    }
}

impl Render for FileRowDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.rel.rsplit('/').next().unwrap_or(&self.rel).to_string();
        let icon = if self.wt.join(&self.rel).is_dir() { "folder" } else { super::file::file_icon(&self.rel) };
        drag_pill(name.into(), icon, cx)
    }
}

/// 标签里文字那段的宽度范围:最窄留得下四五个字(加上图标和 × 整个标签约 120px),最宽约 220px 的标签,再长截断。
/// 文字宽度自己量好写死(`tab_label_w`),别交给 `truncate` 按内容定宽 —— 见 CLAUDE.md「GPUI 截断文字」。
const TAB_LABEL_MIN_W: f32 = 56.;
const TAB_LABEL_MAX_W: f32 = 160.;

/// 标签文字该占多宽:按界面字体、`text_xs` 量出实宽,夹在 [`TAB_LABEL_MIN_W`, `TAB_LABEL_MAX_W`] 之间。
fn tab_label_w(label: &str, window: &Window, cx: &App) -> Pixels {
    let font_size = rems(0.75).to_pixels(window.rem_size());
    let run = TextRun {
        len: label.len(),
        font: font(cx.theme().font_family.clone()),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let w = window.text_system().shape_line(SharedString::from(label.to_string()), font_size, &[run], None).width;
    // 向上取整再留 1px:量出的宽度刚好放下时,截断判断的浮点误差也不会冒出「…」
    px((f32::from(w).ceil() + 1.).clamp(TAB_LABEL_MIN_W, TAB_LABEL_MAX_W))
}
/// 块比这窄时,头部右边的按钮收起来(文件的收进「…」)。
const HEADER_NARROW_BELOW: f32 = 600.;
/// 头部右边按钮全摆出来大约多宽(Markdown 的「源码 / 提交历史 / 外部打开 / 分屏 / 最大化 / 历史对话」)。
/// 块不算窄、但标签一多放不下时也收按钮 —— 标签区优先,别让按钮把标签挤进滚动里。
const HEADER_ACTIONS_FULL_W: f32 = 320.;
/// 标签除文字以外占的宽度:左右内边距 + 边框 + 图标 + 两个间隔 + ×(和下面标签的样式一起改)。
const TAB_CHROME_W: f32 = 58.;

/// 分隔条的命中宽度(看得见的只有 1px 的线,两边各多 3px 好抓)。
const DIVIDER_HIT: f32 = 7.;

/// 偏好里的键:新分屏时终端占多少(千分比)。
pub(crate) const SPLIT_RATIO_KEY: &str = "main_split_ratio";
/// 布局文件里的键。
const LAYOUTS_KEY: &str = "main_layouts";

fn layouts_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".gtree").join("layouts.json"))
}

/// 启动时读回各 worktree 的布局(已经不在的 worktree 丢掉;终端去掉,见 `PaneLayout::restored`)。
/// `restoring`:要接回的终端标签(会话恢复,见 `session_restore`),这些留在原来的位置。
pub(crate) fn load_layouts(restoring: &std::collections::HashSet<String>) -> std::collections::HashMap<PathBuf, PaneLayout> {
    let Some(p) = layouts_file() else { return Default::default() };
    match crate::prefs::get_at(&p, LAYOUTS_KEY) {
        Some(v) => load_all(&v, |wt| wt.is_dir(), restoring),
        None => Default::default(),
    }
}

/// 一帧里画各块要用的东西(布局克隆一份,画的时候不和 `&mut self` 打架)。
struct PaneCtx {
    cwd: PathBuf,
    layout: PaneLayout,
    rects: Vec<(PaneId, Rect)>,
    total: Option<Size<Pixels>>,
    /// 只画这一块(最大化,或窗口太窄放不下)
    solo: Option<PaneId>,
    /// 回放历史 / 正在打开回放时,回放画在哪一块
    home: PaneId,
    replaying: bool,
    opening: bool,
    /// 这一帧要把键盘交给哪个终端
    focus_term: Option<String>,
    lead_pad: f32,
    start_drawn: std::cell::Cell<bool>,
}

impl PaneCtx {
    fn rect(&self, id: PaneId) -> Rect {
        if self.solo.is_some() {
            return Rect { x: 0., y: 0., w: 1., h: 1. };
        }
        self.rects.iter().find(|(l, _)| *l == id).map(|(_, r)| *r).unwrap_or(Rect { x: 0., y: 0., w: 1., h: 1. })
    }
    fn px_w(&self, id: PaneId) -> Option<f32> {
        self.total.map(|s| f32::from(s.width) * self.rect(id).w)
    }
}

impl RootView {
    /// 当前 worktree 的路径(主区域的布局按它记;没有 worktree 时用仓库根)。
    pub(crate) fn pane_wt(&self, cx: &App) -> PathBuf {
        let ws = self.workspace.read(cx);
        ws.active_worktree_info().map(|w| w.path.clone()).unwrap_or_else(|| ws.repo_path.clone())
    }

    /// 当前 worktree 的布局,没有就建一个(一块)。
    pub(crate) fn pane_layout_mut(&mut self, cx: &App) -> &mut PaneLayout {
        let wt = self.pane_wt(cx);
        self.main_layouts.entry(wt).or_default()
    }

    pub(crate) fn pane_layout(&self, cx: &App) -> Option<&PaneLayout> {
        self.main_layouts.get(&self.pane_wt(cx))
    }

    /// 这份文档现在**看得见**吗(是某块的当前标签、没被最大化藏起来)。
    pub(crate) fn doc_visible(&self, item: &DocItem, cx: &App) -> bool {
        self.active_tab == ActiveTab::Chat && self.pane_layout(cx).is_some_and(|l| l.docs_shown().iter().any(|(_, d)| *d == item))
    }

    /// 有当前文件标签(⌘S、⌘F、跳到定义、文件历史栏这些只对文件起作用)。
    pub(crate) fn doc_file_showing(&self, cx: &App) -> bool {
        self.current_file_key(cx).is_some()
    }

    /// 焦点块放得下再分一块吗(两边都要够最小宽度);还没量过当放得下。
    fn focused_has_room(&self, cx: &App) -> bool {
        let Some(b) = self.split_bounds.get() else { return true };
        let Some(l) = self.pane_layout(cx) else { return f32::from(b.size.width) >= TERM_MIN_W + DOC_MIN_W };
        let w = l.rects().into_iter().find(|(id, _)| *id == l.focused).map_or(1., |(_, r)| r.w);
        fits(f32::from(b.size.width) * w, TERM_MIN_W, DOC_MIN_W)
    }

    /// 在主区域打开一份文档(切到这条线的主页)。焦点给它。
    pub(crate) fn open_doc(&mut self, item: DocItem, cx: &mut Context<Self>) {
        if self.active_tab != ActiveTab::Chat {
            self.set_tab(ActiveTab::Chat, cx);
        }
        let (ratio, room) = (self.split_ratio, self.focused_has_room(cx));
        self.pane_layout_mut(cx).open_doc(item, ratio, room);
        // `set_tab(Chat)` 会把键盘交给终端;这里要的是文档
        self.ai_focus_pending = false;
        self.doc_focus_pending = true;
        cx.notify();
    }

    /// 关掉这份文档的所有标签(未提交改动、某一轮详情);块空了就收起。焦点回旁边那块。
    pub(crate) fn close_doc_item(&mut self, item: &DocItem, cx: &mut Context<Self>) {
        let was_focused = self.pane_layout(cx).is_some_and(|l| l.doc_focused());
        if self.pane_layout_mut(cx).close_item(item) {
            self.end_split_drag(cx);
            if was_focused {
                self.ai_focus_pending = true;
            }
            cx.notify();
        }
    }

    /// 改一下这条线的布局(关标签 / 收起一块)。改完之后有没存修改的文件就没有地方再显示了的话,先问:
    /// 保存 / 不保存 / 取消。保存失败不关(提示留在那个文件上)。
    pub(crate) fn change_layout_guarded(
        &mut self,
        op: impl Fn(&mut PaneLayout) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wt = self.pane_wt(cx);
        let mut after = self.pane_layout(cx).cloned().unwrap_or_default();
        op(&mut after);
        let lost = self.unsaved_lost(&wt, &after, cx);
        if lost.is_empty() {
            self.apply_layout_change(&wt, op, cx);
            return;
        }
        let t = crate::i18n::t();
        let names: Vec<String> = lost.iter().map(|b| b.read(cx).rel.rsplit('/').next().unwrap_or_default().to_string()).collect();
        let answer = window.prompt(
            PromptLevel::Warning,
            &(t.root.unsaved_close)(&names.join("、")),
            Some(t.root.unsaved_close_detail),
            &[t.file.save, t.root.dont_save, t.common.cancel],
            cx,
        );
        cx.spawn(async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            if choice == 2 {
                return;
            }
            if choice == 0 {
                // 存完再关:关了内容就放掉了,存在后台的写不能指望它
                for b in &lost {
                    let job = cx.update(|cx| {
                        let b = b.read(cx);
                        (b.dir.clone(), b.rel.clone(), b.base.clone(), b.text.clone())
                    });
                    let (dir, rel, base, text) = job;
                    let t2 = text.clone();
                    let res = cx
                        .background_executor()
                        .spawn(async move { gtree_core::filetree::write_text_if_unchanged(&dir, &rel, &base, &t2) })
                        .await;
                    let ok = matches!(res, Ok(true));
                    let _ = b.update(cx, |b, cx| {
                        if ok {
                            b.base = text;
                            b.edited = b.text != b.base;
                            b.note = None;
                        } else {
                            b.note = Some(match res {
                                Err(e) => crate::state::file_buffer::FileNote::Failed(crate::i18n::core_message(&e.to_string())),
                                _ => crate::state::file_buffer::FileNote::Conflict,
                            });
                        }
                        cx.notify();
                    });
                    if !ok {
                        return;
                    }
                }
                let _ = this.update(cx, |this, cx| this.workspace.update(cx, |ws, cx| ws.reload_status(cx)));
            }
            let _ = this.update(cx, |this, cx| this.apply_layout_change(&wt, op, cx));
        })
        .detach();
    }

    fn apply_layout_change(&mut self, wt: &Path, op: impl Fn(&mut PaneLayout), cx: &mut Context<Self>) {
        let Some(l) = self.main_layouts.get_mut(wt) else { return };
        op(l);
        self.end_split_drag(cx);
        self.ai_focus_pending = true;
        cx.notify();
    }

    /// 在主区域打开 worktree 里的文件(⌘P、⌘⇧F 的结果、跳到定义、文件树、前进后退都走这里)。
    /// `at`:打开后选中哪里 —— (行, Some((起始字符列, 字符数))) 只选中名字,(行, None) 整行。
    /// 打开到焦点块(它是文档块的话),否则最近用过的文档块,都没有就往右分出一块(见 `PaneLayout::open_doc`)。
    pub(crate) fn open_file_in_main(&mut self, rel: String, at: Option<(usize, Option<(usize, usize)>)>, cx: &mut Context<Self>) {
        self.open_doc(DocItem::File { rel: rel.clone() }, cx);
        let wt = self.pane_wt(cx);
        let pane = self.pane_layout(cx).map(|l| l.focused).unwrap_or_default();
        self.workspace.update(cx, |ws, cx| ws.reveal_file(&rel, cx));
        // 已经开着的:手上没有没存的修改就按磁盘重读一遍(内容没变时什么都不动,光标、滚动留着)
        if let Some(b) = self.file_buffers.get(&(wt.clone(), rel.clone())).cloned() {
            if !b.read(cx).edited {
                b.update(cx, |b, cx| b.load(cx));
            }
        }
        let key = (wt, pane, rel);
        match self.file_tabs.get_mut(&key) {
            Some(t) => {
                t.pending_sel = at;
                t.focus_pending = true;
            }
            None => self.file_open_pending = Some((key, at)),
        }
    }

    /// ⌘\ / ⌘⇧\:焦点块有好几个标签就把当前标签挪到新分出来的一块;只有一个就分出一块空的(开始页),
    /// 并弹 ⌘T 的选择框问放什么。已经 4 块了提示一下。
    pub(crate) fn split_pane(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspaces.is_empty() || self.active_tab != ActiveTab::Chat {
            return;
        }
        self.sync_panes(cx);
        match self.pane_layout_mut(cx).split_focused(side) {
            SplitResult::Moved(_) => self.ai_focus_pending = true,
            SplitResult::Copied(_) => self.doc_focus_pending = true,
            SplitResult::Empty(_) => {
                self.ai_focus_pending = true;
                // 「+」要等新块画出来才有位置:过两帧再弹(第一帧画块,第二帧量到「+」)
                let view = cx.entity();
                window.on_next_frame(move |window, cx| {
                    let view = view.clone();
                    window.on_next_frame(move |window, cx| view.update(cx, |this, cx| this.open_agent_picker(window, cx)));
                    let _ = cx;
                });
            }
            SplitResult::Full => {
                window.push_notification(gpui_component::notification::Notification::new().message(crate::i18n::t().root.max_panes), cx);
            }
            SplitResult::Nothing => {}
        }
        cx.notify();
    }

    /// ⌘⌥ 方向键:焦点挪到那个方向的一块(同 iTerm2)。
    pub(crate) fn focus_pane_dir(&mut self, side: Side, _window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab != ActiveTab::Chat {
            return;
        }
        if self.pane_layout_mut(cx).focus_dir(side) {
            self.ai_focus_pending = true;
            cx.notify();
        }
    }

    /// ⌘⇧↩:最大化焦点块 / 还原(临时的,不改分法)。
    pub(crate) fn toggle_max_pane(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab != ActiveTab::Chat {
            return;
        }
        if self.pane_layout_mut(cx).toggle_max() {
            self.ai_focus_pending = true;
            cx.notify();
        }
    }

    /// 点了哪一块,焦点就在哪一块(只改状态,不拦点击)。
    pub(crate) fn focus_pane(&mut self, id: PaneId, cx: &mut Context<Self>) {
        let l = self.pane_layout_mut(cx);
        if l.focused != id && l.focus(id) {
            cx.notify();
        }
    }

    /// ⌘W 在这条线的主页:关焦点块的当前标签。文件先收它的历史栏;终端里有 claude 的先确认;
    /// 回放历史时先退出回放;块是空的(开始页)而还有别的块就收起它。没什么可关返回 false(调用方关窗口)。
    pub(crate) fn close_pane_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.sync_panes(cx);
        let Some(layout) = self.pane_layout(cx).cloned() else { return false };
        let replaying = self.history.read(cx).transcript.is_some();
        let home = home_pane(&layout);
        match layout.focused_tab().cloned() {
            _ if replaying && layout.focused == home => {
                self.select_history(None, false, cx);
                true
            }
            Some(PaneTab::Doc(d)) => {
                if matches!(d, DocItem::File { .. }) && self.file_history_panel.open {
                    self.slide_to(|r| &mut r.file_history_panel, false, cx);
                    self.workspace.update(cx, |ws, cx| ws.set_file_history_wanted(false, cx));
                } else {
                    let (pane, ix) = (layout.focused, layout.group(layout.focused).map_or(0, |g| g.active));
                    self.change_layout_guarded(move |l| {
                        l.close_tab(pane, ix);
                    }, window, cx);
                }
                true
            }
            Some(PaneTab::Term(id)) => {
                let cwd = self.pane_wt(cx);
                if let Some(ix) = self.term_index(&cwd, &id) {
                    if let Some(w) = self.ai_terminals.get_mut(&cwd) {
                        w.active = ix;
                    }
                }
                self.close_current_ai_tab(window, cx)
            }
            None if layout.count() > 1 => {
                self.pane_layout_mut(cx).close_pane(layout.focused);
                self.ai_focus_pending = true;
                true
            }
            None => false,
        }
    }

    /// 收起一块(× / 右键):终端并到旁边那块,文档关掉。
    fn close_pane_by_id(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        self.change_layout_guarded(move |l| {
            l.close_pane(id);
        }, window, cx);
    }

    /// 和终端们、右面板对齐(每帧、⌘W 之前):
    /// - 关掉了的终端从块里去掉,新开的放进焦点块;
    /// - 外面换了「当前终端」(侧栏点进来、新开、跳到会话)就把它翻到眼前、焦点给它那块;
    ///   反过来焦点块的当前标签是终端时,它就是「当前终端」(⌘W、重启、话题都按它);
    /// - 某一轮详情:右面板里已经没选中那一轮了就关掉。
    fn sync_panes(&mut self, cx: &mut Context<Self>) {
        let cwd = self.pane_wt(cx);
        let (live, cur): (Vec<String>, Option<String>) = match self.ai_terminals.get(&cwd) {
            Some(w) => (w.tabs.iter().map(|t| t.id().to_string()).collect(), w.tabs.get(w.active).map(|t| t.id().to_string())),
            None => (Vec::new(), None),
        };
        let turn_gone = self.workspace.read(cx).turn_selected.is_none();
        let l = self.main_layouts.entry(cwd.clone()).or_default();
        l.reconcile(&live);
        if turn_gone {
            l.close_item(&DocItem::Turn);
        }
        let mut reveal = false;
        if cur.is_some() && cur != l.synced_term {
            if let Some((p, ix)) = cur.clone().and_then(|c| l.find(&PaneTab::Term(c))) {
                l.select(p, ix);
                if l.maximized.is_some_and(|m| m != p) {
                    l.maximized = None;
                }
                reveal = true;
            }
            l.synced_term = cur.clone();
        } else if let Some(PaneTab::Term(x)) = l.focused_tab().cloned() {
            if Some(&x) != cur.as_ref() {
                l.synced_term = Some(x.clone());
                if let Some(w) = self.ai_terminals.get_mut(&cwd) {
                    if let Some(ix) = w.tabs.iter().position(|t| t.id() == x) {
                        w.active = ix;
                    }
                }
            }
        }
        if reveal {
            self.ai_focus_pending = true;
        }
    }

    /// 布局变了就写进 `~/.gtree/layouts.json`(截图实例不写)。
    fn save_layouts(&mut self) {
        if !crate::open_projects::enabled() {
            return;
        }
        let v = save_all(self.main_layouts.iter().map(|(k, v)| (k.as_path(), v)));
        let s = v.to_string();
        if s == self.layouts_saved {
            return;
        }
        // 第一次:先和文件里的比一下,没变就不写
        if self.layouts_saved.is_empty() {
            let on_disk = layouts_file().and_then(|p| crate::prefs::get_at(&p, LAYOUTS_KEY)).map(|v| v.to_string());
            if on_disk.as_deref() == Some(s.as_str()) || (on_disk.is_none() && s == "{}") {
                self.layouts_saved = s;
                return;
            }
        }
        if let Some(p) = layouts_file() {
            crate::prefs::set_at(&p, LAYOUTS_KEY, v);
        }
        self.layouts_saved = s;
    }

    /// 拖分隔条开始:这条线的终端先按住尺寸(拖的时候每一帧都发 SIGWINCH,Claude Code 会一直整屏重画)。
    pub(crate) fn begin_split_drag(&mut self, cx: &mut Context<Self>) {
        if self.split_dragging {
            return;
        }
        self.split_dragging = true;
        for t in self.pane_terminals(cx) {
            t.update(cx, |t, _| t.hold_resize(true));
        }
    }

    /// 拖完(松手、拖到窗口外松手、块收起了):按最后的大小给终端发一次尺寸。
    pub(crate) fn end_split_drag(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.split_dragging) {
            return;
        }
        for t in self.pane_terminals(cx) {
            t.update(cx, |t, _| t.hold_resize(false));
        }
        cx.notify();
    }

    /// 当前 worktree 里所有终端(实时的 + 回放用的那个)。
    fn pane_terminals(&self, cx: &App) -> Vec<Entity<gpui_term::Terminal>> {
        let mut out = Vec::new();
        if let Some(wt) = self.ai_terminals.get(&self.pane_wt(cx)) {
            for t in &wt.tabs {
                if let super::ai_terminal::AiTerminal::Running(view, _) = t {
                    out.push(view.read(cx).terminal().clone());
                }
            }
        }
        if let Some((_, view)) = &self.replay_term {
            out.push(view.read(cx).terminal().clone());
        }
        out
    }

    /// 同 [`Self::set_drop_hint`],另记下这个落点放下去是不是「插入路径」(拖文件到终端中间)。
    fn set_drop_hint_insert(&mut self, pane: PaneId, hint: Option<Zone>, insert: bool, cx: &mut Context<Self>) {
        if hint.is_some() && self.drop_insert != insert {
            self.drop_insert = insert;
            cx.notify();
        }
        self.set_drop_hint(pane, hint, cx);
    }

    /// 把路径插进某个终端的光标处(同 VS Code 把文件拖进终端):在终端当前目录下的写相对路径,否则绝对路径;
    /// 按 shell 规则转义、空格隔开、末尾补一个空格;只插文字、不回车。走粘贴通道(同 Finder 拖进来)。焦点给这个终端。
    pub(crate) fn insert_paths_in_term(&mut self, wt: &Path, tid: &str, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let Some(super::ai_terminal::AiTerminal::Running(view, _)) =
            self.ai_terminals.get(wt).and_then(|w| w.tabs.iter().find(|t| t.id() == tid))
        else {
            return;
        };
        let view = view.clone();
        let term = view.read(cx).terminal().clone();
        if term.read(cx).is_display_only() || paths.is_empty() {
            return;
        }
        // shell 拿不到当前目录时按这条线的目录算(终端就是在那里起的)
        let cwd = term.read(cx).current_dir().unwrap_or_else(|| wt.to_path_buf());
        let text = gpui_term::terminal::dropped_paths_text_rel(paths, Some(&cwd));
        tracing::info!(cwd = %cwd.display(), text = %text, "drop paths into terminal");
        term.update(cx, |t, cx| t.paste(&text, cx));
        window.focus(&view.focus_handle(cx), cx);
        cx.notify();
    }

    /// 拖动中落点变了才重画。`hint` 为 None = 鼠标不在这一块上了(只清自己那块的)。
    fn set_drop_hint(&mut self, pane: PaneId, hint: Option<Zone>, cx: &mut Context<Self>) {
        match hint {
            Some(z) => {
                if self.drop_hint != Some((pane, z)) {
                    self.drop_hint = Some((pane, z));
                    cx.notify();
                }
            }
            None => {
                if self.drop_hint.is_some_and(|(p, _)| p == pane) {
                    self.drop_hint = None;
                    cx.notify();
                }
            }
        }
    }

    /// 放下一个标签 / 文件:按落点挪过去、分出来或并进去,焦点给它。
    fn apply_drop(&mut self, tab: PaneTab, from: Option<PaneId>, pane: PaneId, zone: Zone, cx: &mut Context<Self>) {
        self.drop_hint = None;
        let file = tab.file().map(str::to_string);
        let is_doc = matches!(tab, PaneTab::Doc(_));
        if !self.pane_layout_mut(cx).drop_tab(tab, from, pane, zone) {
            cx.notify();
            return;
        }
        // 文件标签挪了块:它的编辑器(滚动、选区)跟着挪
        if let (Some(rel), Some(from)) = (&file, from) {
            let wt = self.pane_wt(cx);
            let to = self.pane_layout(cx).map(|l| l.focused).unwrap_or(pane);
            if self.pane_layout(cx).is_some_and(|l| l.find_in(from, &PaneTab::Doc(DocItem::File { rel: rel.clone() })).is_none()) {
                self.move_file_tab(&wt, from, to, rel);
            }
        }
        if let Some(rel) = &file {
            self.workspace.update(cx, |ws, cx| ws.reveal_file(rel, cx));
        }
        if is_doc {
            self.doc_focus_pending = true;
        } else {
            self.ai_focus_pending = true;
        }
        cx.notify();
    }

    /// 某块在别的块被拖进来时,这个落点实际会怎样:同一块里只有它自己 → 不能分(None);
    /// 已经 4 块 → 边缘当中间(第二个值为真,提示「最多 4 块」)。
    fn effective_zone(&self, tab: Option<(&PaneTab, PaneId)>, pane: PaneId, zone: Zone, cx: &App) -> Option<(Zone, bool)> {
        let l = self.pane_layout(cx)?;
        let src = tab.and_then(|(t, from)| l.find_in(from, t).map(|ix| (from, ix)));
        if let Some((p, _)) = src {
            if p == pane && l.group(p).is_some_and(|g| g.tabs.len() == 1) && matches!(zone, Zone::Edge(_)) {
                return None;
            }
        }
        let src_closes = src.is_some_and(|(p, _)| p != pane && l.group(p).is_some_and(|g| g.tabs.len() == 1));
        match zone {
            Zone::Edge(_) if l.count() >= MAX_PANES && !src_closes => Some((Zone::Center, true)),
            z => Some((z, false)),
        }
    }

    /// 这条线的主页:分屏的各块。没有分过时就是一块(一排标签 + 内容)。
    pub(crate) fn render_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // 拖到窗口外松手收不到 drop:没有拖动了就当拖完
        if !cx.has_active_drag() {
            if self.files_panel_dragging {
                self.end_files_panel_drag(cx);
            }
            if self.split_dragging {
                self.end_split_drag(cx);
            }
            self.drop_hint = None;
        }
        self.sync_panes(cx);
        self.save_layouts();
        let cwd = self.pane_wt(cx);
        let layout = self.main_layouts.get(&cwd).cloned().unwrap_or_default();
        let rects = layout.rects();
        let total = self.split_bounds.get().map(|b| b.size);
        // 窗口太窄、某块小到放不下:只画焦点那一块(⌘⌥ 方向键切过去)
        let squeezed = total.is_some_and(|s| {
            rects.iter().any(|(_, r)| f32::from(s.width) * r.w < PANE_MIN_W * 0.8 || f32::from(s.height) * r.h < PANE_MIN_H * 0.8)
        });
        let solo = layout.maximized.or(squeezed.then_some(layout.focused));
        let history = self.history.read(cx);
        let (replaying, opening) = (history.transcript.is_some(), history.opening());
        let home = home_pane(&layout);

        // 收掉布局里已经没有的文件标签;「当前文件」(文件树高亮、提交历史)跟着焦点
        self.gc_file_tabs(window, cx);
        let cur = self.current_file_key(cx).map(|k| k.2);
        if self.workspace.read(cx).file_open != cur && (cur.is_some() || layout.docs().is_empty()) {
            self.workspace.update(cx, |ws, cx| ws.set_current_file(cur, cx));
        }

        // 键盘交给焦点块(刚打开 / 切过来 / 新开的终端)
        let mut focus_term = None;
        if std::mem::take(&mut self.ai_focus_pending) || self.doc_focus_pending {
            let tab = if replaying && layout.focused == home { None } else { layout.focused_tab().cloned() };
            match tab {
                Some(PaneTab::Term(id)) => {
                    self.doc_focus_pending = false;
                    focus_term = Some(id);
                }
                // 文件要等内容载入,在 `render_file_view` 里给
                Some(PaneTab::Doc(DocItem::File { rel })) => {
                    self.doc_focus_pending = false;
                    match self.file_tabs.get_mut(&(cwd.clone(), layout.focused, rel.clone())) {
                        Some(t) => t.focus_pending = true,
                        None => {
                            if self.file_open_pending.as_ref().is_none_or(|(k, _)| k.2 != rel) {
                                self.file_open_pending = Some(((cwd.clone(), layout.focused, rel.clone()), None));
                            }
                        }
                    }
                }
                Some(PaneTab::Doc(DocItem::Changes)) => {
                    self.doc_focus_pending = false;
                    window.focus(&self.diff_content_focus, cx);
                }
                // 某一轮详情、开始页、回放:没有能打字的地方,给根视图(快捷键才有地方派)
                _ => {
                    self.doc_focus_pending = false;
                    window.focus(&self.focus_handle, cx);
                }
            }
        }

        let ctx = PaneCtx {
            cwd: cwd.clone(),
            rects,
            total,
            solo,
            home,
            replaying,
            opening,
            focus_term,
            lead_pad: super::chrome::lead_pad(240. * self.sidebar.progress(), 8.),
            start_drawn: std::cell::Cell::new(false),
            layout,
        };
        // 「未提交改动」那块窄了,文件列表让位(`render_changes_detail` 读它)
        self.doc_narrow = ctx
            .layout
            .docs()
            .into_iter()
            .find(|(_, d)| **d == DocItem::Changes)
            .and_then(|(id, _)| ctx.px_w(id))
            .is_some_and(|w| w < DOC_WRAP_BELOW);

        let tree = match ctx.solo {
            Some(id) => self.render_leaf(id, &ctx, window, cx),
            None => {
                let root = ctx.layout.root.clone();
                self.render_node(&root, &ctx, window, cx)
            }
        };

        // ⌘Y 历史浮层:盖住各块的内容(侧栏、文件面板不动),贴着标签栏下沿
        let modal = self.history_modal.then(|| {
            let (open_ids, elsewhere_ids) = self.session_places(cx);
            let branch = self.workspace.read(cx).active_worktree_info().map(|w| w.branch.clone()).unwrap_or_default();
            let m = super::chat::render_history_modal(
                super::chat::ModalRender {
                    history: &self.history,
                    history_scroll: &self.history_scroll,
                    search: &self.history_search,
                    selected: self.history_sel.clone(),
                    open_ids,
                    elsewhere_ids,
                    branch,
                    only_wt: self.history_only_wt,
                    rows_cache: &self.history_rows_cache,
                },
                cx,
            );
            div().absolute().top(TAB_BAR_H).left_0().right_0().bottom_0().child(m)
        });

        let measure = {
            let cell = self.split_bounds.clone();
            canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
        };
        div().relative().size_full().child(tree).child(measure).children(modal).into_any_element()
    }

    fn render_node(&mut self, node: &PaneNode, ctx: &PaneCtx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match node {
            PaneNode::Leaf { id, .. } => self.render_leaf(*id, ctx, window, cx),
            PaneNode::Split { id, axis, ratio, a, b } => {
                let (split_id, axis) = (*id, *axis);
                let row = axis == Axis::Row;
                // 按这一刀自己的大小夹住比例(两边都不小于最小宽 / 高)
                let size = ctx.total.map(|s| {
                    let r = node_rect(&ctx.layout.root, split_id).unwrap_or(Rect { x: 0., y: 0., w: 1., h: 1. });
                    if row { f32::from(s.width) * r.w } else { f32::from(s.height) * r.h }
                });
                let min = if row { PANE_MIN_W } else { PANE_MIN_H };
                let ratio = size.map_or(*ratio, |s| clamp_ratio(*ratio, s, min, min));
                let el_a = self.render_node(a, ctx, window, cx);
                let el_b = self.render_node(b, ctx, window, cx);
                let theme = cx.theme();
                let (border, hot) = (theme.border, theme.muted_foreground.opacity(0.45));
                let dragging = self.split_dragging;
                let first = div().relative().flex_none().overflow_hidden().child(div().absolute().top_0().left_0().size_full().child(el_a));
                let first = if row { first.h_full().w(relative(ratio)) } else { first.w_full().h(relative(ratio)) };
                let second = div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(div().absolute().top_0().left_0().size_full().child(el_b));
                let line = if row { div().flex_none().w(px(1.)).h_full().bg(border) } else { div().flex_none().h(px(1.)).w_full().bg(border) };
                let group: SharedString = format!("split-divider-{split_id}").into();
                // 分隔条:看得见的只有 1px 的淡灰线;悬停 / 拖动时盖一条深一点的灰(不用主色 —— 主色只表示选中)
                let divider = div()
                    .id(SharedString::from(format!("split-divider-hit-{split_id}")))
                    // 挡住鼠标:按在分隔条上是拖它,不是点到下面的终端 / 编辑器,也不是拖窗口(它穿过顶上的标签栏)
                    .occlude()
                    .absolute()
                    .flex()
                    .justify_center()
                    .items_center()
                    .group(group.clone())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_drag(SplitDrag { id: split_id }, |_, _, _, cx| cx.new(|_| EmptyView))
                    // 双击回到对半
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _w, cx| {
                        if ev.click_count() == 2 {
                            this.pane_layout_mut(cx).set_ratio(split_id, 0.5);
                            cx.notify();
                        }
                    }));
                let thin = div()
                    .bg(if dragging { hot } else { gpui::transparent_black() })
                    .group_hover(group, move |s| s.bg(hot));
                let divider = if row {
                    divider
                        .top_0()
                        .bottom_0()
                        .left(relative(ratio))
                        .ml(px(-(DIVIDER_HIT / 2.)))
                        .w(px(DIVIDER_HIT))
                        .cursor_col_resize()
                        .child(thin.h_full().w(px(1.)))
                } else {
                    divider
                        .left_0()
                        .right_0()
                        .top(relative(ratio))
                        .mt(px(-(DIVIDER_HIT / 2.)))
                        .h(px(DIVIDER_HIT))
                        .cursor_row_resize()
                        .child(thin.w_full().h(px(1.)))
                };
                let container = if row { h_flex().items_stretch() } else { v_flex() };
                container
                    .id(SharedString::from(format!("split-{split_id}")))
                    .relative()
                    .size_full()
                    .child(first)
                    .child(line)
                    .child(second)
                    .child(divider)
                    .on_drag_move(cx.listener(move |this, ev: &DragMoveEvent<SplitDrag>, _w, cx| {
                        if ev.drag(cx).id != split_id {
                            return;
                        }
                        let b = ev.bounds;
                        let (len, off) = if row {
                            (f32::from(b.size.width), f32::from(ev.event.position.x - b.origin.x))
                        } else {
                            (f32::from(b.size.height), f32::from(ev.event.position.y - b.origin.y))
                        };
                        if len <= 0. {
                            return;
                        }
                        this.begin_split_drag(cx);
                        let r = clamp_ratio((off / len).clamp(0., 1.), len, min, min);
                        this.pane_layout_mut(cx).set_ratio(split_id, r);
                        cx.notify();
                    }))
                    .on_drop(cx.listener(|this, _: &SplitDrag, _w, cx| this.end_split_drag(cx)))
                    .into_any_element()
            }
        }
    }

    /// 一块:头部(标签栏)+ 内容。内容外层只占位(relative),里面绝对定位铺满 —— 内容子树只在尺寸定下来之后
    /// 布局一次,截断文字不会画成某次窄试探的「…」(见 CLAUDE.md)。
    fn render_leaf(&mut self, id: PaneId, ctx: &PaneCtx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let group = ctx.layout.group(id).cloned().unwrap_or_default();
        let header = self.render_pane_header(id, &group, ctx, window, cx);
        let content = self.render_pane_content(id, &group, ctx, window, cx);
        let hint = self.drop_hint.filter(|(p, _)| *p == id).map(|(_, z)| z);
        let insert = hint == Some(Zone::Center) && self.drop_insert;
        let bg = cx.theme().background;
        let wt_tab = ctx.cwd.clone();
        let wt_file = ctx.cwd.clone();
        // 这一块现在显示的是终端:文件树里的文件拖到它中间 = 插入路径
        let term_id = match group.active_tab() {
            Some(PaneTab::Term(tid)) => Some(tid.clone()),
            _ => None,
        };
        let term_move = term_id.clone();
        let body = div()
            .id(SharedString::from(format!("pane-body-{id}")))
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(div().absolute().top_0().left_0().size_full().child(content))
            .on_drag_move(cx.listener(move |this, ev: &DragMoveEvent<PaneTabDrag>, _w, cx| {
                let hint = zone_in(ev.bounds, ev.event.position).and_then(|z| {
                    let d = ev.drag(cx);
                    let (tab, from) = (d.tab.clone(), d.from);
                    this.effective_zone(Some((&tab, from)), id, z, cx).map(|_| z)
                });
                this.set_drop_hint_insert(id, hint, false, cx);
            }))
            .on_drag_move(cx.listener(move |this, ev: &DragMoveEvent<FileRowDrag>, _w, cx| {
                let zone = zone_in(ev.bounds, ev.event.position);
                let insert = zone == Some(Zone::Center) && term_move.is_some();
                // 文件夹只能插路径,开不成标签:别处不给落点
                let hint = if insert || !ev.drag(cx).wt.join(&ev.drag(cx).rel).is_dir() { zone } else { None };
                this.set_drop_hint_insert(id, hint, insert, cx);
            }))
            .on_drop(cx.listener(move |this, d: &PaneTabDrag, _w, cx| {
                if d.wt != wt_tab {
                    return;
                }
                let zone = this.drop_hint.filter(|(p, _)| *p == id).map_or(Zone::Center, |(_, z)| z);
                this.apply_drop(d.tab.clone(), Some(d.from), id, zone, cx);
            }))
            .on_drop(cx.listener(move |this, d: &FileRowDrag, window, cx| {
                let zone = this.drop_hint.filter(|(p, _)| *p == id).map(|(_, z)| z);
                if zone == Some(Zone::Center) && this.drop_insert {
                    if let Some(tid) = &term_id {
                        this.drop_hint = None;
                        this.insert_paths_in_term(&wt_file, tid, &[d.wt.join(&d.rel)], window, cx);
                        return;
                    }
                }
                if d.wt != wt_file || d.wt.join(&d.rel).is_dir() {
                    this.drop_hint = None;
                    cx.notify();
                    return;
                }
                this.apply_drop(PaneTab::Doc(DocItem::File { rel: d.rel.clone() }), None, id, zone.unwrap_or(Zone::Center), cx);
            }))
            .when_some(hint, |d, z| {
                let full = matches!(z, Zone::Edge(_)) && ctx.layout.count() >= MAX_PANES;
                d.child(drop_overlay(z, full, insert, cx))
            });
        v_flex()
            .size_full()
            .bg(bg)
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _w, cx| this.focus_pane(id, cx)))
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// 一块的内容:当前标签(终端 / 文件 / 改动 / 某一轮),空块是这条线的开始页;回放历史画在 `home` 那块。
    fn render_pane_content(&mut self, id: PaneId, group: &Group, ctx: &PaneCtx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if id == ctx.home && (ctx.replaying || ctx.opening) {
            if ctx.opening && !ctx.replaying {
                return div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(crate::i18n::t().root.opening_conversation)
                    .into_any_element();
            }
            let replay = super::chat::ReplayRender { term: self.ensure_replay_term(window, cx), resume: self.replay_resume(cx) };
            return super::chat::render(super::chat::ChatRender { replay: Some(replay), live: None }, &self.history, cx);
        }
        match group.active_tab().cloned() {
            Some(PaneTab::Term(tid)) => {
                let focus = ctx.focus_term.as_deref() == Some(tid.as_str());
                self.render_term_body(&ctx.cwd, &tid, focus, window, cx)
            }
            Some(PaneTab::Doc(DocItem::File { rel })) => {
                // 块窄了,代码也自动换行
                let narrow = ctx.px_w(id).is_some_and(|w| w < DOC_WRAP_BELOW);
                self.render_file_view(&(ctx.cwd.clone(), id, rel), narrow, window, cx)
            }
            Some(PaneTab::Doc(DocItem::Changes)) => self.render_changes_detail(cx),
            Some(PaneTab::Doc(DocItem::Turn)) => self.render_turn_detail(false, cx),
            // 没有会话(还没开过,或全关掉了):这条线的开始页(只画一份,它有自己的滚动状态)
            None if !ctx.start_drawn.replace(true) => self.render_start_page(&ctx.cwd, cx),
            None => div().into_any_element(),
        }
    }

    /// 一块的头部:左边这一块的标签(圆角小标签,当前那个带底色和描边)+「+」,右边这一块的按钮。
    /// 顶在窗口最上面那一行的块,头部兼当标题栏(拖窗口;最左那块给红绿灯让位)。焦点块的头部是内容底色,别的块浅灰底 ——
    /// 只靠底色区分,不画彩色 / 黑色粗线(用户嫌丑)。
    fn render_pane_header(&mut self, id: PaneId, group: &Group, ctx: &PaneCtx, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, border, secondary, primary, bg, side_bg) =
            (theme.foreground, theme.muted_foreground, theme.border, theme.secondary, theme.primary, theme.background, theme.sidebar);
        let r = ctx.rect(id);
        let (top, left, right) = (r.y < 1e-4, r.x < 1e-4, r.x + r.w > 1. - 1e-4);
        let many = ctx.layout.count() > 1;
        let focused = ctx.layout.focused == id;
        let maxed = ctx.layout.maximized == Some(id);
        let cwd = ctx.cwd.clone();
        let n_changes = self.workspace.read(cx).diff_file_count();

        // ── 标签 ──
        // 每个标签按内容定宽、不收缩;放不下时整条横向滚(滚轮竖滚也会换成横滚),选中的那个换了就滚进可见区。
        // 只在「选中项 / 标签数 / 块宽」变了时滚 —— 每帧都滚会和用户手动滚动抢。
        let active_ix = (!group.tabs.is_empty()).then(|| group.active.min(group.tabs.len() - 1));
        // 滚动在 prepaint 里按「上一帧的可视宽度」算,而换了选中项的那一帧右边按钮常跟着变(可视宽度变了),
        // 只滚一次会差一截(实测选中的 × 露在外面)—— 接下来的几帧再各滚一次,之后就不再管,随用户滚。
        let scroll = {
            let entry = self.pane_tab_scroll.entry((cwd.clone(), id)).or_insert_with(|| (ScrollHandle::new(), None, 0));
            // 块宽也算进去:拖分隔条把块拖窄时,选中的标签跟着保持在可见区
            let key = active_ix.map(|ix| (ix, group.tabs.len(), ctx.px_w(id).map_or(0, |w| w.round() as u32)));
            if entry.1 != key {
                entry.1 = key;
                entry.2 = 3;
            }
            if entry.2 > 0 {
                entry.2 -= 1;
                if let Some(ix) = active_ix {
                    entry.0.scroll_to_item(ix);
                }
                cx.on_next_frame(window, |_, _, cx| cx.notify());
            }
            entry.0.clone()
        };
        let mut tabs_w = 0.;
        let mut strip = h_flex()
            .id(SharedString::from(format!("pane-tabs-{id}")))
            .min_w_0()
            .track_scroll(&scroll)
            .gap_1()
            .items_center()
            .overflow_x_scroll()
            // 头部是拖窗口的区域(`drag_region`):在标签上按下要留给点选 / 拖动
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (i, tab) in group.tabs.iter().enumerate() {
            let on = i == group.active && !(ctx.replaying && id == ctx.home);
            let (icon, label, tip): (AnyElement, String, Option<String>) = match tab {
                PaneTab::Term(tid) => {
                    let (phase, alive, label) = self.term_tab_info(&cwd, tid, cx).unwrap_or((None, false, crate::i18n::t().ai.terminal.to_string()));
                    let kind = self.term_agent_kind(&cwd, tid);
                    let id_el = SharedString::from(format!("pane-tab-agent-{tid}"));
                    let icon = match self.term_tab_stop(&cwd, tid, cx) {
                        // 被迫停下:图标按原因(额度 / 断网 / 登录…),琥珀或红
                        Some(i) => super::stopped::status_icon(id_el, &i, super::stopped::now(), false),
                        None => super::common::agent_status_icon_for(id_el, phase, alive, kind, muted, false)
                            .unwrap_or_else(|| licon("square-terminal").size_3p5().text_color(muted).into_any_element()),
                    };
                    (icon, label, None)
                }
                PaneTab::Doc(DocItem::File { rel }) => {
                    let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
                    (licon(super::file::file_icon(rel)).size_3p5().flex_none().text_color(muted).into_any_element(), name, Some(rel.clone()))
                }
                PaneTab::Doc(DocItem::Changes) => (
                    licon("git-compare").size_3p5().flex_none().text_color(muted).into_any_element(),
                    format!("{} {}", crate::i18n::t().overview.changes_heading, n_changes),
                    None,
                ),
                PaneTab::Doc(DocItem::Turn) => (
                    licon("bot").size_3p5().flex_none().text_color(muted).into_any_element(),
                    crate::i18n::t().root.turn_tab.to_string(),
                    None,
                ),
            };
            let dirty = tab.file().is_some_and(|rel| {
                self.file_buffers.get(&(cwd.clone(), rel.to_string())).is_some_and(|b| b.read(cx).edited)
            });
            let label = one_line(&label);
            let label_w = tab_label_w(&label, window, cx);
            tabs_w += f32::from(label_w) + TAB_CHROME_W + 4.;
            let drag = PaneTabDrag { wt: cwd.clone(), tab: tab.clone(), label: label.clone().into(), from: id };
            let (tab_close, tab_drop, tab_menu) = (tab.clone(), cwd.clone(), tab.clone());
            let (cwd_close, view, menu_root) = (cwd.clone(), cx.entity(), cwd.clone());
            let gname: SharedString = format!("pane-tab-{id}-{i}").into();
            strip = strip.child(
                h_flex()
                    .id(gname.clone())
                    .occlude()
                    .group(gname.clone())
                    // 放不下时标签条横向滚,标签本身绝不收缩(选中的以前被压成只剩图标 / 「build.n」)
                    .flex_none()
                    .h(px(28.))
                    .pl_2p5()
                    .pr_1()
                    .gap_1p5()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .text_xs()
                    .cursor_pointer()
                    .when(on, |d| d.bg(secondary).border_color(border).text_color(fg))
                    .when(!on, |d| d.border_color(gpui::transparent_black()).text_color(muted).hover(move |s| s.bg(secondary).text_color(fg)))
                    .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
                    .drag_over::<PaneTabDrag>(move |s, _, _, _| s.border_color(primary))
                    .on_drop(cx.listener(move |this, d: &PaneTabDrag, _w, cx| {
                        cx.stop_propagation();
                        if d.wt == tab_drop {
                            this.apply_drop(d.tab.clone(), Some(d.from), id, Zone::At(i), cx);
                        }
                    }))
                    .child(icon)
                    .child(div().flex_none().w(label_w).overflow_hidden().truncate().child(label))
                    .when(dirty, |d| d.child(div().flex_none().size(px(6.)).rounded_full().bg(super::tokens::warn())))
                    .child(
                        div()
                            .id(SharedString::from(format!("pane-tab-close-{id}-{i}")))
                            .flex_none()
                            .p_0p5()
                            .rounded_sm()
                            .invisible()
                            .group_hover(gname, |s| s.visible())
                            .when(on, |d| d.visible())
                            .hover(move |s| s.bg(border))
                            .child(licon("x").size_3())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab_in_pane(&cwd_close, id, &tab_close, window, cx);
                            })),
                    )
                    .when_some(tip, |d, tip| {
                        d.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        // 正在回放历史时点终端标签 = 回到这个实时会话
                        if this.history.read(cx).transcript.is_some() {
                            this.select_history(None, false, cx);
                        }
                        this.pane_layout_mut(cx).select(id, i);
                        this.ai_focus_pending = true;
                        cx.notify();
                    }))
                    .context_menu(move |m, _w, cx| pane_tab_menu(m, view.clone(), &menu_root, id, i, &tab_menu, cx)),
            );
        }
        // 窄块,或标签多到和按钮抢地方:按钮让位给标签(文件的按钮收进「…」,分屏 / 最大化只在右键菜单和快捷键里)
        let narrow = ctx.px_w(id).is_some_and(|w| w < HEADER_NARROW_BELOW || w - tabs_w - 40. < HEADER_ACTIONS_FULL_W);
        let new_btn = self.new_tab_button(&cwd, id, focused, cx);
        let strip = h_flex().flex_1().min_w_0().gap_1().items_center().child(strip).child(new_btn);

        // ── 右边的按钮 ──
        let active = group.active_tab().cloned();
        let t = &crate::i18n::t().root;
        let mut actions = h_flex().flex_none().gap_0p5().items_center();
        if let Some(PaneTab::Doc(DocItem::File { rel })) = active.as_ref() {
            actions = actions.child(self.render_file_actions(&(cwd.clone(), id, rel.clone()), narrow, cx));
        }
        if let Some(PaneTab::Term(tid)) = active.as_ref() {
            let running = self.ai_terminals.get(&cwd).is_some_and(|w| {
                w.tabs.iter().any(|t| t.id() == tid && matches!(t, super::ai_terminal::AiTerminal::Running(..)))
            });
            if running {
                actions = actions.children(self.render_tab_ports_chip(tid, narrow, cx));
                let (c, tid) = (cwd.clone(), tid.clone());
                actions = actions.child(
                    icon_btn(format!("pane-restart-{id}"), "rotate-ccw", crate::i18n::t().ai.restart, cx)
                        .on_click(cx.listener(move |this, _, window, cx| this.restart_term(&c, &tid, window, cx))),
                );
            }
        }
        // 块窄时分屏 / 最大化按钮让位给标签(右键菜单和 ⌘\ / ⌘⇧↩ 里都有)
        if !group.tabs.is_empty() && ctx.layout.count() < MAX_PANES && !maxed && !narrow {
            actions = actions.child(icon_btn(format!("pane-split-{id}"), "columns-2", t.split_right, cx).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.pane_layout_mut(cx).focus(id);
                    this.split_pane(Side::Right, window, cx);
                },
            )));
        }
        if many {
            if maxed {
                actions = actions.child(
                    h_flex()
                        .id(SharedString::from(format!("pane-restore-{id}")))
                        .occlude()
                        .flex_none()
                        .h(px(24.))
                        .px_2()
                        .gap_1()
                        .items_center()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(fg)
                        .cursor_pointer()
                        .hover(move |s| s.bg(secondary))
                        .child(licon("minimize-2").size_3().flex_none().text_color(muted))
                        .child(t.restore_pane)
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_max_pane(window, cx))),
                );
            } else {
                if !narrow {
                    actions = actions.child(icon_btn(format!("pane-max-{id}"), "maximize-2", t.maximize_pane, cx).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.pane_layout_mut(cx).focus(id);
                            this.toggle_max_pane(window, cx);
                        },
                    )));
                }
                actions = actions.child(
                    icon_btn(format!("pane-close-{id}"), "x", t.close_pane, cx).on_click(cx.listener(move |this, _, window, cx| this.close_pane_by_id(id, window, cx))),
                );
            }
        }
        // 「历史对话」(⌘Y)放在顶上那排里放终端的那块(回放也画在那块);右上角那块放右面板收起后的展开按钮
        let history_here = top && (id == ctx.home && ctx.rect(ctx.home).y < 1e-4 || ctx.rect(ctx.home).y >= 1e-4 && right);
        if history_here {
            let ai = &crate::i18n::t().ai;
            actions = actions.child(
                h_flex()
                    .id("ai-history-toggle")
                    .occlude()
                    .flex_none()
                    .ml_1()
                    .h(px(28.))
                    .px_2()
                    .gap_1p5()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .text_xs()
                    .text_color(fg)
                    .cursor_pointer()
                    .hover(move |s| s.bg(secondary))
                    .child(licon("history").size_3p5().flex_none().text_color(muted))
                    .when(!narrow, |d| d.child(ai.history))
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(crate::i18n::t().ai.history_tip).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.open_history_modal(window, cx))),
            );
        }
        if top && right {
            if !self.files_panel.open && self.files_panel_applies() {
                actions = actions.child(
                    panel_btn("files-expand", "panel-right", Some(crate::i18n::t().status.expand_files_panel), cx)
                        .ml_1()
                        .on_click(cx.listener(|this, _, _w, cx| this.set_files_panel(true, cx))),
                );
            }
        }

        let header_bg = if many && !focused { side_bg.blend(secondary.opacity(0.6)) } else { bg };
        let bar = h_flex()
            .w_full()
            .h(TAB_BAR_H)
            .flex_none()
            .pr_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .bg(header_bg)
            .pl(px(if top && left { ctx.lead_pad } else { 8. }))
            .child(strip)
            .child(actions);
        // 拖标签到头部的空白处 = 并进这一块
        let wt_drop = cwd.clone();
        let bar = if top { self.drag_region(SharedString::from(format!("pane-head-{id}")), bar) } else { bar.id(SharedString::from(format!("pane-head-{id}"))) };
        bar.on_drop(cx.listener(move |this, d: &PaneTabDrag, _w, cx| {
            if d.wt == wt_drop {
                this.apply_drop(d.tab.clone(), Some(d.from), id, Zone::Center, cx);
            }
        }))
        .into_any_element()
    }

    /// 标签上的 ×:终端结束(记录还在),文档关掉。块空了就收起。
    fn close_tab_in_pane(&mut self, cwd: &Path, pane: PaneId, tab: &PaneTab, window: &mut Window, cx: &mut Context<Self>) {
        match tab {
            PaneTab::Term(tid) => {
                if let Some(ix) = self.term_index(cwd, tid) {
                    self.close_ai_tab(cwd, ix, cx);
                }
            }
            PaneTab::Doc(_) => {
                let tab = tab.clone();
                self.change_layout_guarded(
                    move |l| {
                        if let Some(ix) = l.find_in(pane, &tab) {
                            l.close_tab(pane, ix);
                        }
                    },
                    window,
                    cx,
                );
            }
        }
    }

    /// 右键菜单「移到另一块」:挪到下一块(按从左到右、从上到下的顺序)。
    fn move_tab_to_next(&mut self, pane: PaneId, ix: usize, cx: &mut Context<Self>) {
        let l = self.pane_layout_mut(cx);
        let ids: Vec<PaneId> = l.leaves().into_iter().map(|(id, _)| id).collect();
        let Some(pos) = ids.iter().position(|p| *p == pane) else { return };
        let Some(tab) = l.group(pane).and_then(|g| g.tabs.get(ix).cloned()) else { return };
        let next = ids[(pos + 1) % ids.len()];
        if next != pane {
            self.apply_drop(tab, Some(pane), next, Zone::Center, cx);
        }
    }
}

impl RootView {
    /// 调试版 `GTREE_DEBUG_PANES` 的一步(见 app.rs)。
    pub(crate) fn debug_pane_op(&mut self, step: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (op, arg) = step.split_once(':').unwrap_or((step, ""));
        match op {
            "open" => self.open_file_in_main(arg.to_string(), None, cx),
            // `openat:<路径>:<行>`:同全局搜索点一条结果(打开并整行选中;行从 0 数)
            "openat" => {
                if let Some((rel, line)) = arg.rsplit_once(':') {
                    self.open_file_in_main(rel.to_string(), line.parse().ok().map(|l| (l, None)), cx);
                }
            }
            "mdmode" => tracing::info!(source = ?self.cur_file_tab(cx).map(|t| t.md_source), "pane-debug mdmode"),
            // `shell:<要敲的命令>`:在这条线开一个只有 shell 的终端标签(同文件树「在终端中打开」),起来后敲这行(验终端里的链接用)
            "shell" => {
                let wt = self.pane_wt(cx);
                self.set_tab(ActiveTab::Chat, cx);
                self.spawn_shell_terminal(&wt, &wt, window, cx);
                if !arg.is_empty() {
                    let line = format!("{arg}\r");
                    let term = self.ai_terminals.get(&wt).and_then(|w| w.tabs.last()).and_then(|t| match t {
                        super::ai_terminal::AiTerminal::Running(v, _) => Some(v.read(cx).terminal().clone()),
                        _ => None,
                    });
                    if let Some(t) = term {
                        cx.spawn(async move |_, cx| {
                            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
                            let _ = t.update(cx, |t, _| t.write(line.into_bytes()));
                        })
                        .detach();
                    }
                }
            }
            // `select:<worktree 路径>`:切到这条线(同点侧栏;拍演示时让主 agent 那条线在画面中间)
            "select" => {
                let want = std::fs::canonicalize(arg).unwrap_or_else(|_| std::path::PathBuf::from(arg));
                let ix = self.workspace.read(cx).worktrees.iter().position(|w| std::fs::canonicalize(&w.path).unwrap_or_else(|_| w.path.clone()) == want);
                // (同一目录可能是 /var/… 和 /private/var/… 两种写法,按真实路径比)
                if let Some(ix) = ix {
                    self.workspace.update(cx, |ws, cx| ws.switch_worktree(ix, cx));
                    self.set_tab(ActiveTab::Chat, cx);
                }
            }
            // `claude` / `claude:<worktree 路径>`:在这条线(或指定的 worktree)新开一个 claude 标签(同 ⌘T;
            // 验手机对话视图、拍演示时配 PATH 里的假 claude)
            "claude" => {
                // 给的路径换成 gtree 自己记的那条(按真实路径比:/var/… 和 /private/var/… 是同一个目录,
                // 键不一样的话终端挂到别处,当前线下找不到它)
                let wt = if arg.is_empty() {
                    self.pane_wt(cx)
                } else {
                    let want = std::fs::canonicalize(arg).unwrap_or_else(|_| std::path::PathBuf::from(arg));
                    self.workspace
                        .read(cx)
                        .worktrees
                        .iter()
                        .find(|w| std::fs::canonicalize(&w.path).unwrap_or_else(|_| w.path.clone()) == want)
                        .map(|w| w.path.clone())
                        .unwrap_or(want)
                };
                self.set_tab(ActiveTab::Chat, cx);
                self.spawn_ai_terminal_with(&wt, None, None, true, window, cx);
            }
            // `agent:<provider id>[:<一句话>]`:在这条线新开一个那个 agent 的标签,起来后像用户一样敲这句 + 回车
            // (走 `Terminal::input`,按回车的时间会被记下;验非 Claude agent 的会话恢复、标签名,配 PATH 里的假 agent)
            "agent" => {
                let (id, say) = arg.split_once(':').unwrap_or((arg, ""));
                let wt = self.pane_wt(cx);
                self.set_tab(ActiveTab::Chat, cx);
                let tab = self.spawn_agent_terminal(&wt, id, None, None, true, window, cx);
                if !say.is_empty() {
                    let line = format!("{say}\r");
                    if let Some(t) = self.find_terminal(&tab, cx) {
                        cx.spawn(async move |_, cx| {
                            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
                            let _ = t.update(cx, |t, cx| t.input(line.into_bytes(), cx));
                        })
                        .detach();
                    }
                }
            }
            // `offers`:日志里列出各标签「重启前做到一半,要接着做吗?」的提示;`offer-go` / `offer-no`:替用户点第一条的
            // 「接着做」/「不用了」(验重启后接着做,配 GTREE_RESTORE_SESSIONS=1 + 假 claude)
            "offers" | "offer-go" | "offer-no" => {
                let mut found: Vec<(std::path::PathBuf, String, super::session_restore::Was)> = Vec::new();
                for (wt, w) in &self.ai_terminals {
                    for t in &w.tabs {
                        if let super::ai_terminal::AiTerminal::Running(_, g) = t {
                            if let Some(was) = g.resume_offer {
                                found.push((wt.clone(), g.id.clone(), was));
                            }
                        }
                    }
                }
                tracing::info!(?found, "pane-debug: resume offers");
                if let Some((wt, tab, was)) = found.into_iter().next() {
                    if op == "offer-go" {
                        self.accept_resume_offer(&wt, &tab, was, window, cx);
                    } else if op == "offer-no" {
                        self.set_resume_offer(&tab, None);
                        cx.notify();
                    }
                }
            }
            // 文件树的写操作(验就地输入框、改名同步标签、删除关标签用;删除配 GTREE_DEBUG_AUTOCONFIRM=1 跳过确认):
            // `newfile:<目录>` `newdir:<目录>` `rename:<路径>` `delete:<路径>` `move:<路径>><目录>`
            "newfile" | "newdir" => self.tree_new_at(arg, true, op == "newdir", window, cx),
            "rename" => {
                let is_dir = self.workspace.read(cx).files.iter().any(|n| n.path == arg && n.is_dir);
                let parent = arg.rsplit_once('/').map_or(String::new(), |(p, _)| p.to_string());
                self.start_tree_edit(super::file_ops::EditKind::Rename { from: arg.to_string(), is_dir }, &parent, window, cx);
            }
            "delete" => {
                let is_dir = self.workspace.read(cx).files.iter().any(|n| n.path == arg && n.is_dir);
                self.delete_tree_path(arg.to_string(), is_dir, window, cx);
            }
            "move" => {
                if let Some((rel, dir)) = arg.split_once('>') {
                    let d = super::panes::FileRowDrag { wt: self.pane_wt(cx), rel: rel.to_string() };
                    self.tree_move_into(&d, dir.to_string(), window, cx);
                }
            }
            "split" => self.split_pane(Side::Right, window, cx),
            "splitdown" => self.split_pane(Side::Bottom, window, cx),
            "drop" => {
                let (rel, at) = arg.rsplit_once(':').unwrap_or((arg, "center"));
                let zone = match at {
                    "left" => Zone::Edge(Side::Left),
                    "right" => Zone::Edge(Side::Right),
                    "top" => Zone::Edge(Side::Top),
                    "bottom" => Zone::Edge(Side::Bottom),
                    _ => Zone::Center,
                };
                let pane = self.pane_layout(cx).map(|l| l.focused).unwrap_or_default();
                self.apply_drop(PaneTab::Doc(DocItem::File { rel: rel.to_string() }), None, pane, zone, cx);
            }
            "focus" => {
                let n: usize = arg.parse().unwrap_or(0);
                let id = self.pane_layout(cx).and_then(|l| l.leaves().get(n).map(|(id, _)| *id));
                if let Some(id) = id {
                    self.pane_layout_mut(cx).focus(id);
                    self.doc_focus_pending = true;
                }
            }
            "scroll" => {
                let lines: f32 = arg.parse().unwrap_or(20.);
                if let Some(e) = self.cur_editor(cx) {
                    e.update(cx, |e, cx| {
                        let lh = e.line_height().map_or(18., f32::from);
                        let off = e.scroll_offset();
                        e.set_scroll_offset(point(off.x, off.y - px(lh * lines)), cx);
                    });
                }
            }
            // `hscroll:<像素>`:当前编辑器往右滚(验横向滚动时行号旁的改动标记不跟着跑)
            "hscroll" => {
                let dx: f32 = arg.parse().unwrap_or(200.);
                if let Some(e) = self.cur_editor(cx) {
                    e.update(cx, |e, cx| {
                        let off = e.scroll_offset();
                        e.set_scroll_offset(point(off.x - px(dx), off.y), cx);
                    });
                }
            }
            // `wrap`:当前文件标签切换自动换行(同 ⌥Z)
            "wrap" => self.toggle_soft_wrap(window, cx),
            "type" => {
                if let Some(e) = self.cur_editor(cx) {
                    let t = arg.to_string();
                    e.update(cx, |e, cx| e.insert(t, window, cx));
                }
            }
            // `cursor:<行>:<列>`(从 1 起):当前编辑器拿到焦点、光标放过去
            "cursor" => {
                let (l, c) = crate::editor_ops::parse_line_col(arg).unwrap_or((1, None));
                if let Some(e) = self.cur_editor(cx) {
                    e.update(cx, |e, cx| {
                        let text = e.value().to_string();
                        let r = super::code_nav::char_range_in_line(&text, l - 1, c.unwrap_or(1) - 1, 0);
                        e.focus(window, cx);
                        e.set_selected_range(r.start..r.start, cx);
                    });
                }
            }
            // `input:<文字>`:在当前编辑器的所有光标处键入(走输入法那条路,验多光标)
            "input" => {
                if let Some(e) = self.cur_editor(cx) {
                    super::editor_cmds::debug_type_all(&e, arg, window, cx);
                }
            }
            // `windrag:<起始宽>,<结束宽>,<步数>`:像拖窗口边缘那样每 16ms 改一次窗口宽度(高 800),验终端改尺寸的防抖
            "windrag" => {
                let n: Vec<f32> = arg.split(',').filter_map(|v| v.trim().parse().ok()).collect();
                if let [from, to, steps] = n[..] {
                    let steps = steps.max(1.) as usize;
                    cx.spawn_in(window, async move |this, cx| {
                        for i in 0..=steps {
                            let w = from + (to - from) * i as f32 / steps as f32;
                            let _ = this.update_in(cx, |_, window, _| window.resize(size(px(w), px(800.))));
                            cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                        }
                        tracing::info!("windrag done");
                    })
                    .detach();
                }
            }
            // `closeterms`:关掉这条线所有终端标签(量内存时验「关了真的放掉」)
            "closeterms" => {
                let wt = self.pane_wt(cx);
                while self.ai_terminals.get(&wt).is_some_and(|w| !w.tabs.is_empty()) {
                    self.close_ai_tab(&wt, 0, cx);
                }
            }
            // `term:<第几个>`:切到这条线的第几个终端标签;`termstat`:每个终端标签的回滚行数、冻着几行、全文的哈希写进日志
            // (验「看不见的终端冻起回滚、切回来解冻」不丢不乱:同样输出的标签哈希应当一样)
            "term" => {
                let wt = self.pane_wt(cx);
                self.reveal_term(&wt, arg.parse().unwrap_or(0));
            }
            // `remote:<lan,relay>`:远程访问开着哪几条路(空 = 全关),验手机「直连断了切中继、恢复后切回来」
            "remote" => crate::remote::debug_set(arg, cx),
            "termstat" => {
                let wt = self.pane_wt(cx);
                let terms: Vec<_> = self
                    .ai_terminals
                    .get(&wt)
                    .map(|w| {
                        w.tabs
                            .iter()
                            .filter_map(|t| match t {
                                super::ai_terminal::AiTerminal::Running(v, _) => Some(v.read(cx).terminal().clone()),
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                for (i, t) in terms.iter().enumerate() {
                    use std::hash::{Hash, Hasher};
                    let t = t.read(cx);
                    let text = t.text();
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    text.hash(&mut h);
                    tracing::info!(i, lines = text.lines().count(), frozen = t.frozen_rows(), hash = h.finish(), first = text.lines().next().unwrap_or(""), "pane-debug termstat");
                }
            }
            // `termsize`:这条线每个终端标签的列 × 行、手机占没占着尺寸写进日志;`claim:<第几个>`:模拟电脑上点了那个终端
            // (验「终端尺寸谁最后在用按谁」,见 gpui-term 的 size_owner)
            "termsize" | "claim" => {
                let wt = self.pane_wt(cx);
                let terms: Vec<_> = self
                    .ai_terminals
                    .get(&wt)
                    .map(|w| {
                        w.tabs
                            .iter()
                            .filter_map(|t| match t {
                                t @ super::ai_terminal::AiTerminal::Running(v, _) => Some((t.id().to_string(), v.read(cx).terminal().clone())),
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if op == "claim" {
                    if let Some((_, t)) = terms.get(arg.parse::<usize>().unwrap_or(0)) {
                        t.update(cx, |t, cx| t.desktop_claim(cx));
                    }
                }
                for (i, (id, t)) in terms.iter().enumerate() {
                    let t = t.read(cx);
                    let s = t.size();
                    tracing::info!(i, tab = %id, cols = s.columns, rows = s.lines, phone = t.remote_active(), "pane-debug termsize");
                }
            }
            // `dump`:把当前编辑器的内容和主选区写进日志
            "dump" => {
                if let Some(e) = self.cur_editor(cx) {
                    let e = e.read(cx);
                    tracing::info!(sel = ?e.selected_range(), folded = ?e.folded_ranges().iter().map(|r| (r.start_line, r.end_line)).collect::<Vec<_>>(), folds = e.fold_candidates().len(), text = %e.value(), "pane-debug dump");
                }
            }
            "window" => {
                let wt = self.pane_wt(cx);
                self.open_file_window(wt, arg.to_string(), cx);
            }
            // 在最后开的那个文件窗口里按 ⌘W(真按键分发,验它能不能关掉)
            "cmdw-window" => {
                if let Some((_, h, _)) = self.file_windows.last().cloned() {
                    cx.defer(move |cx| {
                        let before = cx.windows().len();
                        if let Ok(ks) = Keystroke::parse("cmd-w") {
                            let _ = cx.update_window(h, |_, w, cx| {
                                w.dispatch_keystroke(ks, cx);
                            });
                        }
                        cx.defer(move |cx| tracing::info!(before, after = cx.windows().len(), "pane-debug cmd-w in file window"));
                    });
                }
            }
            _ => {}
        }
        cx.notify();
        let l = self.pane_layout(cx).cloned().unwrap_or_default();
        let tabs: Vec<String> = l
            .leaves()
            .into_iter()
            .map(|(id, g)| format!("{id}:{:?}", g.tabs.iter().map(|t| t.file().unwrap_or("·").to_string()).collect::<Vec<_>>()))
            .collect();
        let mut eds: Vec<String> = self
            .file_tabs
            .iter()
            .map(|(k, t)| {
                let e = t.editor.read(cx);
                let b = t.buf.read(cx);
                format!(
                    "{}:{} scroll_y={:.0} scroll_x={:.0} sel={:?} len={} edited={} kind={:?}",
                    k.1,
                    k.2,
                    f32::from(e.scroll_offset().y),
                    f32::from(e.scroll_offset().x),
                    e.selected_range(),
                    e.value().len(),
                    b.edited,
                    b.kind
                )
            })
            .collect();
        eds.sort();
        tracing::info!(step, focused = l.focused, panes = ?tabs, editors = ?eds, windows = cx.windows().len(), "pane-debug");
    }
}

/// 回放历史画在哪一块:焦点块是终端 / 空块就是它,否则第一块是终端 / 空块的,都没有就焦点块。
fn home_pane(l: &PaneLayout) -> PaneId {
    let is_home = |g: &Group| !matches!(g.active_tab(), Some(PaneTab::Doc(_)));
    if l.group(l.focused).is_some_and(is_home) {
        return l.focused;
    }
    l.leaves().into_iter().find(|(_, g)| is_home(g)).map_or(l.focused, |(id, _)| id)
}

/// 某一刀(或某块)在主区域里的位置。
fn node_rect(root: &PaneNode, target: PaneId) -> Option<Rect> {
    fn walk(n: &PaneNode, r: Rect, target: PaneId) -> Option<Rect> {
        match n {
            PaneNode::Leaf { id, .. } => (*id == target).then_some(r),
            PaneNode::Split { id, axis, ratio, a, b } => {
                if *id == target {
                    return Some(r);
                }
                let (ra, rb) = match axis {
                    Axis::Row => (Rect { w: r.w * ratio, ..r }, Rect { x: r.x + r.w * ratio, w: r.w * (1. - ratio), ..r }),
                    Axis::Col => (Rect { h: r.h * ratio, ..r }, Rect { y: r.y + r.h * ratio, h: r.h * (1. - ratio), ..r }),
                };
                walk(a, ra, target).or_else(|| walk(b, rb, target))
            }
        }
    }
    walk(root, Rect { x: 0., y: 0., w: 1., h: 1. }, target)
}

/// 鼠标在这块内容区里的话,落在哪个区。`on_drag_move` 会发给所有挂了监听的元素,先判在不在里面。
fn zone_in(b: Bounds<Pixels>, p: Point<Pixels>) -> Option<Zone> {
    if !b.contains(&p) {
        return None;
    }
    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
    if w <= 0. || h <= 0. {
        return None;
    }
    Some(zone_at(f32::from(p.x - b.origin.x) / w, f32::from(p.y - b.origin.y) / h))
}

/// 拖动时的落点指示:半透明的一半(边缘)或整块(中间),中间写着放下去会怎样。
fn drop_overlay(zone: Zone, full: bool, insert: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let (fill, line, fg, pill_bg) = (theme.primary.opacity(0.09), theme.primary.opacity(0.35), theme.foreground, theme.background);
    let t = &crate::i18n::t().root;
    let label = if insert {
        t.drop_insert_path
    } else if full {
        t.max_panes
    } else {
        match zone {
            Zone::Edge(Side::Left) => t.drop_left,
            Zone::Edge(Side::Right) => t.drop_right,
            Zone::Edge(Side::Top) => t.drop_top,
            Zone::Edge(Side::Bottom) => t.drop_bottom,
            Zone::Center | Zone::At(_) => t.drop_here,
        }
    };
    let base = div()
        .absolute()
        .m_1()
        .rounded_md()
        .border_1()
        .border_color(line)
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .child(div().px_2().py_0p5().rounded_md().bg(pill_bg).border_1().border_color(line).text_xs().text_color(fg).child(label));
    let zone = if full { Zone::Center } else { zone };
    match zone {
        Zone::Edge(Side::Left) => base.top_0().left_0().bottom_0().w(relative(0.5)),
        Zone::Edge(Side::Right) => base.top_0().right_0().bottom_0().w(relative(0.5)),
        Zone::Edge(Side::Top) => base.top_0().left_0().right_0().h(relative(0.5)),
        Zone::Edge(Side::Bottom) => base.bottom_0().left_0().right_0().h(relative(0.5)),
        Zone::Center | Zone::At(_) => base.top_0().left_0().bottom_0().right_0(),
    }
}

/// 头部的小图标按钮(带悬停提示)。在拖窗口的区域里,一律 `occlude`。
pub(super) fn icon_btn(id: String, icon: &'static str, tip: &'static str, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let (fg, muted, accent) = (theme.foreground, theme.muted_foreground, theme.accent);
    div()
        .id(SharedString::from(id))
        .occlude()
        .flex_none()
        .p_1()
        .rounded_md()
        .cursor_pointer()
        .text_color(muted)
        .hover(move |s| s.bg(accent).text_color(fg))
        .child(licon(icon).size_3p5())
        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
}

/// 标签的右键菜单:向右分 / 向下分 / 移到另一块 / 最大化 / 关闭 / 关闭其他文件 / 关闭所有文件;文件另有「在新窗口打开」和文件树那一套。
fn pane_tab_menu(
    menu: gpui_component::menu::PopupMenu,
    view: Entity<RootView>,
    cwd: &Path,
    pane: PaneId,
    ix: usize,
    tab: &PaneTab,
    cx: &App,
) -> gpui_component::menu::PopupMenu {
    use gpui_component::menu::PopupMenuItem;
    let t = &crate::i18n::t().root;
    let (count, maxed) = view.read(cx).pane_layout(cx).map_or((1, false), |l| (l.count(), l.maximized == Some(pane)));
    let (others, all) = view.read(cx).pane_layout(cx).map_or((0, 0), |l| (l.closable_docs(pane, Some(tab)), l.closable_docs(pane, None)));
    let split = |side: Side| {
        let v = view.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            v.update(cx, |this, cx| {
                this.pane_layout_mut(cx).select(pane, ix);
                this.split_pane(side, window, cx);
            })
        }
    };
    let mut m = menu
        .item(PopupMenuItem::new(t.split_right).icon(licon("columns-2")).disabled(count >= MAX_PANES).on_click(split(Side::Right)))
        .item(PopupMenuItem::new(t.split_down).icon(licon("rows-2")).disabled(count >= MAX_PANES).on_click(split(Side::Bottom)))
        .item(PopupMenuItem::new(t.move_to_other).disabled(count < 2).on_click({
            let v = view.clone();
            move |_, _w, cx| v.update(cx, |this, cx| this.move_tab_to_next(pane, ix, cx))
        }))
        .separator()
        .item(PopupMenuItem::new(if maxed { t.restore_pane } else { t.maximize_pane }).icon(licon(if maxed { "minimize-2" } else { "maximize-2" })).disabled(count < 2).on_click({
            let v = view.clone();
            move |_, window, cx| {
                v.update(cx, |this, cx| {
                    this.pane_layout_mut(cx).focus(pane);
                    this.toggle_max_pane(window, cx);
                })
            }
        }))
        .item(PopupMenuItem::new(t.close_tab).icon(licon("x")).on_click({
            let (v, c, tab) = (view.clone(), cwd.to_path_buf(), tab.clone());
            move |_, window, cx| v.update(cx, |this, cx| this.close_tab_in_pane(&c, pane, &tab, window, cx))
        }))
        // 只关文件这类标签,终端不动(批量关会一下断掉几个正在跑的会话);没存的照旧问「保存 / 不保存 / 取消」
        .item(PopupMenuItem::new(t.close_other_docs).disabled(others == 0).on_click({
            let (v, keep) = (view.clone(), tab.clone());
            move |_, window, cx| {
                let keep = keep.clone();
                v.update(cx, |this, cx| this.change_layout_guarded(move |l| drop(l.close_docs(pane, Some(&keep))), window, cx))
            }
        }))
        .item(PopupMenuItem::new(t.close_all_docs).disabled(all == 0).on_click({
            let v = view.clone();
            move |_, window, cx| v.update(cx, |this, cx| this.change_layout_guarded(move |l| drop(l.close_docs(pane, None)), window, cx))
        }));
    // 跑着 agent 的终端:换个 agent 接着做(决策卡挂在这个终端下方)
    if let PaneTab::Term(id) = tab {
        let is_agent = view.read(cx).term_agent_kind(cwd, id).is_some_and(|k| crate::agent_providers::init_registry().get(k).is_some());
        if is_agent {
            let (v, c, id) = (view.clone(), cwd.to_path_buf(), id.clone());
            m = m.separator().item(PopupMenuItem::new(crate::i18n::t().handoff.open).icon(licon("arrow-left-right")).on_click(move |_, window, cx| {
                v.update(cx, |this, cx| this.open_handoff(&c, &id, window, cx))
            }));
        }
    }
    // 文件:再接文件树那一套(在新窗口打开、交给系统打开、在 Finder 里看…)
    if let PaneTab::Doc(DocItem::File { rel }) = tab {
        m = super::file::file_menu(m.separator(), view, cwd, rel, false);
    }
    m
}
