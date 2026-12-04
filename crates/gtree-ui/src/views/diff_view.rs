//! Diff:跨分支 tree-to-tree 对比,两步选择对比端 + 文件列表 + 行级内容。
//!
//! 文件列表与内容都用 `uniform_list` 虚拟滚动;内容区支持字符级拖选 + ⌘C 复制,
//! 那部分由自定义 Element `SelectableLine` 实现。
use gpui::prelude::*;
use gpui::*;
use gpui_component::input::Input;
use gpui_component::notification::{Notification, NotificationType};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{h_flex, v_flex, ActiveTheme, Sizable, WindowExt};

use super::common::*;
use super::root::*;
use crate::state::workspace::GitOp;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DiffLineKind {
    /// 折叠起来的一段未改动行(「⋯ N 行未改动」)
    Fold,
    /// 未改动的上下文行
    Context,
    Add,
    Del,
    /// 文件标题(`text` 是路径)。占两行高:下一行是 [`DiffLineKind::HeaderPad`],标题画进它的位置
    Header,
    /// 标题的下半截,本身不画东西
    HeaderPad,
    /// 两个文件之间的空行
    Gap,
    /// 没有文本差异的文件(二进制 / 过大 / 只改了名)占的一行说明
    Note,
    /// 未提交改动里一块(hunk)的标题(`text` 是「@@ -a,b +c,d @@」),数字是它在文件里是第几块。
    /// 悬停时右边出「暂存 / 撤销 / 取消暂存这一块」。只有分了暂存 / 未暂存的工作区 diff 才有
    Hunk(u32),
}

impl DiffLineKind {
    /// 是文件内容(能选中、复制),不是界面加的标题 / 空行 / 提示
    pub(crate) fn is_content(self) -> bool {
        matches!(self, DiffLineKind::Context | DiffLineKind::Add | DiffLineKind::Del)
    }
}

/// Diff 内容区的一行。行号从 1 开始;Fold 两侧都为 None。
#[derive(Clone, Debug)]
pub(crate) struct DiffLine {
    pub(crate) kind: DiffLineKind,
    pub(crate) text: String,
    pub(crate) old_no: Option<u32>,
    pub(crate) new_no: Option<u32>,
}

/// 「仅看变更」模式下每个改动块上下保留的上下文行数。
const DIFF_CONTEXT: usize = 3;

/// 用「旧文件 + hunks」还原整份文件,展开成内容区的行。
///
/// `full = true` 显示全文;否则每个改动块上下只留 [`DIFF_CONTEXT`] 行,
/// 其余折成一行「⋯ N 行未改动」。二进制文件(无 `old_text`)返回空。
pub(crate) fn flatten_hunks(f: &gtree_core::FileDiff, full: bool) -> Vec<DiffLine> {
    let Some(old_text) = f.old_text.as_deref() else {
        return Vec::new();
    };
    // 与 imara-diff 的切行一致(按 \n 切),hunk 的 old_start 才能直接当下标用
    let old: Vec<&str> = old_text.lines().collect();
    let mut out = Vec::new();
    // 分了已暂存 / 未暂存的工作区 diff:每块前面加一行块标题(按块暂存的按钮在它上面)
    let with_hunk_rows = matches!(f.side, Some(gtree_core::DiffSide::Staged | gtree_core::DiffSide::Unstaged));

    // 未改动区间 old[from..to],在新文件中从 new_from 起。「仅看变更」时只在挨着
    // 改动块的一侧留上下文:after_hunk = 前面紧挨一个块,before_hunk = 后面紧挨一个块。
    // (不能用 from == 0 / to == len 判断首尾:文件开头 / 结尾的纯插入块不占旧行。)
    // `hunk_row`:后面紧挨着的那块的标题行,放在它的上文之前(同 git 的 @@ 行)
    let push_context = |out: &mut Vec<DiffLine>,
                        from: usize,
                        to: usize,
                        new_from: usize,
                        after_hunk: bool,
                        before_hunk: bool,
                        hunk_row: Option<DiffLine>| {
        let n = to - from;
        let (head, tail) = if full {
            (n, 0)
        } else {
            let head = if after_hunk { DIFF_CONTEXT.min(n) } else { 0 };
            let tail = if before_hunk { DIFF_CONTEXT.min(n - head) } else { 0 };
            // 只藏一行不如直接显示
            if n - head - tail <= 1 { (n, 0) } else { (head, tail) }
        };
        // 不折叠(全文 / 只藏一行)时也把块标题放在最后几行上文之前,别贴着改动、上文跑到标题上面
        let (head, tail) = if hunk_row.is_some() && head + tail == n {
            let t = DIFF_CONTEXT.min(n);
            (n - t, t)
        } else {
            (head, tail)
        };
        let context = |out: &mut Vec<DiffLine>, i: usize| {
            out.push(DiffLine {
                kind: DiffLineKind::Context,
                text: old[i].to_string(),
                old_no: Some(i as u32 + 1),
                new_no: Some((new_from + i - from) as u32 + 1),
            });
        };
        (from..from + head).for_each(|i| context(out, i));
        if head + tail < n {
            out.push(DiffLine {
                kind: DiffLineKind::Fold,
                text: (crate::i18n::t().diff.folded)(n - head - tail),
                old_no: None,
                new_no: None,
            });
        }
        out.extend(hunk_row);
        (to - tail..to).for_each(|i| context(out, i));
    };

    // hunk 按位置升序且互不重叠:两个 hunk 之间(以及首尾)就是未改动区间
    let (mut old_at, mut new_at) = (0usize, 0usize);
    for (k, h) in f.hunks.iter().enumerate() {
        let hunk_row = with_hunk_rows.then(|| DiffLine {
            kind: DiffLineKind::Hunk(k as u32),
            text: hunk_title(h),
            old_no: None,
            new_no: None,
        });
        push_context(&mut out, old_at, h.old_start as usize, new_at, k > 0, true, hunk_row);
        push_hunk(&mut out, h);
        old_at = h.old_start as usize + h.old_lines.len();
        new_at = h.new_start as usize + h.new_lines.len();
    }
    push_context(&mut out, old_at, old.len(), new_at, !f.hunks.is_empty(), false, None);
    out
}

/// 块标题「@@ -旧起始,行数 +新起始,行数 @@」(行号从 1 起;行数为 0 时起点写它前面那一行,同 git)。
fn hunk_title(h: &gtree_core::DiffHunk) -> String {
    let range = |start: u32, n: usize| if n == 0 { format!("{start},0") } else { format!("{},{n}", start + 1) };
    format!("@@ -{} +{} @@", range(h.old_start, h.old_lines.len()), range(h.new_start, h.new_lines.len()))
}

/// 内容区一行的高度(`uniform_list` 等高)
pub(crate) const DIFF_ROW_H: f32 = 18.;

/// 内容区里一个文件标题要显示的东西
#[derive(Clone)]
pub(crate) struct FileMeta {
    pub(crate) path: String,
    /// 认这个文件的键(部分暂存的文件同一路径有两份,见 `FileDiff::key`)
    pub(crate) key: String,
    pub(crate) side: Option<gtree_core::DiffSide>,
    pub(crate) ins: u32,
    pub(crate) del: u32,
    /// 有没有文本差异(没有的不给「显示全文」)
    pub(crate) has_text: bool,
}

/// 内容区左边文件列表的宽度,收起后剩下的窄栏宽度
pub(crate) const DIFF_FILES_W: f32 = 300.;
const DIFF_FILES_RAIL_W: f32 = 36.;
/// 偏好里记「文件列表收起了」的键(1 = 收起)
pub(crate) const DIFF_FILES_HIDDEN_KEY: &str = "diff_files_hidden";

/// 内容区的全部行:所有文件连成一长条(像 GitHub 的 PR 页),每个文件一个标题,文件之间空一行。
/// 以前一次只显示选中的那个文件,要看下一个得回左边去点。
#[derive(Clone)]
pub(crate) struct DiffRows {
    pub(crate) lines: std::rc::Rc<[DiffLine]>,
    /// 每个文件的标题在第几行,按内容区里的先后(升序,`file_of` 用它二分)
    pub(crate) starts: std::rc::Rc<[usize]>,
    /// 按 `files` 原下标查标题在第几行(点左边的文件就滚到这里)
    pub(crate) file_start: std::rc::Rc<[usize]>,
    /// 每个文件标题上要显示的,按内容区里的先后
    pub(crate) meta: std::rc::Rc<[FileMeta]>,
    /// 最宽的那一行(估算:ASCII 一格、其余两格)。`uniform_list` 横向可滚时按它量内容宽度。
    pub(crate) widest: usize,
}

impl DiffRows {
    /// 第 `row` 行属于第几个文件
    pub(crate) fn file_of(&self, row: usize) -> Option<usize> {
        self.starts.partition_point(|&s| s <= row).checked_sub(1)
    }

    /// 内容区里第 `fi` 个文件(按 `meta` 的先后)占的行:标题到下一个文件的标题之前
    pub(crate) fn file_rows(&self, fi: usize) -> std::ops::Range<usize> {
        let start = self.starts.get(fi).copied().unwrap_or(0);
        let end = self.starts.get(fi + 1).copied().unwrap_or(self.lines.len());
        start..end
    }

    /// 第 `fi` 个文件第 `k` 块的标题在第几行
    pub(crate) fn hunk_row(&self, fi: usize, k: u32) -> Option<usize> {
        self.file_rows(fi).find(|&r| self.lines[r].kind == DiffLineKind::Hunk(k))
    }

    /// 一块占的行:从它的标题到下一个块标题 / 折叠行 / 文件之间的空行之前
    pub(crate) fn hunk_span(&self, fi: usize, k: u32) -> Option<std::ops::Range<usize>> {
        let start = self.hunk_row(fi, k)?;
        let end = (start + 1..self.lines.len())
            .find(|&r| matches!(self.lines[r].kind, DiffLineKind::Hunk(_) | DiffLineKind::Fold | DiffLineKind::Gap | DiffLineKind::Header))
            .unwrap_or(self.lines.len());
        Some(start..end)
    }
}

/// 左边文件列表是树时的文件顺序:目录在前、文件在后、同层按名字(见 `gtree_core::filetree::tree_sort_key`)。
/// 返回 `files` 的下标序列。
pub(crate) fn tree_order(paths: impl Iterator<Item = impl AsRef<str>>) -> Vec<usize> {
    let mut keyed: Vec<(usize, Vec<(u8, String, String)>)> =
        paths.enumerate().map(|(i, p)| (i, gtree_core::filetree::tree_sort_key(p.as_ref()))).collect();
    keyed.sort_by(|a, b| a.1.cmp(&b.1));
    keyed.into_iter().map(|(i, _)| i).collect()
}

