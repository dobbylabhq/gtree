//! 主区域分屏的布局模型:纯数据,不碰 gpui(好写单元测试,也避开 `use gpui::*` 带进来的 `test` 宏)。
//!
//! 一棵二叉树:叶子是一块,每块有自己的一排标签(终端 / 文档混放);内部节点按横向(`Row`)
//! 或竖向(`Col`)把一块分成两半。最多 [`MAX_PANES`] 块。
//!
//! 约束:
//! - 终端只记 id(`TabGuard` 的标记),进程归 `WtTerminals` 管 —— 标签在块之间挪,终端本身不重建;
//! - 文件标签可以有很多个:不同的块里并排看不同的文件,同一个文件也可以开在两块里(各自的编辑器、
//!   各自滚动,内容共享一份,见 `state/file_buffer.rs`);同一块里同一个文件只有一个标签。
//! - 「未提交改动」「某一轮详情」在 RootView 里各只有一份(diff 的状态是全局的),整个布局里各**最多一个**。
//! - 「文档块」= 当前标签是文档的块。打开文件时进焦点块(它是文档块的话),否则进最近用过的文档块,
//!   都没有才往右分出一块(VSCode 的编辑器组)。

use serde::{Deserialize, Serialize};

pub(crate) type PaneId = u32;

/// 最多分成几块。
pub(crate) const MAX_PANES: usize = 4;
/// 终端块最少多宽(再窄 Claude Code 的输入框、状态行就挤得没法看)。打开文件时放不下就不分,作为标签加进当前块
pub(crate) const TERM_MIN_W: f32 = 320.;
/// 文档块最少多宽。
pub(crate) const DOC_MIN_W: f32 = 280.;
/// 拖分隔条时每块最少多宽 / 多高。
pub(crate) const PANE_MIN_W: f32 = 240.;
pub(crate) const PANE_MIN_H: f32 = 120.;
/// 新分出来时原来那块占多少(55 / 45:终端是主角,文档是参考)。
pub(crate) const DEFAULT_RATIO: f32 = 0.55;
/// 文档块比这窄时算「窄块」(文件页不放面包屑、改动详情的文件列表让位)。
pub(crate) const DOC_WRAP_BELOW: f32 = 560.;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) enum Axis {
    /// 左右并排
    Row,
    /// 上下叠放
    Col,
}

/// 新块放在原来那块的哪一边。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    fn axis(self) -> Axis {
        match self {
            Side::Left | Side::Right => Axis::Row,
            Side::Top | Side::Bottom => Axis::Col,
        }
    }
    /// 新块排在前面(左 / 上)?
    fn first(self) -> bool {
        matches!(self, Side::Left | Side::Top)
    }
}

/// 文档标签里放的东西。
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) enum DocItem {
    /// worktree 里的一个文件(相对路径)
    File { rel: String },
    /// 这条线的未提交改动
    Changes,
    /// 右面板里选中的那一轮 AI 改动的详情
    Turn,
}

/// 块里的一个标签。
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) enum PaneTab {
    /// 终端(`TabGuard` 的标记)
    Term(String),
    Doc(DocItem),
}

impl PaneTab {
    fn is_doc(&self) -> bool {
        matches!(self, PaneTab::Doc(_))
    }
    /// 整个布局里只能有一个的标签(终端、未提交改动、某一轮详情);文件可以开在好几块里
    fn unique(&self) -> bool {
        !matches!(self, PaneTab::Doc(DocItem::File { .. }))
    }
    pub fn file(&self) -> Option<&str> {
        match self {
            PaneTab::Doc(DocItem::File { rel }) => Some(rel),
            _ => None,
        }
    }
}

/// 拖到一块上的哪里。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Zone {
    /// 中间:并进这一块的标签组
    Center,
    /// 边缘:在那一边分出一块放过去
    Edge(Side),
    /// 标签条上第几个标签的位置
    At(usize),
}

/// 按鼠标在一块里的相对位置(0–1)算落点:靠边 1/4 是边缘,其余是中间。
pub(crate) fn zone_at(fx: f32, fy: f32) -> Zone {
    const EDGE: f32 = 0.25;
    // 离哪条边最近、且在边缘带里
    let cands = [(fx, Side::Left), (1. - fx, Side::Right), (fy, Side::Top), (1. - fy, Side::Bottom)];
    let (d, side) = cands.into_iter().fold((f32::MAX, Side::Left), |acc, c| if c.0 < acc.0 { c } else { acc });
    if d < EDGE {
        Zone::Edge(side)
    } else {
        Zone::Center
    }
}

/// 一块的标签组。
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Group {
    pub tabs: Vec<PaneTab>,
    pub active: usize,
}

impl Group {
    fn of(tabs: Vec<PaneTab>) -> Self {
        Self { tabs, active: 0 }
    }
    pub fn active_tab(&self) -> Option<&PaneTab> {
        self.tabs.get(self.active.min(self.tabs.len().saturating_sub(1)))
    }
    fn push(&mut self, tab: PaneTab) {
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
    }
    fn insert(&mut self, ix: usize, tab: PaneTab) {
        let ix = ix.min(self.tabs.len());
        self.tabs.insert(ix, tab);
        self.active = ix;
    }
    fn remove(&mut self, ix: usize) -> PaneTab {
        let t = self.tabs.remove(ix);
        if self.active > ix || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        t
    }
    fn position(&self, tab: &PaneTab) -> Option<usize> {
        self.tabs.iter().position(|t| t == tab)
    }
    pub fn has_doc(&self) -> bool {
        self.tabs.iter().any(|t| t.is_doc())
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub(crate) enum PaneNode {
    Leaf { id: PaneId, group: Group },
    /// `ratio`:`a` 占的比例(0–1)
    Split { id: PaneId, axis: Axis, ratio: f32, a: Box<PaneNode>, b: Box<PaneNode> },
}

/// 一块在整个主区域里的位置(0–1 的比例)。
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl PaneNode {
    fn id(&self) -> PaneId {
        match self {
            PaneNode::Leaf { id, .. } | PaneNode::Split { id, .. } => *id,
        }
    }

    fn max_id(&self) -> PaneId {
        match self {
            PaneNode::Leaf { id, .. } => *id,
            PaneNode::Split { id, a, b, .. } => (*id).max(a.max_id()).max(b.max_id()),
        }
    }

    fn collect<'a>(&'a self, out: &mut Vec<(PaneId, &'a Group)>) {
        match self {
            PaneNode::Leaf { id, group } => out.push((*id, group)),
            PaneNode::Split { a, b, .. } => {
                a.collect(out);
                b.collect(out);
            }
        }
    }

    fn groups_mut<'a>(&'a mut self, out: &mut Vec<&'a mut Group>) {
        match self {
            PaneNode::Leaf { group, .. } => out.push(group),
            PaneNode::Split { a, b, .. } => {
                a.groups_mut(out);
                b.groups_mut(out);
            }
        }
    }

    fn rects(&self, r: Rect, out: &mut Vec<(PaneId, Rect)>) {
        match self {
            PaneNode::Leaf { id, .. } => out.push((*id, r)),
            PaneNode::Split { axis, ratio, a, b, .. } => {
                let (ra, rb) = match axis {
                    Axis::Row => (
                        Rect { w: r.w * ratio, ..r },
                        Rect { x: r.x + r.w * ratio, w: r.w * (1. - ratio), ..r },
                    ),
                    Axis::Col => (
                        Rect { h: r.h * ratio, ..r },
                        Rect { y: r.y + r.h * ratio, h: r.h * (1. - ratio), ..r },
                    ),
                };
                a.rects(ra, out);
                b.rects(rb, out);
            }
        }
    }

    fn leaf_mut(&mut self, target: PaneId) -> Option<&mut PaneNode> {
        match self {
            PaneNode::Leaf { id, .. } if *id == target => Some(self),
            PaneNode::Leaf { .. } => None,
            PaneNode::Split { a, b, .. } => match a.leaf_mut(target) {
                Some(n) => Some(n),
                None => b.leaf_mut(target),
            },
        }
    }

    fn split_mut(&mut self, target: PaneId) -> Option<&mut PaneNode> {
        match self {
            PaneNode::Leaf { .. } => None,
            PaneNode::Split { id, .. } if *id == target => Some(self),
            PaneNode::Split { a, b, .. } => match a.split_mut(target) {
                Some(n) => Some(n),
                None => b.split_mut(target),
            },
        }
    }

    /// 去掉叶子 `target`:它的父节点换成兄弟节点。返回去掉的标签组和兄弟节点里的第一块(焦点、并过去的终端给它)。
    fn remove_leaf(&mut self, target: PaneId) -> Option<(Group, PaneId)> {
        let PaneNode::Split { a, b, .. } = self else { return None };
        let hit_a = matches!(**a, PaneNode::Leaf { id, .. } if id == target);
        let hit_b = matches!(**b, PaneNode::Leaf { id, .. } if id == target);
        if hit_a || hit_b {
            let (gone, keep) = if hit_a { (a.as_ref().clone(), b.as_ref().clone()) } else { (b.as_ref().clone(), a.as_ref().clone()) };
            let PaneNode::Leaf { group, .. } = gone else { unreachable!() };
            let mut first = Vec::new();
            keep.collect(&mut first);
            let next = first.first().map(|(id, _)| *id).unwrap_or_else(|| keep.id());
            *self = keep;
            return Some((group, next));
        }
        match a.remove_leaf(target) {
            Some(r) => Some(r),
            None => b.remove_leaf(target),
        }
    }
}

/// ⌘\ / ⌘⇧\ 的结果。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SplitResult {
    /// 当前块有好几个标签:当前标签挪到了新块
    Moved(PaneId),
    /// 当前块只有一个标签:分出一块空的(显示开始页,等用户选放什么)
    Empty(PaneId),
    /// 当前标签是文件:新块里再开一份同一个文件(VSCode 的「拆分编辑器」,两边各自滚动)
    Copied(PaneId),
    /// 已经 4 块了
    Full,
    /// 当前块是空的,没什么可分
    Nothing,
}

