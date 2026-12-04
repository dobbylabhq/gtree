//! 文件页编辑器的几条 VS Code 式命令:⌘/ 行注释、⌘D / ⌘⇧L 选中相同的词、⌘⌥F 查找替换、面包屑,
//! 以及 ⌘P 浮层 `:` `@` `#` 模式要用的「当前文件的符号」。文字运算在 [`crate::editor_ops`](有单元测试)。
//!
//! ## ⌘D / ⌘⇧L 怎么做出多个选区
//! 编辑器(gpui-component 0.7.1)支持多光标、多选区,但**公开接口只能设一个选区**(`set_selected_range` 会去掉
//! 其余光标),加光标只有 ⌥ 点击、⌘⌥↑↓ 两条路。所以这里走它自己的路:
//! 1. 把唯一的选区收成第一处的起点;
//! 2. 对其余每处的起点模拟一次 ⌥ 点击(看不见的先滚过去,等一帧排好版再点);
//! 3. 再派 N 次 `SelectRight`(N = 词的字数)—— 它对**每个**光标都往右扩,于是每处都选中了那个词。
//!
//! 第一处一直是编辑器的「主选区」(`selected_range()` 读到的就是它),据此判断上一次 ⌘D 之后用户有没有动过选区。

use std::ops::Range;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{EditorState, RopeExt};
use gpui_component::{h_flex, ActiveTheme};
use gtree_core::symbols::{self, Def};

use super::common::licon;
use super::file_tab::TabKey;
use super::root::RootView;
use crate::editor_ops;
use crate::state::file_buffer::BufKind;

actions!(gtree, [GoToLine, GoToSymbol, GoToWorkspaceSymbol, FindReplace, ToggleLineComment, SelectNextOccurrence, SelectAllOccurrences, ToggleSoftWrap,
    MoveLineUp, MoveLineDown, CopyLineUp, CopyLineDown, DeleteLine, SelectLine, InsertLineBelow, InsertLineAbove, ToggleBlockComment,
    FoldHere, UnfoldHere, FoldAll, UnfoldAll]);

/// 上一次 ⌘D 选到了哪些(第一处是主选区)。内容一改、主选区一动就作废。
pub(crate) struct Occ {
    needle: String,
    whole_word: bool,
    ranges: Vec<Range<usize>>,
    /// 内容的 (version, edit_gen):改过就作废
    stamp: (u64, u64),
}

/// 一次「做出这些选区」:按帧推进(看不见的位置要先滚过去、等排好版才点得到)。
struct OccJob {
    editor: Entity<EditorState>,
    /// 还没加光标的起点
    starts: Vec<usize>,
    /// 每处选几个字
    chars: usize,
    /// 做完停在哪(⌘D:新加的那处看得见的位置;⌘⇧L:原来的位置)
    reveal: Option<usize>,
    reveal_scroll: Point<Pixels>,
    /// 上一次滚过去找的起点,和同一个起点滚了几次还看不见(折叠起来了之类):够了就跳过它
    last: Option<usize>,
    tries: u8,
}