/// 把所有文件拼成内容区的行。`full`:显示全文的文件;`hidden`:收起来只剩标题的文件(都按 `FileDiff::key` 记)。
/// `tree`:左边的文件列表是树 —— 内容区就按树的顺序拼(目录在前),否则按 `files` 的原顺序;
/// 两边顺序一致,往下滚才和左边一一对应(以前内容区永远按 git 的顺序,`Dockerfile` 排在 `config/` 前面,
/// 左边树里它却在最底下,用户报过)。
pub(crate) fn build_rows(
    files: &[gtree_core::FileDiff],
    full: &std::collections::HashSet<String>,
    hidden: &std::collections::HashSet<String>,
    tree: bool,
) -> DiffRows {
    let blank = |kind| DiffLine { kind, text: String::new(), old_no: None, new_no: None };
    let mut lines = Vec::new();
    let mut starts = Vec::with_capacity(files.len());
    let mut file_start = vec![0; files.len()];
    let mut meta = Vec::with_capacity(files.len());
    let order: Vec<usize> = if tree { tree_order(files.iter().map(|f| f.path.as_str())) } else { (0..files.len()).collect() };
    for (n, fi) in order.into_iter().enumerate() {
        let f = &files[fi];
        if n > 0 {
            lines.push(blank(DiffLineKind::Gap));
        }
        starts.push(lines.len());
        file_start[fi] = lines.len();
        lines.push(DiffLine { kind: DiffLineKind::Header, text: f.path.clone(), old_no: None, new_no: None });
        lines.push(blank(DiffLineKind::HeaderPad));
        let key = f.key();
        let body = flatten_hunks(f, full.contains(&key));
        meta.push(FileMeta {
            path: f.path.clone(),
            key: key.clone(),
            side: f.side,
            ins: f.insertions,
            del: f.deletions,
            has_text: !body.is_empty(),
        });
        if hidden.contains(&key) {
            continue;
        }
        if body.is_empty() {
            lines.push(DiffLine { kind: DiffLineKind::Note, text: crate::i18n::t().diff.no_text_diff.to_string(), old_no: None, new_no: None });
        } else {
            lines.extend(body);
        }
    }
    if !files.is_empty() {
        lines.push(blank(DiffLineKind::Gap));
    }
    let widest = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| matches!(l.kind, DiffLineKind::Add | DiffLineKind::Del | DiffLineKind::Context | DiffLineKind::Fold))
        .max_by_key(|(_, l)| l.text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>())
        .map_or(0, |(i, _)| i);
    DiffRows { lines: lines.into(), starts: starts.into(), file_start: file_start.into(), meta: meta.into(), widest }
}

/// [`build_rows`] 的结果缓存。渲染每帧都会取(拖选文字时每次鼠标移动一帧),全部文件重切一遍不值得。
/// 文件以 `old_text` 的 Arc 身份认:每次重算 diff 都是新分配,缓存自己持有一份引用,地址不会被复用。
pub(crate) struct DiffLinesCache {
    src: Vec<(String, Option<std::sync::Arc<str>>)>,
    full: std::collections::HashSet<String>,
    hidden: std::collections::HashSet<String>,
    tree: bool,
    pub(crate) rows: DiffRows,
}

/// 按块操作前记下的视口位置,见 [`RootView::remember_hunk_anchor`]
pub(crate) struct DiffAnchor {
    key: String,
    hunk: u32,
    /// 那块标题离视口顶多少像素
    y: f32,
}

impl DiffLinesCache {
    fn same_files(&self, files: &[gtree_core::FileDiff]) -> bool {
        self.src.len() == files.len()
            && self.src.iter().zip(files).all(|((p, t), f)| {
                *p == f.key()
                    && match (t, &f.old_text) {
                        (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                        (None, None) => true,
                        _ => false,
                    }
            })
    }
}

impl RootView {
    /// 取内容区的全部行(带缓存)。换了一批文件(新算了一次 diff)时滚到 `selected` 那个文件的标题,没有就回到顶上。
    /// `keep`:这批文件是原地刷新出来的(按块 / 按文件暂存之后):不跳,按刷新前看到的位置对回去,见 [`Self::restore_diff_anchor`]。
    pub(crate) fn diff_rows(&self, files: &[gtree_core::FileDiff], selected: Option<usize>, keep: bool) -> DiffRows {
        let mut cache = self.diff_lines_cache.borrow_mut();
        let same = cache.as_ref().is_some_and(|c| c.same_files(files));
        if let Some(c) = cache
            .as_ref()
            .filter(|c| same && c.full == self.diff_full_files && c.hidden == self.diff_hidden_files && c.tree == self.diff_file_tree)
        {
            return c.rows.clone();
        }
        let rows = build_rows(files, &self.diff_full_files, &self.diff_hidden_files, self.diff_file_tree);
        if !same {
            let restored = keep && cache.as_ref().is_some_and(|old| self.restore_diff_anchor(&old.rows, &rows));
            if !restored && !keep {
                let row = selected.and_then(|i| rows.file_start.get(i).copied()).unwrap_or(0);
                if rows.lines.len() > row {
                    self.diff_lines_scroll.scroll_to_item(row, ScrollStrategy::Top);
                }
            }
        }
        *cache = Some(DiffLinesCache {
            src: files.iter().map(|f| (f.key(), f.old_text.clone())).collect(),
            full: self.diff_full_files.clone(),
            hidden: self.diff_hidden_files.clone(),
            tree: self.diff_file_tree,
            rows: rows.clone(),
        });
        rows
    }

    /// 内容区现在的竖向滚动位置(像素,往下为正)
    fn diff_scroll_top(&self) -> f32 {
        -self.diff_lines_scroll.0.borrow().base_handle.offset().y.as_f32()
    }

    fn set_diff_scroll_top(&self, top: f32) {
        let base = self.diff_lines_scroll.0.borrow().base_handle.clone();
        let x = base.offset().x;
        base.set_offset(point(x, px(-top.max(0.))));
    }

    /// 按块操作前记下「这一块的标题在视口里的哪个高度」:刷新后同一文件的同一位置(那块没了就是接替它的下一块)
    /// 还摆在这个高度,不跳回顶上、也不因为上面多出 / 少了几行而错开。
    pub(crate) fn remember_hunk_anchor(&self, key: &str, k: u32) {
        let cache = self.diff_lines_cache.borrow();
        let Some(rows) = cache.as_ref().map(|c| &c.rows) else { return };
        let Some(fi) = rows.meta.iter().position(|m| m.key == key) else { return };
        let Some(row) = rows.hunk_row(fi, k) else { return };
        let y = row as f32 * DIFF_ROW_H - self.diff_scroll_top();
        *self.diff_anchor.borrow_mut() = Some(DiffAnchor { key: key.to_string(), hunk: k, y });
    }

    /// 原地刷新后把视口对回去。优先按 [`Self::remember_hunk_anchor`] 记下的那块;没有就按视口最上面那行所在的文件 +
    /// 在文件里的第几行。那个文件整个没了(全部暂存 / 撤销完)就留在原来的像素位置。返回是否动过。
    fn restore_diff_anchor(&self, old: &DiffRows, new: &DiffRows) -> bool {
        let top = self.diff_scroll_top();
        if let Some(a) = self.diff_anchor.borrow_mut().take() {
            let Some(fi) = new.meta.iter().position(|m| m.key == a.key) else { return false };
            // 那块没了:接替它位置的是同一文件里同一序号的块(后面的块往前挪了一个);是最后一块就取新的最后一块
            let count = new.file_rows(fi).filter(|&r| matches!(new.lines[r].kind, DiffLineKind::Hunk(_))).count() as u32;
            let row = if count == 0 { new.starts[fi] } else { new.hunk_row(fi, a.hunk.min(count - 1)).unwrap_or(new.starts[fi]) };
            self.set_diff_scroll_top(row as f32 * DIFF_ROW_H - a.y);
            return true;
        }
        let row = (top / DIFF_ROW_H).floor().max(0.) as usize;
        let sub = top - row as f32 * DIFF_ROW_H;
        let Some(fi) = old.file_of(row) else { return false };
        let key = &old.meta[fi].key;
        let Some(nfi) = new.meta.iter().position(|m| &m.key == key) else { return false };
        let delta = row - old.starts[fi];
        let span = new.file_rows(nfi);
        let row = (span.start + delta).min(span.end.saturating_sub(1)).min(new.lines.len().saturating_sub(1));
        self.set_diff_scroll_top(row as f32 * DIFF_ROW_H + sub);
        true
    }

