//! 主区域里的文件标签:每个标签一份自己的编辑器状态(滚动、选区、查找条、⌘ 悬停)、Markdown 预览开关、
//! 看图的缩放、PDF 的页面;内容是共享的 [`FileBuffer`](同一个文件开在几块里、开在新窗口里都是同一份)。
//!
//! 标签按 (worktree, 哪一块, 相对路径) 记在 `RootView::file_tabs`:同一块里同一个文件只有一个标签
//! (布局模型保证,见 `panes/layout.rs`)。标签挪到别的块时状态跟着挪(`move_file_tab`),
//! 布局里已经没有的标签每帧收掉(`gc_file_tabs`);内容在没有任何标签 / 窗口再用它时放掉。
//!
//! 同步:编辑器里一改,内容写进 buffer(`edit_from`);别的编辑器下次画的时候看到 `edit_gen` 变了、又不是自己改的,
//! 只把改了的那一段替换进去(`pull`)—— 光标、滚动、撤销记录都留着。从磁盘重读(版本变了)才整份重灌。

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::*;
use gpui_component::input::{EditorState, InputEvent, RopeExt, TextDecorationCollection};

use super::code_nav::{SharedTabNav, TabNav};
use super::panes::{DocItem, PaneId};
use super::root::{ActiveTab, RootView};
use crate::state::file_buffer::{diff_span, BufEvent, BufKind, FileBuffer};

/// (worktree, 哪一块, 相对路径)
pub(crate) type TabKey = (PathBuf, PaneId, String);
/// (worktree, 相对路径)
pub(crate) type BufKey = (PathBuf, String);

pub(crate) struct FileTab {
    pub buf: Entity<FileBuffer>,
    pub editor: Entity<EditorState>,
    /// 编辑器里装的是 buffer 的第几版(从磁盘读进来的)
    pub loaded_version: u64,
    /// 编辑器里的内容跟上了 buffer 的第几次改动
    pub seen_gen: u64,
    /// 编辑器现在开没开自动换行(只在要变时才设,`set_soft_wrap` 会重排)
    pub wrap: Option<bool>,
    /// 用户在这个标签上按 ⌥Z 把自动换行切成了和默认相反(默认:代码不换行、Markdown 换行,见 `render_file_view`)
    pub wrap_flipped: bool,
    /// Markdown 看源码(默认看预览)
    pub md_source: bool,
    /// Markdown 预览用的全文:(版本, 改动次数) 没变就不再拷一遍 —— 终端一有输出整窗就重画,每帧拷全文白烧
    pub md_cache: Option<((u64, u64), SharedString)>,
    pub image_view: Option<Entity<super::image_view::ImageView>>,
    pub pdf_view: Option<Entity<crate::plugins::pdf::PdfView>>,
    /// 内容到位后要选中哪里:(行, Some((起始字符列, 字符数))) 只选中名字,(行, None) 整行
    pub pending_sel: Option<(usize, Option<(usize, usize)>)>,
    /// 内容到位后把键盘交给它
    pub focus_pending: bool,
    /// 跳到定义:这个编辑器看的是哪个文件
    pub nav: SharedTabNav,
    /// ⌘ 悬停下划线用的装饰(第一次用时建)
    pub hover_deco: Option<TextDecorationCollection>,
    /// ⌘D 上一次选到了哪些(见 `views/editor_cmds.rs`)
    pub occ: Option<super::editor_cmds::Occ>,
    /// 这个文件的符号(面包屑、⌘⇧O):(内容的 version, edit_gen) 和结果;`outline_busy` = 后台正在解析
    pub outline: Option<((u64, u64), Vec<gtree_core::symbols::Def>)>,
    pub outline_busy: bool,
    _sub: Subscription,
    _follow: Subscription,
}