impl RootView {
    /// 挂到根节点上的编辑器命令。
    pub(crate) fn editor_cmd_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(|this, _: &GoToLine, window, cx| this.open_palette_mode(":", window, cx)))
            .on_action(cx.listener(|this, _: &GoToSymbol, window, cx| this.open_palette_mode("@", window, cx)))
            .on_action(cx.listener(|this, _: &GoToWorkspaceSymbol, window, cx| this.open_palette_mode("#", window, cx)))
            .on_action(cx.listener(|this, _: &FindReplace, window, cx| this.open_find_replace(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleLineComment, window, cx| this.toggle_line_comment(window, cx)))
            .on_action(cx.listener(|this, _: &SelectNextOccurrence, window, cx| this.select_occurrences(false, window, cx)))
            .on_action(cx.listener(|this, _: &SelectAllOccurrences, window, cx| this.select_occurrences(true, window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSoftWrap, window, cx| this.toggle_soft_wrap(window, cx)))
            .on_action(cx.listener(|this, _: &MoveLineUp, window, cx| this.line_edit(window, cx, |t, s| editor_ops::move_lines(t, s, true))))
            .on_action(cx.listener(|this, _: &MoveLineDown, window, cx| this.line_edit(window, cx, |t, s| editor_ops::move_lines(t, s, false))))
            .on_action(cx.listener(|this, _: &CopyLineUp, window, cx| this.line_edit(window, cx, |t, s| Some(editor_ops::copy_lines(t, s, true)))))
            .on_action(cx.listener(|this, _: &CopyLineDown, window, cx| this.line_edit(window, cx, |t, s| Some(editor_ops::copy_lines(t, s, false)))))
            .on_action(cx.listener(|this, _: &DeleteLine, window, cx| this.line_edit(window, cx, |t, s| Some(editor_ops::delete_lines(t, s)))))
            .on_action(cx.listener(|this, _: &SelectLine, window, cx| this.select_line(window, cx)))
            // ⌘↩ 在编辑器里是「下面插一行」,但有委派卡片等着时仍是批准(卡片优先,同全局的 ⌘↩)
            .on_action(cx.listener(|this, _: &InsertLineBelow, window, cx| {
                if !this.rpc_key_decide(true, window, cx) {
                    this.line_edit(window, cx, |t, s| Some(editor_ops::insert_line(t, s, false)));
                }
            }))
            .on_action(cx.listener(|this, _: &InsertLineAbove, window, cx| this.line_edit(window, cx, |t, s| Some(editor_ops::insert_line(t, s, true)))))
            .on_action(cx.listener(|this, _: &ToggleBlockComment, window, cx| this.toggle_block_comment(window, cx)))
            .on_action(cx.listener(|this, _: &FoldHere, window, cx| this.fold_cmd(Some(true), window, cx)))
            .on_action(cx.listener(|this, _: &UnfoldHere, window, cx| this.fold_cmd(Some(false), window, cx)))
            .on_action(cx.listener(|this, _: &FoldAll, window, cx| this.fold_all(true, window, cx)))
            .on_action(cx.listener(|this, _: &UnfoldAll, window, cx| this.fold_all(false, window, cx)))
    }

    /// ⌥Z:这个标签切换自动换行(同 VS Code)。默认代码不换行、长行横向滚动,Markdown 换行。
    /// 真正去设编辑器的是 `render_file_view`(看 `wrap_flipped` 算出的和已设的 `wrap` 不一致就重排)。
    pub(crate) fn toggle_soft_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _)) = self.edit_target(window, cx) else { return };
        if let Some(tab) = self.file_tabs.get_mut(&key) {
            tab.wrap_flipped = !tab.wrap_flipped;
            cx.notify();
        }
    }

    /// 编辑命令作用在哪个编辑器上:焦点在哪个文件编辑器里就是它;焦点在根视图上(从命令面板、菜单过来)
    /// 就是当前文件标签的。焦点在终端、输入框里不算(菜单的快捷键在那里按下时别去改文件)。
    fn edit_target(&self, window: &Window, cx: &App) -> Option<(TabKey, Entity<EditorState>)> {
        if let Some((k, t)) = self.file_tabs.iter().find(|(_, t)| t.editor.read(cx).focus_handle(cx).is_focused(window)) {
            return Some((k.clone(), t.editor.clone()));
        }
        if !self.focus_handle.is_focused(window) {
            return None;
        }
        let key = self.current_file_key(cx)?;
        let e = self.cur_editor(cx)?;
        Some((key, e))
    }

    /// ⌘⌥F:当前文件的查找替换条(编辑器自带的 Replace;⌘⇧F 永远是全局搜索)。
    fn open_find_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.cur_editor(cx) else { return };
        let h = e.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        window.defer(cx, |window, cx| window.dispatch_action(Box::new(gpui_component::input::Replace), cx));
    }

    /// ⌘/:选中的行加 / 去行注释(按语言),一步撤销。
    fn toggle_line_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, editor)) = self.edit_target(window, cx) else { return };
        if !self.file_tabs.get(&key).is_some_and(|t| t.buf.read(cx).editable()) {
            return;
        }
        editor.update(cx, |e, cx| {
            let text = e.value().to_string();
            let Some(style) = editor_ops::comment_style_for(&key.2, &text) else { return };
            let Some(edit) = editor_ops::toggle_comment(&text, e.selected_range(), style) else { return };
            e.set_selected_range(edit.range.clone(), cx);
            e.replace(edit.text, window, cx);
            e.set_selected_range(edit.sel, cx);
        });
    }

    /// ⌥↑↓ / ⇧⌥↑↓ / ⌘⇧K:按 `f` 算出的改动整段换掉(一步撤销),再设好选区。只读文件不动。
    /// 只作用在主选区上(编辑器的公开接口只能拿到一个选区,见 CLAUDE.md 多光标那条)。
    fn line_edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&str, std::ops::Range<usize>) -> Option<editor_ops::Edit>,
    ) {
        let Some((key, editor)) = self.edit_target(window, cx) else { return };
        if !self.file_tabs.get(&key).is_some_and(|t| t.buf.read(cx).editable()) {
            return;
        }
        editor.update(cx, |e, cx| {
            let text = e.value().to_string();
            let Some(edit) = f(&text, e.selected_range()) else { return };
            e.set_selected_range(edit.range.clone(), cx);
            e.replace(edit.text, window, cx);
            e.set_selected_range(edit.sel, cx);
        });
    }

    /// ⇧⌥A:选中的一段包上 / 去掉块注释;语言没有块注释(Python、Shell……)就按 ⌘/ 处理。
    fn toggle_block_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, _)) = self.edit_target(window, cx) else { return };
        match editor_ops::block_comment_for(&key.2) {
            Some((open, close)) => self.line_edit(window, cx, |t, s| Some(editor_ops::toggle_block_comment(t, s, open, close))),
            None => self.toggle_line_comment(window, cx),
        }
    }

    /// ⌥⌘[ / ⌥⌘]:折起 / 展开光标所在的块(折叠本身是编辑器的,行号栏的箭头也能点)。折起后光标挪到块的首行行尾,
    /// 不留在被藏起来的行里。
    fn fold_cmd(&mut self, fold: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, editor)) = self.edit_target(window, cx) else { return };
        editor.update(cx, |e, cx| {
            let text = e.value().to_string();
            let at = e.selected_range().start.min(text.len());
            let line = text[..at].matches('\n').count();
            let pairs = |v: Vec<gpui_component::input::FoldRange>| v.into_iter().map(|r| (r.start_line, r.end_line)).collect::<Vec<_>>();
            let (cands, folded) = (pairs(e.fold_candidates()), pairs(e.folded_ranges()));
            match fold {
                Some(true) => {
                    let Some(start) = editor_ops::fold_target(&cands, &folded, line) else { return };
                    e.set_folds(&[start], true, cx);
                    // 光标去块首行的行尾
                    let mut off = 0;
                    for _ in 0..start {
                        off = text[off..].find('\n').map_or(text.len(), |i| off + i + 1);
                    }
                    let end = text[off..].find('\n').map_or(text.len(), |i| off + i);
                    if line != start {
                        e.set_selected_range(end..end, cx);
                    }
                }
                _ => {
                    if let Some(start) = editor_ops::unfold_target(&folded, line) {
                        e.set_folds(&[start], false, cx);
                    }
                }
            }
        });
    }

    /// ⌘K ⌘0 / ⌘K ⌘J:全部折起 / 全部展开。全部折起时光标挪到它所在那一层最外面的块的首行,不留在藏起来的行里。
    fn fold_all(&mut self, fold: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, editor)) = self.edit_target(window, cx) else { return };
        editor.update(cx, |e, cx| {
            if fold {
                let starts: Vec<usize> = e.fold_candidates().iter().map(|r| r.start_line).collect();
                let text = e.value().to_string();
                let at = e.selected_range().start.min(text.len());
                let line = text[..at].matches('\n').count();
                let outer = e.fold_candidates().iter().filter(|r| r.start_line < line && line <= r.end_line).map(|r| r.start_line).min();
                e.set_folds(&starts, true, cx);
                if let Some(start) = outer {
                    let off = text.split_inclusive('\n').take(start).map(str::len).sum::<usize>();
                    let end = text[off..].find('\n').map_or(text.len(), |i| off + i);
                    e.set_selected_range(end..end, cx);
                }
            } else {
                let starts: Vec<usize> = e.folded_ranges().iter().map(|r| r.start_line).collect();
                e.set_folds(&starts, false, cx);
            }
        });
    }

    /// ⌘L:选中整行,再按往下多选一行。
    fn select_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, editor)) = self.edit_target(window, cx) else { return };
        editor.update(cx, |e, cx| {
            let r = editor_ops::select_line(&e.value(), e.selected_range());
            e.set_selected_range(r, cx);
        });
    }

    /// ⌘D(`all` = false):没选中时先选中光标处的词;选中了就把下一处相同的也加进来。
    /// ⌘⇧L(`all` = true):所有相同的一起选中。做法见模块说明。
    fn select_occurrences(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.occ_busy {
            return;
        }
        let Some((key, editor)) = self.edit_target(window, cx) else { return };
        let Some(tab) = self.file_tabs.get_mut(&key) else { return };
        let b = tab.buf.read(cx);
        if b.kind != BufKind::Text {
            return;
        }
        let stamp = (b.version, b.edit_gen);
        let (text, sel) = {
            let e = editor.read(cx);
            (e.value().to_string(), e.selected_range())
        };
        let valid = tab.occ.as_ref().is_some_and(|o| o.stamp == stamp && o.ranges.first() == Some(&sel));
        if !valid {
            if sel.is_empty() {
                let Some(word) = editor_ops::word_range_at(&text, sel.start) else { return };
                tab.occ = Some(Occ { needle: text[word.clone()].to_string(), whole_word: true, ranges: vec![word.clone()], stamp });
                editor.update(cx, |e, cx| e.set_selected_range(word, cx));
                if !all {
                    return;
                }
            } else {
                tab.occ = Some(Occ { needle: text[sel.clone()].to_string(), whole_word: false, ranges: vec![sel.clone()], stamp });
            }
        }
        let Some(occ) = tab.occ.as_mut() else { return };
        let found = editor_ops::find_all(&text, &occ.needle, occ.whole_word);
        let reveal = if all {
            let first = occ.ranges[0].clone();
            occ.ranges = std::iter::once(first.clone()).chain(found.into_iter().filter(|r| *r != first)).collect();
            None
        } else {
            let Some(next) = editor_ops::next_occurrence(&found, &occ.ranges) else { return };
            occ.ranges.push(next.clone());
            Some(next.start)
        };
        if occ.ranges.len() < 2 {
            return;
        }
        let ranges = occ.ranges.clone();
        let chars = occ.needle.chars().count();
        tracing::debug!(n = ranges.len(), all, "select occurrences");
        self.occ_busy = true;
        let reveal_scroll = editor.read(cx).scroll_offset();
        editor.update(cx, |e, cx| {
            e.focus(window, cx);
            e.set_selected_range(ranges[0].start..ranges[0].start, cx);
        });
        let job = OccJob { editor, starts: ranges[1..].iter().map(|r| r.start).collect(), chars, reveal, reveal_scroll, last: None, tries: 0 };
        let view = cx.entity();
        // 刚改了选区:等这一帧画完(主光标的位置排好版)再开始点
        window.on_next_frame(move |window, cx| occ_step(view, job, window, cx));
    }

    /// 当前文件的符号(后台解析,按内容版本缓存):面包屑、⌘⇧O 都用它。返回的可能是上一版内容的(新的在算)。
    pub(crate) fn file_outline(&mut self, key: &TabKey, cx: &mut Context<Self>) -> Option<&[Def]> {
        let lang = symbols::Lang::of(&key.2)?;
        let tab = self.file_tabs.get_mut(key)?;
        let b = tab.buf.read(cx);
        // 大文件不解析符号(面包屑、⌘⇧O 都空着)
        if b.kind != BufKind::Text || b.large {
            return None;
        }
        let stamp = (b.version, b.edit_gen);
        if !tab.outline.as_ref().is_some_and(|(s, _)| *s == stamp) && !tab.outline_busy {
            tab.outline_busy = true;
            let (src, rel, k) = (b.text.clone(), key.2.clone(), key.clone());
            cx.spawn(async move |this, cx| {
                let defs = cx.background_executor().spawn(async move { symbols::defs_in(lang, &rel, &src) }).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(t) = this.file_tabs.get_mut(&k) {
                        t.outline = Some((stamp, defs));
                        t.outline_busy = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.file_tabs.get(key)?.outline.as_ref().map(|(_, d)| d.as_slice())
    }

    /// 文件块里编辑器上方那条细细的面包屑:`目录 › 文件 › 当前符号`。点目录 / 文件在文件树里定位,点符号列出本文件的符号。
    pub(crate) fn render_breadcrumb(&mut self, key: &TabKey, cx: &mut Context<Self>) -> AnyElement {
        let line = self.file_tabs.get(key).map(|t| {
            let e = t.editor.read(cx);
            let off = e.cursor().min(e.text().len());
            RopeExt::offset_to_point(e.text(), off).row as u32
        });
        let syms: Vec<(String, &'static str)> = match (line, self.file_outline(key, cx)) {
            (Some(line), Some(defs)) => editor_ops::enclosing_defs(defs, line).into_iter().map(|d| (d.name.clone(), d.kind)).collect(),
            _ => vec![],
        };
        let theme = cx.theme();
        let (fg, muted, accent, border) = (theme.foreground, theme.muted_foreground, theme.accent, theme.border);
        let t = &crate::i18n::t().editor;
        let parts: Vec<&str> = key.2.split('/').collect();
        let (dirs, file) = parts.split_at(parts.len().saturating_sub(1));
        let sep = || div().flex_none().text_color(muted.opacity(0.6)).child("›");
        let seg = |id: SharedString| {
            div()
                .id(id)
                .flex_none()
                .whitespace_nowrap()
                .px_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(move |s| s.bg(accent).text_color(fg))
        };
        let mut row = h_flex().id(SharedString::from(format!("crumbs-{}-{}", key.1, key.2))).flex_1().min_w_0().overflow_hidden().gap_0p5().items_center();
        // 目录太深:中间的收成「…」(头一层和最后两层留着)
        let shown: Vec<(usize, &str)> = if dirs.len() > 4 {
            let mut v = vec![(0, dirs[0]), (usize::MAX, "…")];
            v.extend(dirs.iter().enumerate().skip(dirs.len() - 2).map(|(i, d)| (i, *d)));
            v
        } else {
            dirs.iter().enumerate().map(|(i, d)| (i, *d)).collect()
        };
        for (i, d) in shown {
            if i == usize::MAX {
                row = row.child(div().flex_none().child("…")).child(sep());
                continue;
            }
            let dir = dirs[..=i].join("/");
            row = row
                .child(
                    seg(SharedString::from(format!("crumb-dir-{}-{i}", key.1)))
                        .child(d.to_string())
                        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(t.reveal_in_tree).build(window, cx))
                        .on_click(cx.listener(move |this, _, _w, cx| this.reveal_in_tree(&dir, cx))),
                )
                .child(sep());
        }
        let rel = key.2.clone();
        let name = file.first().copied().unwrap_or_default().to_string();
        row = row.child(
            seg(SharedString::from(format!("crumb-file-{}", key.1)))
                .flex()
                .items_center()
                .gap_1()
                .text_color(if syms.is_empty() { fg } else { muted })
                .child(licon(super::file::file_icon(&name)).size_3().flex_none())
                .child(name)
                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(t.reveal_in_tree).build(window, cx))
                .on_click(cx.listener(move |this, _, _w, cx| this.reveal_in_tree(&rel, cx))),
        );
        let n = syms.len();
        for (i, (name, kind)) in syms.into_iter().enumerate() {
            row = row.child(sep()).child(
                seg(SharedString::from(format!("crumb-sym-{}-{i}", key.1)))
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(i + 1 == n, |d| d.text_color(fg))
                    .child(licon(symbol_icon(kind)).size_3().flex_none())
                    .child(name)
                    .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(t.crumb_symbols).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.open_palette_mode("@", window, cx))),
            );
        }
        h_flex()
            .w_full()
            .h(px(BREADCRUMB_H))
            .flex_none()
            .px_2()
            .items_center()
            .border_b_1()
            .border_color(border.opacity(0.6))
            .text_xs()
            .text_color(muted)
            .child(row)
            .into_any_element()
    }

    /// 在文件树里定位一个目录 / 文件:展开它的上级、切到「文件」标签、滚到那一行。
    pub(crate) fn reveal_in_tree(&mut self, rel: &str, cx: &mut Context<Self>) {
        self.workspace.update(cx, |ws, cx| ws.reveal_file(rel, cx));
        *self.tree_reveal.borrow_mut() = Some(rel.to_string());
        self.show_right_tab(super::root::RightTab::Files, cx);
    }
}