/// 一条 worktree 的主区域怎么分。
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub(crate) struct PaneLayout {
    pub root: PaneNode,
    /// 键盘输入、⌘W、⌘T、⌘\ 作用在哪一块
    pub focused: PaneId,
    /// 上一次关掉的文档
    #[serde(default)]
    pub last_doc: Option<DocItem>,
    /// 最近用过的文档块(焦点不在文档块上时,打开文件就进这里)
    #[serde(default)]
    pub doc_pane: Option<PaneId>,
    next_id: PaneId,
    /// 最大化的那块(临时的,不改分法,也不记进偏好 —— 同 tmux 的放大)
    #[serde(skip)]
    pub maximized: Option<PaneId>,
    /// 上一帧和 `WtTerminals.active` 对上的终端:外面改了 active(侧栏点进来、新开)就把它翻到眼前
    #[serde(skip)]
    pub synced_term: Option<String>,
}

impl Default for PaneLayout {
    fn default() -> Self {
        Self::single()
    }
}

impl PaneLayout {
    /// 一块、没有标签(开始页)。
    pub fn single() -> Self {
        Self { root: PaneNode::Leaf { id: 0, group: Group::default() }, focused: 0, last_doc: None, doc_pane: None, next_id: 1, maximized: None, synced_term: None }
    }

