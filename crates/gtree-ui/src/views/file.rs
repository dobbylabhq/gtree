//! 文件浏览:主区域左侧的文件面板 + 「文件」Tab 的查看 / 编辑。
//!
//! 文件清单是 git 视角的(见 `gtree_core::filetree`),状态标记与重叠角标都由
//! core 层算好,这里只负责画。
use gpui::prelude::*;
use gpui::*;
use gpui_component::input::Editor;
use gpui_component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{h_flex, v_flex, ActiveTheme, Sizable as _};

use super::common::*;
use super::file_tab::TabKey;
use super::root::*;
use crate::state::file_buffer::{BufKind, FileNote};

/// 按扩展名挑图标。只分几个大类:再细下去要么图标不够用,要么一眼扫过去反而更乱。
pub(crate) fn file_icon(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    match ext.as_str() {
        "rs" | "go" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "rb" | "java" | "kt"
        | "kts" | "swift" | "c" | "h" | "cpp" | "cc" | "hpp" | "zig" | "lua" | "php" | "sh"
        | "bash" | "zsh" | "sql" | "css" | "scss" | "html" | "htm" | "vue" | "svelte" => {
            "file-code"
        }
        "json" | "jsonc" | "toml" | "yaml" | "yml" | "lock" | "ini" | "conf" => "file-json",
        "md" | "markdown" | "txt" | "rst" | "log" => "file-text",
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "icns" | "avif" => "image",
        _ => "file",
    }
}

/// 文件 / 目录的右键菜单:交给系统去打开、看,或在 gtree 的终端里敲命令。`rel` 是相对 worktree 根的路径。
/// 文件的「在终端中打开」开在它所在的目录 —— 终端只能停在目录里。
pub(crate) fn file_menu(
    menu: PopupMenu,
    view: Entity<RootView>,
    root: &std::path::Path,
    rel: &str,
    is_dir: bool,
) -> PopupMenu {
    let t = &crate::i18n::t().file;
    let abs = root.join(rel);
    let term_dir = if is_dir { abs.clone() } else { abs.parent().map_or(root.to_path_buf(), |p| p.to_path_buf()) };
    let item = |label: &'static str, icon: &str, f: Box<dyn Fn(&mut Window, &mut App)>| {
        PopupMenuItem::new(label).icon(licon(icon)).on_click(move |_, w, cx| f(w, cx))
    };
    // 新建:在目录上 = 建在它里面,在文件上 = 建在同级(同 VS Code)
    let mut menu = menu;
    for (label, icon, dir) in [(t.m_new_file, "file-plus", false), (t.m_new_folder, "folder-plus", true)] {
        let (v, r) = (view.clone(), rel.to_string());
        menu = menu.item(item(label, icon, Box::new(move |w, cx| v.update(cx, |this, cx| this.tree_new_at(&r, is_dir, dir, w, cx)))));
    }
    menu = menu.separator();
    if !is_dir {
        // 在新窗口里看 / 改:和主窗口里开着的是同一份内容
        let (v, wt, r) = (view.clone(), root.to_path_buf(), rel.to_string());
        menu = menu.item(item(crate::i18n::t().root.open_in_window, "app-window", Box::new(move |_, cx| {
            let (wt, r) = (wt.clone(), r.clone());
            v.update(cx, |this, cx| this.open_file_window(wt, r, cx));
        })));
        if is_web_page(rel) {
            let p = abs.clone();
            menu = menu.item(item(t.m_open_browser, "globe", Box::new(move |_, cx| open_in_browser(&p, cx))));
        }
        let p = abs.clone();
        menu = menu.item(item(t.m_open_default, "external-link", Box::new(move |_, cx| cx.open_with_system(&p))));
    }
    let (p_reveal, p_copy, rel) = (abs.clone(), abs.to_string_lossy().into_owned(), rel.to_string());
    let (v_ren, v_del, r_ren, r_del) = (view.clone(), view.clone(), rel.clone(), rel.clone());
    let wt = root.to_path_buf();
    // gtree 自己的终端:当前 worktree 的终端组里新开一个 tab,切到 AI 视图
    let open_term = move |w: &mut Window, cx: &mut App| {
        view.update(cx, |this, cx| {
            this.spawn_shell_terminal(&wt, &term_dir, w, cx);
            this.active_tab = ActiveTab::Chat;
        });
    };
    let menu = menu
        .item(item(t.m_reveal, "folder-open", Box::new(move |_, cx| cx.reveal_path(&p_reveal))))
        .item(item(t.m_open_terminal, "square-terminal", Box::new(open_term)))
        .separator()
        .item(item(t.m_copy_path, "copy", Box::new(move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(p_copy.clone())))))
        .item(item(t.m_copy_rel_path, "copy", Box::new(move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(rel.clone())))))
        .separator();
    // 重命名(F2 同效:改的是当前文件)、删除(移到废纸篓,先确认)
    let rename = move |w: &mut Window, cx: &mut App| {
        let parent = r_ren.rsplit_once('/').map_or(String::new(), |(p, _)| p.to_string());
        let kind = super::file_ops::EditKind::Rename { from: r_ren.clone(), is_dir };
        v_ren.update(cx, |this, cx| this.start_tree_edit(kind, &parent, w, cx));
    };
    menu.item(item(t.m_rename, "pencil-line", Box::new(rename)))
        .item(item(t.m_delete, "trash-2", Box::new(move |w, cx| v_del.update(cx, |this, cx| this.delete_tree_path(r_del.clone(), is_dir, w, cx)))))
}

/// 渲染用的提示(文字已按当前语言算好)。
pub(crate) enum FileNoteView {
    Conflict,
    Text(String),
}

thread_local! {
    /// 大文件上一帧的滚动位置(只用来量滚动时一帧的耗时,见 `render_file_view`)
    static LARGE_SCROLL_Y: std::cell::Cell<f32> = const { std::cell::Cell::new(f32::NAN) };
}