/// 面包屑里每段的高度。很细:只是告诉你在哪,不抢编辑器的地方。
pub(crate) const BREADCRUMB_H: f32 = 22.;

/// 符号种类的图标(⌘⇧O 列表、面包屑)。
pub(crate) fn symbol_icon(kind: &str) -> &'static str {
    match kind {
        "function" | "method" | "macro" => "square-function",
        "struct" | "class" | "union" | "interface" | "trait" | "type" | "enum" => "braces",
        "module" => "box",
        "constant" | "variable" => "variable",
        "field" | "variant" => "hash",
        _ => "hash",
    }
}

/// 推进一步:看得见的起点都 ⌥ 点一下;还有看不见的就滚到第一个、等排好版再来;都点完了往右扩选区。
fn occ_step(view: Entity<RootView>, mut job: OccJob, window: &mut Window, cx: &mut App) {
    let editor = job.editor.clone();
    // 编辑器已经不在了(标签关了)
    if !view.read(cx).file_tabs.values().any(|t| t.editor == editor) {
        view.update(cx, |v, _| v.occ_busy = false);
        return;
    }
    let mut clicks = Vec::new();
    let mut hidden = Vec::new();
    {
        let e = editor.read(cx);
        for &s in &job.starts {
            match caret_point(e, s) {
                Some(p) => clicks.push((s, p)),
                None => hidden.push(s),
            }
        }
    }
    for (s, p) in clicks {
        alt_click(p, window, cx);
        if job.reveal == Some(s) {
            job.reveal_scroll = editor.read(cx).scroll_offset();
        }
    }
    if let Some(&next) = hidden.first() {
        job.tries = if job.last == Some(next) { job.tries + 1 } else { 0 };
        job.last = Some(next);
        if job.tries > 4 {
            // 怎么滚都看不见(折叠着):跳过它
            tracing::debug!(offset = next, "occurrence not reachable, skipped");
            hidden.remove(0);
            job.tries = 0;
        }
        job.starts = hidden;
        if let Some(&next) = job.starts.first() {
            editor.update(cx, |e, cx| scroll_toward(e, next, cx));
        }
        // 滚动在下一次排版时才生效:等这一帧开始、再等它画完
        window.on_next_frame(move |window, _cx| window.on_next_frame(move |window, cx| occ_step(view, job, window, cx)));
        return;
    }
    // 都加上光标了:每处往右扩 N 个字。焦点在编辑器上,直接派给它(同步执行)
    let focus = editor.read(cx).focus_handle(cx);
    if let Ok(act) = cx.build_action("ui::SelectRight", None) {
        for _ in 0..job.chars {
            focus.dispatch_action(act.as_ref(), window, cx);
        }
    }
    // 往右扩会把视野拉回主选区:回到要看的那处
    let scroll = job.reveal_scroll;
    editor.update(cx, |e, cx| e.set_scroll_offset(scroll, cx));
    // ⌥ 点完窗口记着「⌥ 按着」(编辑器里鼠标变十字):还原
    let _ = window.dispatch_event(
        PlatformInput::ModifiersChanged(ModifiersChangedEvent { modifiers: Modifiers::default(), capslock: Capslock::default() }),
        cx,
    );
    view.update(cx, |v, cx| {
        v.occ_busy = false;
        cx.notify();
    });
}

