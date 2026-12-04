//! 文件页的「跳到定义」:按住 ⌘ 悬停名字出下划线,⌘ 点击 / F12 / 右键「跳到定义」跳过去;
//! ⌃- / ⌃⇧- 后退 / 前进(和 VS Code 一样)。
//!
//! 定义在哪由 `gtree_core::symbols` 的按名字索引回答(不接语言服务,见 docs/todo.md B12)。
//! 编辑器(gpui-component)自带 ⌘ 悬停 / 点击的交互,只要给它一个 `DefinitionProvider`;
//! 跳转本身一律由 gtree 接管(`show_document`):跨文件要在文件页打开别的文件,同名多处要让人选,
//! 跳之前还要记一步后退。
//!
//! 编辑器只拿得到「第一个候选」,所以完整结果放在共享的 `NavCtx.last` 里,跳的时候从那儿取。
//!
//! ⌘ 悬停的下划线也由 gtree 自己画(`cmd_hover_definition`):编辑器自带的那份滚过一屏就不出了。

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    deferred, div, px, App, Context, Focusable, Hsla, IntoElement, KeyDownEvent, MouseMoveEvent, Pixels, Point, Task,
    UnderlineStyle, WeakEntity, Window,
};
use gpui_component::input::{
    DefinitionProvider, EditorState, Rope, RopeExt as _, ShowDocumentHandler, TextDecoration, TextDecorationCollection,
};
use gpui_component::{h_flex, v_flex, ActiveTheme};
use gtree_core::symbols::{self, Def, Found, Index};

use super::root::{NavPoint, RootView};

/// 跳转后选择框最多列这么多个(同名的太多时只列最像的这些)。
const PICK_MAX: usize = 12;
/// 同一个 worktree 两次刷新索引至少隔这么久(刷新只重解析改过的文件,但要列一遍文件)。
const REFRESH_EVERY: Duration = Duration::from_secs(20);
/// 选择框里一行的高度(路径一行 + 代码一行)。
const PICK_ROW_H: f32 = 46.;

/// 一个 worktree 的索引。刷新在后台对一份拷贝做,做完再换进来 —— 查的时候不会被刷新卡住。
pub(crate) struct WtIndex {
    pub(crate) index: Arc<Mutex<Index>>,
    refreshing: bool,
    last: Option<Instant>,
}

impl WtIndex {
    /// 上次刷新完的时刻(还没刷新完过是 None):⌘P `#` 模式的结果按它判断要不要重排
    pub(crate) fn last_refresh(&self) -> Option<Instant> {
        self.last
    }
}

/// 编辑器的定义提供者和 gtree 共享的状态:上一次查到什么、⌘ 悬停的下划线现在标在哪。
/// 每个文件标签的编辑器看的是哪个文件、用哪份索引,在各自的 [`TabNav`] 里。
#[derive(Default)]
pub(crate) struct NavCtx {
    last: Option<Found>,
    /// 上一次接管跳转的时刻:同一下 ⌘ 点击可能从两条路各来一次(见 `cmd_click_definition`),只跳一次
    jumped_at: Option<Instant>,
    /// ⌘ 悬停的下划线:画在某个编辑器的一组文字装饰里(每个文件标签第一次用时建),现在标着哪一段,正在查哪个词
    hover_deco: Option<TextDecorationCollection>,
    hover_range: Option<std::ops::Range<usize>>,
    hover_query: Option<std::ops::Range<usize>>,
    _hover_task: Option<Task<()>>,
}

pub(crate) type SharedNav = Rc<RefCell<NavCtx>>;

/// 一个文件标签的编辑器看的是哪个文件、用哪个 worktree 的索引(不是代码文件时没有索引)。
#[derive(Default)]
pub(crate) struct TabNav {
    pub(crate) rel: String,
    pub(crate) index: Option<Arc<Mutex<Index>>>,
}

pub(crate) type SharedTabNav = Rc<RefCell<TabNav>>;

/// 同名定义不止一处时的选择框。
pub(crate) struct DefPicker {
    name: String,
    defs: Vec<Def>,
    sel: usize,
}

/// 交给编辑器的定义提供者(每个文件标签的编辑器一个,共享 `NavCtx`)。
pub(crate) struct DefProvider(pub(crate) SharedNav, pub(crate) SharedTabNav);

