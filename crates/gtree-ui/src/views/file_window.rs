//! 「在新窗口打开」:单独一个窗口看 / 改一个文件。
//!
//! 内容和主窗口共享同一份 `FileBuffer`(见 `state/file_buffer.rs`):这里改,主窗口里开着的标签跟着变,反过来也一样;
//! ⌘S 存一次就都存上了。编辑器是这个窗口自己的(自己的滚动、选区、查找条)。窗口回到前台时按磁盘重读一遍
//! (没有没存的修改才换内容)。⌘W 关窗。图片直接显示;非 UTF-8 的只能看。

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Editor, EditorState, InputEvent};
use gpui_component::{h_flex, v_flex, ActiveTheme};

use super::common::licon;
use crate::state::file_buffer::{BufKind, FileBuffer};

thread_local! {
    /// 开着的文件窗口(⌘W 的兜底:焦点不在窗口里任何元素上时,动作派不到它的视图,由全局的处理关掉)
    static WINDOWS: std::cell::RefCell<std::collections::HashSet<WindowId>> = Default::default();
}

/// 这个窗口是「在新窗口打开」开出来的吗。
pub(crate) fn is_file_window(id: WindowId) -> bool {
    WINDOWS.with(|w| w.borrow().contains(&id))
}

pub(crate) struct FileWindow {
    buf: Entity<FileBuffer>,
    editor: Entity<EditorState>,
    focus: FocusHandle,
    loaded_version: u64,
    seen_gen: u64,
    _subs: Vec<Subscription>,
}

impl FileWindow {
    fn new(buf: Entity<FileBuffer>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rel = buf.read(cx).rel.clone();
        let lang = crate::syntax::language_of(&rel).unwrap_or("text");
        // 和主窗口的文件标签一样:代码不换行、横向滚动,Markdown 换行(见 `render_file_view`)
        let editor = cx.new(|cx| EditorState::new(window, cx).language(lang).line_number(true).soft_wrap(lang == "markdown"));
        let b = buf.clone();
        let subs = vec![
            // 光标跳到远处的长行末尾时横向也滚过去(同主窗口的文件标签)
            super::file_tab::follow_caret_x(&editor, window, cx),
            // 回到前台就按磁盘重读一遍(别处改完存了,这里跟着变;有没存的修改时不覆盖)
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.buf.update(cx, |b, cx| b.load(cx));
                }
            }),
            cx.observe(&buf, |_, _, cx| cx.notify()),
            cx.subscribe(&editor, move |_, ed, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let text = ed.read(cx).value();
                    let id = ed.entity_id();
                    b.update(cx, |b, cx| b.edit_from(id, &text, cx));
                }
            }),
        ];
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        WINDOWS.with(|w| w.borrow_mut().insert(window.window_handle().window_id()));
        Self { buf, editor, focus, loaded_version: 0, seen_gen: 0, _subs: subs }
    }

    /// 跟上共享的内容:重读过就整份重灌,别处改过只换那一段。
    fn pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let b = self.buf.read(cx);
        if b.kind != BufKind::Text {
            return;
        }
        let (version, gen, last, text) = (b.version, b.edit_gen, b.last_editor, b.text.clone());
        // 大文件不高亮、不折行(同主窗口的文件标签)
        let large = b.large;
        let lang = if large { "text" } else { crate::syntax::language_of(&b.rel).unwrap_or("text") };
        if self.loaded_version != version {
            let first = self.loaded_version == 0;
            self.editor.update(cx, |e, cx| {
                e.set_highlighter(lang, cx);
                if large {
                    e.set_soft_wrap(false, window, cx);
                }
                e.set_value(text, window, cx)
            });
            self.loaded_version = version;
            self.seen_gen = gen;
            if first {
                let ed = self.editor.clone();
                window.defer(cx, move |window, cx| ed.update(cx, |e, cx| e.focus(window, cx)));
            }
        } else if self.seen_gen != gen {
            if last != Some(self.editor.entity_id()) {
                super::file_tab::mirror_into(&self.editor, &text, window, cx);
            }
            self.seen_gen = gen;
        }
    }
}