    /// 内容区滚到第 `idx` 个文件的标题(点左边的文件列表)。
    pub(crate) fn scroll_diff_to_file(&self, idx: usize) {
        let row = self.diff_lines_cache.borrow().as_ref().and_then(|c| c.rows.file_start.get(idx).copied());
        if let Some(row) = row {
            self.diff_lines_scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
    }
}

fn push_hunk(out: &mut Vec<DiffLine>, h: &gtree_core::DiffHunk) {
    for (j, l) in h.old_lines.iter().enumerate() {
        out.push(DiffLine {
            kind: DiffLineKind::Del,
            text: l.clone(),
            old_no: Some(h.old_start + j as u32 + 1),
            new_no: None,
        });
    }
    for (j, l) in h.new_lines.iter().enumerate() {
        out.push(DiffLine {
            kind: DiffLineKind::Add,
            text: l.clone(),
            old_no: None,
            new_no: Some(h.new_start + j as u32 + 1),
        });
    }
}

/// 单行 diff 内容的可选文本 Element:字符级鼠标拖选 + 选区高亮。
/// 文本只含纯内容(+/- 在外层 gutter 列,不属于可选文本),命中测试用 ShapedLine
/// 把鼠标 x 映射到行内字节偏移(`closest_index_for_x`);复制时天然不含 +/-。
pub(crate) struct SelectableLine {
    pub(crate) row: usize,
    pub(crate) text: SharedString,
    pub(crate) mono: SharedString,
    pub(crate) color: Hsla,
    pub(crate) sel_bg: Hsla,
    /// 本行选区 [起点列, 终点列](字节);None = 本行无选区
    pub(crate) sel: Option<(usize, usize)>,
    /// 选区跨到下一行 → 高亮延伸到行尾
    pub(crate) to_eol: bool,
    pub(crate) view: Entity<RootView>,
    pub(crate) focus: FocusHandle,
}

/// Diff 文件列表的一行(列表模式只有 File;树模式含 Dir)。
#[derive(Clone)]
pub(crate) enum DiffListRow {
    Dir { depth: usize, name: String, full_path: String, collapsed: bool },
    File {
        depth: usize,
        idx: usize,
        name: String,
        dir: String,
        status: gtree_core::ChangeStatus,
        ins: u32,
        del: u32,
        is_sel: bool,
        path: String,
        /// 工作区 diff 里这一份是已暂存 / 未暂存的(部分暂存的文件列两行)
        side: Option<gtree_core::DiffSide>,
    },
}

/// 内容区左边文件列表的一项:(在 `files` 里的下标, 路径, 状态, 新增, 删除, 选中, 已暂存 / 未暂存)
pub(crate) type FileListItem = (usize, String, gtree_core::ChangeStatus, u32, u32, bool, Option<gtree_core::DiffSide>);

/// 把扁平 diff 文件构建成目录树行序列(目录在前;折叠的目录跳过其子项)。
fn build_diff_tree(
    files: &[FileListItem],
    collapsed: &std::collections::HashSet<String>,
) -> Vec<DiffListRow> {
    // 目录和文件都按插入顺序存;输入先按树的排序键排好,出来的树自然就是「目录在前、同层按名字」,
    // 和内容区(`build_rows` 的 tree 模式)、侧栏文件树用的是同一把键
    #[derive(Default)]
    struct Node {
        dirs: Vec<(String, Node)>,
        files: Vec<usize>, // index into `files`
    }
    let mut root = Node::default();
    for vi in tree_order(files.iter().map(|f| f.1.as_str())) {
        let path = &files[vi].1;
        let segs: Vec<&str> = path.split('/').collect();
        let mut cur = &mut root;
        for seg in &segs[..segs.len().saturating_sub(1)] {
            let pos = match cur.dirs.iter().position(|(n, _)| n == seg) {
                Some(p) => p,
                None => {
                    cur.dirs.push((seg.to_string(), Node::default()));
                    cur.dirs.len() - 1
                }
            };
            cur = &mut cur.dirs[pos].1;
        }
        cur.files.push(vi);
    }
    fn emit(
        node: &Node,
        depth: usize,
        prefix: &str,
        files: &[FileListItem],
        collapsed: &std::collections::HashSet<String>,
        out: &mut Vec<DiffListRow>,
    ) {
        for (name, child) in &node.dirs {
            let full = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            let is_collapsed = collapsed.contains(&full);
            out.push(DiffListRow::Dir {
                depth,
                name: name.clone(),
                full_path: full.clone(),
                collapsed: is_collapsed,
            });
            if !is_collapsed {
                emit(child, depth + 1, &full, files, collapsed, out);
            }
        }
        for &vi in &node.files {
            let (i, path, status, ins, del, is_sel, side) = &files[vi];
            let name = path.rsplit('/').next().unwrap_or(path).to_string();
            out.push(DiffListRow::File {
                depth,
                idx: *i,
                name,
                dir: String::new(),
                status: *status,
                ins: *ins,
                del: *del,
                is_sel: *is_sel,
                path: path.clone(),
                side: *side,
            });
        }
    }
    let mut out = Vec::new();
    emit(&root, 0, "", files, collapsed, &mut out);
    out
}

/// 抽屉文件行(目录或文件)。
pub(crate) struct FileRow {
    pub(crate) depth: usize,
    pub(crate) is_dir: bool,
    pub(crate) name: String,
    /// 完整路径(文件用于跳 Diff 定位;目录为其路径)
    pub(crate) full_path: String,
    pub(crate) status: Option<gtree_core::ChangeStatus>,
    pub(crate) ins: u32,
    pub(crate) del: u32,
}

/// 把扁平文件列表构建成目录树的行序列(目录在前、各层内按名排序)。
pub(crate) fn build_file_tree(files: &[gtree_core::FileDiff]) -> Vec<FileRow> {
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct Node {
        dirs: BTreeMap<String, Node>,
        files: Vec<(String, usize)>,
    }
    let mut root = Node::default();
    for (i, f) in files.iter().enumerate() {
        let segs: Vec<&str> = f.path.split('/').collect();
        let mut cur = &mut root;
        for seg in &segs[..segs.len().saturating_sub(1)] {
            cur = cur.dirs.entry(seg.to_string()).or_default();
        }
        let name = segs.last().copied().unwrap_or("").to_string();
        cur.files.push((name, i));
    }
    fn emit(
        node: &Node,
        depth: usize,
        prefix: &str,
        files: &[gtree_core::FileDiff],
        out: &mut Vec<FileRow>,
    ) {
        for (name, child) in &node.dirs {
            let dir_path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            out.push(FileRow {
                depth,
                is_dir: true,
                name: name.clone(),
                full_path: dir_path.clone(),
                status: None,
                ins: 0,
                del: 0,
            });
            emit(child, depth + 1, &dir_path, files, out);
        }
        let mut fs = node.files.clone();
        fs.sort_by(|a, b| a.0.cmp(&b.0));
        for (fname, idx) in fs {
            let f = &files[idx];
            out.push(FileRow {
                depth,
                is_dir: false,
                name: fname,
                full_path: f.path.clone(),
                status: Some(f.status),
                ins: f.insertions,
                del: f.deletions,
            });
        }
    }
    let mut out = Vec::new();
    emit(&root, 0, "", files, &mut out);
    out
}

/// 渲染一条抽屉文件行(等高,供虚拟滚动)。点击文件 → 预览其 diff。
#[allow(clippy::too_many_arguments)]
pub(crate) fn file_row(
    row_idx: usize,
    row: &FileRow,
    fg: Hsla,
    muted: Hsla,
    hover_bg: Hsla,
    add_color: Rgba,
    del_color: Rgba,
    mono: gpui::SharedString,
    commit_oid: String,
    parent: Option<String>,
    view: Entity<RootView>,
) -> gpui::AnyElement {
    let indent = 12.0 + row.depth as f32 * 14.0;
    if row.is_dir {
        h_flex()
            .w_full()
            .h(px(26.))
            .pl(px(indent))
            .pr_3()
            .items_center()
            .gap_1p5()
            .text_xs()
            .text_color(muted)
            .child(licon("chevron-right").size_3().flex_none())
            .child(row.name.clone())
            .into_any_element()
    } else {
        let (badge, badge_color) = match row.status {
            Some(gtree_core::ChangeStatus::Added) => ("A", add_color),
            Some(gtree_core::ChangeStatus::Deleted) => ("D", del_color),
            _ => ("M", Rgba::from(super::tokens::warn())),
        };
        let full_path = row.full_path.clone();
        h_flex()
            .id(("drawer-file", row_idx))
            .w_full()
            .h(px(26.))
            .pl(px(indent))
            .pr_3()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .hover(|s| s.bg(hover_bg))
            .child(
                div()
                    .w(px(14.))
                    .font_family(mono.clone())
                    .text_xs()
                    .text_color(badge_color)
                    .child(badge),
            )
            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(fg).child(row.name.clone()))
            .when(row.ins > 0, |t| {
                t.child(div().text_xs().text_color(add_color).child(format!("+{}", row.ins)))
            })
            .when(row.del > 0, |t| {
                t.child(div().text_xs().text_color(del_color).child(format!("-{}", row.del)))
            })
            // 点击文件 → 跳到 Diff tab 展示该 commit 的详情并定位该文件
            .on_click(move |_, _w, cx| {
                let path = full_path.clone();
                let oid = commit_oid.clone();
                let parent = parent.clone();
                view.update(cx, |this, cx| {
                    this.active_tab = ActiveTab::Diff;
                    this.workspace.update(cx, |ws, cx| {
                        ws.show_commit_diff(oid, parent, Some(path), cx);
                    });
                    cx.notify();
                });
            })
            .into_any_element()
    }
}

impl RootView {
    // ───────────────────────── Diff 内容 ─────────────────────────
    pub(crate) fn render_diff(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let ws = self.workspace.read(cx);
        let (fg, muted, border, secondary, accent, primary, mono) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.secondary,
            theme.accent,
            theme.primary,
            theme.mono_font_family.clone(),
        );

        // 标签后附上实际解析到的具体 commit 短 oid,让用户清楚 diff 的是哪两个提交
        let with_oid = |label: &str, oid: &str| -> String {
            if label.is_empty() {
                crate::i18n::t().diff.click_to_pick.to_string()
            } else if oid.is_empty() {
                label.to_string()
            } else {
                format!("{label}  ·  {oid}")
            }
        };
        let left_label = with_oid(&ws.diff_left_label, &ws.diff_left_oid);
        let right_label = with_oid(&ws.diff_right_label, &crate::i18n::core_message(&ws.diff_right_oid));
        let loading = ws.diff_loading;
        let total_files = ws.diff_file_count();
        let truncated = ws.diff_truncated;
        let locked = ws.diff_locked;
        // 锁定模式(查看 commit / 工作区 / 指定对比)不开放选择器
        let picker = if locked { None } else { self.diff_picker };

        // 文件列表数据
        let files: Vec<FileListItem> = ws
            .diff_files
            .iter()
            .enumerate()
            .map(|(i, f)| {
                (i, f.path.clone(), f.status, f.insertions, f.deletions, Some(i) == ws.diff_selected, f.side)
            })
            .collect();

        // 所有文件连成一长条
        let diff_rows = self.diff_rows(&ws.diff_files, ws.diff_selected, ws.diff_keep_scroll);