impl DefinitionProvider for DefProvider {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<lsp_types::LocationLink>>> {
        let (index, rel) = {
            let c = self.1.borrow();
            match c.index.clone() {
                Some(ix) if symbols::Lang::of(&c.rel).is_some() => (ix, c.rel.clone()),
                _ => return Task::ready(Ok(vec![])),
            }
        };
        let src = text.to_string();
        let shared = self.0.clone();
        let bg = cx.background_executor().spawn(async move {
            let found = {
                let ix = index.lock().ok()?;
                symbols::find_definitions(&ix, &rel, &src, offset)?
            };
            let origin = lsp_types::Range::new(position(&src, found.range.0), position(&src, found.range.1));
            Some((found, origin))
        });
        cx.spawn(async move |_cx| {
            let r = bg.await;
            tracing::debug!(offset, found = ?r.as_ref().map(|(f, _)| (f.defs.len(), f.clear)), "definition lookup");
            let Some((found, origin)) = r else {
                return Ok(vec![]);
            };
            let links = found
                .defs
                .iter()
                .enumerate()
                .filter_map(|(i, d)| {
                    let at = lsp_types::Position::new(d.line, d.col);
                    let end = lsp_types::Position::new(d.line, d.col + d.name.chars().count() as u32);
                    Some(lsp_types::LocationLink {
                        origin_selection_range: Some(origin),
                        // 自己的记号:跳的时候按下标从 `last` 里取完整的那一项(见 `show_document_handler`)
                        target_uri: lsp_types::Uri::from_str(&format!("gtree:def/{i}")).ok()?,
                        target_range: lsp_types::Range::new(at, end),
                        target_selection_range: lsp_types::Range::new(at, end),
                    })
                })
                .collect();
            shared.borrow_mut().last = Some(found);
            Ok(links)
        })
    }
}

/// 字节偏移 → 编辑器用的 (行, 字符列)。
fn position(src: &str, offset: usize) -> lsp_types::Position {
    let before = &src[..offset.min(src.len())];
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    lsp_types::Position::new(line, before[line_start..].chars().count() as u32)
}

/// 编辑器要跳转时交给 gtree:是我们的记号就接管(返回 true),否则交还编辑器。
/// 这时编辑器正在被 update,不能回头再改它 —— 推到这一轮之后做。
pub(crate) fn show_document_handler(root: WeakEntity<RootView>, nav: SharedNav) -> ShowDocumentHandler {
    Rc::new(move |params, window, cx| {
        if !params.uri.as_str().starts_with("gtree:def/") {
            return false;
        }
        let Some(found) = nav.borrow().last.clone() else { return true };
        {
            let mut c = nav.borrow_mut();
            if c.jumped_at.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
                tracing::debug!("definition jump ignored (same click already jumped)");
                return true;
            }
            c.jumped_at = Some(Instant::now());
        }
        let root = root.clone();
        window.defer(cx, move |window, cx| {
            let _ = root.update(cx, |this, cx| this.def_found(found, window, cx));
        });
        true
    })
}