/// 字节偏移 `off` 处光标在窗口里的点(稍微往右偏一点,点上去落在这个字的前面);排版里没有(滚出视野)给 None。
fn caret_point(e: &EditorState, off: usize) -> Option<Point<Pixels>> {
    let b = e.range_to_bounds(&(off..off))?;
    // 横向滚到了视野外(不换行的长行)也算看不见:点下去会落在行号栏或块外
    if super::file_tab::reveal_x(e, off).is_some() {
        return None;
    }
    let view = e.input_bounds();
    let p = point(b.left() + px(1.), b.top() + b.size.height / 2.);
    (view.contains(&point(p.x, b.top())) && view.contains(&point(p.x, b.bottom() - px(1.)))).then_some(p)
}

/// 往 `off` 那一行滚(让它落在视野上三分之一处)。按行高估算,软换行 / 折叠时不准,下一帧再看、再调。
/// 那一行已经排过版、只是横向在视野外(不换行的长行)时,横向也滚过去。
fn scroll_toward(e: &mut EditorState, off: usize, cx: &mut Context<EditorState>) {
    let (Some(lh), Some(rows)) = (e.line_height(), e.visible_row_range()) else { return };
    let line = RopeExt::offset_to_point(e.text(), off).row as f32;
    let span = (rows.end.saturating_sub(rows.start)) as f32;
    let delta = line - rows.start as f32 - span / 3.;
    let cur = e.scroll_offset();
    let x = super::file_tab::reveal_x(e, off).unwrap_or(cur.x);
    e.set_scroll_offset(point(x, cur.y - lh * delta), cx);
}

/// 模拟一次 ⌥ 点击(编辑器的「加一个光标」)。
fn alt_click(position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let modifiers = Modifiers { alt: true, ..Default::default() };
    let _ = window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }), cx);
    let _ = window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count: 1, first_mouse: false }),
        cx,
    );
    let _ = window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position, modifiers, click_count: 1 }), cx);
}

/// 调试用:在当前编辑器的所有光标处「键入」文字(走输入法那条路,多光标都会插入)。
pub(crate) fn debug_type_all(editor: &Entity<EditorState>, text: &str, window: &mut Window, cx: &mut App) {
    editor.update(cx, |e, cx| EntityInputHandler::replace_text_in_range(e, None, text, window, cx));
}