impl RootView {
    /// 某个文件的内容(没有就建一个、开始读)。
    pub(crate) fn file_buffer(&mut self, wt: &Path, rel: &str, cx: &mut Context<Self>) -> Entity<FileBuffer> {
        let key = (wt.to_path_buf(), rel.to_string());
        if let Some(b) = self.file_buffers.get(&key) {
            return b.clone();
        }
        let buf = cx.new(|cx| {
            let mut b = FileBuffer::new(key.0.clone(), key.1.clone());
            b.load(cx);
            b
        });
        // 内容 / 未保存 / 提示变了要重画标签和文件页;存上了刷新 git 状态(文件树的改动标记、看改动按钮)
        cx.observe(&buf, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&buf, |this, _, ev: &BufEvent, cx| match ev {
            BufEvent::Saved => this.workspace.update(cx, |ws, cx| ws.reload_status(cx)),
        })
        .detach();
        self.file_buffers.insert(key, buf.clone());
        buf
    }

    /// 文件标签的状态,没有就建(编辑器要 `window`,所以在渲染时建)。刚启动、worktree 还没读出来时建不了。
    pub(crate) fn ensure_file_tab(&mut self, key: &TabKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.file_tabs.contains_key(key) {
            return true;
        }
        if self.workspace.read(cx).active_worktree_info().is_none() {
            return false;
        }
        let buf = self.file_buffer(&key.0, &key.2, cx);
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("text")
                .line_number(true)
                // 折不折行在载入后按标签设(代码默认不折、Markdown 折,⌥Z 切换;见 `render_file_view`)
                .soft_wrap(false)
        });
        // 跳到定义:⌘ 悬停 / 点击、F12、右键菜单都是编辑器自带的,给它定义提供者;跳转本身由 gtree 接管
        let nav: SharedTabNav = Rc::new(RefCell::new(TabNav::default()));
        {
            let (shared, root) = (self.code_nav.clone(), cx.weak_entity());
            let nav = nav.clone();
            editor.update(cx, |e, _| {
                e.lsp_mut().definition_provider = Some(Rc::new(super::code_nav::DefProvider(shared.clone(), nav)));
                e.lsp_mut().show_document = Some(super::code_nav::show_document_handler(root, shared));
            });
        }
        // 编辑:内容写进共享的那一份(别处下次画的时候拉过去)
        let b = buf.clone();
        let sub = cx.subscribe(&editor, move |_, ed, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                let text = ed.read(cx).value();
                let id = ed.entity_id();
                b.update(cx, |b, cx| b.edit_from(id, &text, cx));
            }
        });
        let follow = follow_caret_x(&editor, window, cx);
        let pending = self.file_open_pending.take_if(|(k, _)| k == key);
        let tab = FileTab {
            buf,
            editor,
            loaded_version: 0,
            seen_gen: 0,
            wrap: None,
            wrap_flipped: false,
            md_source: self.md_source,
            md_cache: None,
            image_view: None,
            pdf_view: None,
            pending_sel: pending.as_ref().and_then(|(_, at)| *at),
            focus_pending: pending.is_some(),
            nav,
            hover_deco: None,
            occ: None,
            outline: None,
            outline_busy: false,
            _sub: sub,
            _follow: follow,
        };
        // 同一个文件已经开在别的块里(拆分):新的这份从它现在的位置看起
        let sibling = self.file_tabs.iter().find(|(k, _)| k.0 == key.0 && k.2 == key.2).map(|(_, t)| t.editor.clone());
        self.file_tabs.insert(key.clone(), tab);
        self.pull_file_tab(key, window, cx);
        if let Some(sib) = sibling {
            let (scroll, sel) = {
                let s = sib.read(cx);
                (s.scroll_offset(), s.selected_range())
            };
            if let Some(t) = self.file_tabs.get(key) {
                t.editor.update(cx, |e, cx| {
                    e.set_selected_range(sel, cx);
                    e.set_scroll_offset(scroll, cx);
                });
            }
        }
        true
    }

    /// 让编辑器跟上 buffer:从磁盘重读过(版本变了)就整份重灌;别处改过就只把那一段换进来。
    pub(crate) fn pull_file_tab(&mut self, key: &TabKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.file_tabs.get(key) else { return };
        let (editor, buf) = (tab.editor.clone(), tab.buf.read(cx));
        if buf.kind != BufKind::Text {
            return;
        }
        let (version, gen, last, text, large) = (buf.version, buf.edit_gen, buf.last_editor, buf.text.clone(), buf.large);
        if tab.loaded_version != version {
            // 大文件不高亮:tree-sitter 解析几 MB 要秒级,每次改动 / 滚动还要再查
            let lang = if large { "text" } else { crate::syntax::language_of(&key.2).unwrap_or("text") };
            let t0 = std::time::Instant::now();
            let lines = text.lines().count();
            editor.update(cx, |e, cx| {
                e.set_highlighter(lang, cx);
                e.set_value(text, window, cx);
            });
            let ms = t0.elapsed().as_millis() as u64;
            if large {
                tracing::info!(file = %key.2, lines, ms, "large file editor load");
            } else {
                tracing::debug!(file = %key.2, lines, ms, "editor load");
            }
            log_first_layout(editor.clone(), key.2.clone(), t0, 0, large, window);
            let nav = tab.nav.clone();
            if let Some(t) = self.file_tabs.get_mut(key) {
                t.loaded_version = version;
                t.seen_gen = gen;
                // 换了内容:按新内容重新决定折不折行
                t.wrap = None;
            }
            // 跳到定义:告诉它现在看的是哪个文件,顺便让这个 worktree 的索引建起来 / 刷新。
            // 大文件不接(没有索引 = ⌘ 悬停 / ⌘ 点击 / F12 都不做)
            if large {
                self.clear_cmd_hover(cx);
                *nav.borrow_mut() = super::code_nav::TabNav { rel: key.2.clone(), index: None };
            } else {
                self.code_nav_loaded(&nav, &key.0, &key.2, cx);
            }
            return;
        }
        if tab.seen_gen != gen {
            if last != Some(editor.entity_id()) {
                mirror_into(&editor, &text, window, cx);
            }
            if let Some(t) = self.file_tabs.get_mut(key) {
                t.seen_gen = gen;
            }
        }
    }

    /// 标签挪到了别的块:状态跟着挪(落点那块已经有同一个文件就不用,旧的那份随后被收掉)。
    pub(crate) fn move_file_tab(&mut self, wt: &Path, from: PaneId, to: PaneId, rel: &str) {
        let (old, new) = ((wt.to_path_buf(), from, rel.to_string()), (wt.to_path_buf(), to, rel.to_string()));
        if from != to && !self.file_tabs.contains_key(&new) {
            if let Some(t) = self.file_tabs.remove(&old) {
                self.file_tabs.insert(new, t);
            }
        }
    }

    /// 布局里已经没有的文件标签收掉;没有任何标签、窗口再用的内容放掉。
    pub(crate) fn gc_file_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live: std::collections::HashSet<TabKey> = self
            .main_layouts
            .iter()
            .flat_map(|(wt, l)| {
                l.docs().into_iter().filter_map(move |(p, d)| match d {
                    DocItem::File { rel } => Some((wt.clone(), p, rel.clone())),
                    _ => None,
                })
            })
            .collect();
        let gone: Vec<TabKey> = self.file_tabs.keys().filter(|k| !live.contains(*k)).cloned().collect();
        for k in gone {
            if let Some(t) = self.file_tabs.remove(&k) {
                if let Some(v) = t.pdf_view {
                    v.update(cx, |v, cx| v.release(window, cx));
                }
            }
        }
        if self.file_buffers.len() > self.file_tabs.len() {
            let used = self.buffers_in_use(cx);
            self.file_buffers.retain(|k, _| used.contains(k));
        }
    }

    /// 还有标签或「在新窗口打开」的窗口在用的内容。
    fn buffers_in_use(&mut self, cx: &App) -> std::collections::HashSet<BufKey> {
        self.file_windows.retain(|(_, h, _)| cx.windows().iter().any(|w| w == h));
        let mut used: std::collections::HashSet<BufKey> = self.file_tabs.keys().map(|(wt, _, rel)| (wt.clone(), rel.clone())).collect();
        used.extend(self.file_windows.iter().filter_map(|(_, _, k)| k.clone()));
        used
    }

    /// 布局换成 `after` 之后,哪些有没存修改的文件就没有地方再显示了(要先问一声再关)。
    pub(crate) fn unsaved_lost(&mut self, wt: &Path, after: &super::panes::PaneLayout, cx: &App) -> Vec<Entity<FileBuffer>> {
        self.file_windows.retain(|(_, h, _)| cx.windows().iter().any(|w| w == h));
        let mut keep: std::collections::HashSet<BufKey> =
            after.docs().into_iter().filter_map(|(_, d)| d_file(d)).map(|rel| (wt.to_path_buf(), rel)).collect();
        // 别的 worktree 的标签:按它们自己的 worktree 算
        for (k, l) in &self.main_layouts {
            if k.as_path() != wt {
                keep.extend(l.docs().into_iter().filter_map(|(_, d)| d_file(d)).map(|rel| (k.clone(), rel)));
            }
        }
        keep.extend(self.file_windows.iter().filter_map(|(_, _, k)| k.clone()));
        self.file_buffers
            .iter()
            .filter(|(k, b)| !keep.contains(*k) && b.read(cx).edited)
            .map(|(_, b)| b.clone())
            .collect()
    }

    /// 「当前文件标签」:这条线的主页里,焦点块(或最近用过的文档块)的当前标签是文件时就是它。
    /// ⌘S、⌘F、⌘G、跳到定义、文件历史栏、前进后退记的文件都按它。
    pub(crate) fn current_file_key(&self, cx: &App) -> Option<TabKey> {
        if self.active_tab != ActiveTab::Chat {
            return None;
        }
        let wt = self.pane_wt(cx);
        let l = self.main_layouts.get(&wt)?;
        match l.current_doc()? {
            (p, DocItem::File { rel }) => Some((wt, p, rel.clone())),
            _ => None,
        }
    }

    pub(crate) fn cur_file_tab(&self, cx: &App) -> Option<&FileTab> {
        self.file_tabs.get(&self.current_file_key(cx)?)
    }

    /// 当前文件标签的编辑器(看图 / PDF / Markdown 预览时编辑器不画,不算)。
    pub(crate) fn cur_editor(&self, cx: &App) -> Option<Entity<EditorState>> {
        let t = self.cur_file_tab(cx)?;
        let b = t.buf.read(cx);
        let md_preview = crate::plugins::viewer_for(&b.rel) == Some(crate::plugins::Plugin::MarkdownPreview) && !t.md_source;
        (b.kind == BufKind::Text && !md_preview).then(|| t.editor.clone())
    }

    /// 当前文件有没存的修改。
    pub(crate) fn cur_file_edited(&self, cx: &App) -> bool {
        self.cur_file_tab(cx).is_some_and(|t| t.buf.read(cx).edited)
    }

    /// ⌘S:存当前文件标签的内容(开在几处都是同一份,存一次)。
    pub(crate) fn save_file(&mut self, force: bool, cx: &mut Context<Self>) {
        if let Some(b) = self.cur_file_tab(cx).map(|t| t.buf.clone()) {
            b.update(cx, |b, cx| b.save(force, cx));
        }
    }

    /// Markdown 文件在预览 / 源码之间切换(头部按钮、⌘⇧P 都走这里)。只对当前文件标签起作用;
    /// 新打开的 Markdown 跟着最后一次的选择。
    pub(crate) fn toggle_md_preview(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.current_file_key(cx) else { return };
        if crate::plugins::viewer_for(&key.2) != Some(crate::plugins::Plugin::MarkdownPreview) {
            return;
        }
        if let Some(t) = self.file_tabs.get_mut(&key) {
            t.md_source = !t.md_source;
            self.md_source = t.md_source;
            // 切回源码:键盘给编辑器
            t.focus_pending = t.md_source;
        }
        cx.notify();
    }
}