    fn alloc(&mut self) -> PaneId {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// 所有块,按从左到右 / 从上到下的顺序。
    pub fn leaves(&self) -> Vec<(PaneId, &Group)> {
        let mut out = Vec::new();
        self.root.collect(&mut out);
        out
    }

    pub fn count(&self) -> usize {
        self.leaves().len()
    }

    pub fn is_split(&self) -> bool {
        matches!(self.root, PaneNode::Split { .. })
    }

    /// 每块的位置(0–1)。
    pub fn rects(&self) -> Vec<(PaneId, Rect)> {
        let mut out = Vec::new();
        self.root.rects(Rect { x: 0., y: 0., w: 1., h: 1. }, &mut out);
        out
    }

    pub fn group(&self, id: PaneId) -> Option<&Group> {
        self.leaves().into_iter().find(|(l, _)| *l == id).map(|(_, g)| g)
    }

    fn group_mut(&mut self, id: PaneId) -> Option<&mut Group> {
        match self.root.leaf_mut(id)? {
            PaneNode::Leaf { group, .. } => Some(group),
            _ => None,
        }
    }

    fn has(&self, id: PaneId) -> bool {
        self.leaves().iter().any(|(l, _)| *l == id)
    }

    /// 某个标签在哪一块、第几个(文件可能开在好几块里,给第一处)。
    pub fn find(&self, tab: &PaneTab) -> Option<(PaneId, usize)> {
        self.leaves().into_iter().find_map(|(id, g)| g.position(tab).map(|ix| (id, ix)))
    }

    /// 某块里有没有这个标签、第几个。
    pub fn find_in(&self, pane: PaneId, tab: &PaneTab) -> Option<usize> {
        self.group(pane)?.position(tab)
    }

    /// 所有文档标签:(哪一块, 内容)。
    pub fn docs(&self) -> Vec<(PaneId, &DocItem)> {
        self.leaves()
            .into_iter()
            .flat_map(|(id, g)| {
                g.tabs.iter().filter_map(move |t| match t {
                    PaneTab::Doc(d) => Some((id, d)),
                    PaneTab::Term(_) => None,
                })
            })
            .collect()
    }

    /// 某一块看得见吗(没被别的块的最大化藏起来)。
    pub fn visible(&self, id: PaneId) -> bool {
        self.has(id) && self.maximized.is_none_or(|m| m == id)
    }

    /// 看得见的文档块的当前标签:(哪一块, 内容)。
    pub fn docs_shown(&self) -> Vec<(PaneId, &DocItem)> {
        self.leaves()
            .into_iter()
            .filter(|(id, _)| self.visible(*id))
            .filter_map(|(id, g)| match g.active_tab() {
                Some(PaneTab::Doc(d)) => Some((id, d)),
                _ => None,
            })
            .collect()
    }

    /// 「当前文档」:焦点块的当前标签是文档就是它,否则是最近用过的文档块的当前标签(看得见的话)。
    /// ⌘S、⌘F、⌘G、跳到定义、文件历史栏都按它。
    pub fn current_doc(&self) -> Option<(PaneId, &DocItem)> {
        let at = |id: PaneId| match self.group(id)?.active_tab()? {
            PaneTab::Doc(d) if self.visible(id) => Some((id, d)),
            _ => None,
        };
        at(self.focused).or_else(|| self.doc_pane.and_then(at))
    }

    /// 焦点块的当前标签。
    pub fn focused_tab(&self) -> Option<&PaneTab> {
        self.group(self.focused)?.active_tab()
    }

    /// 焦点在文档上(它是焦点块的当前标签)?
    pub fn doc_focused(&self) -> bool {
        self.focused_tab().is_some_and(|t| t.is_doc())
    }

    /// 记下最近用过的文档块:焦点块的当前标签是文档就是它;记着的那块没了 / 里面没文档了就忘掉。
    fn touch(&mut self) {
        if self.doc_focused() {
            self.doc_pane = Some(self.focused);
        } else if self.doc_pane.is_some_and(|p| !self.group(p).is_some_and(|g| g.has_doc())) {
            self.doc_pane = None;
        }
    }

    /// 打开一份文档,返回它在哪一块(焦点给它)。
    /// - 「未提交改动」「某一轮详情」全局只有一个:已经开着就翻到眼前;
    /// - 焦点块里已经有这个文件:翻到它;
    /// - 焦点块是文档块(当前标签是文档)就作为新标签加进去,否则加进最近用过的文档块;
    /// - 都没有:别的块里开着这个文件就翻到那里,否则把焦点块往右分出一块(原来那块占 `ratio`)——
    ///   `room` 为假(主区域太窄)或已经 4 块时,作为标签加进焦点块。
    pub fn open_doc(&mut self, item: DocItem, ratio: f32, room: bool) -> PaneId {
        self.last_doc = Some(item.clone());
        let tab = PaneTab::Doc(item);
        let target = if self.has(self.focused) { self.focused } else { self.leaves()[0].0 };
        let reveal = |l: &mut Self, id: PaneId, ix: usize| {
            l.select(id, ix);
            l.unmax_for(id);
            id
        };
        if tab.unique() {
            if let Some((id, ix)) = self.find(&tab) {
                return reveal(self, id, ix);
            }
        } else if let Some(ix) = self.find_in(target, &tab) {
            return reveal(self, target, ix);
        }
        let doc_pane = if self.doc_focused() {
            Some(target)
        } else {
            self.doc_pane.filter(|p| self.group(*p).is_some_and(|g| g.has_doc()))
        };
        if let Some(p) = doc_pane {
            if let Some(ix) = self.find_in(p, &tab) {
                return reveal(self, p, ix);
            }
            self.group_mut(p).expect("has").push(tab);
            self.focused = p;
            self.unmax_for(p);
            self.touch();
            return p;
        }
        if let Some((id, ix)) = self.find(&tab) {
            return reveal(self, id, ix);
        }
        // 焦点块是空的(开始页):直接放进去
        let empty = self.group(target).is_some_and(|g| g.tabs.is_empty());
        let id = if !empty && room && self.count() < MAX_PANES {
            self.split(target, Side::Right, vec![tab.clone()], ratio).unwrap_or(target)
        } else {
            target
        };
        if id == target {
            if let Some(g) = self.group_mut(target) {
                g.push(tab);
            }
        }
        self.focused = id;
        self.unmax_for(id);
        self.touch();
        id
    }

    /// 关掉所有这份文档的标签(某一轮详情:右面板里已经没选中那一轮了)。块空了就收起。
    pub fn close_item(&mut self, item: &DocItem) -> bool {
        let tab = PaneTab::Doc(item.clone());
        let mut any = false;
        while let Some((id, ix)) = self.find(&tab) {
            self.close_tab(id, ix);
            any = true;
        }
        any
    }

    /// 文件改了名 / 挪了位置:标签里的路径跟着换(`map` 给出新路径,None = 不相干)。返回有没有换。
    /// 同一块里换完撞上一个已经开着的同名标签就去掉这一个(一块里同一个文件只有一个标签)。
    pub fn rename_files(&mut self, map: impl Fn(&str) -> Option<String>) -> bool {
        let mut any = false;
        let mut groups = Vec::new();
        self.root.groups_mut(&mut groups);
        for g in groups {
            let mut i = 0;
            while i < g.tabs.len() {
                if let Some(new) = g.tabs[i].file().and_then(&map) {
                    any = true;
                    let tab = PaneTab::Doc(DocItem::File { rel: new });
                    if g.position(&tab).is_some_and(|j| j != i) {
                        g.remove(i);
                        continue;
                    }
                    g.tabs[i] = tab;
                }
                i += 1;
            }
        }
        if let Some(DocItem::File { rel }) = &mut self.last_doc {
            if let Some(new) = map(rel) {
                *rel = new;
            }
        }
        any
    }

    /// 关掉所有 `pred` 认的文件标签(文件被删了)。块空了就收起。
    pub fn close_files(&mut self, pred: impl Fn(&str) -> bool) -> bool {
        let items: Vec<DocItem> = self
            .docs()
            .into_iter()
            .filter(|(_, d)| matches!(d, DocItem::File { rel } if pred(rel)))
            .map(|(_, d)| d.clone())
            .collect();
        let mut any = false;
        for d in items {
            any |= self.close_item(&d);
        }
        if matches!(&self.last_doc, Some(DocItem::File { rel }) if pred(rel)) {
            self.last_doc = None;
        }
        any
    }

    /// 关掉某块的第 `ix` 个标签;块空了就收起。返回关掉的标签。
    pub fn close_tab(&mut self, pane: PaneId, ix: usize) -> Option<PaneTab> {
        let g = self.group_mut(pane)?;
        if ix >= g.tabs.len() {
            return None;
        }
        let t = g.remove(ix);
        let empty = g.tabs.is_empty();
        if let PaneTab::Doc(d) = &t {
            self.last_doc = Some(d.clone());
        }
        if empty {
            self.close_pane(pane);
        }
        self.touch();
        Some(t)
    }

    /// 右键「关闭其他文件 / 关闭所有文件」:关掉某块里的文档标签(`keep` 那个除外),终端一个不动 ——
    /// 批量关终端会一下断掉几个正在跑的会话。留下的 `keep` 成为当前标签;块空了就收起。返回关掉了几个。
    pub fn close_docs(&mut self, pane: PaneId, keep: Option<&PaneTab>) -> usize {
        let Some(g) = self.group(pane) else { return 0 };
        let doomed: Vec<usize> = g.tabs.iter().enumerate().filter(|(_, t)| t.is_doc() && Some(*t) != keep).map(|(i, _)| i).collect();
        for &ix in doomed.iter().rev() {
            self.close_tab(pane, ix);
        }
        if let Some(k) = keep {
            if let Some(g) = self.group_mut(pane) {
                if let Some(ix) = g.position(k) {
                    g.active = ix;
                }
            }
        }
        doomed.len()
    }

    /// 某块里能被「关闭其他文件 / 关闭所有文件」关掉的文档标签有几个(`keep` 除外)。菜单据此置灰。
    pub fn closable_docs(&self, pane: PaneId, keep: Option<&PaneTab>) -> usize {
        self.group(pane).map_or(0, |g| g.tabs.iter().filter(|t| t.is_doc() && Some(*t) != keep).count())
    }

    /// 新终端放进焦点块(成为当前标签)。已经在了就只翻到眼前。
    pub fn add_term(&mut self, id: &str) {
        let tab = PaneTab::Term(id.to_string());
        if let Some((p, ix)) = self.find(&tab) {
            if let Some(g) = self.group_mut(p) {
                g.active = ix;
            }
            return;
        }
        let target = if self.has(self.focused) { self.focused } else { self.leaves()[0].0 };
        if let Some(g) = self.group_mut(target) {
            g.push(tab);
        }
        self.touch();
    }

    /// 「重启当前」:新终端顶替旧的位置。
    pub fn replace_term(&mut self, old: &str, new: &str) -> bool {
        let Some((p, ix)) = self.find(&PaneTab::Term(old.to_string())) else { return false };
        if let Some(g) = self.group_mut(p) {
            g.tabs[ix] = PaneTab::Term(new.to_string());
        }
        if self.synced_term.as_deref() == Some(old) {
            self.synced_term = Some(new.to_string());
        }
        true
    }

    /// 和 `WtTerminals` 对齐:已经没有的终端从块里去掉(块空了就收起),块里还没有的加进焦点块。
    /// 有变化返回 true。
    pub fn reconcile(&mut self, live: &[String]) -> bool {
        let mut changed = false;
        loop {
            let stale = self.leaves().into_iter().find_map(|(p, g)| {
                g.tabs.iter().position(|t| matches!(t, PaneTab::Term(id) if !live.contains(id))).map(|ix| (p, ix))
            });
            let Some((p, ix)) = stale else { break };
            self.close_tab(p, ix);
            changed = true;
        }
        for id in live {
            if self.find(&PaneTab::Term(id.clone())).is_none() {
                self.add_term(id);
                changed = true;
            }
        }
        if self.maximized.is_some_and(|m| !self.has(m)) {
            self.maximized = None;
        }
        changed
    }

    /// 把块 `target` 往 `side` 那边分出一块放 `tabs`;原来那块占 `ratio`。已经 4 块了返回 None。
    pub fn split(&mut self, target: PaneId, side: Side, tabs: Vec<PaneTab>, ratio: f32) -> Option<PaneId> {
        if self.count() >= MAX_PANES || !self.has(target) {
            return None;
        }
        let new_id = self.alloc();
        let split_id = self.alloc();
        let leaf = self.root.leaf_mut(target)?;
        let old = std::mem::replace(leaf, PaneNode::Leaf { id: target, group: Group::default() });
        let new = PaneNode::Leaf { id: new_id, group: Group::of(tabs) };
        let ratio = ratio.clamp(0.05, 0.95);
        *leaf = if side.first() {
            PaneNode::Split { id: split_id, axis: side.axis(), ratio: 1. - ratio, a: Box::new(new), b: Box::new(old) }
        } else {
            PaneNode::Split { id: split_id, axis: side.axis(), ratio, a: Box::new(old), b: Box::new(new) }
        };
        self.maximized = None;
        Some(new_id)
    }

    /// ⌘\ / ⌘⇧\:
    /// - 焦点块的当前标签是文件:新块里再开一份同一个文件(VSCode 的拆分编辑器);
    /// - 否则焦点块有好几个标签就把当前标签挪到新分出来的那块;只有一个就分出一块空的。
    pub fn split_focused(&mut self, side: Side) -> SplitResult {
        let target = self.focused;
        let Some(g) = self.group(target) else { return SplitResult::Nothing };
        if g.tabs.is_empty() {
            return SplitResult::Nothing;
        }
        if self.count() >= MAX_PANES {
            return SplitResult::Full;
        }
        let cur = g.active_tab().cloned();
        if let Some(tab) = cur.filter(|t| !t.unique()) {
            let id = self.split(target, side, vec![tab], 0.5).expect("room checked");
            self.focused = id;
            self.touch();
            return SplitResult::Copied(id);
        }
        if g.tabs.len() > 1 {
            let ix = g.active.min(g.tabs.len() - 1);
            let tab = self.group_mut(target).map(|g| g.remove(ix)).expect("group");
            let id = self.split(target, side, vec![tab], 0.5).expect("room checked");
            self.focused = id;
            self.touch();
            return SplitResult::Moved(id);
        }
        // 已经有一块空的:不再多分一块,焦点过去
        if let Some((id, _)) = self.leaves().into_iter().find(|(_, g)| g.tabs.is_empty()) {
            self.focused = id;
            self.touch();
            return SplitResult::Empty(id);
        }
        let id = self.split(target, side, Vec::new(), 0.5).expect("room checked");
        self.focused = id;
        self.touch();
        SplitResult::Empty(id)
    }

    /// 拖放:把标签 `tab` 放到块 `target` 的 `zone`。`from` 是它原来在哪一块(从文件树 / 改动列表拖进来的文件是 None,
    /// 等于新开;终端、未提交改动、某一轮详情全局唯一,不给也按它现在的位置算)。原来那块空了就收起。
    /// 落点那块已经有同一个文件:不再多一个标签,翻到它。焦点给落点那块。返回有没有动。
    pub fn drop_tab(&mut self, tab: PaneTab, from: Option<PaneId>, target: PaneId, zone: Zone) -> bool {
        if !self.has(target) {
            return false;
        }
        let src = if tab.unique() { self.find(&tab) } else { from.and_then(|p| self.find_in(p, &tab).map(|ix| (p, ix))) };
        if let PaneTab::Doc(d) = &tab {
            self.last_doc = Some(d.clone());
        }
        // 已经 4 块:边缘放不下了,当成放进这一块(除非源块会因此收起,块数不变)
        let src_closes = src.is_some_and(|(p, _)| p != target && self.group(p).is_some_and(|g| g.tabs.len() == 1));
        let zone = match zone {
            Zone::Edge(_) if self.count() >= MAX_PANES && !src_closes => Zone::Center,
            z => z,
        };
        match (src, zone) {
            // 同一块里
            (Some((p, ix)), _) if p == target => {
                let g = self.group_mut(p).expect("has");
                match zone {
                    Zone::Center => g.active = ix,
                    Zone::At(to) => {
                        g.remove(ix);
                        g.insert(to, tab);
                    }
                    Zone::Edge(side) => {
                        // 只有它自己:没法和自己分
                        if g.tabs.len() == 1 {
                            return false;
                        }
                        g.remove(ix);
                        match self.split(p, side, vec![tab], 0.5) {
                            Some(id) => self.focused = id,
                            None => return false,
                        }
                        self.touch();
                        return true;
                    }
                }
                self.focused = p;
            }
            _ => {
                if let Some((p, ix)) = src {
                    // 从原来那块拿走(空了就收起 —— target 不是它,还在)
                    let g = self.group_mut(p).expect("has");
                    g.remove(ix);
                    if g.tabs.is_empty() {
                        self.close_pane(p);
                    }
                }
                // 落点那块已经有同一个文件:翻到它(拖到标签条上就挪到那个位置)
                let existing = self.find_in(target, &tab);
                match (zone, existing) {
                    (Zone::Center, Some(ix)) => self.group_mut(target).expect("has").active = ix,
                    (Zone::At(to), Some(ix)) => {
                        let g = self.group_mut(target).expect("has");
                        let t = g.remove(ix);
                        g.insert(to, t);
                    }
                    (Zone::Center, None) => self.group_mut(target).expect("has").push(tab),
                    (Zone::At(to), None) => self.group_mut(target).expect("has").insert(to, tab),
                    (Zone::Edge(side), _) => {
                        // 落点那块是空的(开始页):直接放进去,不再分
                        if self.group(target).is_some_and(|g| g.tabs.is_empty()) {
                            self.group_mut(target).expect("has").push(tab);
                        } else {
                            match self.split(target, side, vec![tab.clone()], 0.5) {
                                Some(id) => {
                                    self.focused = id;
                                    self.maximized = None;
                                    self.touch();
                                    return true;
                                }
                                None => match self.find_in(target, &tab) {
                                    Some(ix) => self.group_mut(target).expect("has").active = ix,
                                    None => self.group_mut(target).expect("has").push(tab),
                                },
                            }
                        }
                    }
                }
                self.focused = target;
            }
        }
        self.maximized = None;
        self.touch();
        true
    }

    /// 切到某块的第 `ix` 个标签(焦点也给那块)。
    pub fn select(&mut self, pane: PaneId, ix: usize) {
        if let Some(g) = self.group_mut(pane) {
            if ix < g.tabs.len() {
                g.active = ix;
            }
            self.focused = pane;
            self.touch();
        }
    }

    /// 收起一块:里面的终端并到旁边那块(不结束进程),文档标签关掉;旁边那块撑满、拿到焦点
    /// (如果焦点原来在这块上)。只剩一块时收不了。
    pub fn close_pane(&mut self, id: PaneId) -> bool {
        let Some((group, next)) = self.root.remove_leaf(id) else { return false };
        for t in group.tabs {
            match t {
                PaneTab::Term(_) => {
                    if let Some(g) = self.group_mut(next) {
                        g.tabs.push(t);
                    }
                }
                PaneTab::Doc(d) => self.last_doc = Some(d),
            }
        }
        if self.focused == id || !self.has(self.focused) {
            self.focused = next;
        }
        if self.maximized.is_some_and(|m| m == id || !self.has(m)) {
            self.maximized = None;
        }
        self.touch();
        true
    }

    pub fn set_ratio(&mut self, split: PaneId, r: f32) {
        if let Some(PaneNode::Split { ratio, .. }) = self.root.split_mut(split) {
            *ratio = r.clamp(0.05, 0.95);
        }
    }

    pub fn focus(&mut self, id: PaneId) -> bool {
        let ok = self.has(id);
        if ok {
            self.focused = id;
            self.touch();
        }
        ok
    }

    /// ⌘⌥ 方向键:焦点挪到那个方向上紧挨着的一块(和当前块在另一个方向上有重叠的里面最近的)。
    /// 那边没有块了就不动,返回 false。最大化时不动。
    pub fn focus_dir(&mut self, side: Side) -> bool {
        if self.maximized.is_some() {
            return false;
        }
        let rects = self.rects();
        let Some(cur) = rects.iter().find(|(id, _)| *id == self.focused).map(|(_, r)| *r) else { return false };
        const EPS: f32 = 1e-4;
        let mut best: Option<(f32, f32, PaneId)> = None; // (距离, -重叠, id)
        for (id, r) in &rects {
            if *id == self.focused {
                continue;
            }
            let (dist, overlap) = match side {
                Side::Left => (cur.x - (r.x + r.w), overlap(cur.y, cur.h, r.y, r.h)),
                Side::Right => (r.x - (cur.x + cur.w), overlap(cur.y, cur.h, r.y, r.h)),
                Side::Top => (cur.y - (r.y + r.h), overlap(cur.x, cur.w, r.x, r.w)),
                Side::Bottom => (r.y - (cur.y + cur.h), overlap(cur.x, cur.w, r.x, r.w)),
            };
            if dist < -EPS || overlap <= EPS {
                continue;
            }
            let key = (dist, -overlap, *id);
            if best.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
                best = Some(key);
            }
        }
        match best {
            Some((_, _, id)) => {
                self.focused = id;
                self.touch();
                true
            }
            None => false,
        }
    }

