//! 「区块」:把 RootView 的几大块界面(侧栏、主内容区、右边的文件面板)包成独立的**缓存视图**(B14)。
//!
//! 为什么:GPUI 每出一帧都从根视图起重建元素树、重新排版(只有光栅化在 GPU 上),根视图本身永远不缓存。
//! 而让窗口出帧的原因很多:任何视图 notify(还会沿祖先链一路标脏到根)、**上一帧渲染时读过的任何 Entity** notify。
//! gtree 的界面几乎都是 `impl RootView` 的方法,于是:
//! - 侧栏里一个转圈转一格(`tick.rs`,每 80ms)= 整窗重建;
//! - 侧栏 / 标签读过每个终端的标题,所以**任何一个终端(包括看不见的标签)每输出一次** = 整窗重建、重排版。
//!   Claude Code 干活时一秒输出十几次,几个标签一起跑就是一秒几十次整窗重排。
//!
//! 区块是一个很薄的 Entity:`render` 里借 RootView 调原来的渲染函数(函数和点击回调都不用改,回调仍是 RootView 的),
//! 外面用 `.cached()` 挂到 RootView 下。区块没被标脏时 GPUI 直接复用它上一帧的排版和绘制结果,
//! 根视图只剩一个很薄的外壳(几个容器 + 状态栏 + 工具条)要重建。
//!
//! **什么时候区块会重画**(其余时候复用上一帧):
//! - RootView notify:区块订阅了 RootView,跟着 notify —— 和以前一样整块重建,不会显示旧数据。
//! - 区块里的子视图 notify(终端输出、输入框打字、编辑器):GPUI 沿祖先链标脏,这一块重建,别的块复用。
//! - 区块里的转圈转一格:`Tick` 通知的是「当前视图」,也就是这个区块。
//! - 换主题、换语言、焦点变化:`refresh_windows` / `window.refresh()` 跳过所有缓存,整窗重建。
//!
//! **坑**:缓存视图**不会**因为它渲染时读过的普通 Entity(非视图)notify 而失效 —— 以前靠「根视图每帧整个重画」
//! 掩盖了。所以区块读到的每一种非视图 Entity 都要有人在它变化时 notify RootView:`WorkspaceState`(所有项目,
//! `sync_section_subs`)、`HistoryState`、`NetworkState`(这里订阅)、`FileBuffer`(`file_tab` 打开时已订阅)、
//! 终端 `Terminal`(`ai_terminal` 里只在状态 / 话题 / 退出变化时 notify)。**新加一种在渲染里读的非视图 Entity,
//! 要在它变化时 notify RootView**,不然区块停在旧数据上。输入框、编辑器、终端视图这些本身是视图,不用管。
use gpui::*;

use super::root::RootView;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SectionKind {
    Sidebar,
    Main,
    Files,
}

impl SectionKind {
    fn index(self) -> usize {
        match self {
            SectionKind::Sidebar => 0,
            SectionKind::Main => 1,
            SectionKind::Files => 2,
        }
    }
}

pub(crate) struct Section {
    root: WeakEntity<RootView>,
    kind: SectionKind,
    _sub: Subscription,
}

impl Section {
    fn new(root: &Entity<RootView>, kind: SectionKind, cx: &mut Context<Self>) -> Self {
        Self { root: root.downgrade(), kind, _sub: cx.observe(root, |_, _, cx| cx.notify()) }
    }
}

impl Render for Section {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.kind;
        // 覆盖层画的转圈:这一块重画,先清掉上一帧登记的(见 views/tick.rs)
        super::tick::clear_view(cx.entity_id(), window, cx);
        self.root
            .update(cx, |root, cx| match kind {
                SectionKind::Sidebar => root.render_sidebar(cx).into_any_element(),
                SectionKind::Main => root.render_main_content(window, cx),
                SectionKind::Files => root.render_file_panel(cx).into_any_element(),
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}

/// RootView 里和区块有关的状态。
#[derive(Default)]
pub(crate) struct Sections {
    views: [Option<Entity<Section>>; 3],
    /// 画转圈的覆盖层(见 views/tick.rs)
    overlay: Option<Entity<super::tick::SpinOverlay>>,
    /// 这一帧放进界面的区块(覆盖层只画它们登记的转圈)
    placed: Vec<EntityId>,
    /// 对**所有**项目的 `WorkspaceState` 的订阅(不只当前那个):别的项目在后台刷新了也要让 RootView(进而让区块)知道
    ws_subs: std::collections::HashMap<EntityId, Subscription>,
    /// `HistoryState` / `NetworkState`:以前它们 notify 时靠「读过的 Entity 变了 → 根视图整个重画」带着界面走,
    /// 区块缓存后要显式转成 RootView 的 notify
    model_subs: Vec<Subscription>,
}

impl RootView {
    /// 某一块的缓存视图元素(第一次用时建),铺满父容器。顺带把订阅对齐。
    pub(crate) fn section_element(&mut self, kind: SectionKind, cx: &mut Context<Self>) -> AnyElement {
        self.sync_section_subs(cx);
        let root = cx.entity();
        let s = self.sections.views[kind.index()].get_or_insert_with(|| cx.new(|cx| Section::new(&root, kind, cx))).clone();
        self.sections.placed.push(s.entity_id());
        AnyView::from(s).cached(StyleRefinement::default().size_full()).into_any_element()
    }

    /// 每帧开头:清空「这一帧放进去的区块」,区块元素建好后再调 [`Self::spin_overlay_element`]。
    pub(crate) fn begin_sections_frame(&mut self) {
        self.sections.placed.clear();
    }

    /// 转圈覆盖层(放在主体之后、浮层之前)。顺带告诉它这一帧的宿主是哪些(RootView 自己 + 放进去的区块)。
    pub(crate) fn spin_overlay_element(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let placed = std::mem::take(&mut self.sections.placed);
        super::tick::begin_frame(cx.entity_id(), placed, window, cx);
        let o = self.sections.overlay.get_or_insert_with(|| cx.new(|cx| super::tick::SpinOverlay::new(window, cx))).clone();
        AnyView::from(o).into_any_element()
    }

    /// 每个打开的项目、历史、协作状态都订阅一次:它们 notify 时 RootView 跟着 notify(区块订阅的是 RootView)。
    /// 关掉的项目的订阅顺手丢掉。
    fn sync_section_subs(&mut self, cx: &mut Context<Self>) {
        if self.sections.model_subs.is_empty() {
            let (history, network) = (self.history.clone(), self.network.clone());
            self.sections.model_subs = vec![cx.observe(&history, |_, _, cx| cx.notify()), cx.observe(&network, |_, _, cx| cx.notify())];
        }
        let subs = &self.sections.ws_subs;
        let same = subs.len() == self.workspaces.len() && self.workspaces.iter().all(|w| subs.contains_key(&w.entity_id()));
        if same {
            return;
        }
        let live = self.workspaces.clone();
        self.sections.ws_subs.retain(|id, _| live.iter().any(|w| w.entity_id() == *id));
        for w in live {
            let id = w.entity_id();
            if !self.sections.ws_subs.contains_key(&id) {
                let sub = cx.observe(&w, |_, _, cx| cx.notify());
                self.sections.ws_subs.insert(id, sub);
            }
        }
    }
}