/// 编辑器里窗口坐标 `pos` 处的字节偏移;不在文字上(编辑器外、行号栏、行尾之后)给 None。
///
/// 编辑器自己的「点 → 偏移」是私有的;公开的 `character_index_for_point` 和它的 ⌘ 悬停一样,
/// 用**带滚动偏移**的 `last_bounds` 判断点在不在范围里,滚过一屏就永远是 None。这里只用公开的
/// `range_to_bounds`(编辑器画 ⌘ 悬停的点击区也用它,滚动后照样对):先比行首 / 行尾的位置找到鼠标在哪一行
/// (自动换行时一行占几个视觉行),再在这一行里按 (视觉行, x) 二分。
fn offset_at(e: &EditorState, pos: Point<Pixels>) -> Option<usize> {
    if !e.input_bounds().contains(&pos) {
        return None;
    }
    let text = e.text();
    let rows = e.visible_row_range()?;
    let n = text.lines_len();
    let caret = |off: usize| e.range_to_bounds(&(off..off));
    for row in rows.start..rows.end.min(n) {
        let start = text.line_start_offset(row);
        let Some(b) = caret(start) else { continue };
        // 自动换行时一行占几个视觉行:纵向范围从行首那格的上沿到行尾那格的下沿
        let end = text.line_end_offset(row);
        let bottom = caret(end).map_or(b.bottom(), |e| e.bottom().max(b.bottom()));
        if pos.y < b.top() || pos.y >= bottom {
            continue;
        }
        // 折叠起来的行在布局里没有,它的行首会被算到下一个看得见的行上:和下一行重合就是被折叠了
        if row + 1 < n && caret(text.line_start_offset(row + 1)) == Some(b) {
            continue;
        }
        let line = text.slice_line(row).to_string();
        let cuts: Vec<usize> = line.char_indices().map(|(i, _)| i).chain([line.len()]).collect();
        // 各字符的格子按 (视觉行, x) 单调:「在鼠标之前」= 在上面的视觉行,或同一视觉行里 x 不超过鼠标
        let before = |k: usize| -> Option<bool> {
            let c = caret(start + cuts[k])?;
            Some(c.bottom() <= pos.y || (c.top() <= pos.y && c.left() <= pos.x))
        };
        if !before(0)? {
            return None;
        }
        let (mut lo, mut hi) = (0, cuts.len() - 1);
        if before(hi)? {
            return None; // 在行尾之后
        }
        // 不变式:before(lo) 且 !before(hi)
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if before(mid)? {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        // 换行处那一格的位置可前可后,这里不细分:鼠标落在某个视觉行行尾后的那点空白里,算作这一视觉行最后一个字
        let a = caret(start + cuts[lo])?;
        if !(a.top() <= pos.y && pos.y < a.bottom()) {
            return None;
        }
        return Some(start + cuts[lo]);
    }
    None
}

/// 第 `line` 行(0 起)第 `col` 个字符起、`len` 个字符长的字节范围;越界的夹回行内。
pub(crate) fn char_range_in_line(text: &str, line: usize, col: usize, len: usize) -> std::ops::Range<usize> {
    let line_start = text.split_inclusive('\n').take(line).map(str::len).sum::<usize>().min(text.len());
    let line_text = text[line_start..].split('\n').next().unwrap_or("");
    let byte_at = |n: usize| line_text.char_indices().nth(n).map_or(line_text.len(), |(i, _)| i);
    let start = byte_at(col);
    let end = byte_at(col + len).max(start);
    line_start + start..line_start + end
}

impl RootView {
    /// 某个文件标签载入了一个文件:告诉它的定义提供者看的是哪个,并确保这个 worktree 的索引在建 / 是新的。
    pub(crate) fn code_nav_loaded(&mut self, nav: &SharedTabNav, root: &Path, rel: &str, cx: &mut Context<Self>) {
        self.clear_cmd_hover(cx);
        if symbols::Lang::of(rel).is_none() {
            *nav.borrow_mut() = TabNav { rel: rel.to_string(), index: None };
            return;
        }
        let index = self.ensure_code_index(root, cx);
        *nav.borrow_mut() = TabNav { rel: rel.to_string(), index: Some(index) };
        self.code_nav.borrow_mut().last = None;
    }

    /// 这个 worktree 的索引;没建过就建,上次刷新够久了就在后台增量刷新。
    pub(crate) fn ensure_code_index(&mut self, root: &Path, cx: &mut Context<Self>) -> Arc<Mutex<Index>> {
        let wt = self.code_indexes.entry(root.to_path_buf()).or_insert_with(|| WtIndex {
            index: Arc::new(Mutex::new(Index::default())),
            refreshing: false,
            last: None,
        });
        let index = wt.index.clone();
        if !wt.refreshing && wt.last.is_none_or(|t| t.elapsed() >= REFRESH_EVERY) {
            wt.refreshing = true;
            let base = index.lock().map(|ix| ix.clone()).unwrap_or_default();
            let (root, target) = (root.to_path_buf(), index.clone());
            cx.spawn(async move |this, cx| {
                let started = Instant::now();
                let r = root.clone();
                let fresh = cx
                    .background_executor()
                    .spawn(async move {
                        let mut ix = base;
                        let n = ix.refresh(&r);
                        (ix, n)
                    })
                    .await;
                tracing::debug!(root = %root.display(), parsed = fresh.1, ms = started.elapsed().as_millis() as u64, "code index refreshed");
                if let Ok(mut slot) = target.lock() {
                    *slot = fresh.0;
                }
                let _ = this.update(cx, |this, _| {
                    if let Some(wt) = this.code_indexes.get_mut(&root) {
                        wt.refreshing = false;
                        wt.last = Some(Instant::now());
                    }
                });
            })
            .detach();
        }
        index
    }

    /// ⌘ 点击编辑器(在编辑器外层接的鼠标按下,编辑器自己先处理完):按光标处查定义并跳过去。
    ///
    /// 编辑器自带的 ⌘ 点击要先有「⌘ 悬停查到了定义」才认,而它判断鼠标在不在自己范围里用的是
    /// **带上滚动偏移**的边框(gpui-component 0.7.1 的 `last_bounds`):往下滚过一屏之后,
    /// 鼠标永远被当成在编辑器外面,悬停查询根本不发,⌘ 点击也就没反应 —— 只有文件开头那一屏能跳。
    /// 所以这里不依赖悬停:编辑器已经把光标放到点击处,补派一个「跳到定义」(和 F12 同一条路)。
    /// 悬停那条路也成功时两边各来一次,`show_document_handler` 里按时间去重。
    pub(crate) fn cmd_click_definition(&mut self, key: &super::file_tab::TabKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.file_tabs.get(key) else { return };
        if tab.nav.borrow().index.is_none() {
            return;
        }
        let h = tab.editor.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| {
            if !h.is_focused(window) {
                window.focus(&h, cx);
            }
            window.dispatch_action(Box::new(gpui_component::input::GoToDefinition), cx);
        });
    }

    /// 按住 ⌘ 在编辑器上移动鼠标:鼠标下的名字查得到定义就标下划线(像链接),松开 ⌘ 或移开就去掉。
    ///
    /// 编辑器自带这个,但它判断鼠标在不在自己范围里用的是带滚动偏移的边框(见 `cmd_click_definition`),
    /// 滚过一屏就不再出下划线。这里在编辑器外层接鼠标移动,自己算鼠标下是哪个字(`offset_at`),
    /// 用同一个定义提供者查,标在编辑器公开的文字装饰上。编辑器自己认得的位置(第一屏)仍交给它。
    pub(crate) fn cmd_hover_definition(&mut self, key: &super::file_tab::TabKey, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.modifiers;
        let want = m.secondary() && !m.alt && !m.shift && ev.pressed_button.is_none();
        let Some((editor, tab_nav)) = self.file_tabs.get(key).map(|t| (t.editor.clone(), t.nav.clone())) else { return };
        let offset = if want && tab_nav.borrow().index.is_some() {
            let e = editor.read(cx);
            // 编辑器自己认得这个位置(第一屏)时交给它,别两份一起标:它把自己的下划线样式追加在已排好序的
            // 高亮后面,再和我们的装饰合并时顺序乱了,整个文件的语法高亮都会消失(实测)
            if e.text_bounds().is_some_and(|b| b.contains(&ev.position)) {
                None
            } else {
                offset_at(e, ev.position)
            }
        } else {
            None
        };
        let Some(offset) = offset else {
            self.clear_cmd_hover(cx);
            return;
        };
        {
            let c = self.code_nav.borrow();
            let inside = |r: &Option<std::ops::Range<usize>>| r.as_ref().is_some_and(|r| r.contains(&offset));
            if inside(&c.hover_range) || inside(&c.hover_query) {
                return;
            }
        }
        // 换了个词:先去掉旧的下划线,再查这个
        self.clear_cmd_hover(cx);
        let rope = editor.read(cx).text().clone();
        let Some(word) = rope.word_range(offset).filter(|r| !r.is_empty()) else { return };
        let lookup = DefProvider(self.code_nav.clone(), tab_nav).definitions(&rope, offset, window, cx);
        let query = word.clone();
        let key = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let links = lookup.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.code_nav.borrow().hover_query.as_ref() != Some(&word) {
                    return;
                }
                this.code_nav.borrow_mut().hover_query = None;
                let Some(first) = links.first() else { return };
                // 下划线标在查到的那个名字上(编辑器自带的也这样取),没给就标整个词
                let range = first
                    .origin_selection_range
                    .map(|r| rope.position_to_offset(&r.start)..rope.position_to_offset(&r.end))
                    .filter(|r| !r.is_empty())
                    .unwrap_or(word);
                let theme = cx.theme();
                let mut style = theme.highlight_theme.style("link_text").unwrap_or_default();
                if style.color.is_none() {
                    style.color = Some(theme.link);
                }
                style.underline = Some(UnderlineStyle { thickness: px(1.), ..Default::default() });
                let Some(deco) = this.cmd_hover_deco(&key, cx) else { return };
                deco.set(vec![TextDecoration::new(range.clone(), style)], cx);
                let mut c = this.code_nav.borrow_mut();
                c.hover_range = Some(range);
                c.hover_deco = Some(deco);
            });
        });
        let mut c = self.code_nav.borrow_mut();
        c.hover_query = Some(query);
        c._hover_task = Some(task);
    }

    /// 这个文件标签的编辑器上 ⌘ 悬停下划线用的那组装饰(第一次用时建,之后一直复用)。
    fn cmd_hover_deco(&mut self, key: &super::file_tab::TabKey, cx: &mut Context<Self>) -> Option<TextDecorationCollection> {
        let tab = self.file_tabs.get_mut(key)?;
        if let Some(d) = tab.hover_deco.clone() {
            return Some(d);
        }
        let d = tab.editor.update(cx, |e, cx| e.create_decorations_collection(vec![], cx));
        tab.hover_deco = Some(d.clone());
        Some(d)
    }

    /// 去掉 ⌘ 悬停的下划线,停掉还没回来的查询。
    pub(crate) fn clear_cmd_hover(&mut self, cx: &mut Context<Self>) {
        let deco = {
            let mut c = self.code_nav.borrow_mut();
            c.hover_query = None;
            c._hover_task = None;
            c.hover_range.take().and(c.hover_deco.take())
        };
        if let Some(d) = deco {
            d.clear(cx);
        }
    }

    /// 编辑器要跳了:明显胜出就直接跳,同名多处、分不出谁更像就弹选择框。
    pub(crate) fn def_found(&mut self, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = found.defs.first().cloned() else { return };
        if found.clear {
            self.jump_to_def(first, window, cx);
            return;
        }
        let mut defs = found.defs;
        defs.truncate(PICK_MAX);
        self.def_picker = Some(DefPicker { name: first.name.clone(), defs, sel: 0 });
        window.focus(&self.def_picker_focus, cx);
        cx.notify();
    }

    /// 跳到一处定义:先记一步后退,同一文件直接选中名字,别的文件打开后再选中。
    pub(crate) fn jump_to_def(&mut self, d: Def, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(path = %d.path, line = d.line + 1, name = %d.name, "jump to definition");
        let from = self.nav_here(cx);
        self.nav_back.push(from);
        self.nav_fwd.clear();
        let len = d.name.chars().count();
        let cur = self.current_file_key(cx).filter(|k| k.2 == d.path).and_then(|k| self.file_tabs.get(&k)).map(|t| t.editor.clone());
        if let Some(editor) = cur {
            editor.update(cx, |e, cx| {
                let text = e.value().to_string();
                let range = char_range_in_line(&text, d.line as usize, d.col as usize, len);
                e.focus(window, cx);
                e.set_selected_range(range, cx);
            });
        } else {
            self.open_file_in_main(d.path.clone(), Some((d.line as usize, Some((d.col as usize, len)))), cx);
        }
        let mut here = self.nav_point(cx);
        here.line = Some(d.line as usize);
        self.nav_last = Some(here);
        cx.notify();
    }

    /// 在已经开着的这个文件标签里跳到 `range`(⌃G 跳行):先记一步后退,再选中、把键盘给编辑器。
    pub(crate) fn jump_in_file(&mut self, key: &super::file_tab::TabKey, range: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.file_tabs.get(key).map(|t| t.editor.clone()) else { return };
        let from = self.nav_here(cx);
        self.nav_back.push(from);
        self.nav_fwd.clear();
        let line = {
            let e = editor.read(cx);
            gpui_component::input::RopeExt::offset_to_point(e.text(), range.start).row
        };
        editor.update(cx, |e, cx| {
            e.focus(window, cx);
            e.set_selected_range(range, cx);
        });
        let mut here = self.nav_point(cx);
        here.line = Some(line);
        self.nav_last = Some(here);
        cx.notify();
    }

    /// 现在的位置,在文件页时带上光标所在行(后退回来要回到这一行)。
    pub(crate) fn nav_here(&self, cx: &App) -> NavPoint {
        let mut p = self.nav_point(cx);
        if p.file.is_some() {
            if let Some(e) = self.cur_editor(cx) {
                let e = e.read(cx);
                let text = e.value();
                let at = e.cursor().min(text.len());
                p.line = Some(text[..at].matches('\n').count());
            }
        }
        p
    }

    pub(crate) fn close_def_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.def_picker.take().is_some() {
            // 焦点还给编辑器,快捷键和方向键才接着有用
            match self.cur_editor(cx) {
                Some(e) => window.focus(&e.read(cx).focus_handle(cx), cx),
                None => window.focus(&self.focus_handle, cx),
            }
            cx.notify();
        }
    }

    fn def_pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.def_picker.take() else { return };
        if let Some(d) = p.defs.get(ix).cloned() {
            self.jump_to_def(d, window, cx);
        }
    }

    pub(crate) fn render_def_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, bg, accent): (Hsla, Hsla, Hsla, Hsla, Hsla) =
            (theme.foreground, theme.muted_foreground, theme.border, theme.popover, theme.accent);
        let mono = theme.mono_font_family.clone();
        let t = &crate::i18n::t().file;
        let Some(p) = self.def_picker.as_ref() else { return div().into_any_element() };
        let n = p.defs.len();
        let sel = p.sel;
        let rows = p.defs.iter().enumerate().map(|(i, d)| {
            v_flex()
                .id(("def-pick", i))
                .flex_none()
                .h(px(PICK_ROW_H))
                .px_2()
                .justify_center()
                .gap_0p5()
                .rounded_md()
                .cursor_pointer()
                .when(i == sel, |r| r.bg(accent))
                .child(
                    h_flex()
                        .min_w_0()
                        .text_sm()
                        .child(div().flex_initial().min_w_0().truncate().text_color(fg).child(d.path.clone()))
                        .child(div().flex_none().text_color(muted).child(format!(":{}", d.line + 1))),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_family(mono.clone())
                        .text_color(muted)
                        .child(super::common::one_line(&d.snippet)),
                )
                // 鼠标真的移动了才改选中(停着的鼠标不抢键盘选中,见 `common::when_pointer_moved`)
                .on_mouse_move(super::common::when_pointer_moved(cx.listener(move |this, _, _w, cx| {
                    if let Some(p) = this.def_picker.as_mut().filter(|p| p.sel != i) {
                        p.sel = i;
                        cx.notify();
                    }
                })))
                .on_click(cx.listener(move |this, _, window, cx| this.def_pick(i, window, cx)))
        });
        let panel = v_flex()
            .occlude()
            .w(px(560.))
            .p_1()
            .gap_0p5()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(bg)
            .shadow_lg()
            .child(div().flex_none().px_2().pt_1().pb_1().text_xs().text_color(muted).child((t.def_title)(&p.name, n)))
            .children(rows)
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .pt_1()
                    .pb_0p5()
                    .border_t_1()
                    .border_color(border)
                    .text_xs()
                    .text_color(muted)
                    .child(t.def_hint),
            );
        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .track_focus(&self.def_picker_focus)
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    let Some(p) = this.def_picker.as_mut() else { return };
                    match ev.keystroke.key.as_str() {
                        "up" => p.sel = (p.sel + n - 1) % n,
                        "down" | "tab" => p.sel = (p.sel + 1) % n,
                        "enter" => {
                            let i = p.sel;
                            this.def_pick(i, window, cx);
                        }
                        "escape" => this.close_def_picker(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                    cx.notify();
                }))
                .child(
                    div()
                        .id("def-picker-scrim")
                        .absolute()
                        .size_full()
                        .on_click(cx.listener(|this, _, window, cx| this.close_def_picker(window, cx))),
                )
                .child(h_flex().absolute().top(px(120.)).left_0().right_0().justify_center().child(panel)),
        )
        .with_priority(2)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{char_range_in_line, position};

    #[test]
    fn 按字符列取范围() {
        let t = "a\n中文 foo\nx";
        let r = char_range_in_line(t, 1, 3, 3);
        assert_eq!(&t[r], "foo");
        // 越界夹回行内
        let r = char_range_in_line(t, 2, 5, 3);
        assert_eq!(&t[r], "");
    }

    #[test]
    fn 字节偏移换成行与字符列() {
        let s = "ab\n中文x";
        let p = position(s, s.find('x').unwrap());
        assert_eq!((p.line, p.character), (1, 2));
    }
}