    /// ⌘⇧↩:最大化焦点块 / 还原。只有一块时不用最大化,返回 false。
    pub fn toggle_max(&mut self) -> bool {
        if self.maximized.take().is_some() {
            return true;
        }
        if self.count() < 2 {
            return false;
        }
        self.maximized = Some(self.focused);
        true
    }

    /// 某块被最大化藏起来了:打开 / 翻到它时先还原。
    fn unmax_for(&mut self, id: PaneId) {
        if self.maximized.is_some_and(|m| m != id) {
            self.maximized = None;
        }
    }

    /// 重启后恢复用:终端是进程,重启就没了 —— 去掉终端标签(要接回的 `keep` 留着位置,接回后换成新标记);
    /// 空了的块里只留第一块(显示开始页),其余收起(免得一屏空的开始页)。
    #[cfg(test)]
    pub fn restored(self) -> Self {
        self.restored_keeping(&Default::default())
    }

    pub fn restored_keeping(mut self, keep: &std::collections::HashSet<String>) -> Self {
        let mut kept_empty = false;
        for id in self.leaves().into_iter().map(|(id, _)| id).collect::<Vec<_>>() {
            let Some(g) = self.group_mut(id) else { continue };
            g.tabs.retain(|t| match t {
                PaneTab::Term(id) => keep.contains(id),
                PaneTab::Doc(_) => true,
            });
            g.active = g.active.min(g.tabs.len().saturating_sub(1));
            if g.tabs.is_empty() {
                if kept_empty {
                    self.close_pane(id);
                } else {
                    kept_empty = true;
                }
            }
        }
        // 全局唯一的(未提交改动、某一轮详情)多于一个、同一块里同一个文件两个(旧数据 / 手改坏了):只留第一个
        let mut seen: Vec<PaneTab> = Vec::new();
        for id in self.leaves().into_iter().map(|(id, _)| id).collect::<Vec<_>>() {
            let Some(g) = self.group_mut(id) else { continue };
            let mut here: Vec<PaneTab> = Vec::new();
            g.tabs.retain(|t| {
                let dup = if t.unique() { seen.contains(t) } else { here.contains(t) };
                if t.unique() {
                    seen.push(t.clone());
                }
                here.push(t.clone());
                !dup
            });
            g.active = g.active.min(g.tabs.len().saturating_sub(1));
        }
        self.next_id = self.next_id.max(self.root.max_id() + 1);
        if !self.has(self.focused) {
            self.focused = self.leaves()[0].0;
        }
        self.maximized = None;
        self.synced_term = None;
        if self.doc_pane.is_some_and(|p| !self.group(p).is_some_and(|g| g.has_doc())) {
            self.doc_pane = None;
        }
        self
    }
}