        // ── 顶部:对比端选择 ──
        let selector =
            |label: &'static str, value: String, left: bool, open: bool, cx: &mut Context<Self>| {
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().text_xs().text_color(muted).child(label))
                    .child(
                        h_flex()
                            .id(if left { "diff-left" } else { "diff-right" })
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(secondary)
                            .border_1()
                            .border_color(if open { primary } else { border })
                            .text_color(fg)
                            .text_sm()
                            .cursor_pointer()
                            .hover(|s| s.bg(accent))
                            .justify_between()
                            .gap_2()
                            .child(div().flex_1().min_w_0().truncate().child(value))
                            .child(
                                licon(if open { "chevron-down" } else { "chevron-right" })
                                    .size_3()
                                    .text_color(muted)
                                    .flex_none(),
                            )
                            .on_click(cx.listener(move |this, _ev, _window, cx| {
                                this.diff_picker =
                                    if this.diff_picker == Some(left) { None } else { Some(left) };
                                this.diff_picker_wt = None; // 回到第 1 步
                                cx.notify();
                            })),
                    )
            };

        let header = if locked {
            // 锁定:只读展示「base ⇄ compare」,直接看 diff;右侧留「自定义对比」入口
            h_flex()
                .w_full()
                .px_3()
                .py_2()
                .gap_2()
                .items_center()
                .border_b_1()
                .border_color(border)
                .child(div().flex_none().text_xs().text_color(muted).child(left_label))
                .child(div().flex_none().text_color(muted).child("⇄"))
                .child(div().flex_1().min_w_0().truncate().text_sm().text_color(fg).child(right_label))
                .child(
                    div()
                        .id("diff-unlock")
                        .flex_none()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(accent).text_color(fg))
                        .child(crate::i18n::t().diff.custom_compare)
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.workspace.update(cx, |ws, _| ws.diff_locked = false);
                            cx.notify();
                        })),
                )
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .p_3()
                .gap_3()
                .items_end()
                .border_b_1()
                .border_color(border)
                .child(selector(crate::i18n::t().diff.left_base, left_label, true, picker == Some(true), cx))
                .child(div().pb(px(8.)).text_color(muted).child("⇄"))
                .child(selector(crate::i18n::t().diff.right_compare, right_label, false, picker == Some(false), cx))
                .into_any_element()
        };

        // ── 主体:picker 面板 或 (文件列表 | diff 内容) ──
        let body = if let Some(side) = picker {
            self.render_diff_picker(side, cx).into_any_element()
        } else {
            h_flex()
                .items_stretch()
                .flex_1()
                .min_h_0()
                .child(self.render_diff_file_list(files, total_files, truncated, loading, false, None, cx))
                .child(self.render_diff_content(diff_rows, loading, mono, cx))
                .into_any_element()
        };

        v_flex().size_full().child(header).child(body)
    }

    // 对比端选择向导(两步):① 选 worktree → ② 选分支
    fn render_diff_picker(&self, side: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, secondary) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.secondary,
        );

        let side_name = if side { crate::i18n::t().diff.left_base } else { crate::i18n::t().diff.right_compare };
        let body = match self.diff_picker_wt {
            None => self.render_picker_step1(side, cx).into_any_element(),
            Some(wt) => self.render_picker_step2(side, wt, cx).into_any_element(),
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .bg(secondary)
            // 标题行 + 关闭
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().text_sm().text_color(fg).child((crate::i18n::t().diff.set_target)(side_name)))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(if self.diff_picker_wt.is_none() {
                                        crate::i18n::t().diff.step1
                                    } else {
                                        crate::i18n::t().diff.step2
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("diff-picker-close")
                            .px_2()
                            .text_color(muted)
                            .cursor_pointer()
                            .hover(|s| s.text_color(fg))
                            .child(licon("x").size_3().flex_none())
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.diff_picker = None;
                                this.diff_picker_wt = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(body)
    }

    // 第 1 步:选择 worktree
    fn render_picker_step1(&self, _side: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, accent, primary) = (
            theme.foreground,
            theme.muted_foreground,
            theme.accent,
            theme.primary,
        );
        let ws = self.workspace.read(cx);
        let worktrees: Vec<(usize, String, String, bool)> = ws
            .worktrees
            .iter()
            .enumerate()
            .map(|(i, w)| (i, w.name.clone(), w.branch.clone(), w.is_main))
            .collect();

        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(muted)
                    .child(crate::i18n::t().diff.pick_worktree_hint),
            )
            .child(
                div().relative().flex_1().min_h_0().child(
                v_flex().id("picker-wt").size_full().overflow_y_scroll().track_scroll(&self.picker_wt_scroll).px_2().gap_px().children(
                    worktrees.into_iter().map(|(i, name, branch, is_main)| {
                        h_flex()
                            .id(("pick-wt", i))
                            .w_full()
                            .px_3()
                            .py_2()
                            .gap_2()
                            .items_center()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(accent))
                            .child(div().text_color(primary).child("●"))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(div().text_sm().text_color(fg).truncate().child(name))
                                            .when(is_main, |t| {
                                                t.child(
                                                    div()
                                                        .px_1()
                                                        .rounded_sm()
                                                        .bg(muted)
                                                        .text_color(theme.secondary)
                                                        .text_xs()
                                                        .child("main"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div().text_xs().text_color(muted).truncate().child(format!("{branch}")),
                                    ),
                            )
                            .child(h_flex().gap_0p5().items_center().text_color(muted).text_xs().child(crate::i18n::t().diff.pick).child(licon("chevron-right").size_3()))
                            .on_click(cx.listener(move |this, _ev, window, cx| {
                                this.diff_picker_wt = Some(i);
                                // 进入第 2 步,聚焦搜索框
                                let h = this.diff_search.read(cx).focus_handle(cx);
                                window.focus(&h, cx);
                                cx.notify();
                            }))
                    }),
                ),
                )
                .vertical_scrollbar(&self.picker_wt_scroll),
            )
    }

    // 第 2 步:在选定 worktree 下选择分支(可搜索)
    fn render_picker_step2(&self, side: bool, wt: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, accent, primary, border) = (
            theme.foreground,
            theme.muted_foreground,
            theme.accent,
            theme.primary,
            theme.border,
        );

        let q = self.diff_search.read(cx).value().to_string().to_lowercase();
        let ws = self.workspace.read(cx);
        let wt_name = ws.worktrees.get(wt).map(|w| w.name.clone()).unwrap_or_default();
        let wt_branch = ws.worktrees.get(wt).map(|w| w.branch.clone()).unwrap_or_default();

        let branches: Vec<String> = ws
            .branches
            .iter()
            .map(|b| b.name.clone())
            .filter(|n| q.is_empty() || n.to_lowercase().contains(&q))
            .collect();
        let branch_total = branches.len();
        let view = cx.entity();
        let wt_name_for_list = wt_name.clone();

        v_flex()
            .flex_1()
            .min_h_0()
            // 返回 + 当前 worktree
            .child(
                h_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .id("picker-back")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .text_xs()
                            .text_color(fg)
                            .cursor_pointer()
                            .hover(|s| s.bg(accent))
                            .child(crate::i18n::t().diff.back)
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.diff_picker_wt = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(muted)
                            .truncate()
                            .child((crate::i18n::t().diff.wt_current_branch)(&wt_name, &wt_branch)),
                    ),
            )
            // 搜索框
            .child(div().px_3().py_2().w_full().child(Input::new(&self.diff_search)))
            .child(section_header(
                if q.is_empty() { crate::i18n::t().diff.pick_branch } else { crate::i18n::t().diff.matching_branches },
                muted,
            ))
            .child(
                div().relative().flex_1().min_h_0().child(
                uniform_list("diff-branch-list", branch_total, move |range, _window, _cx| {
                    let view = view.clone();
                    let wt_name = wt_name_for_list.clone();
                    range
                        .map(|i| {
                            let name = branches[i].clone();
                            let is_current = name == wt_branch;
                            let view = view.clone();
                            let wt_name = wt_name.clone();
                            h_flex()
                                .id(("diff-branch", i))
                                .w_full()
                                .h(px(32.))
                                .px_3()
                                .gap_2()
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(accent))
                                .child(
                                    div()
                                        .text_color(if is_current { primary } else { muted })
                                        .child(if is_current {
                                            licon("check").size_3().flex_none()
                                        } else {
                                            licon("git-branch").size_3().flex_none()
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_sm()
                                        .text_color(fg)
                                        .truncate()
                                        .child(name.clone()),
                                )
                                .when(is_current, |t| {
                                    t.child(div().flex_none().text_xs().text_color(muted).child(crate::i18n::t().diff.current))
                                })
                                .on_click(move |_ev, _window, cx| {
                                    let name = name.clone();
                                    let label = format!("{wt_name} · {name}");
                                    view.update(cx, |this, cx| {
                                        this.diff_picker = None;
                                        this.diff_picker_wt = None;
                                        this.workspace.update(cx, |ws, cx| {
                                            ws.set_diff_target(side, name.clone(), label.clone(), cx)
                                        });
                                        cx.notify();
                                    });
                                })
                        })
                        .collect()
                })
                .track_scroll(&self.diff_branch_scroll)
                .size_full(),
                )
                .vertical_scrollbar(&self.diff_branch_scroll),
            )
    }

    /// 内容区左边的文件列表,可收起:收起后只剩一条窄栏(一个展开按钮),开合走阻尼动画(`Slide`)。
    pub(crate) fn render_diff_file_list(
        &self,
        files: Vec<FileListItem>,
        total: usize,
        truncated: bool,
        loading: bool,
        snap: bool,
        snap_round: Option<usize>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let panel = &self.diff_files_panel;
        let open = panel.open;
        let shown = panel.shown();
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let list = shown.then(|| self.render_diff_file_list_inner(files, total, truncated, loading, snap, snap_round, cx).into_any_element());
        h_flex()
            .flex_none()
            .h_full()
            .items_stretch()
            .when(!open, |d| {
                d.child(
                    v_flex()
                        .flex_none()
                        .w(px(DIFF_FILES_RAIL_W))
                        .h_full()
                        .items_center()
                        .pt_1p5()
                        .border_r_1()
                        .border_color(border)
                        .child(
                            div()
                                .id("diff-files-show")
                                .p_1()
                                .rounded_md()
                                .cursor_pointer()
                                .text_color(muted)
                                .hover(|s| s.bg(cx.theme().secondary))
                                .child(licon("panel-left-open").size_4())
                                .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(crate::i18n::t().diff.files_show).build(window, cx))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_diff_files(cx))),
                        ),
                )
            })
            .when_some(list, |d, list| d.child(self.diff_files_panel.clip(DIFF_FILES_W, true, list)))
    }

    pub(crate) fn toggle_diff_files(&mut self, cx: &mut Context<Self>) {
        let open = !self.diff_files_panel.open;
        crate::prefs::set_i64(DIFF_FILES_HIDDEN_KEY, (!open) as i64);
        self.slide_to(|r| &mut r.diff_files_panel, open, cx);
    }

    fn render_diff_file_list_inner(
        &self,
        files: Vec<FileListItem>,
        total: usize,
        truncated: bool,
        loading: bool,
        snap: bool,
        snap_round: Option<usize>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, accent, primary) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.accent,
            theme.primary,
        );
        let (add_c, del_c, mod_c) = (super::tokens::ok(), super::tokens::danger(), super::tokens::warn()); // 修改 = 琥珀色
        let hover_bg = theme.muted;
        let workspace = self.workspace.clone();
        let tree_mode = self.diff_file_tree;
        let view = cx.entity();

        // 文件名/路径过滤(大小写不敏感);保留原始 index 以便选中映射不变
        let query = self.diff_file_search.read(cx).value().trim().to_lowercase();
        let filtering = !query.is_empty();
        let files: Vec<_> = if filtering {
            files
                .into_iter()
                .filter(|(_, path, ..)| path.to_lowercase().contains(&query))
                .collect()
        } else {
            files
        };
        // 按路径数(部分暂存的文件有两行),和 total 同一口径
        let matched = crate::state::workspace::distinct_paths(files.iter().map(|(_, path, ..)| path.as_str()));

        // 行数据:树模式构建目录树(折叠过滤),列表模式平铺
        let rows: Vec<DiffListRow> = if tree_mode {
            build_diff_tree(&files, &self.diff_collapsed)
        } else {
            files
                .iter()
                .map(|(i, path, status, ins, del, is_sel, side)| {
                    let (dir, name) = split_path(path);
                    DiffListRow::File {
                        depth: 0,
                        idx: *i,
                        name,
                        dir,
                        status: *status,
                        ins: *ins,
                        del: *del,
                        is_sel: *is_sel,
                        path: path.clone(),
                        side: *side,
                    }
                })
                .collect()
        };
        let row_h = if tree_mode { 28.0 } else { 48.0 };
        let row_count = rows.len();

        v_flex()
            .w(px(DIFF_FILES_W))
            .h_full()
            .border_r_1()
            .border_color(border)
            .child(
                h_flex()
                    .pl_1p5()
                    .pr_3()
                    .py_1p5()
                    .gap_1p5()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .border_b_1()
                    .border_color(border)
                    // 收起:给代码让出地方
                    .child(
                        div()
                            .id("diff-files-hide")
                            .flex_none()
                            .p_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().secondary).text_color(fg))
                            .child(licon("panel-left-close").size_4())
                            .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(crate::i18n::t().diff.files_hide).build(window, cx))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_diff_files(cx))),
                    )
                    .child(div().flex_1().child(if loading {
                        crate::i18n::t().diff.computing.to_string()
                    } else if filtering {
                        (crate::i18n::t().diff.files_matched)(matched, total)
                    } else if truncated {
                        (crate::i18n::t().diff.files_truncated)(total)
                    } else {
                        (crate::i18n::t().diff.files_changed)(total)
                    }))
                    // 树 / 列表切换
                    .child(
                        div()
                            .id("diff-tree-toggle")
                            .px_1p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_color(if tree_mode { fg } else { muted })
                            .hover(|s| s.text_color(fg))
                            .child(if tree_mode { crate::i18n::t().diff.tree } else { crate::i18n::t().diff.list })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.diff_file_tree = !this.diff_file_tree;
                                cx.notify();
                            })),
                    ),
            )
            // 文件名过滤框
            .child(
                div()
                    .w_full()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .child(Input::new(&self.diff_file_search).cleanable(true).small()),
            )
            .child(
                div().relative().flex_1().min_h_0().child(
                uniform_list("diff-files", row_count, move |range, _window, _cx| {
                    let workspace = workspace.clone();
                    let view = view.clone();
                    range
                        .map(|ri| match rows[ri].clone() {
                            DiffListRow::Dir { depth, name, full_path, collapsed } => {
                                let indent = 8.0 + depth as f32 * 14.0;
                                let view = view.clone();
                                h_flex()
                                    .id(SharedString::from(format!("diff-dir-{full_path}")))
                                    .w_full()
                                    .h(px(row_h))
                                    .pl(px(indent))
                                    .pr_3()
                                    .gap_1()
                                    .items_center()
                                    .text_xs()
                                    .text_color(muted)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover_bg))
                                    .child(licon(if collapsed { "chevron-right" } else { "chevron-down" }).size_3().flex_none())
                                    .child(div().flex_1().min_w_0().truncate().child(name))
                                    .on_click(move |_, _w, cx| {
                                        let full = full_path.clone();
                                        view.update(cx, |this, cx| {
                                            if !this.diff_collapsed.remove(&full) {
                                                this.diff_collapsed.insert(full);
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .into_any_element()
                            }
                            DiffListRow::File { depth, idx: i, name, dir, status, ins, del, is_sel, path, side } => {
                                // 部分暂存的文件列两行:已暂存的那份名字后面跟个「已暂存」(未暂存的不标,和右面板「更改」一组一样是常态)
                                let staged_tag = (side == Some(gtree_core::DiffSide::Staged)).then_some(crate::i18n::t().diff.side_staged);
                                let (badge, badge_c) = match status {
                                    gtree_core::ChangeStatus::Added => ("A", add_c),
                                    gtree_core::ChangeStatus::Modified => ("M", mod_c),
                                    gtree_core::ChangeStatus::Deleted => ("D", del_c),
                                };
                                let indent = if tree_mode { 8.0 + depth as f32 * 14.0 } else { 12.0 };
                                let workspace = workspace.clone();
                                let ws_rb = workspace.clone();
                                let path_rb = path.clone();
                                let view = view.clone();
                                h_flex()
                                    .id(("diff-file", i))
                                    .w_full()
                                    .h(px(row_h))
                                    .pl(px(indent))
                                    .pr_3()
                                    .gap_2()
                                    .items_center()
                                    .cursor_pointer()
                                    .when(is_sel, |t| t.bg(accent))
                                    .when(!is_sel, |t| t.hover(|s| s.bg(accent)))
                                    .child(div().w(px(12.)).text_xs().text_color(badge_c).child(badge))
                                    .child(if tree_mode {
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_1p5()
                                            .child(div().flex_initial().min_w_0().truncate().text_sm().text_color(fg).child(name))
                                            .when_some(staged_tag, |d, tag| d.child(div().flex_none().text_xs().text_color(add_c).child(tag)))
                                            .into_any_element()
                                    } else {
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .child(div().text_sm().text_color(fg).truncate().child(name))
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .when_some(staged_tag, |d, tag| d.child(div().flex_none().text_xs().text_color(add_c).child(tag)))
                                                    .child(div().flex_1().min_w_0().text_xs().text_color(muted).truncate().child(if dir.is_empty() { "·".to_string() } else { dir })),
                                            )
                                            .into_any_element()
                                    })
                                    .when(ins > 0, |t| {
                                        t.child(div().text_xs().text_color(add_c).child(format!("+{ins}")))
                                    })
                                    .when(del > 0, |t| {
                                        t.child(div().text_xs().text_color(del_c).child(format!("-{del}")))
                                    })
                                    .when_some(snap_round, move |t, round| {
                                        t.child(
                                            div()
                                                .id(("snap-file-rb", i))
                                                .px_1()
                                                .rounded_sm()
                                                .text_xs()
                                                .text_color(muted)
                                                .cursor_pointer()
                                                .hover(|s| s.text_color(primary))
                                                .child(licon("undo-2").size_3())
                                                .on_click(move |_ev, _window, cx| {
                                                    cx.stop_propagation();
                                                    let p = path_rb.clone();
                                                    ws_rb.update(cx, |ws, cx| {
                                                        ws.rollback_snapshot_file(round, p, cx)
                                                    });
                                                }),
                                        )
                                    })
                                    .on_click(move |_ev, _window, cx| {
                                        // 所有文件连在一条里:滚到它的标题(收起来的也看得到标题)
                                        view.update(cx, |this, _cx| this.scroll_diff_to_file(i));
                                        workspace.update(cx, |ws, cx| {
                                            if snap {
                                                ws.select_snap_file(i, cx)
                                            } else {
                                                ws.select_diff_file(i, cx)
                                            }
                                        });
                                    })
                                    .into_any_element()
                            }
                        })
                        .collect()
                })
                .track_scroll(&self.diff_files_scroll)
                .size_full(),
                )
                .vertical_scrollbar(&self.diff_files_scroll),
            )
    }

    /// 复制 Diff 内容中当前字符级选区到剪贴板。
    /// 选区只覆盖内容文本列(+/- 在独立 gutter 列、不属于可选文本),所以复制天然不含 +/-;
    /// 文件标题、文件之间的空行、「⋯ N 行未改动」是界面加的,也不复制。
    pub(crate) fn copy_diff_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (a, b) = match (self.diff_sel_anchor, self.diff_sel_focus) {
            (Some(a), Some(b)) => if a <= b { (a, b) } else { (b, a) },
            _ => return,
        };
        // 取内容区正在显示的那份(Diff 与快照共用同一内容区)
        let Some(lines) = self.diff_lines_cache.borrow().as_ref().map(|c| c.rows.lines.clone()) else {
            return;
        };
        if lines.is_empty() {
            return;
        }
        // 行内字节偏移取自 glyph 边界(closest_index_for_x),按字符边界安全切片。
        let clip = |s: &str, i: usize| {
            let i = i.min(s.len());
            if s.is_char_boundary(i) { i } else { s.len() }
        };
        let (ar, ac) = a;
        let (br, bc) = b;
        let br = br.min(lines.len() - 1);
        let ar = ar.min(br);
        let mut parts: Vec<&str> = Vec::new();
        for r in ar..=br {
            let l = &lines[r];
            if !l.kind.is_content() {
                continue;
            }
            let s = l.text.as_str();
            let c1 = if r == br { clip(s, bc) } else { s.len() };
            let c0 = if r == ar { clip(s, ac) } else { 0 }.min(c1);
            parts.push(&s[c0..c1]);
        }
        let text = parts.join("\n");
        if text.is_empty() {
            return;
        }
        let chars = text.chars().count();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        window.push_notification(
            Notification::new()
                .with_type(NotificationType::Success)
                .title(crate::i18n::t().diff.copied)
                .message((crate::i18n::t().diff.copied_chars)(chars)),
            cx,
        );
    }

    /// 内容区:所有文件连成一长条,每个文件顶上一个标题(点它收起 / 展开,右边切「显示全文 / 仅看变更」)。
    pub(crate) fn render_diff_content(
        &self,
        rows: DiffRows,
        loading: bool,
        mono: SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 颜色跟主题:底色、文字、折叠段直接用主题的;增删行的红绿按深浅各取 GitHub 那一套
        // (深色下是半透明叠在背景上 —— 实底的浅红浅绿放在深色里刺眼)。早先这里写死了
        // 浅色,深色主题下 diff 区是一大块白
        let theme = cx.theme();
        let dark = theme.is_dark();
        let (fg, muted, ctx_bg, header_bg, hover_btn, border): (Hsla, Hsla, Hsla, Hsla, Hsla, Hsla) = (
            theme.foreground,
            theme.muted_foreground,
            theme.background,
            theme.secondary,
            theme.accent,
            theme.border,
        );
        let c = |hex: u32| -> Hsla { rgb(hex).into() };
        let ca = |hex: u32| -> Hsla { rgba(hex).into() };
        let (add_bg, add_fg, del_bg, del_fg, sel_bg) = if dark {
            (ca(0x2ea04326), c(0x3fb950), ca(0xf8514926), c(0xff7b72), ca(0x388bfd55))
        } else {
            (c(0xe6ffec), c(0x1a7f37), c(0xffebe9), c(0x82071e), c(0xb3d7ff))
        };

        if rows.lines.is_empty() {
            let msg = if loading { crate::i18n::t().diff.computing_diff } else { crate::i18n::t().diff.empty_hint };
            return v_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child(msg)
                .into_any_element();
        }

        let count = rows.lines.len();
        // 行号列宽按最大行号的位数定:text_xs 是 12px,等宽数字字宽约 0.6em ≈ 7.2px,
        // 取 7.5 留余量;+8 是 pr_2 的右内边距。行要等高等宽,所以整列用同一个宽度。
        let max_no = rows.lines.iter().filter_map(|l| l.new_no.max(l.old_no)).max().unwrap_or(1);
        let no_w = px(max_no.to_string().len() as f32 * 7.5 + 8.);
        // 字符级选区,按 (行, 列) 升序归一:ordered = Some((起点, 终点))
        let ordered: Option<((usize, usize), (usize, usize))> =
            match (self.diff_sel_anchor, self.diff_sel_focus) {
                (Some(a), Some(b)) => Some(if a <= b { (a, b) } else { (b, a) }),
                _ => None,
            };
        let has_sel = ordered.map_or(false, |(a, b)| a != b);
        let mono_family: SharedString = mono.clone();
        let view = cx.entity();
        let focus = self.diff_content_focus.clone();
        let full_files = self.diff_full_files.clone();
        let hidden_files = self.diff_hidden_files.clone();
        let t = &crate::i18n::t().diff;
        let t_side = t;
        let (label_full, label_changes) = (t.full_file, t.changes_only);
        let (danger_bg, danger_fg) = (theme.danger, theme.danger_foreground);
        // 正在按块暂存 / 撤销的那一块:按钮换成转圈、这一块变淡,等刷新出来的新 diff 接替它
        let busy_hunk = self.hunk_busy_now(cx);
        let busy_span = busy_hunk.as_ref().and_then(|(key, k)| {
            let fi = rows.meta.iter().position(|m| &m.key == key)?;
            rows.hunk_span(fi, *k)
        });
        let widest = rows.widest;
        // 横向滚动时,文件标题 / 说明 / 折叠行要钉在视口左边,不跟着内容跑:
        // 行的原点随滚动偏移左移了 |sx|,给这些行补 |sx| 的左内边距就回到视口左缘。
        let scroll_handle = self.diff_lines_scroll.clone();

        v_flex()
            .track_focus(&self.diff_content_focus)
            .key_context("DiffContent")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    // 右边留一条窄边:长行横向滚动时文字和底色停在这里,不贴着右面板的边线(像被面板盖住了一截);
                    // 竖向滚动条也落在这条边里,不压字
                    .pr(px(10.))
                    .child(
                        uniform_list("diff-lines", count, move |range, _window, _cx| {
                            let (sx, vw) = {
                                let base = &scroll_handle.0.borrow().base_handle;
                                (-base.offset().x, base.bounds().size.width)
                            };
                            range
                                .map(|i| {
                                    let DiffLine { kind, text, old_no, new_no } = &rows.lines[i];
                                    match kind {
                                        DiffLineKind::Gap | DiffLineKind::HeaderPad => {
                                            return div().w_full().h(px(18.)).into_any_element();
                                        }
                                        DiffLineKind::Header => {
                                            let fi = rows.file_of(i).unwrap_or(0);
                                            let FileMeta { path, key, side, ins, del, has_text } = rows.meta[fi].clone();
                                            let hidden = hidden_files.contains(&key);
                                            let full = full_files.contains(&key);
                                            let (v1, v2, p1, p2) = (view.clone(), view.clone(), key.clone(), key.clone());
                                            // 工作区 diff 分了两边:标题上注明这一份是已暂存的还是未暂存的
                                            let side_tag = match side {
                                                Some(gtree_core::DiffSide::Staged) => Some(t_side.side_staged),
                                                Some(gtree_core::DiffSide::Unstaged) => Some(t_side.side_unstaged),
                                                Some(gtree_core::DiffSide::Conflicted) => Some(t_side.side_conflicted),
                                                None => None,
                                            };
                                            // 标题占两行高:这一行只占位,标题画在一个往下伸出一行的绝对定位块里
                                            // (下一行 HeaderPad 什么都不画)。uniform_list 要求行等高,这样标题才够醒目
                                            let bar = h_flex()
                                                .id(("diff-head", i))
                                                .absolute()
                                                .top_0()
                                                .left(sx)
                                                .w(vw)
                                                .h(px(36.))
                                                .px_3()
                                                .gap_2()
                                                .items_center()
                                                .bg(header_bg)
                                                .border_y_1()
                                                .border_color(border)
                                                .text_xs()
                                                .cursor_pointer()
                                                .child(
                                                    licon(if hidden { "chevron-right" } else { "chevron-down" })
                                                        .size_3p5()
                                                        .flex_none()
                                                        .text_color(muted),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_color(fg)
                                                        .font_family(mono_family.clone())
                                                        .child(path),
                                                )
                                                .when_some(side_tag, |d, tag| {
                                                    d.child(
                                                        div()
                                                            .flex_none()
                                                            .px_1p5()
                                                            .rounded_sm()
                                                            .border_1()
                                                            .border_color(border)
                                                            .text_color(muted)
                                                            .child(tag),
                                                    )
                                                })
                                                .when(ins > 0, |d| d.child(div().flex_none().text_color(add_fg).child(format!("+{ins}"))))
                                                .when(del > 0, |d| d.child(div().flex_none().text_color(del_fg).child(format!("-{del}"))))
                                                .when(has_text && !hidden, |d| {
                                                    d.child(
                                                        div()
                                                            .id(("diff-full-toggle", i))
                                                            .flex_none()
                                                            .px_2()
                                                            .py_0p5()
                                                            .rounded_sm()
                                                            .text_color(fg)
                                                            .bg(ctx_bg)
                                                            .border_1()
                                                            .border_color(border)
                                                            .hover(move |s| s.bg(hover_btn))
                                                            .child(if full { label_changes } else { label_full })
                                                            .on_click(move |_, _w, cx| {
                                                                cx.stop_propagation();
                                                                let p = p2.clone();
                                                                v2.update(cx, |this, cx| {
                                                                    if !this.diff_full_files.remove(&p) {
                                                                        this.diff_full_files.insert(p);
                                                                    }
                                                                    // 行序号全变了,旧选区无意义
                                                                    this.diff_sel_anchor = None;
                                                                    this.diff_sel_focus = None;
                                                                    cx.notify();
                                                                });
                                                            }),
                                                    )
                                                })
                                                .on_click(move |_, _w, cx| {
                                                    let p = p1.clone();
                                                    v1.update(cx, |this, cx| {
                                                        if !this.diff_hidden_files.remove(&p) {
                                                            this.diff_hidden_files.insert(p);
                                                        }
                                                        this.diff_sel_anchor = None;
                                                        this.diff_sel_focus = None;
                                                        cx.notify();
                                                    });
                                                });
                                            return div().relative().w_full().h(px(18.)).child(bar).into_any_element();
                                        }
                                        DiffLineKind::Hunk(k) => {
                                            let fi = rows.file_of(i).unwrap_or(0);
                                            let meta = &rows.meta[fi];
                                            let busy = busy_hunk.as_ref().is_some_and(|(bk, bh)| *bk == meta.key && *bh == *k);
                                            let group: SharedString = format!("diff-hunk-{i}").into();
                                            // 小按钮:行高 18,按钮 16;底色照组件库(撤销 = 不可逆 → danger,其余 secondary)
                                            let hunk_btn = |id: &'static str, label: &'static str, icon: &'static str, danger: bool, action: gtree_core::HunkAction| {
                                                let (key, k, view) = (meta.key.clone(), *k, view.clone());
                                                h_flex()
                                                    .id((id, i))
                                                    .flex_none()
                                                    .h(px(16.))
                                                    .px_1p5()
                                                    .gap_1()
                                                    .items_center()
                                                    .rounded_sm()
                                                    .text_xs()
                                                    .cursor_pointer()
                                                    .when(danger, |b| b.bg(danger_bg).text_color(danger_fg))
                                                    .when(!danger, |b| b.bg(header_bg).border_1().border_color(border).text_color(fg))
                                                    .hover(|s| s.opacity(0.85))
                                                    .child(licon(icon).size_3().flex_none())
                                                    .child(label)
                                                    .on_click(move |_, window, cx| {
                                                        cx.stop_propagation();
                                                        let key = key.clone();
                                                        view.update(cx, |this, cx| this.start_hunk_op(key, k, action, window, cx));
                                                    })
                                            };
                                            let buttons = match meta.side {
                                                Some(gtree_core::DiffSide::Unstaged) => vec![
                                                    hunk_btn("hunk-stage", t_side.stage_hunk, "plus", false, gtree_core::HunkAction::Stage),
                                                    hunk_btn("hunk-discard", t_side.discard_hunk, "undo-2", true, gtree_core::HunkAction::Discard),
                                                ],
                                                Some(gtree_core::DiffSide::Staged) => {
                                                    vec![hunk_btn("hunk-unstage", t_side.unstage_hunk, "minus", false, gtree_core::HunkAction::Unstage)]
                                                }
                                                _ => vec![],
                                            };
                                            return div()
                                                .id(("diff-hunk", i))
                                                .group(group.clone())
                                                .relative()
                                                .w_full()
                                                .h(px(DIFF_ROW_H))
                                                .bg(header_bg)
                                                .child(
                                                    // 标题文字和按钮都钉在视口里(横向滚动不跟着跑)
                                                    h_flex()
                                                        .absolute()
                                                        .top_0()
                                                        .left(sx)
                                                        .w(vw)
                                                        .h_full()
                                                        .pl(no_w * 2. + px(12.))
                                                        .pr_3()
                                                        .gap_1()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_xs()
                                                                .text_color(muted)
                                                                .font_family(mono_family.clone())
                                                                .child(text.clone()),
                                                        )
                                                        .when(busy, |d| d.child(super::common::animated_icon(("hunk-spin", i), "loader-circle", muted)))
                                                        .when(!busy && !buttons.is_empty(), |d| {
                                                            d.child(
                                                                h_flex()
                                                                    .flex_none()
                                                                    .gap_1()
                                                                    .items_center()
                                                                    // 平时藏着,悬停这一行才出来
                                                                    .invisible()
                                                                    .group_hover(group.clone(), |s| s.visible())
                                                                    .children(buttons),
                                                            )
                                                        }),
                                                )
                                                .into_any_element();
                                        }
                                        DiffLineKind::Note => {
                                            return div()
                                                .w_full()
                                                .h(px(18.))
                                                .pl(px(12.) + sx)
                                                .pr_3()
                                                .text_xs()
                                                .text_color(muted)
                                                .child(text.clone())
                                                .into_any_element();
                                        }
                                        _ => {}
                                    }
                                    let (bg, fg2, prefix) = match kind {
                                        DiffLineKind::Add => (add_bg, add_fg, "+"),
                                        DiffLineKind::Del => (del_bg, del_fg, "-"),
                                        DiffLineKind::Fold => (header_bg, muted, ""),
                                        _ => (ctx_bg, fg, " "),
                                    };
                                    let no = |n: &Option<u32>| {
                                        div()
                                            .w(no_w)
                                            .flex_none()
                                            .pr_2()
                                            .text_right()
                                            .text_color(muted)
                                            .font_family(mono_family.clone())
                                            .child(n.map(|n| n.to_string()).unwrap_or_default())
                                    };
                                    // 本行选区([起点列, 终点列] 裁剪到本行)+ 是否选到行尾(跨行时延伸高亮)
                                    let len = text.len();
                                    let (line_sel, to_eol) = match ordered {
                                        Some(((ar, ac), (br, bc))) if i >= ar && i <= br => {
                                            let s = if i == ar { ac } else { 0 }.min(len);
                                            let e = if i == br { bc } else { len }.min(len);
                                            let to_eol = i < br;
                                            if s == e && !to_eol { (None, false) } else { (Some((s, e)), to_eol) }
                                        }
                                        _ => (None, false),
                                    };
                                    // 行号 + 「+/-」是一个钉在视口左缘的 gutter(绝对定位、带底色,横向滚动时盖住滚到它下面的文字);
                                    // 内容从 gutter 宽度之后开始排
                                    let gutter_w = no_w * 2. + px(12.);
                                    h_flex()
                                        .id(("diff-line", i))
                                        .relative()
                                        // 至少占满视口,长行按内容撑宽(背景跟着铺满)
                                        .min_w(relative(1.))
                                        .h(px(18.))
                                        .pl(gutter_w)
                                        .pr_3()
                                        .when(*kind == DiffLineKind::Fold, |d| d.pl(gutter_w + sx))
                                        .bg(bg)
                                        .text_color(fg2)
                                        .text_xs()
                                        .cursor_text()
                                        .when(busy_span.as_ref().is_some_and(|r| r.contains(&i)), |d| d.opacity(0.45))
                                        // 内容:自定义可选 Element,字符级拖选 + 选区高亮
                                        .child(SelectableLine {
                                            row: i,
                                            text: text.clone().into(),
                                            mono: mono_family.clone(),
                                            color: fg2.into(),
                                            sel_bg,
                                            sel: line_sel,
                                            to_eol,
                                            view: view.clone(),
                                            focus: focus.clone(),
                                        })
                                        .child(
                                            h_flex()
                                                .absolute()
                                                .top_0()
                                                .left(sx)
                                                .w(gutter_w)
                                                .h_full()
                                                // 深色主题的红绿是半透明的,先铺一层实底再叠行色,才能盖住滚到下面的文字
                                                .bg(ctx_bg)
                                                .occlude()
                                                .child(
                                                    h_flex()
                                                        .size_full()
                                                        .bg(bg)
                                                        // 行号:旧 / 新各一列,折叠行两列都空
                                                        .child(no(old_no))
                                                        .child(no(new_no))
                                                        // +/- 标记:独立 gutter 列,不属于可选文本 → 复制天然不含
                                                        .child(div().w(px(12.)).flex_none().font_family(mono_family.clone()).child(prefix.to_string())),
                                                ),
                                        )
                                        .into_any_element()
                                })
                                .collect()
                        })
                        // 按最宽的行撑开内容宽度,超出视口横向滚动(SelectableLine 按文字实宽要尺寸)
                        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                        .with_width_from_item(Some(widest))
                        .track_scroll(&self.diff_lines_scroll)
                        .size_full(),
                    )
                    // 选中了文字:右上角浮一个「复制选中」(⌘C 同效)
                    .when(has_sel, |d| {
                        d.child(
                            div()
                                .id("diff-copy-sel")
                                .absolute()
                                .top_2()
                                .right_4()
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .text_xs()
                                .text_color(fg)
                                .bg(ctx_bg)
                                .border_1()
                                .border_color(border)
                                .shadow_sm()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_btn))
                                .child(crate::i18n::t().diff.copy_selection)
                                .on_click(cx.listener(|this, _, window, cx| this.copy_diff_selection(window, cx))),
                        )
                    })
                    .scrollbar(&self.diff_lines_scroll, gpui_component::scroll::ScrollbarAxis::Both),
            )
            .into_any_element()
    }
}