impl Render for FileWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.pull(window, cx);
        let theme = cx.theme();
        let (fg, muted, border, bg, secondary) = (theme.foreground, theme.muted_foreground, theme.border, theme.background, theme.secondary);
        let t = crate::i18n::t();
        let b = self.buf.read(cx);
        let path = b.abs();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let dir = path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let (edited, read_only, text) = (b.edited, b.kind == BufKind::Text && !b.editable(), b.kind == BufKind::Text);
        let conflict = matches!(b.note, Some(crate::state::file_buffer::FileNote::Conflict));
        let body: AnyElement = match &b.kind {
            BufKind::Image(p) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(img(p.clone()).max_w_full().max_h_full())
                .into_any_element(),
            BufKind::Error(e) => div().p_4().text_sm().text_color(super::tokens::warn()).child(e.clone()).into_any_element(),
            BufKind::Text => Editor::new(&self.editor).readonly(read_only).appearance(false).h_full().into_any_element(),
            _ => div().into_any_element(),
        };
        let pill = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex_none()
                .flex()
                .gap_1()
                .items_center()
                .px_2()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .hover(move |s| s.bg(secondary))
                .child(label)
        };
        v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &super::chrome::CloseActive, window, _| window.remove_window()))
            .on_action(cx.listener(|this, _: &super::chrome::SaveFile, _w, cx| this.buf.update(cx, |b, cx| b.save(false, cx))))
            .child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .h(px(34.))
                    .px_3()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(border)
                    .child(licon(super::file::file_icon(&name)).size_3p5().flex_none().text_color(muted))
                    .child(div().flex_none().text_sm().child(name))
                    .when(edited, |d| d.child(div().flex_none().size(px(6.)).rounded_full().bg(super::tokens::warn())))
                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(dir))
                    .when(read_only, |d| d.child(div().flex_none().text_xs().text_color(muted).child(t.root.window_read_only)))
                    .when(conflict, |d| d.child(div().flex_none().text_xs().text_color(super::tokens::warn()).child(t.file.conflict)))
                    .when(edited, |d| {
                        d.child(pill("file-window-save", t.file.save).bg(secondary).on_click(cx.listener(|this, _, _w, cx| {
                            this.buf.update(cx, |b, cx| b.save(false, cx))
                        })))
                    })
                    .when(text && !edited, |d| {
                        d.child(
                            pill("file-window-reload", t.root.window_reload)
                                .on_click(cx.listener(|this, _, _w, cx| this.buf.update(cx, |b, cx| b.load(cx)))),
                        )
                    }),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl super::root::RootView {
    /// 在新窗口里看这个文件(只读)。已经开着同一个文件的窗口就拿到前面。
    pub(crate) fn open_file_window(&mut self, wt: PathBuf, rel: String, cx: &mut Context<Self>) {
        let abs = wt.join(&rel);
        // 关掉了的窗口从表里去掉
        self.file_windows.retain(|(_, h, _)| cx.windows().iter().any(|w| w == h));
        if let Some((_, h, _)) = self.file_windows.iter().find(|(p, _, _)| *p == abs) {
            let _ = h.update(cx, |_, window, _| window.activate_window());
            return;
        }
        let buf = self.file_buffer(&wt, &rel, cx);
        let name = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let bounds = Bounds::centered(None, size(px(860.), px(720.)), cx);
        let background = crate::background::for_launch_window();
        let handle = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some(name.into()), appears_transparent: false, traffic_light_position: None }),
                focus: !background,
                show: !background,
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| FileWindow::new(buf, window, cx));
                cx.new(|cx| gpui_component::Root::new(view, window, cx))
            },
        );
        match handle {
            Ok(h) => {
                #[cfg(target_os = "macos")]
                if background {
                    crate::background::order_in_behind_front_window();
                }
                tracing::info!(path = %abs.display(), "file window opened");
                self.file_windows.push((abs, h.into(), Some((wt, rel))));
            }
            Err(e) => tracing::warn!(error = %e, "open file window failed"),
        }
    }
}