fn overlap(a: f32, alen: f32, b: f32, blen: f32) -> f32 {
    ((a + alen).min(b + blen) - a.max(b)).max(0.)
}

/// 两块都放得下最小宽度吗(放不下时只画焦点那块)。
pub(crate) fn fits(total: f32, min_a: f32, min_b: f32) -> bool {
    total >= min_a + min_b
}

/// 把比例夹在「两边都不小于最小宽度」的范围里。放不下时原样返回(比例留着等窗口变宽)。
pub(crate) fn clamp_ratio(r: f32, total: f32, min_a: f32, min_b: f32) -> f32 {
    if !fits(total, min_a, min_b) || total <= 0. {
        return r.clamp(0.05, 0.95);
    }
    r.clamp(min_a / total, 1. - min_b / total)
}

pub(crate) fn ratio_from_permille(v: Option<i64>) -> f32 {
    match v {
        Some(v) if (50..=950).contains(&v) => v as f32 / 1000.,
        _ => DEFAULT_RATIO,
    }
}

/// 最多记多少条 worktree 的布局。
pub(crate) const MAX_SAVED: usize = 50;

/// 按 worktree 记的布局 → JSON(`{ "<worktree 绝对路径>": <布局> }`)。
pub(crate) fn save_all<'a>(all: impl Iterator<Item = (&'a std::path::Path, &'a PaneLayout)>) -> serde_json::Value {
    let mut m = serde_json::Map::new();
    for (wt, l) in all.take(MAX_SAVED) {
        // 只有一块、没文档:等于没分过,不记
        if !l.is_split() && l.docs().is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::to_value(l) {
            m.insert(wt.to_string_lossy().into_owned(), v);
        }
    }
    serde_json::Value::Object(m)
}