fn d_file(d: &DocItem) -> Option<String> {
    match d {
        DocItem::File { rel } => Some(rel.clone()),
        _ => None,
    }
}

/// 把别处的改动拉进这个编辑器:只替换改了的那一段,光标(按改动挪一下)和滚动位置留着。
pub(crate) fn mirror_into(editor: &Entity<EditorState>, text: &str, window: &mut Window, cx: &mut App) {
    editor.update(cx, |e, cx| {
        let old = e.value();
        let Some((range, ins)) = diff_span(&old, text) else { return };
        let (sel, scroll) = (e.selected_range(), e.scroll_offset());
        e.set_selected_range(range.clone(), cx);
        e.replace(ins.clone(), window, cx);
        let delta = ins.len() as isize - range.len() as isize;
        let fix = |p: usize| {
            if p <= range.start {
                p
            } else if p >= range.end {
                (p as isize + delta).max(0) as usize
            } else {
                range.start + ins.len()
            }
        };
        e.set_selected_range(fix(sel.start)..fix(sel.end), cx);
        e.set_scroll_offset(scroll, cx);
    });
}

/// 调试日志:从灌内容到编辑器第一次排好版(含按块宽换行)用了多久 —— 看大文件打开慢不慢。
/// 每帧开头看一次,最多看 30 帧(Markdown 预览时编辑器不画,等不到)。
fn log_first_layout(editor: Entity<EditorState>, file: String, t0: std::time::Instant, frames: u32, large: bool, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        if editor.read(cx).visible_row_range().is_some() {
            let ms = t0.elapsed().as_millis() as u64;
            if large {
                tracing::info!(file = %file, frames, ms, "large file editor first layout");
            } else {
                tracing::debug!(file = %file, frames, ms, "editor first layout");
            }
        } else if frames < 30 {
            log_first_layout(editor, file, t0, frames + 1, large, window);
        }
    });
}