/// 等着执行的按块操作(撤销要先过二次确认)
pub(crate) struct HunkPending {
    /// 在哪个 worktree 上做(正在看的未提交改动属于它)
    dir: std::path::PathBuf,
    path: String,
    key: String,
    k: u32,
    hunk: gtree_core::DiffHunk,
    action: gtree_core::HunkAction,
}

impl RootView {
    /// 点了某块标题上的按钮。暂存 / 取消暂存直接做;撤销先弹二次确认(和「丢弃文件改动」同一个确认框)。
    pub(crate) fn start_hunk_op(&mut self, key: String, k: u32, action: gtree_core::HunkAction, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.workspace.read(cx);
        let Some(dir) = ws.diff_working_dir.clone() else { return };
        let Some(f) = ws.diff_files.iter().find(|f| f.key() == key) else { return };
        let Some(hunk) = f.hunks.get(k as usize).cloned() else { return };
        let path = f.path.clone();
        // 确认框 / 失败通知标题上的 worktree 名;不在列表里(刚删掉)就不做
        let Some(idx) = ws.worktrees.iter().position(|w| w.path == dir) else { return };
        let op = match action {
            gtree_core::HunkAction::Stage => GitOp::StageHunk,
            gtree_core::HunkAction::Unstage => GitOp::UnstageHunk,
            gtree_core::HunkAction::Discard => GitOp::DiscardHunk,
        };
        // 确认框里写「哪个文件第几行」(工作区那边的行号;只删了行的块写删除处)
        let from = hunk.new_start + 1;
        let to = from + (hunk.new_lines.len() as u32).saturating_sub(1);
        let at = (crate::i18n::t().diff.hunk_where)(&path, from, to);
        self.hunk_pending = Some(HunkPending { dir, path, key, k, hunk, action });
        self.request_git_op(idx, op, at, None, window, cx);
    }

