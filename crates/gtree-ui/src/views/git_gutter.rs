//! 编辑器行号旁的 git 改动标记(同 VS Code 的 dirty diff):新增的行绿条、改过的行琥珀条、删掉的地方一个红色小三角。
//! 基准是 HEAD 里这个文件的内容,对比的是编辑器**现在的内容**(没存的修改也算),停手 300ms 后在后台重算
//! (`FileBuffer::refresh_changes`)。未跟踪的新文件(HEAD 里没有)不画 —— 整份都是绿条没有信息量,文件树上已经标着「未跟踪」。
//!
//! **画在编辑器外层**:一块不接鼠标的 canvas 盖在编辑器上,每帧按编辑器公开的 `range_to_bounds` 量出可见行的位置
//! (滚动、折叠、自动换行都跟着对),紧贴正文左边画细条 —— 和 ⌘ 悬停下划线一样只用公开接口。
//! 不用编辑器的文字装饰 / 诊断去标:那条路会和语法高亮合并,顺序一乱整个文件的高亮就没了(见 CLAUDE.md)。
//!
//! 颜色(`views/tokens.rs` 的规矩):新增 = `ok` 绿(「git 自己的绿」,Diff 里新增行同色);修改 = `warn` 琥珀
//! (文件树上「改过」的点、Diff 里修改的标记都是它;蓝色在 gtree 里没有意思,主色只表示选中,深青是 AI);
//! 删除 = `danger` 红(Diff 里删除行同色)。
//!
//! ⌥F5 / ⇧⌥F5 跳到下一处 / 上一处改动;点标记弹一个小浮层看这一块原来的内容,可以「撤销这一块」。

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{EditorState, RopeExt};
use gpui_component::{h_flex, v_flex, ActiveTheme};
use gtree_core::diff::{DiffHunk, LineChange};

use super::common::licon;
use super::file_tab::TabKey;
use super::root::RootView;
use crate::state::file_buffer::FileBuffer;

actions!(gtree, [NextChange, PrevChange]);

/// 竖条宽、离正文多远
const BAR_W: f32 = 3.;
const BAR_GAP: f32 = 3.;
/// 点击的判定范围(竖条左右放宽一点,细条很难点中)
const HIT_W: f32 = 12.;

/// 点了改动标记弹出的小浮层。
pub(crate) struct HunkPeek {
    pub key: TabKey,
    pub hunk: DiffHunk,
    /// 弹在哪(窗口坐标)
    pub at: Point<Pixels>,
}

/// 第 `row` 行在窗口里的位置:(正文左边缘 —— 去掉横向滚动, 上沿, 下沿)。看不见 / 折叠起来的给 None。
fn row_span(e: &EditorState, row: usize) -> Option<(Pixels, Pixels, Pixels)> {
    let text = e.text();
    let n = text.lines_len();
    if row >= n {
        return None;
    }
    let start = text.line_start_offset(row);
    let caret = |off: usize| e.range_to_bounds(&(off..off));
    let a = caret(start)?;
    // 折叠起来的行在布局里没有,它的行首会被算到下一个看得见的行上:和下一行重合就是被折叠了
    if row + 1 < n && caret(text.line_start_offset(row + 1)) == Some(a) {
        return None;
    }
    // 自动换行的长行占好几行高:下沿取行尾那一格
    let b = caret(text.line_end_offset(row)).unwrap_or(a);
    Some((a.left() - e.scroll_offset().x, a.top(), b.bottom().max(a.bottom())))
}

/// 一块改动在编辑器里占的可见范围:(竖条的左右, 上沿, 下沿, 第几块)。删除给的是删除处那条线上下各一点。
fn visible_marks(e: &EditorState, hunks: &[DiffHunk]) -> Vec<(LineChange, Bounds<Pixels>, usize)> {
    let Some(rows) = e.visible_row_range() else { return vec![] };
    let n = e.text().lines_len();
    let mut out = Vec::new();
    for (i, h) in hunks.iter().enumerate() {
        let (start, len) = (h.new_start as usize, h.new_lines.len());
        match h.kind() {
            LineChange::Added | LineChange::Modified => {
                let (lo, hi) = (start.max(rows.start), (start + len).min(rows.end));
                let spans: Vec<_> = (lo..hi).filter_map(|r| row_span(e, r)).collect();
                let (Some(first), Some(last)) = (spans.first(), spans.last()) else { continue };
                let x = first.0 - px(BAR_GAP + BAR_W);
                out.push((h.kind(), Bounds::from_corners(point(x, first.1), point(x + px(BAR_W), last.2)), i));
            }
            LineChange::Deleted => {
                // 删在第 start 行之前:画在它的上沿;删的是文末几行就画在最后一行的下沿
                // (看不见的行 `row_span` 给 None,自然不画)
                let row = start.min(n.saturating_sub(1));
                if row < rows.start || row >= rows.end {
                    continue;
                }
                let Some((y, left)) = row_span(e, row).map(|s| if start < n { (s.1, s.0) } else { (s.2, s.0) }) else { continue };
                let x = left - px(BAR_GAP + BAR_W);
                out.push((h.kind(), Bounds::from_corners(point(x - px(1.), y - px(4.)), point(x + px(BAR_W + 2.), y + px(4.))), i));
            }
        }
    }
    out
}