/// 不换行时:光标被挪到远处的长行末尾(⌃G、全局搜索 / 跳到定义打开、编辑器自己的「查找下一个」)后,横向也滚到看得见。
/// 编辑器(gpui-component 0.7.1)只在目标行**这一帧已经排过版**(本来就在视野里)时才横向跟随;远处的行它只纵向滚过去,
/// 横向停在原处,于是命中在右边看不见。这里在光标变了之后等两帧(按新位置排好版、画完),光标还在左右视野外就横向滚过去。
/// 光标没动(用户自己横着滚开)时不管;编辑器自己已经跟上了(打字、← →、点击)时什么都不做。
pub(crate) fn follow_caret_x<V: 'static>(editor: &Entity<EditorState>, window: &mut Window, cx: &mut Context<V>) -> Subscription {
    let last = Rc::new(Cell::new(usize::MAX));
    cx.observe_in(editor, window, move |_, ed, window, cx| {
        let cur = ed.read(cx).cursor();
        if last.replace(cur) == cur {
            return;
        }
        let ed = ed.downgrade();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |_, cx| {
                let Some(ed) = ed.upgrade() else { return };
                ed.update(cx, |e, cx| {
                    if let Some(x) = reveal_x(e, e.cursor()) {
                        let y = e.scroll_offset().y;
                        e.set_scroll_offset(point(x, y), cx);
                    }
                });
            })
        });
    })
}

/// 字节偏移 `off` 处横向不在视野里时,让它看得见的横向滚动偏移;已经看得见 / 这一行没排版(不在视野里)给 None。
pub(crate) fn reveal_x(e: &EditorState, off: usize) -> Option<Pixels> {
    const MARGIN: f32 = 24.;
    let caret = e.range_to_bounds(&(off..off))?;
    let text = e.text();
    let line_start = text.line_start_offset(text.offset_to_point(off).row);
    let start = e.range_to_bounds(&(line_start..line_start))?;
    let sx = e.scroll_offset().x;
    // 正文的左边缘(行号栏右边,不随横向滚动)和右边缘
    let (left, right) = (start.left() - sx, e.input_bounds().right() - px(MARGIN));
    let x = caret.left();
    if right - left < px(3. * MARGIN) || (x >= left && x <= right) {
        return None;
    }
    let target = if x > right { right } else { left + px(MARGIN) };
    Some((sx + target - x).min(px(0.)))
}