/// 读回来:坏的条目跳过,每条都按 [`PaneLayout::restored`] 收拾(终端去掉),`keep` 为假的 worktree(已经不在了)丢掉。
pub(crate) fn load_all(
    v: &serde_json::Value,
    keep: impl Fn(&std::path::Path) -> bool,
    restoring: &std::collections::HashSet<String>,
) -> std::collections::HashMap<std::path::PathBuf, PaneLayout> {
    let mut out = std::collections::HashMap::new();
    let Some(m) = v.as_object() else { return out };
    for (k, v) in m.iter().take(MAX_SAVED) {
        let p = std::path::PathBuf::from(k);
        if !keep(&p) {
            continue;
        }
        if let Ok(l) = serde_json::from_value::<PaneLayout>(v.clone()) {
            out.insert(p, l.restored_keeping(restoring));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rel: &str) -> DocItem {
        DocItem::File { rel: rel.into() }
    }
    fn term(id: &str) -> PaneTab {
        PaneTab::Term(id.into())
    }
    /// 一块里有终端 `t1` 的布局
    fn with_term() -> PaneLayout {
        let mut l = PaneLayout::single();
        l.add_term("t1");
        l
    }
    fn tabs_of(l: &PaneLayout) -> Vec<Vec<PaneTab>> {
        l.leaves().into_iter().map(|(_, g)| g.tabs.clone()).collect()
    }

    #[test]
    fn 关闭其他文件_留下右键那个_终端不动() {
        let mut l = with_term();
        let p = l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        l.add_term("t2"); // 焦点在文档块:终端也进这一块,和文件混在一起
        for f in ["b.rs", "c.rs"] {
            l.open_doc(file(f), DEFAULT_RATIO, true);
        }
        assert!(l.group(p).unwrap().tabs.contains(&term("t2")));
        let keep = PaneTab::Doc(file("b.rs"));
        assert_eq!(l.closable_docs(p, Some(&keep)), 2);
        assert_eq!(l.close_docs(p, Some(&keep)), 2);
        let g = l.group(p).unwrap();
        assert!(g.tabs.iter().all(|t| !t.is_doc() || *t == keep));
        assert_eq!(g.tabs[g.active], keep);
        assert!(g.tabs.contains(&term("t2")));
        assert!(l.find(&term("t1")).is_some());
        assert_eq!(l.closable_docs(p, Some(&keep)), 0);
    }

    #[test]
    fn 关闭所有文件_只剩文件的块收起_终端还在() {
        let mut l = with_term();
        let d = l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        l.open_doc(file("b.rs"), DEFAULT_RATIO, true);
        assert_eq!(l.count(), 2);
        assert_eq!(l.close_docs(d, None), 2);
        assert_eq!(l.count(), 1);
        assert_eq!(tabs_of(&l), vec![vec![term("t1")]]);
    }

    #[test]
    fn 打开文档_终端留在左边_文档在右边() {
        let mut l = with_term();
        assert!(!l.is_split());
        let id = l.open_doc(file("README.md"), DEFAULT_RATIO, true);
        assert!(l.is_split());
        assert_eq!(tabs_of(&l), vec![vec![term("t1")], vec![PaneTab::Doc(file("README.md"))]]);
        assert_eq!(l.focused, id);
        assert!(l.doc_focused());
        assert_eq!(l.current_doc().map(|(p, _)| p), Some(id));
        assert_eq!(l.doc_pane, Some(id));
    }

    #[test]
    fn 焦点在终端时打开到最近用过的文档块_作为新标签() {
        let mut l = with_term();
        let a = l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        l.focus(l.leaves()[0].0);
        let b = l.open_doc(DocItem::Changes, DEFAULT_RATIO, true);
        assert_eq!(a, b);
        assert_eq!(l.count(), 2);
        assert_eq!(tabs_of(&l), vec![vec![term("t1")], vec![PaneTab::Doc(file("a.rs")), PaneTab::Doc(DocItem::Changes)]]);
        assert!(l.doc_focused());
        // 再开一个文件:还是进这一块,不再多分
        l.focus(l.leaves()[0].0);
        l.open_doc(file("b.rs"), DEFAULT_RATIO, true);
        assert_eq!(l.count(), 2);
        assert_eq!(l.group(a).unwrap().tabs.len(), 3);
        // 已经开着的文件:翻到它,不重复加
        l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        assert_eq!(l.group(a).unwrap().tabs.len(), 3);
        assert_eq!(l.current_doc().map(|(_, d)| d.clone()), Some(file("a.rs")));
        // 未提交改动全局只有一个:翻到它
        l.open_doc(DocItem::Changes, DEFAULT_RATIO, true);
        assert_eq!(l.docs().iter().filter(|(_, d)| **d == DocItem::Changes).count(), 1);
    }

    #[test]
    fn 焦点在文档块上_文件开进焦点块() {
        // [t1] [a] [b]:焦点在 b 那块,打开 c 进 b 那块
        let mut l = with_term();
        l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        let SplitResult::Copied(p3) = l.split_focused(Side::Right) else { panic!() };
        l.open_doc(file("c.rs"), DEFAULT_RATIO, true);
        assert_eq!(l.group(p3).unwrap().tabs, vec![PaneTab::Doc(file("a.rs")), PaneTab::Doc(file("c.rs"))]);
        assert_eq!(l.focused, p3);
    }

    #[test]
    fn 太窄或已满时文档作为标签加进焦点块() {
        let mut l = with_term();
        l.open_doc(file("a.rs"), DEFAULT_RATIO, false);
        assert_eq!(l.count(), 1);
        assert_eq!(tabs_of(&l), vec![vec![term("t1"), PaneTab::Doc(file("a.rs"))]]);
        // 空的开始页块:直接放进去
        let mut l = PaneLayout::single();
        l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        assert_eq!(l.count(), 1);
    }

    #[test]
    fn 关文档_块空了收起_终端撑满_记住上一份() {
        let mut l = with_term();
        l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        let (p, ix) = l.find(&PaneTab::Doc(file("a.rs"))).unwrap();
        assert!(l.close_tab(p, ix).is_some());
        assert!(!l.is_split());
        assert_eq!(tabs_of(&l), vec![vec![term("t1")]]);
        assert_eq!(l.last_doc, Some(file("a.rs")));
        assert_eq!(l.doc_pane, None);
        assert!(!l.close_item(&file("a.rs")));
        // 只剩一块时收不了
        assert!(!l.close_pane(l.focused));
    }

    #[test]
    fn 往下分_上下两块() {
        let mut l = with_term();
        l.add_term("t2");
        assert_eq!(l.split_focused(Side::Bottom), SplitResult::Moved(l.focused));
        let rects = l.rects();
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].1, Rect { x: 0., y: 0., w: 1., h: 0.5 });
        assert_eq!(rects[1].1, Rect { x: 0., y: 0.5, w: 1., h: 0.5 });
        assert_eq!(tabs_of(&l), vec![vec![term("t1")], vec![term("t2")]]);
    }

    #[test]
    fn 只有一个标签时拆分出空块_已有空块就不再多分() {
        let mut l = with_term();
        let r = l.split_focused(Side::Right);
        let SplitResult::Empty(id) = r else { panic!("{r:?}") };
        assert_eq!(l.focused, id);
        assert_eq!(l.count(), 2);
        l.focus(l.leaves()[0].0);
        assert_eq!(l.split_focused(Side::Bottom), SplitResult::Empty(id));
        assert_eq!(l.count(), 2);
        // 空块里拆不了
        assert_eq!(l.split_focused(Side::Right), SplitResult::Nothing);
    }

    #[test]
    fn 最多四块() {
        let mut l = with_term();
        for t in ["t2", "t3", "t4", "t5"] {
            l.add_term(t);
        }
        assert!(matches!(l.split_focused(Side::Right), SplitResult::Moved(_)));
        l.focus(l.leaves()[0].0);
        assert!(matches!(l.split_focused(Side::Bottom), SplitResult::Moved(_)));
        l.focus(l.leaves()[0].0);
        assert!(matches!(l.split_focused(Side::Right), SplitResult::Moved(_)));
        assert_eq!(l.count(), 4);
        l.focus(l.leaves()[0].0);
        assert_eq!(l.split_focused(Side::Right), SplitResult::Full);
        // 拖到边缘也不再多分:当成放进那一块
        let target = l.leaves()[3].0;
        let before = l.count();
        assert!(l.drop_tab(term("t1"), None, target, Zone::Edge(Side::Left)));
        assert_eq!(l.count(), before);
        assert!(l.group(target).unwrap().tabs.contains(&term("t1")));
        // 文档也一样
        l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        assert_eq!(l.count(), 4);
    }

    #[test]
    fn 拖到边缘_新分一块_源块空了收起() {
        let mut l = with_term();
        l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        let (left, right) = (l.leaves()[0].0, l.leaves()[1].0);
        // 文档拖到终端块的下边缘:右边那块空了收起,左边上下分
        assert!(l.drop_tab(PaneTab::Doc(file("a.rs")), Some(right), left, Zone::Edge(Side::Bottom)));
        assert_eq!(l.count(), 2);
        assert!(l.group(right).is_none());
        let rects = l.rects();
        assert_eq!(rects[1].1.y, 0.5);
        assert_eq!(tabs_of(&l), vec![vec![term("t1")], vec![PaneTab::Doc(file("a.rs"))]]);
        assert!(l.doc_focused());
    }

    #[test]
    fn 拖到中间_并进那块的标签组() {
        let mut l = with_term();
        l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        let right = l.leaves()[1].0;
        assert!(l.drop_tab(term("t1"), None, right, Zone::Center));
        assert_eq!(l.count(), 1);
        assert_eq!(tabs_of(&l), vec![vec![PaneTab::Doc(file("a.rs")), term("t1")]]);
        assert_eq!(l.focused_tab(), Some(&term("t1")));
    }

    #[test]
    fn 交换位置_拖到对面的边缘() {
        let mut l = with_term();
        l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        let right = l.leaves()[1].0;
        // 终端拖到文档块的右边缘 = 两块换了位置
        assert!(l.drop_tab(term("t1"), None, right, Zone::Edge(Side::Right)));
        assert_eq!(tabs_of(&l), vec![vec![PaneTab::Doc(file("a.rs"))], vec![term("t1")]]);
    }

    #[test]
    fn 从文件树拖进来_是新开_不动别处开着的文件() {
        let mut l = with_term();
        l.add_term("t2");
        l.split_focused(Side::Right); // [t1] [t2]
        l.focus(l.leaves()[0].0);
        l.open_doc(file("a.rs"), DEFAULT_RATIO, false); // [t1, a] [t2]
        let right = l.leaves()[1].0;
        assert!(l.drop_tab(PaneTab::Doc(file("b.rs")), None, right, Zone::Center));
        assert_eq!(tabs_of(&l), vec![vec![term("t1"), PaneTab::Doc(file("a.rs"))], vec![term("t2"), PaneTab::Doc(file("b.rs"))]]);
        // 拖到只开着一个文件的那块的右边缘:右边新开一块放它(VSCode 的行为),两个文件并排
        let mut l = with_term();
        let d = l.open_doc(file("a.png"), DEFAULT_RATIO, true);
        assert!(l.drop_tab(PaneTab::Doc(file("b.svg")), None, d, Zone::Edge(Side::Right)));
        assert_eq!(l.count(), 3);
        assert_eq!(tabs_of(&l), vec![vec![term("t1")], vec![PaneTab::Doc(file("a.png"))], vec![PaneTab::Doc(file("b.svg"))]]);
        assert_eq!(l.current_doc().map(|(_, d)| d.clone()), Some(file("b.svg")));
        // 同一个文件拖到它自己那块的边缘:等于拆分,两块各一份
        let mut l = with_term();
        let d = l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        assert!(l.drop_tab(PaneTab::Doc(file("a.rs")), None, d, Zone::Edge(Side::Bottom)));
        assert_eq!(l.docs().len(), 2);
        // 新文件拖到空的开始页块:直接放进去
        let mut l = PaneLayout::single();
        assert!(l.drop_tab(PaneTab::Doc(file("a.rs")), None, 0, Zone::Edge(Side::Right)));
        assert_eq!(l.count(), 1);
    }

    #[test]
    fn 拖文件标签_挪过去_落点已有同一个文件就并成一个() {
        let mut l = with_term();
        let d = l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        l.open_doc(file("b.rs"), DEFAULT_RATIO, true); // [t1] [a, b]
        // b 拖到右边缘:挪出去成一块
        assert!(l.drop_tab(PaneTab::Doc(file("b.rs")), Some(d), d, Zone::Edge(Side::Right)));
        assert_eq!(tabs_of(&l), vec![vec![term("t1")], vec![PaneTab::Doc(file("a.rs"))], vec![PaneTab::Doc(file("b.rs"))]]);
        let right = l.leaves()[2].0;
        // a 拖进右块:左边那块空了收起
        assert!(l.drop_tab(PaneTab::Doc(file("a.rs")), Some(d), right, Zone::Center));
        assert_eq!(tabs_of(&l), vec![vec![term("t1")], vec![PaneTab::Doc(file("b.rs")), PaneTab::Doc(file("a.rs"))]]);
        // 拆一份 a 到下面,再把下面那份拖回去:并成一个
        let SplitResult::Copied(low) = l.split_focused(Side::Bottom) else { panic!() };
        assert_eq!(l.docs().len(), 3);
        assert!(l.drop_tab(PaneTab::Doc(file("a.rs")), Some(low), right, Zone::Center));
        assert_eq!(tabs_of(&l), vec![vec![term("t1")], vec![PaneTab::Doc(file("b.rs")), PaneTab::Doc(file("a.rs"))]]);
        assert_eq!(l.focused_tab(), Some(&PaneTab::Doc(file("a.rs"))));
        // 只有它一个的块拖到自己的边缘:不动
        let mut l = with_term();
        let d = l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        let before = l.clone();
        assert!(!l.drop_tab(PaneTab::Doc(file("a.rs")), Some(d), d, Zone::Edge(Side::Bottom)));
        assert_eq!(l, before);
    }

    #[test]
    fn 拆分文件_新块里同一个文件_两块各一个标签() {
        let mut l = with_term();
        let d = l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        l.open_doc(file("b.rs"), DEFAULT_RATIO, true); // [t1] [a, b]
        let SplitResult::Copied(n) = l.split_focused(Side::Right) else { panic!() };
        // 原来那块不变,新块里只有当前那个文件
        assert_eq!(l.group(d).unwrap().tabs, vec![PaneTab::Doc(file("a.rs")), PaneTab::Doc(file("b.rs"))]);
        assert_eq!(l.group(n).unwrap().tabs, vec![PaneTab::Doc(file("b.rs"))]);
        assert_eq!(l.focused, n);
        assert_eq!(l.find_in(d, &PaneTab::Doc(file("b.rs"))), Some(1));
        // 关掉其中一份,另一份还在
        l.close_pane(n);
        assert_eq!(l.find(&PaneTab::Doc(file("b.rs"))), Some((d, 1)));
        // 未提交改动不能拆成两份:只有一个标签时分出空块
        let mut l = with_term();
        let c = l.open_doc(DocItem::Changes, DEFAULT_RATIO, true);
        assert!(matches!(l.split_focused(Side::Right), SplitResult::Empty(_)));
        assert_eq!(l.docs().len(), 1);
        let _ = c;
    }

    #[test]
    fn 标签条上排序() {
        let mut l = with_term();
        l.add_term("t2");
        l.add_term("t3");
        let p = l.focused;
        assert!(l.drop_tab(term("t3"), None, p, Zone::At(0)));
        assert_eq!(tabs_of(&l), vec![vec![term("t3"), term("t1"), term("t2")]]);
        assert_eq!(l.focused_tab(), Some(&term("t3")));
    }

    #[test]
    fn 收起一块_终端并到旁边_文档关掉() {
        let mut l = with_term();
        l.add_term("t2");
        l.split_focused(Side::Right); // [t1] [t2]
        let right = l.focused;
        l.open_doc(file("a.rs"), DEFAULT_RATIO, false); // [t1] [t2, a]
        assert!(l.close_pane(right));
        assert_eq!(tabs_of(&l), vec![vec![term("t1"), term("t2")]]);
        assert_eq!(l.last_doc, Some(file("a.rs")));
        assert_eq!(l.focused, l.leaves()[0].0);
    }

    #[test]
    fn 终端没了从块里去掉_新的加进焦点块() {
        let mut l = with_term();
        l.add_term("t2");
        l.split_focused(Side::Right); // [t1] [t2]
        assert!(l.reconcile(&["t1".into(), "t3".into()]));
        // t2 没了 → 右块空了收起;t3 加进焦点块(焦点跟着到了左块)
        assert_eq!(tabs_of(&l), vec![vec![term("t1"), term("t3")]]);
        assert!(!l.reconcile(&["t1".into(), "t3".into()]));
        assert!(l.replace_term("t3", "t4"));
        assert_eq!(tabs_of(&l), vec![vec![term("t1"), term("t4")]]);
    }

    #[test]
    fn 焦点按方向切_到头不动() {
        // ┌────┬────┐
        // │ t1 │ t2 │
        // │    ├────┤
        // │    │ t3 │
        // └────┴────┘
        let mut l = with_term();
        l.add_term("t2");
        l.add_term("t3");
        l.select(l.focused, 1);
        l.split_focused(Side::Right); // [t1, t3] [t2]
        let first = l.leaves()[0].0;
        l.select(first, 1);
        l.split_focused(Side::Right); // [t1] [t3] [t2]
        // 把 t3 挪到 t2 下面
        let t2 = l.find(&term("t2")).unwrap().0;
        l.drop_tab(term("t3"), None, t2, Zone::Edge(Side::Bottom));
        let (p1, p2, p3) = (l.find(&term("t1")).unwrap().0, l.find(&term("t2")).unwrap().0, l.find(&term("t3")).unwrap().0);
        assert_eq!(l.count(), 3);
        l.focus(p1);
        assert!(!l.focus_dir(Side::Left));
        assert!(l.focus_dir(Side::Right));
        assert_eq!(l.focused, p2);
        assert!(l.focus_dir(Side::Bottom));
        assert_eq!(l.focused, p3);
        assert!(!l.focus_dir(Side::Bottom));
        assert!(l.focus_dir(Side::Left));
        assert_eq!(l.focused, p1);
    }

    #[test]
    fn 最大化是临时的_不改分法() {
        let mut l = with_term();
        l.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        let before = l.root.clone();
        assert!(l.toggle_max());
        assert_eq!(l.maximized, Some(l.focused));
        assert_eq!(l.root, before);
        assert!(!l.focus_dir(Side::Left));
        assert!(l.toggle_max());
        assert_eq!(l.maximized, None);
        // 一块时不用最大化
        let mut s = with_term();
        assert!(!s.toggle_max());
        // 最大化的不是文档块时文档看不见;打开文档自动还原
        l.focus(l.leaves()[0].0);
        l.toggle_max();
        assert!(l.current_doc().is_none());
        assert!(l.docs_shown().is_empty());
        l.open_doc(file("b.rs"), DEFAULT_RATIO, true);
        assert_eq!(l.maximized, None);
        assert!(l.current_doc().is_some());
    }

    #[test]
    fn 序列化来回_重启后终端去掉只留一块开始页() {
        let mut l = with_term();
        l.add_term("t2");
        l.split_focused(Side::Right); // [t1] [t2]
        l.focus(l.leaves()[0].0);
        l.open_doc(file("a.rs"), 0.6, true); // [t1] [a] [t2]
        let wt = std::path::PathBuf::from("/tmp/wt");
        let v = save_all([(wt.as_path(), &l)].into_iter());
        let s = serde_json::to_string(&v).unwrap();
        let back = load_all(&serde_json::from_str(&s).unwrap(), |_| true, &Default::default());
        let r = back.get(&wt).expect("restored");
        // 两块纯终端:第一块留着(开始页),第二块收起;文档还在原处
        assert_eq!(tabs_of(r), vec![vec![], vec![PaneTab::Doc(file("a.rs"))]]);
        assert!(r.focused == r.leaves()[0].0 || r.focused == r.leaves()[1].0);
        // 不在了的 worktree 丢掉
        assert!(load_all(&v, |_| false, &Default::default()).is_empty());
        // 多个文件、同一个文件开在两块:原样恢复;记得最近用过的文档块
        let mut m = with_term();
        let d = m.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        m.open_doc(file("b.md"), DEFAULT_RATIO, true);
        m.open_doc(DocItem::Changes, DEFAULT_RATIO, true);
        m.select(d, 0);
        let SplitResult::Copied(n) = m.split_focused(Side::Bottom) else { panic!() };
        let v2 = save_all([(wt.as_path(), &m)].into_iter());
        let back2 = load_all(&serde_json::from_str(&serde_json::to_string(&v2).unwrap()).unwrap(), |_| true, &Default::default());
        let r2 = back2.get(&wt).expect("restored");
        assert_eq!(
            tabs_of(r2),
            vec![
                vec![],
                vec![PaneTab::Doc(file("a.rs")), PaneTab::Doc(file("b.md")), PaneTab::Doc(DocItem::Changes)],
                vec![PaneTab::Doc(file("a.rs"))]
            ]
        );
        assert_eq!(r2.doc_pane, Some(n));
        // 坏了的旧数据:未提交改动两个、同一块里同一个文件两个 —— 各留第一个
        let mut bad = with_term();
        let d = bad.open_doc(file("a.rs"), DEFAULT_RATIO, true);
        bad.group_mut(d).unwrap().tabs.extend([PaneTab::Doc(file("a.rs")), PaneTab::Doc(DocItem::Changes), PaneTab::Doc(DocItem::Changes)]);
        let r3 = bad.restored();
        assert_eq!(tabs_of(&r3)[1], vec![PaneTab::Doc(file("a.rs")), PaneTab::Doc(DocItem::Changes)]);
        // 坏数据不 panic
        assert!(load_all(&serde_json::json!({"/x": {"root": 3}}), |_| true, &Default::default()).is_empty());
        // 没分过、没文档的不记
        let single = with_term();
        assert_eq!(save_all([(wt.as_path(), &single)].into_iter()), serde_json::json!({}));
        // 恢复后新分的块 id 不和旧的撞
        let mut r = r.clone();
        let ids: Vec<_> = r.leaves().into_iter().map(|(id, _)| id).collect();
        r.focus(ids[0]);
        r.add_term("t9");
        let SplitResult::Empty(n) = r.split_focused(Side::Right) else { panic!() };
        assert!(!ids.contains(&n));
    }

    #[test]
    fn 落点按位置分区() {
        assert_eq!(zone_at(0.1, 0.5), Zone::Edge(Side::Left));
        assert_eq!(zone_at(0.9, 0.5), Zone::Edge(Side::Right));
        assert_eq!(zone_at(0.5, 0.1), Zone::Edge(Side::Top));
        assert_eq!(zone_at(0.5, 0.95), Zone::Edge(Side::Bottom));
        assert_eq!(zone_at(0.5, 0.5), Zone::Center);
        // 角上:离哪条边近算哪边
        assert_eq!(zone_at(0.05, 0.2), Zone::Edge(Side::Left));
    }

    #[test]
    fn 比例夹在两边最小宽度之间() {
        assert!((clamp_ratio(0.1, 1000., TERM_MIN_W, DOC_MIN_W) - 0.32).abs() < 1e-6);
        assert!((clamp_ratio(0.9, 1000., TERM_MIN_W, DOC_MIN_W) - 0.72).abs() < 1e-6);
        assert!((clamp_ratio(0.5, 1000., TERM_MIN_W, DOC_MIN_W) - 0.5).abs() < 1e-6);
        assert!(!fits(500., TERM_MIN_W, DOC_MIN_W));
        assert!((clamp_ratio(0.55, 500., TERM_MIN_W, DOC_MIN_W) - 0.55).abs() < 1e-6);
    }

    #[test]
    fn 比例的千分比来回换() {
        assert!((ratio_from_permille(Some(550)) - 0.55).abs() < 1e-6);
        assert_eq!(ratio_from_permille(None), DEFAULT_RATIO);
        assert_eq!(ratio_from_permille(Some(2000)), DEFAULT_RATIO);
    }

    #[test]
    fn 改名后标签跟着换_删掉的关掉() {
        let mut l = with_term();
        l.open_doc(file("src/a.rs"), DEFAULT_RATIO, true);
        l.open_doc(file("src/b.rs"), DEFAULT_RATIO, true);
        l.open_doc(file("README.md"), DEFAULT_RATIO, true);
        assert!(l.rename_files(|p| gtree_core::fs_ops::moved_path(p, "src", "lib")));
        assert_eq!(
            tabs_of(&l),
            vec![vec![term("t1")], vec![PaneTab::Doc(file("lib/a.rs")), PaneTab::Doc(file("lib/b.rs")), PaneTab::Doc(file("README.md"))]]
        );
        // 改成同一块里已经开着的名字:去掉重复的那个
        assert!(l.rename_files(|p| (p == "lib/b.rs").then(|| "README.md".to_string())));
        assert_eq!(tabs_of(&l)[1], vec![PaneTab::Doc(file("lib/a.rs")), PaneTab::Doc(file("README.md"))]);
        assert!(l.close_files(|p| gtree_core::fs_ops::is_under(p, "lib")));
        assert_eq!(tabs_of(&l)[1], vec![PaneTab::Doc(file("README.md"))]);
        assert!(l.close_files(|p| p == "README.md"));
        assert_eq!(tabs_of(&l), vec![vec![term("t1")]], "块空了就收起");
        assert!(!l.close_files(|_| true));
    }
}