fn mark_color(k: LineChange) -> Hsla {
    match k {
        LineChange::Added => super::tokens::ok(),
        LineChange::Modified => super::tokens::warn(),
        LineChange::Deleted => super::tokens::danger(),
    }
}

/// 盖在编辑器上的那层:不接鼠标,只画改动标记。放在编辑器**后面**(同一帧里编辑器先排好版,量到的才是这一帧的位置)。
pub(crate) fn change_bars(editor: Entity<EditorState>, buf: Entity<FileBuffer>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let hunks = buf.read(cx).changes.clone();
            if hunks.is_empty() {
                return;
            }
            let marks = visible_marks(editor.read(cx), &hunks);
            // 只画在编辑器里:滚出顶上的半行别压到面包屑上
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (kind, b, _) in marks {
                    match kind {
                        LineChange::Deleted => {
                            // 指向正文的小三角,尖在删除处那条线上
                            let (l, r, y) = (b.left(), b.right(), b.center().y);
                            let mut p = PathBuilder::fill();
                            p.move_to(point(l, b.top()));
                            p.line_to(point(r + px(2.), y));
                            p.line_to(point(l, b.bottom()));
                            p.close();
                            if let Ok(path) = p.build() {
                                window.paint_path(path, mark_color(kind));
                            }
                        }
                        _ => window.paint_quad(fill(b, mark_color(kind)).corner_radii(px(1.))),
                    }
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl RootView {
    pub(crate) fn git_gutter_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(|this, _: &NextChange, window, cx| this.goto_change(true, window, cx)))
            .on_action(cx.listener(|this, _: &PrevChange, window, cx| this.goto_change(false, window, cx)))
    }

    /// ⌥F5 / ⇧⌥F5:光标跳到下一处 / 上一处改动的第一行(到头了绕回来,同 VS Code)。
    pub(crate) fn goto_change(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.current_file_key(cx) else { return };
        let Some(tab) = self.file_tabs.get(&key) else { return };
        if self.cur_editor(cx).is_none() {
            return;
        }
        let hunks = tab.buf.read(cx).changes.clone();
        if hunks.is_empty() {
            return;
        }
        let (n, cur) = {
            let e = tab.editor.read(cx);
            (e.text().lines_len(), e.text().offset_to_point(e.cursor()).row)
        };
        let start = |h: &DiffHunk| (h.new_start as usize).min(n.saturating_sub(1));
        let inside = |h: &DiffHunk| cur >= start(h) && cur < start(h) + h.new_lines.len().max(1);
        let target = if next {
            hunks.iter().find(|h| start(h) > cur).or(hunks.first())
        } else {
            hunks.iter().rev().find(|h| start(h) < cur && !inside(h)).or(hunks.last())
        };
        let Some(row) = target.map(start) else { return };
        let off = tab.editor.read(cx).text().line_start_offset(row);
        self.hunk_peek = None;
        self.jump_in_file(&key, off..off, window, cx);
    }

    /// 点了编辑器左边:点在某块改动的标记上就弹出它原来的内容。返回点中了没有。
    pub(crate) fn gutter_click(&mut self, key: &TabKey, pos: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.file_tabs.get(key) else { return false };
        let hunks = tab.buf.read(cx).changes.clone();
        if hunks.is_empty() {
            return false;
        }
        let marks = visible_marks(tab.editor.read(cx), &hunks);
        let hit = marks.into_iter().find(|(_, b, _)| {
            let cx_ = b.center().x;
            pos.x >= cx_ - px(HIT_W / 2.) && pos.x <= cx_ + px(HIT_W / 2.) && pos.y >= b.top() && pos.y <= b.bottom()
        });
        let Some((_, b, i)) = hit else { return false };
        self.hunk_peek = Some(HunkPeek { key: key.clone(), hunk: hunks[i].clone(), at: point(b.right() + px(6.), pos.y) });
        cx.notify();
        true
    }

    /// 浮层里的「撤销这一块」:编辑器里这一块换回 HEAD 里的样子(一步,⌘Z 能撤回;不存盘,同 VS Code)。
    /// 按**现在**的内容重算一次再找这一块:弹出来之后又改过的话,存着的行号可能已经不对了。
    fn revert_peeked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(peek) = self.hunk_peek.take() else { return };
        cx.notify();
        let Some(tab) = self.file_tabs.get(&peek.key) else { return };
        let Some(head) = tab.buf.read(cx).head.clone() else { return };
        if !tab.buf.read(cx).editable() {
            return;
        }
        let editor = tab.editor.clone();
        let text = editor.read(cx).value().to_string();
        let (hunks, _, _) = gtree_core::diff::line_hunks(&head, &text);
        let Some(h) = hunks.iter().find(|h| h.old_start == peek.hunk.old_start && h.old_lines == peek.hunk.old_lines && h.new_lines == peek.hunk.new_lines)
        else {
            return;
        };
        let (range, with) = gtree_core::diff::revert_hunk(&head, &text, h);
        editor.update(cx, |e, cx| {
            e.focus(window, cx);
            e.set_selected_range(range.clone(), cx);
            e.replace(with.clone(), window, cx);
            let at = range.start + with.len();
            e.set_selected_range(range.start.min(at)..range.start.min(at), cx);
        });
    }

    /// 改动标记的小浮层(只在弹出它的那个文件标签里画):这一块原来的内容 + 「撤销这一块」。
    pub(crate) fn render_hunk_peek(&self, key: &TabKey, cx: &mut Context<Self>) -> Option<AnyElement> {
        let peek = self.hunk_peek.as_ref().filter(|p| &p.key == key)?;
        let theme = cx.theme();
        let (fg, muted, border, bg, secondary) = (theme.foreground, theme.muted_foreground, theme.border, theme.popover, theme.secondary);
        let mono = theme.mono_font_family.clone();
        let t = &crate::i18n::t().editor;
        let added = peek.hunk.kind() == LineChange::Added;
        let editable = self.file_tabs.get(key).is_some_and(|t| t.buf.read(cx).editable());
        let red = super::tokens::danger();
        let lines: Vec<String> = peek.hunk.old_lines.iter().take(400).cloned().collect();
        let panel = v_flex()
            .id("hunk-peek")
            .occlude()
            .w(px(520.))
            .max_w(px(640.))
            .rounded_md()
            .border_1()
            .border_color(border)
            .bg(bg)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _w, cx| {
                this.hunk_peek = None;
                cx.notify();
            }))
            .child(
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .text_xs()
                    .child(div().flex_1().min_w_0().truncate().text_color(muted).child(if added { t.hunk_added } else { t.hunk_before }))
                    .when(editable, |d| {
                        d.child(
                            h_flex()
                                .id("hunk-peek-revert")
                                .flex_none()
                                .gap_1()
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .bg(secondary)
                                .text_color(fg)
                                .cursor_pointer()
                                .child(licon("undo-2").size_3())
                                .child(t.hunk_revert)
                                .on_click(cx.listener(|this, _, window, cx| this.revert_peeked(window, cx))),
                        )
                    })
                    .child(
                        div()
                            .id("hunk-peek-close")
                            .flex_none()
                            .p_0p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_color(muted)
                            .hover(move |s| s.text_color(fg))
                            .child(licon("x").size_3p5())
                            .on_click(cx.listener(|this, _, _w, cx| {
                                this.hunk_peek = None;
                                cx.notify();
                            })),
                    ),
            )
            .when(!lines.is_empty(), |d| {
                // 长度不定:限高,超出滚动
                d.child(
                    div().id("hunk-peek-body").max_h(px(240.)).overflow_y_scroll().py_1().bg(super::tokens::tint(red)).child(
                        v_flex().font_family(mono).text_xs().text_color(fg).children(lines.into_iter().map(|l| {
                            div().px_2().whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { l.replace('\t', "    ") })
                        })),
                    ),
                )
            });
        Some(deferred(anchored().position(peek.at).snap_to_window_with_margin(px(8.)).child(panel)).with_priority(2).into_any_element())
    }
}