    /// 后台跑 `apply_hunk`,完成后原地刷新状态和 diff。进行中按 worktree 记在 `git_busy` 里(提交按钮等跟着禁用)。
    pub(crate) fn run_hunk_op(&mut self, op: GitOp, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.hunk_pending.take() else { return };
        if self.git_busy.contains_key(&p.dir) {
            return;
        }
        self.git_busy.insert(p.dir.clone(), op);
        let gen = self.workspace.read(cx).diff_refresh_gen;
        self.hunk_busy = Some((p.key.clone(), p.k, gen));
        // 刷新后让这一块原来的位置还在视口的同一高度(块没了就是接替它的那块)
        self.remember_hunk_anchor(&p.key, p.k);
        self.diff_sel_anchor = None;
        self.diff_sel_focus = None;
        cx.notify();
        let wt_name = self
            .workspace
            .read(cx)
            .worktrees
            .iter()
            .find(|w| w.path == p.dir)
            .map(|w| w.name.clone())
            .unwrap_or_default();
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |this, cx| {
            let dir = p.dir.clone();
            let res = cx
                .background_executor()
                .spawn(async move { gtree_core::hunk::apply_hunk(&p.dir, &p.path, &p.hunk, p.action) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.git_busy.remove(&dir);
                if let Err(e) = res {
                    // 没做成:不等刷新,马上收起「进行中」
                    this.hunk_busy = None;
                    this.diff_anchor.borrow_mut().take();
                    let t = &crate::i18n::t().diff;
                    let title = format!("[{wt_name}] {}", op.label());
                    let note = match e {
                        gtree_core::HunkError::Changed => {
                            Notification::new().with_type(NotificationType::Warning).title(title).message(t.hunk_changed)
                        }
                        gtree_core::HunkError::Unsupported => {
                            Notification::new().with_type(NotificationType::Warning).title(title).message(t.hunk_unsupported)
                        }
                        gtree_core::HunkError::Git(out) => super::common::git_error_notification(title, &out),
                    };
                    window.push_notification(note, cx);
                }
                // 成功、失败都刷新:失败多半是文件刚变过,刷新后看到的才是真的
                workspace.update(cx, |ws, cx| {
                    ws.reload_status(cx);
                    ws.refresh_working_diff(cx);
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 正在跑的按块操作那一块(刷新出新 diff 之后就不算了)
    pub(crate) fn hunk_busy_now(&self, cx: &App) -> Option<(String, u32)> {
        let (key, k, gen) = self.hunk_busy.as_ref()?;
        (self.workspace.read(cx).diff_refresh_gen == *gen).then(|| (key.clone(), *k))
    }
}

#[cfg(test)]
mod tests {
    use super::{build_rows, flatten_hunks, DiffLine, DiffLineKind};
    use gtree_core::{ChangeStatus, FileDiff};

    fn file(old: &str, new: &str) -> FileDiff {
        let (hunks, insertions, deletions) = gtree_core::diff::line_hunks(old, new);
        FileDiff {
            path: "a.txt".into(),
            status: if old.is_empty() { ChangeStatus::Added } else { ChangeStatus::Modified },
            hunks,
            insertions,
            deletions,
            binary: false,
            old_text: Some(old.into()),
            side: None,
        }
    }

    fn numbered(n: usize) -> String {
        (1..=n).map(|i| format!("l{i}\n")).collect()
    }

    /// 去掉新增行 = 旧文件;去掉删除行 = 新文件(折叠行两边都不算)
    fn old_side(lines: &[DiffLine]) -> Vec<&str> {
        lines.iter().filter(|l| matches!(l.kind, DiffLineKind::Context | DiffLineKind::Del)).map(|l| l.text.as_str()).collect()
    }
    fn new_side(lines: &[DiffLine]) -> Vec<&str> {
        lines.iter().filter(|l| matches!(l.kind, DiffLineKind::Context | DiffLineKind::Add)).map(|l| l.text.as_str()).collect()
    }
    fn folds(lines: &[DiffLine]) -> Vec<&str> {
        lines.iter().filter(|l| l.kind == DiffLineKind::Fold).map(|l| l.text.as_str()).collect()
    }

    /// 折叠行的文字跟着界面语言走,断言里也按当前语言算
    fn fold(n: usize) -> String {
        (crate::i18n::t().diff.folded)(n)
    }

    #[test]
    fn full_mode_reconstructs_both_files_with_line_numbers() {
        let old = numbered(30);
        let new = old.replace("l2\n", "l2\nINS\n").replace("l20\n", "CHG\n");
        let lines = flatten_hunks(&file(&old, &new), true);
        assert!(folds(&lines).is_empty(), "全文模式不折叠");
        assert_eq!(old_side(&lines), old.lines().collect::<Vec<_>>());
        assert_eq!(new_side(&lines), new.lines().collect::<Vec<_>>());
        let old_nos: Vec<u32> = lines.iter().filter_map(|l| l.old_no).collect();
        let new_nos: Vec<u32> = lines.iter().filter_map(|l| l.new_no).collect();
        assert_eq!(old_nos, (1..=30).collect::<Vec<_>>());
        assert_eq!(new_nos, (1..=31).collect::<Vec<_>>());
    }

    #[test]
    fn compact_mode_keeps_context_around_change() {
        let old = numbered(30);
        let lines = flatten_hunks(&file(&old, &old.replace("l15\n", "CHG\n")), false);
        assert_eq!(folds(&lines), [fold(11), fold(12)]);
        let ctx: Vec<u32> = lines.iter().filter(|l| l.kind == DiffLineKind::Context).filter_map(|l| l.old_no).collect();
        assert_eq!(ctx, [12, 13, 14, 16, 17, 18]);
    }

    #[test]
    fn compact_mode_keeps_context_after_insert_at_top() {
        // 开头纯插入不占旧行:其后的未改动段要留头部上下文,不能当成「文件开头」处理
        let old = numbered(20);
        let lines = flatten_hunks(&file(&old, &format!("TOP\n{old}")), false);
        assert_eq!(lines[0].kind, DiffLineKind::Add);
        assert_eq!(new_side(&lines)[..4], ["TOP", "l1", "l2", "l3"]);
        assert_eq!(folds(&lines), [fold(17)]);
    }

    #[test]
    fn compact_mode_shows_single_hidden_line_instead_of_folding() {
        let old = numbered(7);
        let lines = flatten_hunks(&file(&old, &old.replace("l4\n", "CHG\n")), false);
        assert!(folds(&lines).is_empty());
        assert_eq!(new_side(&lines).len(), 7);
    }

    #[test]
    fn added_file_is_all_additions() {
        let lines = flatten_hunks(&file("", "a\nb\n"), false);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l.kind == DiffLineKind::Add));
    }

    #[test]
    fn binary_file_has_no_lines() {
        let f = FileDiff { old_text: None, binary: true, ..file("a\n", "b\n") };
        assert!(flatten_hunks(&f, true).is_empty());
    }
    #[test]
    fn all_files_in_one_strip_with_headers() {
        use std::collections::HashSet;
        let a = FileDiff { path: "a.txt".into(), ..file("x\n", "y\n") };
        let bin = FileDiff { path: "b.png".into(), old_text: None, binary: true, ..file("a\n", "b\n") };
        let c = FileDiff { path: "c.txt".into(), ..file("1\n", "1\n2\n") };
        let files = vec![a, bin, c];
        let kinds = |r: &super::DiffRows| r.lines.iter().map(|l| l.kind).collect::<Vec<_>>();
        use DiffLineKind::*;

        let rows = build_rows(&files, &HashSet::new(), &HashSet::new(), false);
        assert_eq!(
            kinds(&rows),
            [Header, HeaderPad, Del, Add, Gap, Header, HeaderPad, Note, Gap, Header, HeaderPad, Context, Add, Gap]
        );
        assert_eq!(&*rows.starts, &[0, 5, 9]);
        // 每一行认得出是哪个文件的(点标题收起 / 复制时要用)
        assert_eq!(rows.file_of(0), Some(0));
        assert_eq!(rows.file_of(4), Some(0));
        assert_eq!(rows.file_of(7), Some(1));
        assert_eq!(rows.file_of(12), Some(2));
        assert!(!rows.meta[1].has_text, "二进制文件没有文本差异");

        // 收起的文件只剩标题
        let hidden: HashSet<String> = ["a.txt".to_string()].into();
        let rows = build_rows(&files, &HashSet::new(), &hidden, false);
        assert_eq!(&kinds(&rows)[..4], [Header, HeaderPad, Gap, Header]);
        assert_eq!(&*rows.starts, &[0, 3, 7]);
    }

    #[test]
    fn tree_mode_orders_content_like_the_file_tree() {
        // git 给的顺序是全路径字节序:Dockerfile(大写 D)排在 config/ 前面;树模式下目录在前、文件在后
        use std::collections::HashSet;
        let mk = |p: &str| FileDiff { path: p.into(), ..file("x\n", "y\n") };
        let files = vec![mk("Dockerfile"), mk("config/nginx.conf"), mk("config/sites/a.conf"), mk("docker-compose.yml")];
        // 同层不分大小写:docker-compose.yml 的「-」排在 Dockerfile 的「f」前面(和侧栏文件树一致)
        assert_eq!(super::tree_order(files.iter().map(|f| f.path.as_str())), [2, 1, 3, 0]);

        let rows = build_rows(&files, &HashSet::new(), &HashSet::new(), true);
        let headers: Vec<&str> = rows.meta.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(headers, ["config/sites/a.conf", "config/nginx.conf", "docker-compose.yml", "Dockerfile"]);
        // starts 按内容区先后升序;file_start 按原下标查
        assert!(rows.starts.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(rows.file_start[0], rows.starts[3], "Dockerfile 的标题在内容区最后一个");
        assert_eq!(rows.file_of(rows.file_start[0]), Some(3));
        // 平铺模式保持 git 的顺序
        let flat = build_rows(&files, &HashSet::new(), &HashSet::new(), false);
        assert_eq!(flat.meta.iter().map(|m| m.path.as_str()).collect::<Vec<_>>(), ["Dockerfile", "config/nginx.conf", "config/sites/a.conf", "docker-compose.yml"]);
        assert_eq!(&*flat.file_start, &*flat.starts);
    }

    #[test]
    fn working_diff_puts_a_title_row_before_each_hunk() {
        use gtree_core::DiffSide;
        // 第 2、10 行改了:两块,中间隔 7 行(仅看变更时折起 1 行)
        let old = numbered(12);
        let new = old.replace("l2\n", "L2\n").replace("l10\n", "L10\n");
        let f = FileDiff { side: Some(DiffSide::Unstaged), ..file(&old, &new) };
        let lines = flatten_hunks(&f, false);
        let k: Vec<DiffLineKind> = lines.iter().map(|l| l.kind).collect();
        use DiffLineKind::*;
        // 第一块:标题在它的上文(l1)之前;第二块:中间只多出 1 行不折叠,标题照样放在最后 3 行上文之前
        assert_eq!(
            k,
            [Hunk(0), Context, Del, Add, Context, Context, Context, Context, Hunk(1), Context, Context, Context, Del, Add, Context, Context]
        );
        // 隔得远的折起来:标题在折叠行之后
        let far = numbered(20).replace("l2\n", "L2\n").replace("l18\n", "L18\n");
        let g = FileDiff { side: Some(DiffSide::Staged), ..file(&numbered(20), &far) };
        let k: Vec<DiffLineKind> = flatten_hunks(&g, false).iter().map(|l| l.kind).collect();
        let fold = k.iter().position(|&x| x == Fold).unwrap();
        assert_eq!(k[fold + 1], Hunk(1));
        assert_eq!(lines[0].text, "@@ -2,1 +2,1 @@");
        // 全文模式也一样:标题后面跟着最多 3 行上文
        let full = flatten_hunks(&f, true);
        let at = full.iter().position(|l| l.kind == Hunk(1)).unwrap();
        assert_eq!(full[at + 1].text, "l7");
        assert!(!full.iter().any(|l| l.kind == Fold));
        // 两个提交之间的对比没有块标题
        assert!(!flatten_hunks(&file(&old, &new), false).iter().any(|l| matches!(l.kind, Hunk(_))));
    }

    #[test]
    fn partially_staged_file_appears_twice_with_its_own_key() {
        use gtree_core::DiffSide;
        use std::collections::HashSet;
        let staged = FileDiff { side: Some(DiffSide::Staged), ..file("a\nb\n", "A\nb\n") };
        let unstaged = FileDiff { side: Some(DiffSide::Unstaged), ..file("A\nb\n", "A\nB\n") };
        let files = vec![staged, unstaged];
        assert_ne!(files[0].key(), files[1].key());
        // 只收起已暂存那份
        let hidden: HashSet<String> = [files[0].key()].into();
        let rows = build_rows(&files, &HashSet::new(), &hidden, true);
        assert_eq!(rows.meta.len(), 2);
        assert_eq!(rows.meta[0].side, Some(DiffSide::Staged), "树模式下同一路径的两份保持「已暂存在前」");
        let second = rows.file_rows(1);
        assert!(second.clone().any(|r| rows.lines[r].kind == DiffLineKind::Hunk(0)));
        assert!(!rows.file_rows(0).any(|r| rows.lines[r].kind == DiffLineKind::Hunk(0)), "收起的那份没有内容");
        // 一块占的行:标题到这块的最后一行上下文
        let span = rows.hunk_span(1, 0).unwrap();
        assert_eq!(rows.lines[span.start].kind, DiffLineKind::Hunk(0));
        assert!(rows.lines[span.clone()].iter().skip(1).all(|l| l.kind.is_content()));
    }
}