impl RootView {
    /// 一个文件标签:gpui-component 的代码编辑器,行号、语法高亮、等宽排版、
    /// 选中复制、Cmd+F 搜索、撤销、折叠都用它自带的;⌘S 存盘。同一个文件开在几块里时内容共享一份
    /// (见 `views/file_tab.rs`),各块各自滚动。
    /// 大文件与二进制在 core 层就被挡掉,这里只负责显示原因;非 UTF-8 的只能看。
    /// `narrow`:块窄,不放面包屑。
    pub(crate) fn render_file_view(&mut self, key: &TabKey, narrow: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.ensure_file_tab(key, window, cx) {
            return div().size_full().into_any_element();
        }
        self.pull_file_tab(key, window, cx);
        let current = self.current_file_key(cx).as_ref() == Some(key);
        let path = key.2.clone();
        let markdown = crate::plugins::viewer_for(&path) == Some(crate::plugins::Plugin::MarkdownPreview);
        let tab = self.file_tabs.get_mut(key).expect("ensured");
        let buf = tab.buf.read(cx);
        let (kind, version, edit_gen, editable) = (buf.kind.clone(), buf.version, buf.edit_gen, buf.editable());
        // 大文件(2–20MB)只读、不高亮;超过 20MB 没读,给「用默认程序打开」
        let (large, too_large) = (buf.large && kind == BufKind::Text, buf.too_large);
        let abs = buf.abs();
        let note = buf.note.as_ref().map(|n| match n {
            FileNote::Conflict => FileNoteView::Conflict,
            FileNote::Failed(e) => FileNoteView::Text((crate::i18n::t().file.save_failed)(e)),
        });
        let (image, pdf, err) = match &kind {
            BufKind::Image(p) => (Some(p.clone()), None, None),
            BufKind::Pdf(p) => (None, Some(p.clone()), None),
            BufKind::Error(e) => (None, None, Some(e.clone())),
            _ => (None, None, None),
        };
        let loaded = kind == BufKind::Text && tab.loaded_version == version;
        // PDF:换了内容就放掉旧的页面纹理,建新的
        if tab.pdf_view.as_ref().is_some_and(|v| Some(v.read(cx).path()) != pdf.as_deref()) {
            if let Some(v) = tab.pdf_view.take() {
                v.update(cx, |v, cx| v.release(window, cx));
            }
        }
        if let (Some(abs), None) = (&pdf, &tab.pdf_view) {
            let abs = abs.clone();
            tab.pdf_view = Some(cx.new(|cx| crate::plugins::pdf::PdfView::new(abs, cx)));
        }
        // 看图同理:换了图就换一个(缩放比例、平移位置跟着重置)
        if tab.image_view.as_ref().is_some_and(|v| Some(v.read(cx).path()) != image.as_deref()) {
            tab.image_view = None;
        }
        if let (Some(abs), None) = (&image, &tab.image_view) {
            let abs = abs.clone();
            tab.image_view = Some(cx.new(|cx| super::image_view::ImageView::new(abs, cx)));
        }
        // 折不折行:同 VS Code 的默认 —— 代码不换行、长行横向滚动(换行要按块宽把每行都量一遍,大文件慢),
        // Markdown 按块宽换行;⌥Z 按标签切成相反的。横向能滚多宽靠 vendor/gpui-base 的补丁按显示宽度算(见 CLAUDE.md)。
        // 只在要变时才设(会重排)
        // 大文件一律不换行:换行要把每行都按块宽量一遍
        let wrap = !large && ((crate::syntax::language_of(&path) == Some("markdown")) != tab.wrap_flipped);
        if loaded && tab.wrap != Some(wrap) {
            tab.wrap = Some(wrap);
            let t0 = std::time::Instant::now();
            tab.editor.update(cx, |e, cx| e.set_soft_wrap(wrap, window, cx));
            // 换行是在下一次排版时按块宽把每行量一遍:等两帧(排完、画完)再记总耗时,看大文件慢不慢
            let file = path.clone();
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |_, _| {
                    tracing::debug!(file = %file, wrap, ms = t0.elapsed().as_millis() as u64, "editor soft wrap");
                })
            });
        }
        // 从全局搜索 / 跳到定义过来、要选中某一行的 Markdown:切到源码 —— 预览里没有编辑器,跳了等于没动(用户报过)。
        // 只改这个标签,不改「新打开的 Markdown 跟着最后一次选择」那个偏好
        if markdown && tab.pending_sel.is_some() && !tab.md_source {
            tab.md_source = true;
            tab.focus_pending = true;
        }
        // 大文件不渲染 Markdown 预览(几 MB 的排版会卡住界面),直接看源码
        let md_preview = markdown && !tab.md_source && !large;
        // 刚打开(或 ⌘⌥→ 切过来):内容就位后把键盘交给编辑器;看图 / PDF / Markdown 预览没有编辑器,给根视图
        // (Markdown 预览时编辑器不画:焦点给它就落在不画的元素上,快捷键无处可派,见 CLAUDE.md 浮层那条)
        if tab.focus_pending && (loaded || image.is_some() || pdf.is_some() || err.is_some()) {
            tab.focus_pending = false;
            if loaded && !md_preview {
                let editor = tab.editor.clone();
                window.defer(cx, move |window, cx| editor.update(cx, |e, cx| e.focus(window, cx)));
            } else if !self.file_tree_focus.is_focused(window) {
                // 从文件树点开的(焦点在树上):留在树上,F2 / ↩ 照样能重命名这一行
                window.focus(&self.focus_handle, cx);
            }
        }
        let tab = self.file_tabs.get_mut(key).expect("ensured");
        // 从全局搜索 / 跳到定义过来的:内容灌进去之后,下一帧(排好版了)把目标选中 —— 选区会被滚进视野。
        // 「载入了」要看是不是**这份**内容:刚换内容时编辑器里还是旧的,这时选会被新内容冲掉
        if let (Some((line, col)), true) = (tab.pending_sel, loaded) {
            tab.pending_sel = None;
            let text = tab.buf.read(cx).text.clone();
            // 跳到定义过来的只选中名字,其余(全局搜索)整行选中
            let range = match col {
                Some((col, len)) => super::code_nav::char_range_in_line(&text, line, col, len),
                None => line_byte_range(&text, line),
            };
            let editor = tab.editor.clone();
            window.defer(cx, move |window, cx| {
                editor.update(cx, |e, cx| {
                    e.focus(window, cx);
                    e.set_selected_range(range, cx);
                });
            });
        }
        let tab = self.file_tabs.get(key).expect("ensured");
        // 大文件滚动时量一帧要多久(滚动位置变了的那一帧:排版 + 绘制,到下一帧开始),验「滚动卡不卡」
        if large {
            let y = f32::from(tab.editor.read(cx).scroll_offset().y);
            let moved = LARGE_SCROLL_Y.with(|c| c.replace(y)) != y;
            if moved {
                let t0 = std::time::Instant::now();
                window.on_next_frame(move |_, _| tracing::debug!(y, ms = t0.elapsed().as_secs_f32() * 1000., "large file scroll frame"));
            }
        }
        let (editor, image_view, pdf_view) = (tab.editor.clone(), tab.image_view.clone(), tab.pdf_view.clone());
        let buf_entity = tab.buf.clone();
        // Markdown 预览:内容取共享的那一份(切去源码改了,切回来看到的就是改过的)
        let md_text = (loaded && md_preview).then(|| match &tab.md_cache {
            Some((k, t)) if *k == (version, edit_gen) => t.clone(),
            _ => SharedString::from(tab.buf.read(cx).text.clone()),
        });
        if let (Some(t), Some(tab)) = (&md_text, self.file_tabs.get_mut(key)) {
            tab.md_cache = Some(((version, edit_gen), t.clone()));
        }
        // 「提交历史」栏只跟着当前文件标签
        let history = current && self.file_history_panel.shown();
        let k1 = key.clone();
        let (k2, k3, k4, k5) = (key.clone(), key.clone(), key.clone(), key.clone());
        // 面包屑(目录 › 文件 › 当前符号):在标签栏下面、内容区里,各块的头部照样对齐;窄块里不放
        let crumbs = (!narrow && kind != BufKind::Loading).then(|| self.render_breadcrumb(key, cx));
        // 点了改动标记弹出的那一块旧内容(只画在这个标签里)
        let hunk_peek = self.render_hunk_peek(key, cx);
        let k6 = key.clone();

        // 文件名在这一块的标签上,保存 / 看改动 / 预览切换 / 历史在标签栏右边(`render_file_actions`)
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .children(crumbs)
                            .when_some(note, |col, note| col.child(self.render_file_note(key, note, cx)))
                            .when_some(err, |col, e| {
                                col.child(
                                    v_flex()
                                        .w_full()
                                        .px_4()
                                        .py_3()
                                        .gap_2()
                                        .items_start()
                                        .child(div().text_color(super::tokens::warn()).child(e))
                                        // 超过 20MB:交给系统里关联的程序(同右键菜单的「用默认程序打开」)
                                        .when(too_large, |d| {
                                            let abs = abs.clone();
                                            d.child(
                                                gpui_component::button::Button::new("open-too-large")
                                                    .small()
                                                    .label(crate::i18n::t().file.m_open_default)
                                                    .icon(licon("external-link"))
                                                    .on_click(move |_, _, cx| cx.open_with_system(&abs)),
                                            )
                                        }),
                                )
                            })
                            // 大文件:只读、不高亮,在内容上面说一句(次要色小字)
                            .when(large, |col| {
                                col.child(
                                    div()
                                        .w_full()
                                        .flex_none()
                                        .px_4()
                                        .py_1()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(crate::i18n::t().file.large_note),
                                )
                            })
                            .when(kind == BufKind::Loading, |col| col.child(div().flex_1()))
                            // 看图:适应窗口 / 缩放 / 平移都在 `ImageView` 里(编辑器的底色,透明图底下铺棋盘格;比例 / 缩放按钮在块头部)。
                            // 弹性子项要 overflow_hidden:图放大后怎么算都出不了这一格
                            .when_some(image_view.filter(|_| image.is_some()), |col, v| {
                                col.child(div().flex_1().min_h_0().overflow_hidden().child(v))
                            })
                            .when_some(pdf_view.filter(|_| pdf.is_some()), |col, v| col.child(div().flex_1().min_h_0().child(v)))
                            .when_some(md_text, |col, text| {
                                col.child(
                                    div().flex_1().min_h_0().child(
                                        gpui_component::text::TextView::markdown(
                                            SharedString::from(format!("md-preview-{}-{path}", key.1)),
                                            text,
                                        )
                                        // 代码块(常是 ASCII 框图)不折行、横向滚 —— 分屏后块一窄,折了行的框图全乱;只有正文段落自动换行。
                                        // 横滑 / ⇧滚轮滚鼠标下那一块、竖滑仍滚整篇,靠 vendor/gpui-base 的补丁(见 CLAUDE.md「Markdown 预览」那条)。
                                        // 宽表格同样:列先按内容收窄(单元格折行),到下限后整张表横向滚
                                        .style(
                                            gpui_component::text::TextViewStyle::default()
                                                .code_block({
                                                    let mut s = StyleRefinement::default();
                                                    s.text.white_space = Some(WhiteSpace::Nowrap);
                                                    s.overflow.x = Some(Overflow::Scroll);
                                                    s
                                                })
                                                .table({
                                                    let mut s = StyleRefinement::default();
                                                    s.overflow.x = Some(Overflow::Scroll);
                                                    s
                                                }),
                                        )
                                        .selectable(true)
                                        .scrollable(true)
                                        .size_full()
                                        .px_8()
                                        .py_6(),
                                    ),
                                )
                            })
                            .when(loaded && !md_preview, |col| {
                                col.child(
                                    // ⌘G / ⌘⇧G:焦点在编辑器或它的查找条里时在这一层接住,在文件里找下一处 / 上一处
                                    // (不往上冒到 RootView —— 那里的同名动作是跨文件搜索的)
                                    div()
                                        .id(SharedString::from(format!("file-editor-host-{}-{}", key.1, path)))
                                        .flex_1()
                                        .min_h_0()
                                        .key_context("FileEditor")
                                        // ⌘ 悬停出下划线:编辑器自带的那份滚过一屏就不出了,这里补(见 `cmd_hover_definition`)
                                        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, window, cx| this.cmd_hover_definition(&k1, ev, window, cx)))
                                        .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                                            if !*hovered {
                                                this.clear_cmd_hover(cx);
                                            }
                                        }))
                                        .on_action(cx.listener(move |this, _: &super::root::FindNext, window, cx| this.file_find_step(&k2, 1, window, cx)))
                                        .on_action(cx.listener(move |this, _: &super::root::FindPrev, window, cx| this.file_find_step(&k3, -1, window, cx)))
                                        // ⌘S:存的是这一份(焦点在这个编辑器里时,不管焦点块算谁)
                                        .on_action(cx.listener(move |this, _: &super::chrome::SaveFile, _w, cx| {
                                            if let Some(b) = this.file_tabs.get(&k5).map(|t| t.buf.clone()) {
                                                b.update(cx, |b, cx| b.save(false, cx));
                                            }
                                        }))
                                        // ⌘ 点击跳到定义:编辑器自带的那条路滚过一屏就失灵,这里补一条(见 `cmd_click_definition`)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                let m = ev.modifiers;
                                                if m.platform && !m.alt && !m.shift && !m.control && ev.click_count == 1 {
                                                    this.cmd_click_definition(&k4, window, cx);
                                                } else if m == Modifiers::default() && ev.click_count == 1 {
                                                    // 点在行号旁的改动标记上:弹出这一块原来的内容
                                                    this.gutter_click(&k6, ev.position, cx);
                                                }
                                            }),
                                        )
                                        .relative()
                                        .child(
                                            Editor::new(&editor)
                                                // 非 UTF-8 的只能看:存回去会把那些字节改坏
                                                .readonly(!editable)
                                                // 不要输入框那一圈边框,铺满就是编辑器
                                                .appearance(false)
                                                .h_full(),
                                        )
                                        // 行号旁的 git 改动标记:盖在编辑器上、不接鼠标(见 views/git_gutter.rs)
                                        .child(super::git_gutter::change_bars(editor.clone(), buf_entity.clone()))
                                        .children(hunk_peek),
                                )
                            }),
                    )
                    .when(history, |row| row.child(self.file_history_panel.clip(300., false, self.render_file_history(&path, cx)))),
            )
            .into_any_element()
    }

    /// 文件块标签栏右边的按钮:保存、看改动、预览 / 源码切换、提交历史、在新窗口打开。
    /// 块窄(`narrow`)时只留保存和预览切换,其余收进「…」菜单(块头的标签至少要留得下图标 + 几个字)。
    /// 按钮都在拖窗口的头部里,一律 `occlude`。
    pub(crate) fn render_file_actions(&self, key: &TabKey, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, secondary) = (theme.foreground, theme.muted_foreground, theme.secondary);
        let Some(tab) = self.file_tabs.get(key) else { return div().into_any_element() };
        let path = key.2.clone();
        let buf = tab.buf.read(cx);
        let image = matches!(buf.kind, BufKind::Image(_));
        let markdown = crate::plugins::viewer_for(&path) == Some(crate::plugins::Plugin::MarkdownPreview);
        let svg = path.to_lowercase().ends_with(".svg");
        let loaded = buf.kind == BufKind::Text;
        let ws = self.workspace.read(cx);
        let dirty = ws.status_entries.iter().any(|e| e.path == path && (e.worktree != '.' || e.index != '.'));
        let editable = buf.kind != BufKind::Text || buf.lossless;
        let edited = buf.edited;
        let current = self.current_file_key(cx).as_ref() == Some(key);
        let id = |s: &str| SharedString::from(format!("{s}-{}", key.1));
        let pill = move |id: SharedString| {
            div()
                .id(id)
                .occlude()
                .flex_none()
                .whitespace_nowrap()
                .px_2()
                .py_0p5()
                .rounded_md()
                .bg(secondary)
                .text_xs()
                .text_color(fg)
                .cursor_pointer()
        };
        let t = crate::i18n::t();
        let (wt, k_save, k_md) = (key.0.clone(), key.clone(), key.clone());
        let mut row = h_flex()
            .flex_none()
            .gap_1p5()
            .items_center()
            .when(!narrow, |r| {
                r.when_some(tab.pdf_view.as_ref().and_then(|v| v.read(cx).page_count()), |r, n| {
                    r.child(div().flex_none().whitespace_nowrap().text_color(muted).text_xs().child((t.plugins.pdf_pages)(n)))
                })
                .when(!editable, |r| r.child(div().flex_none().whitespace_nowrap().text_color(muted).text_xs().child(t.file.read_only_lossy)))
            })
            // 有没存的修改:保存按钮(⌘S 同效);标签上另有一个琥珀色圆点
            .when(edited, |r| {
                r.child(
                    pill(id("file-view-save"))
                        .child(if narrow { t.file.save.to_string() } else { format!("{}  ⌘S", t.file.save) })
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            if let Some(b) = this.file_tabs.get(&k_save).map(|t| t.buf.clone()) {
                                b.update(cx, |b, cx| b.save(false, cx));
                            }
                        })),
                )
            })
            // Markdown 预览插件:预览 / 源码切换
            .when(markdown && loaded, |r| {
                let source = tab.md_source;
                r.child(
                    pill(id("file-view-md"))
                        .child(if source { t.plugins.show_preview } else { t.plugins.show_source })
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            this.pane_layout_mut(cx).focus(k_md.1);
                            this.toggle_md_preview(cx);
                        })),
                )
            });
        // 看图:「宽 × 高 · 比例」+ 缩放按钮(以前是浮在图上的一条黑胶囊);窄块收进「…」
        let image_view = tab.image_view.clone().filter(|_| image);
        let image_info = image_view.as_ref().and_then(|v| v.read(cx).info());
        if narrow {
            // 窄块:其余按钮收进「…」
            let (view, k) = (cx.entity(), key.clone());
            let menu_dirty = dirty;
            let menu_image = image_view.clone().zip(image_info);
            row = row.child(div().id(id("file-view-more-wrap")).occlude().flex_none().child({
                use gpui_component::button::{Button, ButtonVariants};
                use gpui_component::menu::DropdownMenu;
                use gpui_component::Sizable;
                Button::new(id("file-view-more"))
                    .ghost()
                    .xsmall()
                    .icon(licon("ellipsis"))
                    .tooltip(crate::i18n::t().overview.more_actions)
                    .dropdown_menu(move |m, _w, _cx| file_more_menu(m, view.clone(), &k, menu_dirty, svg, image, menu_image.clone()))
            }));
            return row.into_any_element();
        }
        let (k_diff, k_svg, k_hist, k_win) = (key.clone(), key.clone(), key.clone(), key.clone());
        if let (Some(v), Some((w, h, pct))) = (image_view, image_info) {
            let btn = |name: &str, icon: &'static str, tip: &'static str, f: fn(&mut super::image_view::ImageView, &mut Context<super::image_view::ImageView>)| {
                let v = v.clone();
                super::panes::icon_btn(format!("{name}-{}", key.1), icon, tip, cx).on_click(move |_, _w, cx| v.update(cx, |v, cx| f(v, cx)))
            };
            let actual = {
                let v = v.clone();
                div()
                    .id(id("file-image-actual"))
                    .occlude()
                    .flex_none()
                    .px_1()
                    .py_0p5()
                    .rounded_md()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(move |s| s.bg(secondary).text_color(fg))
                    .child("1:1")
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(crate::i18n::t().file.img_actual).build(window, cx))
                    .on_click(move |_, _w, cx| v.update(cx, |v, cx| v.actual(cx)))
            };
            row = row.child(
                h_flex()
                    .flex_none()
                    .gap_0p5()
                    .items_center()
                    .child(div().flex_none().pr_1().whitespace_nowrap().text_xs().text_color(muted).child((t.file.img_info)(w, h, pct)))
                    .child(btn("file-image-out", "minus", t.file.img_zoom_out, |v, cx| v.step(false, cx)))
                    .child(btn("file-image-in", "plus", t.file.img_zoom_in, |v, cx| v.step(true, cx)))
                    .child(btn("file-image-fit", "scan", t.file.img_fit, |v, cx| v.fit(cx)))
                    .child(actual),
            );
        }
        row
            // 改过的文件才给「看改动」——复用现成的工作区 Diff,行为与别处一致
            .when(dirty, |r| {
                r.child(pill(id("file-view-diff")).child(t.file.view_changes).on_click(cx.listener(move |this, _, _w, cx| {
                    this.show_file_changes(&k_diff.2, cx);
                })))
            })
            // svg 本身是文本:看图 / 看源码切换
            .when(svg, |r| {
                let as_image = !image;
                r.child(
                    pill(id("file-view-svg"))
                        .child(if as_image { t.file.view_preview } else { t.file.view_source })
                        .on_click(cx.listener(move |this, _, _w, cx| this.set_file_as_image(&k_svg, as_image, cx))),
                )
            })
            .child({
                let open = current && self.file_history_panel.open;
                div()
                    .id(id("file-view-history"))
                    .occlude()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1p5()
                    .py_0p5()
                    .rounded_md()
                    .when(open, |d| d.bg(secondary))
                    .text_xs()
                    .text_color(if open { fg } else { muted })
                    .cursor_pointer()
                    .hover(move |s| s.bg(secondary).text_color(fg))
                    .whitespace_nowrap()
                    .child(licon("history").size_3p5())
                    .child(t.file.history)
                    .on_click(cx.listener(move |this, _, _w, cx| this.toggle_file_history(&k_hist, cx)))
            })
            // 在新窗口里看 / 改(和这里是同一份内容)
            .child(
                div()
                    .id(id("file-view-window"))
                    .occlude()
                    .flex_none()
                    .p_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(muted)
                    .hover(move |s| s.bg(secondary).text_color(fg))
                    .child(licon("app-window").size_3p5())
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new(crate::i18n::t().root.open_in_window).build(window, cx))
                    .on_click(cx.listener(move |this, _, _w, cx| this.open_file_window(wt.clone(), k_win.2.clone(), cx))),
            )
            .into_any_element()
    }

    /// 「看改动」:去 Diff 看这个文件没提交的改动。
    pub(crate) fn show_file_changes(&mut self, rel: &str, cx: &mut Context<Self>) {
        let p = rel.to_string();
        self.workspace.update(cx, |ws, cx| ws.show_working_diff(Some(p), cx));
        self.active_tab = ActiveTab::Diff;
        cx.notify();
    }

    /// svg:看图 / 看源码。
    pub(crate) fn set_file_as_image(&mut self, key: &TabKey, as_image: bool, cx: &mut Context<Self>) {
        if let Some(b) = self.file_tabs.get(key).map(|t| t.buf.clone()) {
            b.update(cx, |b, cx| b.set_as_image(as_image, cx));
        }
    }

    /// 「提交历史」栏开 / 关(跟着当前文件标签:先把焦点给这一块)。
    pub(crate) fn toggle_file_history(&mut self, key: &TabKey, cx: &mut Context<Self>) {
        self.pane_layout_mut(cx).focus(key.1);
        let open = !self.file_history_panel.open;
        self.slide_to(|r| &mut r.file_history_panel, open, cx);
        let rel = key.2.clone();
        self.workspace.update(cx, |ws, cx| {
            ws.set_current_file(Some(rel), cx);
            ws.set_file_history_wanted(open, cx)
        });
    }

    /// 文件页右边的「提交历史」:动过这个文件的提交,新的在前;点一条去 Diff 看那次提交改了什么。
    fn render_file_history(&self, rel: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, border, accent) = (theme.foreground, theme.muted_foreground, theme.border, theme.accent);
        let t = &crate::i18n::t().file;
        let ws = self.workspace.read(cx);
        let list = ws.file_history.as_ref().filter(|(p, _)| p == rel).map(|(_, l)| l.clone());
        let head = h_flex()
            .flex_none()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(muted)
            .child(t.history)
            .when_some(list.as_ref().map(|l| l.len()), |d, n| d.child(div().font_weight(FontWeight::NORMAL).child(n.to_string())));
        let body = match list {
            None => div().px_3().text_xs().text_color(muted).child(t.history_loading).into_any_element(),
            Some(l) if l.is_empty() => div().px_3().text_xs().text_color(muted).child(t.history_empty).into_any_element(),
            Some(l) => {
                let current = rel.to_string();
                let view = cx.entity();
                let n = l.len();
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(div().flex_none().px_3().pb_1p5().text_xs().text_color(muted).child(t.history_tip))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(
                                uniform_list("file-history", n, move |range, _w, _cx| {
                                    range
                                        .map(|i| {
                                            let c = &l[i];
                                            let short: String = c.oid.chars().take(7).collect();
                                            // 改名前的提交:写出当时的路径,不然对不上号
                                            let second = if c.path != current {
                                                format!("{short} · {}", c.path)
                                            } else {
                                                format!("{short} · {} · {}", c.author, super::common::relative_time(c.time))
                                            };
                                            let (oid, parent, path, view) = (c.oid.clone(), c.parent.clone(), c.path.clone(), view.clone());
                                            v_flex()
                                                .id(("file-history-row", i))
                                                .flex_none()
                                                .w_full()
                                                .h(px(48.))
                                                .px_3()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(accent))
                                                .child(div().text_sm().text_color(fg).truncate().child(super::common::one_line(&c.subject)))
                                                .child(div().text_xs().text_color(muted).truncate().child(second))
                                                .on_click(move |_, _w, cx| {
                                                    let (oid, parent, path) = (oid.clone(), parent.clone(), path.clone());
                                                    view.update(cx, |this, cx| {
                                                        this.workspace.update(cx, |ws, cx| ws.show_commit_diff(oid, parent, Some(path), cx));
                                                        this.active_tab = ActiveTab::Diff;
                                                        cx.notify();
                                                    });
                                                })
                                        })
                                        .collect()
                                })
                                .track_scroll(&self.file_history_scroll)
                                .size_full(),
                            )
                            .vertical_scrollbar(&self.file_history_scroll),
                    )
                    .into_any_element()
            }
        };
        v_flex().size_full().border_l_1().border_color(border).child(head).child(body).into_any_element()
    }

    /// 保存冲突 / 失败的提示条。冲突时给两条路:丢掉自己的修改重新载入,或者覆盖。
    fn render_file_note(&self, key: &TabKey, note: FileNoteView, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, secondary) = (theme.foreground, theme.secondary);
        let t = &crate::i18n::t().file;
        let amber = super::tokens::warn();
        let id = |s: &str| SharedString::from(format!("{s}-{}", key.1));
        let action = |id: SharedString, label: &'static str| {
            div()
                .id(id)
                .flex_none()
                .px_2()
                .py_0p5()
                .rounded_md()
                .bg(secondary)
                .text_xs()
                .text_color(fg)
                .cursor_pointer()
                .child(label)
        };
        let (msg, conflict) = match note {
            FileNoteView::Conflict => (t.conflict.to_string(), true),
            FileNoteView::Text(s) => (s, false),
        };
        let Some(buf) = self.file_tabs.get(key).map(|t| t.buf.clone()) else { return div().into_any_element() };
        let (b1, b2, b3) = (buf.clone(), buf.clone(), buf);
        h_flex()
            .w_full()
            .px_4()
            .py_2()
            .gap_3()
            .items_center()
            .text_sm()
            .text_color(amber)
            .child(licon("triangle-alert").size_4().flex_none())
            .child(div().flex_1().min_w_0().child(msg))
            .when(conflict, |h| {
                // 丢掉修改,按磁盘重新载入(开在几处的都跟着变)
                h.child(action(id("file-note-reload"), t.reload).on_click(move |_, _w, cx| b1.update(cx, |b, cx| b.discard_and_reload(cx))))
                    .child(action(id("file-note-overwrite"), t.overwrite).on_click(move |_, _w, cx| b2.update(cx, |b, cx| b.save(true, cx))))
            })
            .when(!conflict, |h| {
                h.child(div().id(id("file-note-close")).flex_none().cursor_pointer().child(licon("x").size_3p5()).on_click(move |_, _w, cx| {
                    b3.update(cx, |b, cx| {
                        b.note = None;
                        cx.notify();
                    })
                }))
            })
            .into_any_element()
    }

    /// 文件树全部收起,滚回顶部(标签栏的按钮、命令面板)。打开着的文件不动;它那一行被折进去了,
    /// 「已定位」的标记照旧,不会又把树滚回它那里。
    pub(crate) fn collapse_file_tree(&mut self, cx: &mut Context<Self>) {
        self.workspace.update(cx, |ws, cx| ws.collapse_all_dirs(cx));
        self.file_tree_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// 文件树全部展开(git 管着的目录,被忽略的照旧折着;有上限,见 `Workspace::expand_all_dirs`),从顶上看起。
    pub(crate) fn expand_file_tree(&mut self, cx: &mut Context<Self>) {
        self.workspace.update(cx, |ws, cx| ws.expand_all_dirs(cx));
        self.file_tree_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// 主区域左侧的文件面板:标题栏(可折叠)+ 文件树。
    /// 左侧文件面板(仅展开时渲染;收起后的展开入口在 TabBar 最左)。
    pub(crate) fn render_file_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);

        // 在窗口最右边,标题栏和其他顶栏同高、能拖窗口。标签贴着底边那条分隔线(`items_stretch`)
        let header = h_flex()
            .w_full()
            .h(TAB_BAR_H)
            .flex_none()
            .pr_3()
            .gap_1()
            .items_stretch()
            .border_b_1()
            .border_color(border)
            .pl_2();
        let fl = &crate::i18n::t().file;
        let on_files = self.right_tab == super::root::RightTab::Files;
        let on_search = self.right_tab == super::root::RightTab::Search;
        let sim_tab = self.sim_tab_applies(cx);
        let on_sim = sim_tab && self.right_tab == super::root::RightTab::Sim;
        let ports_tab = self.ports_tab_applies(cx);
        let on_ports = self.right_tab == super::root::RightTab::Ports;
        // 停在「模拟器」但这条 worktree 没有(换了 worktree):按「文件」显示
        let on_files = on_files || (self.right_tab == super::root::RightTab::Sim && !sim_tab);
        let on_changes = !on_files && !on_search && !on_sim && !on_ports;
        let changed = self.workspace.read(cx).status_entries.len();
        let (fg, accent, primary) = (cx.theme().foreground, cx.theme().accent, cx.theme().primary);
        // 下划线标签:选中的文字加深 + 贴着分隔线一条主色下划线;没选中的灰字、没有底色。
        // 以前是「选中 = 灰底」,又在「文件」后面挂了个灰底的总数胶囊,两块灰底分不清,用户看不出这是能切换的。
        // 数字只给「改动」(没提交的文件数,0 不写),纯文字、颜色跟着标签走 —— 不加底色,免得像按钮或选中态
        let tab = |id: &'static str, label: &'static str, count: usize, on: bool, tip: &'static str, target: super::root::RightTab, cx: &mut Context<Self>| {
            div()
                .id(id)
                // 挡住鼠标:标签在顶栏里,别让点它冒泡成双击放大窗口
                .occlude()
                .flex_none()
                .relative()
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    h_flex()
                        .h(px(24.))
                        .px_2()
                        .gap_1()
                        .items_center()
                        .rounded_md()
                        .text_xs()
                        .text_color(if on { fg } else { muted })
                        .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                        .when(!on, |d| d.hover(move |s| s.bg(accent).text_color(fg)))
                        .child(label)
                        .when(count > 0, |d| d.child(format!("{count}"))),
                )
                .when(on, |d| d.child(div().absolute().left_2().right_2().bottom(px(-1.)).h(px(2.)).rounded_sm().bg(primary)))
                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.sim.manual_tab_at = Some(std::time::Instant::now());
                    // 点「搜索」同 ⌘⇧F:光标直接进搜索框
                    if target == super::root::RightTab::Search {
                        this.toggle_global_find(window, cx);
                    } else {
                        this.show_right_tab(target, cx);
                    }
                }))
        };
        v_flex()
            // 宽度由外面的开合裁剪框给(`Slide::clip`)
            .size_full()
            .border_l_1()
            .border_color(border)
            .child(
                self.drag_region("files-drag", header)
                    // 标签占剩下的宽度、放不下就自己横向滚(两头淡出),右边的按钮宽度固定。以前标签和按钮都不让,
                    // 面板一窄右边的按钮就被挤出面板、看不见也点不到(2026-11-12 用户报过)
                    .child({
                        let sc = &self.right_tabs_scroll;
                        // 选中的标签换了(⌘⇧F 切到「搜索」、agent 打开模拟器)就滚进视野。连滚几帧:换标签时右边按钮的个数跟着变,
                        // 可视宽度下一帧才定下来,只滚一次会差一截
                        let ix: u8 = if on_files {
                            0
                        } else if on_search {
                            2
                        } else if on_sim {
                            3
                        } else if on_ports {
                            3 + sim_tab as u8
                        } else {
                            1
                        };
                        let (last, left) = self.right_tabs_reveal.get();
                        let left = if last != ix { 3 } else { left };
                        if left > 0 {
                            sc.scroll_to_item(ix as usize);
                            self.right_tabs_reveal.set((ix, left - 1));
                            let me = cx.entity();
                            cx.defer(move |cx| me.update(cx, |_, cx| cx.notify()));
                        } else {
                            self.right_tabs_reveal.set((ix, 0));
                        }
                        let (off, max) = (-f32::from(sc.offset().x), f32::from(sc.max_offset().x));
                        let bg = cx.theme().background;
                        let fade = |left: bool| {
                            let (from, to) = if left { (bg, bg.opacity(0.)) } else { (bg.opacity(0.), bg) };
                            div()
                                .absolute()
                                .top_0()
                                .bottom(px(1.))
                                .w(px(20.))
                                .map(|d| if left { d.left_0() } else { d.right_0() })
                                .bg(linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.)))
                        };
                        div()
                            .flex_1()
                            .min_w_0()
                            .relative()
                            .flex()
                            .items_stretch()
                            .child(
                                h_flex()
                                    .id("right-tabs")
                                    .size_full()
                                    .gap_1()
                                    .items_stretch()
                                    .overflow_x_scroll()
                                    .track_scroll(sc)
                                    // 淡出要跟着滚动位置变,这一块是缓存区块,滚了得自己叫重画
                                    .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.notify()))
                                    .child(tab("right-tab-files", fl.files, 0, on_files, fl.files_tip, super::root::RightTab::Files, cx))
                                    .child(tab("right-tab-changes", fl.changes_tab, changed, on_changes, fl.changes_tip, super::root::RightTab::Changes, cx))
                                    .child(tab("right-tab-search", fl.search_tab, 0, on_search, fl.search_tip, super::root::RightTab::Search, cx))
                                    .when(sim_tab, |d| {
                                        let s = &crate::i18n::t().sim;
                                        d.child(tab("right-tab-sim", s.tab, 0, on_sim, s.tip, super::root::RightTab::Sim, cx))
                                    })
                                    .when(ports_tab, |d| {
                                        let p = &crate::i18n::t().ports;
                                        let n = self.ports_of_active_wt(cx);
                                        d.child(tab("right-tab-ports", p.panel_tab, n, on_ports, p.panel_tip, super::root::RightTab::Ports, cx))
                                    }),
                            )
                            .when(off > 1., |d| d.child(fade(true)))
                            .when(max - off > 1., |d| d.child(fade(false)))
                    })
                    // 「全部收起 / 全部展开」只对文件树有意义,只在「文件」标签时出现。
                    // 同一个位置切换:还有展开着的目录就是收起,全都收着就是展开
                    .when(on_files, |d| {
                        // 新建文件 / 文件夹:建在当前文件所在的目录(没有就建在根上),树里就地出一行输入框
                        let new_file = panel_btn("files-new-file", "file-plus", Some(fl.m_new_file), cx)
                            .on_click(cx.listener(|this, _, w, cx| this.tree_new_here(false, w, cx)));
                        let new_dir = panel_btn("files-new-folder", "folder-plus", Some(fl.m_new_folder), cx)
                            .on_click(cx.listener(|this, _, w, cx| this.tree_new_here(true, w, cx)));
                        d.child(h_flex().flex_none().items_center().child(new_file).child(new_dir))
                    })
                    .when(on_files, |d| {
                        let btn = if self.workspace.read(cx).any_dir_expanded() {
                            panel_btn("files-collapse-all", "chevrons-down-up", Some(fl.collapse_all), cx)
                                .on_click(cx.listener(|this, _, _w, cx| this.collapse_file_tree(cx)))
                        } else {
                            panel_btn("files-expand-all", "chevrons-up-down", Some(fl.expand_all), cx)
                                .on_click(cx.listener(|this, _, _w, cx| this.expand_file_tree(cx)))
                        };
                        d.child(h_flex().flex_none().items_center().child(btn))
                    })
                    .child(
                        h_flex().flex_none().items_center().child(
                            panel_btn("files-collapse", "panel-right", Some(crate::i18n::t().status.collapse_files_panel), cx)
                                .on_click(cx.listener(|this, _, _w, cx| this.set_files_panel(false, cx))),
                        ),
                    ),
            )
            // 标签下面的内容区一律 `overflow_hidden`:它是标签栏下面的弹性子项,裁在这里,里面的东西(虚拟列表、
            // 动画中的块)再怎么算错自己的高度 / 位置,也画不到标签栏上(用户报过:文件树滚动后第一行压在标签上)
            .child(if on_files {
                // 文件树:外层占位、列表绝对定位铺满 —— 虚拟列表要外部给定高度,`absolute().inset_0()` 给的是确定值,
                // 不靠百分比高度一层层往下传
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .overflow_hidden()
                    .child(div().absolute().inset_0().child(self.render_file_tree(cx)))
                    .into_any_element()
            } else if on_search {
                v_flex().flex_1().min_h_0().overflow_hidden().child(self.render_search_panel(cx)).into_any_element()
            } else if on_sim {
                v_flex().flex_1().min_h_0().overflow_hidden().child(self.render_sim_panel(cx)).into_any_element()
            } else if on_ports {
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .overflow_hidden()
                    .child(div().absolute().inset_0().child(self.render_ports_right_panel(cx)))
                    .into_any_element()
            } else {
                // 「改动」:上半未提交(暂存 / 提交),下半 AI 每一轮(点一轮在主区域看详情、恢复)
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .overflow_hidden()
                    // 上半按内容定高、最多占 55%(干净时只剩一行小标题);剩下的都给「AI 每一轮」,至少 160。
                    // 「AI 每一轮」收起时标题行原地不动,只有它下面的列表收起来
                    .map(|d| {
                        // 进度 1 = 展开、0 = 收起(阻尼动画,见 `Slide`)。动画途中下半按「标题行 ↔ 展开时该有的高度」插值,
                        // 空出来的用占位补在最下面。「展开时该有的高度」每帧现算:
                        // 面板高 − min(上半实际高, 面板的 55%) —— 用量出来的面板高和上半高,第一次展开也不会到头再跳一下
                        let p = self.turns_panel.progress();
                        let settled_open = p >= 0.999 && !self.turns_collapsed;
                        let section: f32 = super::overview::SECTION_H;
                        let (body_h, top_h) = (self.turns_open_h.get(), self.turns_top_h.get());
                        let open_h = if body_h > section { (body_h - top_h.min(body_h * 0.55)).max(160.) } else { 320. };
                        let (mb, mt) = (self.turns_open_h.clone(), self.turns_top_h.clone());
                        let measure = |cell: std::rc::Rc<std::cell::Cell<f32>>| {
                            canvas(
                                move |b, window, _cx| {
                                    let h: f32 = b.size.height.into();
                                    if (cell.get() - h).abs() > 0.5 {
                                        cell.set(h);
                                        window.refresh();
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full()
                        };
                        d.child(measure(mb))
                            .child(
                                v_flex()
                                    .relative()
                                    .w_full()
                                    .flex_none()
                                    .flex_shrink(1.)
                                    .min_h_0()
                                    // 上限固定 55%,不跟开合动画变 —— 变了的话标题行会跟着上下动(用户要求开合时标题不动)
                                    .max_h(relative(0.55))
                                    .child(self.render_changes_body(cx))
                                    .child(measure(mt)),
                            )
                            .child(
                                div()
                                    .relative()
                                    .border_t_1()
                                    .border_color(border)
                                    .when(settled_open, |d| d.flex_1().min_h(px(160.)))
                                    .when(!settled_open, |d| d.flex_none().h(px(section + (open_h - section) * p)).overflow_hidden())
                                    .child(self.render_turn_list(true, cx)),
                            )
                            // 收起后空出来的放在**下面**:标题行原地不动,只有它下面的列表收起来(用户报过:放上面的话
                            // 标题会被推到面板最底下)
                            .when(!settled_open, |d| d.child(div().flex_1()))
                    })
                    .into_any_element()
            })
            .into_any_element()
    }

    /// 侧边栏文件树。**git 视角**的文件清单(已跟踪 + 未跟踪,ignored 天然不在),
    /// 每行带 git 状态标记 —— 这是相比普通文件浏览器真正有用的地方:
    /// 不用点进去就知道哪儿动过、哪儿跟别的 worktree 撞了。
    fn render_file_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        use gtree_core::FileGitStatus as FS;
        let theme = cx.theme();
        let (fg, muted, primary, accent) = (
            theme.foreground,
            theme.muted_foreground,
            theme.primary,
            theme.accent,
        );
        // 高亮的那一行:树里点选过的(打开的文件后来换了就不算),否则是打开着的文件
        let selected = self.tree_selection(cx).map(|(p, _)| p);
        let tree_focus = self.file_tree_focus.clone();
        let ws = self.workspace.read(cx);
        let open = ws.file_open.clone();
        let collapsed = ws.files_collapsed.clone();
        // 文件清单就是 active worktree 的
        let wt_root = ws.active_worktree_info().map(|w| w.path.clone()).unwrap_or_default();

        // 折叠只是过滤:某行的任一祖先被折叠起来,它就不出现。
        // 扁平数组 + depth 的好处在这儿 —— 不用重建树,也保持了等高行。
        let mut rows: Vec<gtree_core::FileNode> = ws
            .files
            .iter()
            .filter(|n| {
                let mut cur = n.path.as_str();
                while let Some(cut) = cur.rfind('/') {
                    cur = &cur[..cut];
                    if collapsed.contains(cur) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();

        // 正在就地新建 / 重命名:新建是在目录那行下面插一行输入框(根上就插在最前面),重命名是那一行换成输入框
        let edit = self.tree_edit.as_ref().filter(|e| e.wt == wt_root);
        let mut edit_ix = None;
        if let Some(e) = edit {
            match &e.kind {
                super::file_ops::EditKind::Rename { from, .. } => edit_ix = rows.iter().position(|n| &n.path == from),
                _ => {
                    let (at, depth) = match rows.iter().position(|n| n.path == e.parent).filter(|_| !e.parent.is_empty()) {
                        Some(i) => (i + 1, rows[i].depth + 1),
                        None => (0, 0),
                    };
                    rows.insert(
                        at,
                        gtree_core::FileNode {
                            path: String::new(),
                            name: String::new(),
                            depth,
                            is_dir: e.is_dir(),
                            status: Default::default(),
                            overlap: false,
                            ignored: false,
                            lazy: false,
                        },
                    );
                    edit_ix = Some(at);
                }
            }
            if let (Some(ix), false) = (edit_ix, e.revealed.get()) {
                self.file_tree_scroll.scroll_to_item(ix, ScrollStrategy::Center);
                e.revealed.set(true);
            }
        }
        let edit_view = edit.map(|e| (e.input.clone(), e.error.clone()));
        let (bg, danger) = (cx.theme().background, super::tokens::danger());

        // 打开了一个还没定位过的文件:滚到它那一行(祖先目录在 open_file 里已展开)。
        // 只在找到那一行时才记下 —— 文件清单还在建的时候先不算,等它出来再滚
        if let Some(open) = open.as_deref() {
            let mut revealed = self.file_tree_revealed.borrow_mut();
            if revealed.as_deref() != Some(open) {
                if let Some(ix) = rows.iter().position(|n| n.path == open) {
                    self.file_tree_scroll.scroll_to_item(ix, ScrollStrategy::Center);
                    *revealed = Some(open.to_string());
                }
            }
        }

        // 面包屑点了目录 / 文件:滚到那一行(树还没建好时留着,建好再滚)
        {
            let mut want = self.tree_reveal.borrow_mut();
            if let Some(ix) = want.as_deref().and_then(|w| rows.iter().position(|n| n.path == w)) {
                self.file_tree_scroll.scroll_to_item(ix, ScrollStrategy::Center);
                *want = None;
            }
        }
        let view = cx.entity();
        let count = rows.len();
        // 文件清单还没建好(第一次打开、大仓库要一两秒):骨架占位。建好了还是空(空仓库)就留白
        if count == 0 && !self.workspace.read(cx).files_loaded {
            return div()
                .size_full()
                .overflow_hidden()
                .px_3()
                .pt_1()
                .child(skeleton_list(20, 26., false, true))
                .into_any_element();
        }

        div()
            .relative()
            .size_full()
            .min_h_0()
            // 焦点在树上(点过树里的行)时:F2 / ↩ 就地重命名选中的行。只在点树时拿焦点,不抢编辑器 / 终端
            .key_context("FileTree")
            .track_focus(&self.file_tree_focus)
            .on_action(cx.listener(|this, _: &super::file_ops::RenameSelectedInTree, window, cx| this.rename_tree_selection(window, cx)))
            .child(
                uniform_list("file-tree", count, move |range, _window, _cx| {
                    range
                        .filter_map(|i| rows.get(i).cloned().map(|n| (i, n)))
                        .map(|(k, n)| {
                            let dir_collapsed = n.is_dir && collapsed.contains(&n.path);
                            if let (Some((input, error)), true) = (&edit_view, edit_ix == Some(k)) {
                                return tree_edit_row(k, &n, dir_collapsed, input, error.clone(), view.clone(), (muted, primary, bg, danger));
                            }
                            let is_open = selected.as_deref() == Some(n.path.as_str());
                            // 状态色:黄=改过 / 绿=已暂存 / 灰=未跟踪 / 红=冲突
                            let dot: Option<Hsla> = match n.status {
                                FS::Clean => None,
                                FS::Untracked => Some(muted),
                                FS::Staged => Some(super::tokens::ok()),
                                FS::Modified => Some(super::tokens::warn()),
                                FS::Conflicted => Some(super::tokens::danger()),
                            };
                            let (path, is_dir) = (n.path.clone(), n.is_dir);
                            let view = view.clone();
                            let tree_focus = tree_focus.clone();
                            let (root, rel, menu_view) = (wt_root.clone(), n.path.clone(), view.clone());
                            // 文件夹也能拖:拖进终端 = 插入路径,拖到别的文件夹上 = 挪进去(开不成标签,主区域别处不接)
                            let drag = Some(super::panes::FileRowDrag { wt: wt_root.clone(), rel: n.path.clone() });
                            h_flex()
                                .id(("file-row", k))
                                .w_full()
                                .h(px(22.))
                                .pr_2()
                                .pl(px(8.0 + n.depth as f32 * 10.0))
                                .gap_1()
                                .items_center()
                                .rounded_sm()
                                .when(is_open, |t| t.bg(accent))
                                .hover(|s| s.bg(accent))
                                .cursor_pointer()
                                // 三角只有目录才有;文件行留一个等宽空位,让名字跟同级目录对齐
                                .child(if is_dir {
                                    licon(if dir_collapsed { "chevron-right" } else { "chevron-down" })
                                        .size_3()
                                        .flex_none()
                                        .text_color(muted)
                                        .into_any_element()
                                } else {
                                    div().flex_none().w(px(12.)).into_any_element()
                                })
                                // 文件夹 / 文件类型图标 —— 一眼能分清哪些能展开
                                .child(
                                    licon(if is_dir {
                                        if dir_collapsed { "folder" } else { "folder-open" }
                                    } else {
                                        file_icon(&n.name)
                                    })
                                    .size_3p5()
                                    .flex_none()
                                    .text_color(if is_dir { primary.opacity(if n.ignored { 0.4 } else { 0.75 }) } else { muted }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        // 被 .gitignore 忽略的(.env、target/):看得到,但灰着 —— 和 VSCode 一样
                                        .text_color(if is_open { primary } else if n.ignored { muted } else { fg })
                                        .child(n.name.clone()),
                                )
                                // 跨 worktree 重叠:橙色角标,与工作台警告条同色
                                .when(n.overlap, |t| {
                                    t.child(
                                        licon("triangle-alert")
                                            .size_3()
                                            .flex_none()
                                            .text_color(super::tokens::warn()),
                                    )
                                })
                                .when_some(dot, |t, c| {
                                    // 用真正的圆形元素画,而不是 "●" 字符 —— 字符大小随字体走,
                                    // 在不同行里看着不一样大
                                    t.child(div().flex_none().size(px(6.)).rounded_full().bg(c))
                                })
                                // 文件拖进主区域:按落点在那里打开(边缘 = 新分一块,中间 = 在那一块打开;终端块中间 = 插入路径;见 views/panes.rs)
                                .when_some(drag, |t, d| t.on_drag(d, |d, _, _, cx| cx.new(|_| d.clone())))
                                // 拖到文件夹上 = 挪进去(拖到主区域仍是打开)
                                .when(is_dir, |t| {
                                    let (v, dir) = (view.clone(), n.path.clone());
                                    t.drag_over::<super::panes::FileRowDrag>(move |s, _, _, _| s.bg(accent))
                                        .on_drop(move |d: &super::panes::FileRowDrag, w, cx| {
                                            v.update(cx, |this, cx| this.tree_move_into(d, dir.clone(), w, cx))
                                        })
                                })
                                .on_click(move |_, w, cx| {
                                    let path = path.clone();
                                    // 点了树里的行:键盘给文件树(F2 / ↩ 重命名这一行);打开文件时编辑器要拿焦点的话会再拿走
                                    w.focus(&tree_focus, cx);
                                    view.update(cx, |this, cx| {
                                        let open_before = this.workspace.read(cx).file_open.clone();
                                        this.tree_selected = Some((path.clone(), if is_dir { open_before } else { Some(path.clone()) }));
                                        if is_dir {
                                            this.workspace.update(cx, |ws, cx| ws.toggle_dir(path, cx));
                                        } else {
                                            // 点的就是眼前这行,不用再滚。开在终端右边,终端不被盖住
                                            *this.file_tree_revealed.borrow_mut() = Some(path.clone());
                                            this.open_file_in_main(path, None, cx);
                                        }
                                        cx.notify();
                                    });
                                })
                                // 右键:交给系统打开 / 在 Finder 里看 / 开终端
                                .context_menu(move |m, _w, _c| file_menu(m, menu_view.clone(), &root, &rel, is_dir))
                                .into_any_element()
                        })
                        .collect::<Vec<_>>()
                })
                .track_scroll(&self.file_tree_scroll)
                .h_full(),
            )
            .into_any_element()
    }
}

/// 文件树里就地新建 / 重命名的那一行:图标 + 输入框(回车确认、esc 取消、失焦按名字行不行确认或取消,见 views/file_ops.rs)。
/// 名字不行时下面浮一条提示(浮层画在后面的行之上,行高不变 —— `uniform_list` 要等高行)。
fn tree_edit_row(
    k: usize,
    n: &gtree_core::FileNode,
    dir_collapsed: bool,
    input: &Entity<gpui_component::input::InputState>,
    error: Option<String>,
    view: Entity<RootView>,
    (muted, primary, bg, danger): (Hsla, Hsla, Hsla, Hsla),
) -> AnyElement {
    use gpui_component::Sizable;
    let pl = 8.0 + n.depth as f32 * 10.0;
    h_flex()
        .id(("file-row", k))
        .relative()
        .w_full()
        .h(px(22.))
        .pr_2()
        .pl(px(pl))
        .gap_1()
        .items_center()
        // esc 取消:输入框自己不处理 esc(往上冒),在这里接住
        .capture_key_down(move |ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key == "escape" {
                cx.stop_propagation();
                view.update(cx, |this, cx| this.cancel_tree_edit(true, window, cx));
            }
        })
        .child(if n.is_dir {
            licon(if dir_collapsed { "chevron-right" } else { "chevron-down" }).size_3().flex_none().text_color(muted).into_any_element()
        } else {
            div().flex_none().w(px(12.)).into_any_element()
        })
        .child(
            licon(if n.is_dir { "folder" } else if n.name.is_empty() { "file" } else { file_icon(&n.name) })
                .size_3p5()
                .flex_none()
                .text_color(if n.is_dir { primary.opacity(0.75) } else { muted }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(px(20.))
                .flex()
                .items_center()
                .rounded_sm()
                .border_1()
                .border_color(if error.is_some() { danger } else { primary })
                .bg(bg)
                .child(gpui_component::input::Input::new(input).appearance(false).xsmall()),
        )
        .when_some(error, |row, msg| {
            row.child(
                div().absolute().top(px(22.)).left(px(pl + 30.)).child(
                    deferred(
                        anchored().snap_to_window_with_margin(px(4.)).child(
                            div()
                                .occlude()
                                .max_w(px(260.))
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .border_1()
                                .border_color(danger)
                                .bg(bg)
                                .text_xs()
                                .text_color(danger)
                                .child(msg),
                        ),
                    )
                    .with_priority(1),
                ),
            )
        })
        .into_any_element()
}

/// 窄块里文件标签头部的「…」:看改动、svg 看图 / 源码、提交历史、在新窗口打开。
fn file_more_menu(
    menu: PopupMenu,
    view: Entity<RootView>,
    key: &TabKey,
    dirty: bool,
    svg: bool,
    image: bool,
    image_view: Option<(Entity<super::image_view::ImageView>, (u32, u32, u32))>,
) -> PopupMenu {
    let t = crate::i18n::t();
    let mut m = menu;
    // 看图:尺寸 · 比例(只看)+ 缩放
    if let Some((v, (w, h, pct))) = image_view {
        type F = fn(&mut super::image_view::ImageView, &mut Context<super::image_view::ImageView>);
        let items: [(&'static str, &'static str, F); 4] = [
            (t.file.img_zoom_in, "plus", |v, cx| v.step(true, cx)),
            (t.file.img_zoom_out, "minus", |v, cx| v.step(false, cx)),
            (t.file.img_fit, "scan", |v, cx| v.fit(cx)),
            (t.file.img_actual, "maximize-2", |v, cx| v.actual(cx)),
        ];
        m = m.item(PopupMenuItem::label((t.file.img_info)(w, h, pct)));
        for (label, icon, f) in items {
            let v = v.clone();
            m = m.item(PopupMenuItem::new(label).icon(licon(icon)).on_click(move |_, _w, cx| v.update(cx, |v, cx| f(v, cx))));
        }
        m = m.item(PopupMenuItem::separator());
    }
    if dirty {
        let (v, rel) = (view.clone(), key.2.clone());
        m = m.item(PopupMenuItem::new(t.file.view_changes).icon(licon("git-compare")).on_click(move |_, _w, cx| {
            v.update(cx, |this, cx| this.show_file_changes(&rel, cx))
        }));
    }
    if svg {
        let (v, k) = (view.clone(), key.clone());
        let label = if image { t.file.view_source } else { t.file.view_preview };
        m = m.item(PopupMenuItem::new(label).icon(licon("image")).on_click(move |_, _w, cx| v.update(cx, |this, cx| this.set_file_as_image(&k, !image, cx))));
    }
    let (v, k) = (view.clone(), key.clone());
    m = m.item(PopupMenuItem::new(t.file.history).icon(licon("history")).on_click(move |_, _w, cx| v.update(cx, |this, cx| this.toggle_file_history(&k, cx))));
    let (wt, rel) = (key.0.clone(), key.2.clone());
    m.item(PopupMenuItem::new(t.root.open_in_window).icon(licon("app-window")).on_click(move |_, _w, cx| {
        let (wt, rel) = (wt.clone(), rel.clone());
        view.update(cx, |this, cx| this.open_file_window(wt, rel, cx))
    }))
}

/// 第 `line` 行(0 起)在文本里的字节范围,不含换行符;越界时落在文末。
fn line_byte_range(text: &str, line: usize) -> std::ops::Range<usize> {
    let start = text.split_inclusive('\n').take(line).map(str::len).sum::<usize>();
    let rest = &text[start.min(text.len())..];
    let len = rest.find('\n').unwrap_or(rest.len());
    start..start + len
}

#[cfg(test)]
mod tests {
    use super::{file_icon, is_web_page, line_byte_range};

    #[test]
    fn 行的字节范围不含换行_越界落在文末() {
        let t = "ab\n中文\n\nz";
        assert_eq!(&t[line_byte_range(t, 0)], "ab");
        assert_eq!(&t[line_byte_range(t, 1)], "中文");
        assert_eq!(line_byte_range(t, 2), 10..10, "空行");
        assert_eq!(&t[line_byte_range(t, 3)], "z");
        assert_eq!(line_byte_range(t, 9), t.len()..t.len());
    }

    #[test]
    fn 按扩展名分到对的图标大类() {
        assert_eq!(file_icon("main.rs"), "file-code");
        assert_eq!(file_icon("Cargo.toml"), "file-json");
        assert_eq!(file_icon("README.md"), "file-text");
        assert_eq!(file_icon("logo.PNG"), "image", "扩展名要大小写不敏感");
        assert_eq!(file_icon("Makefile"), "file", "没有扩展名就用通用图标");
        assert_eq!(file_icon(".gitignore"), "file", "点开头的不算扩展名");
    }

    #[test]
    fn 只有网页文件才给在浏览器中打开() {
        assert!(is_web_page("docs/index.html"));
        assert!(is_web_page("a.HTM"));
        assert!(!is_web_page("main.rs"));
        assert!(!is_web_page("html"), "没有扩展名的不算");
    }
}
