//! Cmd+P 快速跳转文件 / Cmd+Shift+P 命令面板 —— 同一个浮层,同 VSCode,看输入框开头的字:
//! `>` 找命令、`:` 跳到当前文件的某行(⌃G)、`@` 当前文件的符号(⌘⇧O)、`#` 工作区里的符号,
//! 其余是找文件(`foo.rs:42:5` 打开并定位;没输入时最近打开的排最前)。
//! `:` `@` 模式下 ↑↓ 会把编辑器挪过去预览,esc 回到原处。
//!
//! 文件数据直接来自 `WorkspaceState.files`(文件树已经把 git 认识的文件都装在内存里了),
//! 所以不需要额外扫盘;匹配与排序见 [`crate::fuzzy`]。
//! 命令就是菜单 / 快捷键背后那些 action(`commands()`),执行 = 关掉浮层、把焦点还给根视图、派发 action ——
//! 和按快捷键走的是同一条路,不另写一份逻辑。插件提供的命令也列在这里(开着才出现)。

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::Input;
use gpui_component::{h_flex, v_flex, ActiveTheme};

use super::common::licon;
use super::root::{ActiveTab, RootView};
use crate::fuzzy;

/// 最多列出多少条。再多也看不过来,而且每多一条就多一次布局。
const MAX_HITS: usize = 40;
/// 一行的高度,与列表里的 `.h(px(..))` 必须一致 —— `uniform_list` 靠等高行定位。
const ROW_H: f32 = 30.;
/// 面板最多同时露出几行,再多就滚动。超过一屏的候选看不过来,面板也会变得笨重。
const MAX_VISIBLE: usize = 12;

impl RootView {
    /// 打开/关闭快速跳转。打开时聚焦输入框并清空上次的查询。
    pub(crate) fn toggle_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_mode("", window, cx);
    }

    /// 打开/关闭命令面板(输入框预填 `> `)。已经开着文件模式的话,切成命令模式而不是关掉。
    pub(crate) fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_mode(">", window, cx);
    }

    /// 按某种模式打开浮层(`""` 文件、`>` 命令、`:` 跳到行、`@` 本文件符号、`#` 工作区符号)。
    /// 已经开着同一种模式就关掉(再按一次快捷键 = 关),开着别的模式就切过去。
    pub(crate) fn open_palette_mode(&mut self, prefix: &str, window: &mut Window, cx: &mut Context<Self>) {
        let want = Mode::of(prefix);
        if self.quick_open {
            if self.palette_mode(cx).0 == want {
                self.close_quick_open(window, cx);
                return;
            }
        } else {
            // 记下当前文件编辑器的位置:`:` `@` 预览会挪它,esc 时还原
            self.quick_origin = self.current_file_key(cx).zip(self.cur_editor(cx)).map(|(k, e)| {
                let e = e.read(cx);
                (k, e.selected_range(), e.scroll_offset())
            });
        }
        let prefill = match want {
            Mode::Command => "> ".to_string(),
            Mode::Files => String::new(),
            _ => prefix.to_string(),
        };
        self.quick_open = true;
        // 每次打开都重算一遍(最近打开的文件可能变了)
        *self.quick_files_cache.borrow_mut() = None;
        self.quick_input.update(cx, |i, cx| i.set_value(prefill, window, cx));
        let h = self.quick_input.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        self.palette_changed(window, cx);
        // 文件模式没输入:第一条是正开着的文件,光标放第二条(回车 = 回到上一个文件,同 VS Code)
        if want == Mode::Files {
            let cur = self.current_file_key(cx).map(|k| k.2);
            let hits = self.quick_hits(cx).0;
            if hits.len() > 1 && matches!((&hits[0].target, &cur), (Target::File(p, _), Some(c)) if p == c) {
                self.quick_cursor = 1;
            }
        }
        cx.notify();
    }

    /// 输入变了(或刚打开):光标回到第一条;要用的符号先备好;`:` `@` 模式把编辑器挪过去预览。
    pub(crate) fn palette_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_cursor = 0;
        match self.palette_mode(cx).0 {
            Mode::Symbol => {
                if let Some(k) = self.current_file_key(cx) {
                    self.file_outline(&k, cx);
                }
            }
            Mode::WsSymbol => {
                let wt = self.pane_wt(cx);
                self.ensure_code_index(&wt, cx);
            }
            _ => {}
        }
        self.quick_preview(window, cx);
        cx.notify();
    }

    /// (模式, 去掉前缀之后的查询)
    pub(crate) fn palette_mode(&self, cx: &App) -> (Mode, String) {
        let q = self.quick_input.read(cx).value().to_string();
        let mode = q.chars().next().map_or(Mode::Files, |c| Mode::of(&c.to_string()));
        let rest = if mode == Mode::Files { q } else { q[1..].trim().to_string() };
        (mode, rest)
    }

    /// 关掉浮层。**焦点要还给根视图**:输入框随浮层一起不画了,焦点留在它身上的话,
    /// 快捷键无处可派(根节点上的 `on_action` 收不到)—— esc 关掉后再按 ⌘P / ⌘⇧P 就出不来了(用户报过)。
    pub(crate) fn close_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_open {
            self.quick_open = false;
            // 预览挪过编辑器的话,回到打开浮层前的位置
            if let Some((key, sel, scroll)) = self.quick_origin.take() {
                if let Some(e) = self.file_tabs.get(&key).map(|t| t.editor.clone()) {
                    let len = e.read(cx).text().len();
                    e.update(cx, |e, cx| {
                        e.set_selected_range(sel.start.min(len)..sel.end.min(len), cx);
                        e.set_scroll_offset(scroll, cx);
                    });
                    // 焦点还给编辑器(从编辑器里按 ⌃G / ⌘⇧O 打开的,关掉后接着打字)
                    if self.current_file_key(cx).as_ref() == Some(&key) {
                        e.update(cx, |e, cx| e.focus(window, cx));
                        cx.notify();
                        return;
                    }
                }
            }
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    /// `:` `@` 模式:把编辑器挪到高亮的那一行 / 那个符号(预览,不改焦点)。
    fn quick_preview(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, ..)) = self.quick_origin.clone() else { return };
        let Some(hit) = self.quick_hits(cx).0.get(self.quick_cursor).cloned() else { return };
        let Some(range) = self.hit_range(&key, &hit.target, cx) else { return };
        if let Some(e) = self.file_tabs.get(&key).map(|t| t.editor.clone()) {
            e.update(cx, |e, cx| e.set_selected_range(range, cx));
        }
    }

    /// 一条 `:` / `@` 结果在当前文件里对应的字节范围。
    fn hit_range(&self, key: &super::file_tab::TabKey, target: &Target, cx: &App) -> Option<std::ops::Range<usize>> {
        let tab = self.file_tabs.get(key)?;
        let text = &tab.buf.read(cx).text;
        match target {
            Target::Line(line, col) => {
                let n = text.split('\n').count();
                let l = (*line).clamp(1, n) - 1;
                let r = super::code_nav::char_range_in_line(text, l, col.unwrap_or(1) - 1, 0);
                Some(r.start..r.start)
            }
            Target::Symbol(d) if d.path == key.2 => {
                Some(super::code_nav::char_range_in_line(text, d.line as usize, d.col as usize, d.name.chars().count()))
            }
            _ => None,
        }
    }

    /// 上下移动高亮行。
    pub(crate) fn quick_open_move(&mut self, delta: i32, cx: &mut Context<Self>) {
        let n = self.quick_hits(cx).0.len();
        if n == 0 {
            return;
        }
        let cur = self.quick_cursor as i32;
        // 环绕:到底了再往下回到第一条,符合命令面板的手感
        self.quick_cursor = (cur + delta).rem_euclid(n as i32) as usize;
        cx.notify();
    }

    /// ↑↓ 之后(带窗口):`:` `@` 模式顺便预览。
    pub(crate) fn quick_open_move_preview(&mut self, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.quick_open_move(delta, cx);
        self.quick_preview(window, cx);
    }

    /// 打开当前高亮的文件 / 执行当前高亮的命令 / 跳到高亮的行或符号。
    pub(crate) fn quick_open_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.quick_hits(cx).0.get(self.quick_cursor).cloned() else {
            return;
        };
        self.quick_open = false;
        window.focus(&self.focus_handle, cx);
        // 预览挪过的位置先还原:跳之前记「后退」要记的是原来那一行
        let origin = self.quick_origin.take();
        if let Some((key, sel, scroll)) = &origin {
            if let Some(e) = self.file_tabs.get(key).map(|t| t.editor.clone()) {
                let len = e.read(cx).text().len();
                e.update(cx, |e, cx| {
                    e.set_selected_range(sel.start.min(len)..sel.end.min(len), cx);
                    e.set_scroll_offset(*scroll, cx);
                });
            }
        }
        cx.notify();
        match hit.target {
            Target::File(path, at) => {
                // 行、列从 1 起;只给行时光标放行首
                let at = at.map(|(l, c)| (l.saturating_sub(1), Some((c.unwrap_or(1).saturating_sub(1), 0))));
                self.open_file_in_main(path, at, cx);
            }
            Target::Command(action) => {
                // 焦点上面已还给根视图,走和快捷键一样的派发(视图级的在根节点上接,全局的 `cx.on_action` 也接得到)
                window.dispatch_action(action, cx);
            }
            Target::Line(..) => {
                let Some((key, ..)) = origin else { return };
                let Some(range) = self.hit_range(&key, &hit.target, cx) else { return };
                self.jump_in_file(&key, range, window, cx);
            }
            Target::Symbol(d) => self.jump_to_def(d, window, cx),
        }
    }

    /// 命令面板里列哪些命令:(名字, action)。只列**眼下做得了的**,做不了的(不在 AI 视图里的「新开会话」、
    /// 没打开 Markdown 时的「切换预览」)不出现 —— 列出来点了没反应,用户会以为坏了。
    fn commands(&self, cx: &App) -> Vec<(String, Box<dyn Action>)> {
        use super::chrome::*;
        use crate::plugins::Plugin;
        let t = crate::i18n::t();
        let (m, c, p) = (&t.menu, &t.common, &t.plugins);
        let ws = self.workspace.read(cx);
        let ai = self.active_tab == ActiveTab::Chat;
        let file = self.doc_file_showing(cx);
        let md = ws.file_open.as_deref().and_then(crate::plugins::viewer_for) == Some(Plugin::MarkdownPreview);
        let panel = self.files_panel_applies();
        let mut out: Vec<(String, Box<dyn Action>)> = vec![
            (p.cmd_quick_open.into(), Box::new(super::root::QuickOpen)),
            (p.cmd_global_find.into(), Box::new(super::root::GlobalFind)),
            (c.tab_network.into(), Box::new(ShowNetwork)),
            (c.tab_current.into(), Box::new(ShowOverview)),
            (c.tab_changes.into(), Box::new(ShowChanges)),
            (c.tab_ai.into(), Box::new(ShowAi)),
            (c.tab_timeline.into(), Box::new(ShowSnapshot)),
            ((c.changes_sub)(c.tab_graph), Box::new(ShowGraph)),
            ((c.changes_sub)(c.tab_diff), Box::new(ShowDiff)),
        ];
        if ai {
            out.push((p.cmd_new_session.into(), Box::new(NewAgentSession)));
            out.push((p.cmd_history.into(), Box::new(ToggleHistory)));
            out.push((m.split_right.into(), Box::new(SplitRight)));
            out.push((m.split_down.into(), Box::new(SplitDown)));
            if self.pane_layout(cx).is_some_and(|l| l.is_split()) {
                out.push((m.maximize_pane.into(), Box::new(MaximizePane)));
                out.push((m.focus_left_pane.into(), Box::new(FocusPaneLeft)));
                out.push((m.focus_right_pane.into(), Box::new(FocusPaneRight)));
                out.push((m.focus_up_pane.into(), Box::new(FocusPaneUp)));
                out.push((m.focus_down_pane.into(), Box::new(FocusPaneDown)));
            }
        }
        if file && md {
            out.push((p.cmd_toggle_preview.into(), Box::new(TogglePreview)));
        }
        if file && self.cur_file_edited(cx) {
            out.push((p.cmd_save.into(), Box::new(SaveFile)));
        }
        // 文件编辑器的命令(只在当前文件是能编辑的文字时列)
        let e = &t.editor;
        if self.cur_editor(cx).is_some() {
            use super::editor_cmds::*;
            out.push((e.go_to_line.into(), Box::new(GoToLine)));
            out.push((e.go_to_symbol.into(), Box::new(GoToSymbol)));
            out.push((e.find_replace.into(), Box::new(FindReplace)));
            out.push((e.toggle_comment.into(), Box::new(ToggleLineComment)));
            out.push((e.toggle_word_wrap.into(), Box::new(ToggleSoftWrap)));
            out.push((e.select_next.into(), Box::new(SelectNextOccurrence)));
            out.push((e.select_all_occurrences.into(), Box::new(SelectAllOccurrences)));
            out.push((e.next_change.into(), Box::new(super::git_gutter::NextChange)));
            out.push((e.prev_change.into(), Box::new(super::git_gutter::PrevChange)));
        }
        // 文件树:新建 / 重命名 / 删除(后两个作用在当前文件上)
        {
            use super::file_ops::*;
            let f = &t.file;
            out.push((f.m_new_file.into(), Box::new(NewFileInTree)));
            out.push((f.m_new_folder.into(), Box::new(NewFolderInTree)));
            if self.workspace.read(cx).file_open.is_some() {
                out.push((f.m_rename.into(), Box::new(RenameInTree)));
                out.push((f.m_delete.into(), Box::new(DeleteInTree)));
            }
        }
        out.push((e.go_to_workspace_symbol.into(), Box::new(super::editor_cmds::GoToWorkspaceSymbol)));
        if panel {
            out.push((p.cmd_files_tab.into(), Box::new(ShowFilesTab)));
            out.push((p.cmd_changes_tab.into(), Box::new(ShowChangesTab)));
            out.push((t.file.collapse_all.into(), Box::new(CollapseAllFolders)));
            out.push((t.file.expand_all.into(), Box::new(ExpandAllFolders)));
        }
        out.extend([
            (m.toggle_sidebar.into(), Box::new(ToggleSidebar) as Box<dyn Action>),
            (m.toggle_files.into(), Box::new(ToggleFiles)),
            (m.back.into(), Box::new(NavBack)),
            (m.forward.into(), Box::new(NavForward)),
            (m.open_repo.into(), Box::new(OpenRepo)),
            (m.clone_repo.into(), Box::new(CloneRepo)),
            (m.settings.into(), Box::new(crate::app::OpenSettings)),
            // 「gtree 命令」:装着就只列卸载,没装只列安装
            match crate::cli_install::cached_installed() {
                Some(true) => (t.settings.cmd_uninstall_cli.into(), Box::new(crate::app::UninstallCli) as Box<dyn Action>),
                _ => (t.settings.cmd_install_cli.into(), Box::new(crate::app::InstallCli)),
            },
            (p.cmd_plugins.into(), Box::new(OpenPlugins)),
            (m.about.into(), Box::new(crate::app::About)),
            (m.quit.into(), Box::new(crate::app::Quit)),
        ]);
        out
    }

    /// 当前查询下的命中列表、候选总数,以及没有命中时显示什么(None = 默认的「没有匹配」)。
    ///
    /// 一起返回是为了只遍历一遍 `files` —— 大仓库里这个数组有几千条,每帧算两遍没必要。
    pub(crate) fn quick_hits(&self, cx: &App) -> (Vec<Hit>, usize, Option<String>) {
        let (mode, q) = self.palette_mode(cx);
        let te = &crate::i18n::t().editor;
        match mode {
            Mode::Command => {
                let cmds = self.commands(cx);
                let total = cmds.len();
                // 没输入时按上面排好的顺序列(常用的在前);输入了按匹配度
                let hits = if q.is_empty() {
                    cmds.into_iter().map(|(l, a)| Hit::command(l, a)).collect()
                } else {
                    let labels: Vec<&str> = cmds.iter().map(|(l, _)| l.as_str()).collect();
                    fuzzy::rank(&q, labels.iter().copied())
                        .into_iter()
                        .filter_map(|(l, _)| cmds.iter().find(|(x, _)| x == l))
                        .map(|(l, a)| Hit::command(l.clone(), a.boxed_clone()))
                        .collect()
                };
                return (hits, total, None);
            }
            Mode::Line => {
                let Some(tab) = self.current_file_key(cx).and_then(|k| self.file_tabs.get(&k)).filter(|_| self.cur_editor(cx).is_some()) else {
                    return (vec![], 0, Some(te.need_file.into()));
                };
                // 行数按 (buffer, 读盘次数, 改动次数) 缓存:每帧把整个文件切一遍没必要
                let buf = tab.buf.read(cx);
                let key = (tab.buf.entity_id(), buf.version, buf.edit_gen);
                let n = match self.quick_lines_cache.get() {
                    Some((k, n)) if k == key => n,
                    _ => {
                        let n = buf.text.bytes().filter(|&b| b == b'\n').count() + 1;
                        self.quick_lines_cache.set(Some((key, n)));
                        n
                    }
                };
                return match crate::editor_ops::parse_line_col(&q) {
                    Some((l, c)) => {
                        let l = l.min(n);
                        (vec![Hit { target: Target::Line(l, c), name: (te.go_line)(l, c), dir: String::new(), icon: "text-cursor-input" }], 1, None)
                    }
                    None => (vec![], 0, Some((te.line_hint)(n))),
                };
            }
            Mode::Symbol => {
                let Some(tab) = self.current_file_key(cx).and_then(|k| self.file_tabs.get(&k)) else {
                    return (vec![], 0, Some(te.need_file.into()));
                };
                let Some((_, defs)) = tab.outline.as_ref() else {
                    return (vec![], 0, Some(if tab.outline_busy { te.indexing_symbols } else { te.no_symbols }.into()));
                };
                let total = defs.len();
                let hits: Vec<Hit> = if q.is_empty() {
                    defs.iter().map(Hit::symbol_here).collect()
                } else {
                    let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
                    let mut seen = std::collections::HashSet::new();
                    fuzzy::rank(&q, names.iter().copied())
                        .into_iter()
                        // 同名的(重载、各个 impl 里的 new)都列出来
                        .flat_map(|(n, _)| defs.iter().filter(move |d| d.name == n))
                        .filter(|d| seen.insert((d.line, d.col)))
                        .map(Hit::symbol_here)
                        .collect()
                };
                let empty = (total == 0).then(|| te.no_symbols.into()).or_else(|| hits.is_empty().then(|| te.no_matching_symbols.into()));
                return (hits, total, empty);
            }
            Mode::WsSymbol => {
                let wt = self.pane_wt(cx);
                let Some(ix) = self.code_indexes.get(&wt) else {
                    return (vec![], 0, Some(te.indexing_symbols.into()));
                };
                let stamp = ix.last_refresh();
                if let Some((cq, cs, hits)) = self.quick_cache.borrow().as_ref() {
                    if *cq == q && *cs == stamp {
                        let empty = if q.is_empty() { Some(te.ws_symbol_hint.to_string()) } else { hits.is_empty().then(|| te.no_matching_symbols.into()) };
                        return (hits.clone(), hits.len(), empty);
                    }
                }
                let hits: Vec<Hit> = {
                    let Ok(index) = ix.index.lock() else { return (vec![], 0, None) };
                    if index.is_empty() {
                        return (vec![], 0, Some(if stamp.is_none() { te.indexing_symbols } else { te.no_symbols }.into()));
                    }
                    let defs: Vec<&gtree_core::symbols::Def> = index.all_defs().filter(|d| !matches!(d.kind, "field" | "variant")).collect();
                    if q.is_empty() {
                        vec![]
                    } else {
                        let names: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
                        let mut seen = std::collections::HashSet::new();
                        fuzzy::rank(&q, names.iter().copied())
                            .into_iter()
                            .filter(|(n, _)| seen.insert(*n))
                            .flat_map(|(n, _)| defs.iter().filter(move |d| d.name == n))
                            .take(MAX_HITS)
                            .map(|d| Hit::symbol_in(d))
                            .collect()
                    }
                };
                *self.quick_cache.borrow_mut() = Some((q.clone(), stamp, hits.clone()));
                let empty = if q.is_empty() { Some(te.ws_symbol_hint.to_string()) } else { hits.is_empty().then(|| te.no_matching_symbols.into()) };
                return (hits.clone(), hits.len(), empty);
            }
            Mode::Files => {}
        }
        // 文件模式的结果按 (查询, 文件列表, 当前 worktree) 缓存 —— 以前每次重画(光标移动、悬停、终端输出)
        // 都对全部文件做一遍模糊排序,大仓库里几千条。文件列表换了(重读文件树)按它的地址 + 条数认出来
        let wt = self.pane_wt(cx);
        let key = {
            let ws = self.workspace.read(cx);
            QuickFilesKey { query: q.clone(), ws: self.workspace.entity_id(), files: (ws.files.as_ptr() as usize, ws.files.len()), wt: wt.clone() }
        };
        if let Some((k, hits, total)) = self.quick_files_cache.borrow().as_ref() {
            if *k == key {
                return (hits.clone(), *total, None);
            }
        }
        // `foo.rs:42:5`:按前面那段找文件,打开后定位
        let (q, at) = crate::editor_ops::split_file_line(&q);
        let ws = self.workspace.read(cx);
        let paths: Vec<&str> = ws
            .files
            .iter()
            // 被忽略的(node_modules、target 里的)不收:和 VSCode 一样,跳转只找自己的文件
            .filter(|n| !n.is_dir && !n.ignored)
            .map(|n| n.path.as_str())
            .collect();
        let total = paths.len();
        let hits: Vec<Hit> = if q.is_empty() {
            // 没输入:最近打开的排最前
            let mru = self.file_mru.get(&wt).map(Vec::as_slice).unwrap_or_default();
            crate::editor_ops::mru_first(&paths, mru).into_iter().take(MAX_HITS).map(|p| Hit::file(p, None)).collect()
        } else {
            fuzzy::rank(q, paths).into_iter().take(MAX_HITS).map(|(p, _)| Hit::file(p, at)).collect()
        };
        *self.quick_files_cache.borrow_mut() = Some((key, hits.clone(), total));
        (hits, total, None)
    }

    /// 快速跳转浮层。盖在主区域中上方,像命令面板。
    pub(crate) fn render_quick_open(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, border, bg, accent, secondary) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.background,
            theme.accent,
            theme.secondary,
        );
        let (hits, total, empty_msg) = self.quick_hits(cx);
        let mode = self.palette_mode(cx).0;
        let command_mode = mode == Mode::Command;
        let cursor = self.quick_cursor.min(hits.len().saturating_sub(1));
        // 浮层高度**必须算出来**:外层只有 max_h,没有确定高度,`flex_1` 的 basis 是 0、
        // 而 `uniform_list` 又不自撑内容高 —— 两者一撞列表就被压成 0 高,面板看着
        // 只剩输入框和底栏,像"搜不到东西"。所以这里按行数给死高度。
        let visible = hits.len().min(MAX_VISIBLE);
        let list_h = visible as f32 * ROW_H;

        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                // ↑↓ 选择、esc 关闭。输入框吃掉大部分按键,所以在**捕获阶段**处理 ——
                // 否则方向键会被输入框当成移动光标
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    match ev.keystroke.key.as_str() {
                        "escape" => {
                            this.close_quick_open(window, cx);
                            cx.stop_propagation();
                        }
                        "up" => {
                            this.quick_open_move_preview(-1, window, cx);
                            cx.stop_propagation();
                        }
                        "down" => {
                            this.quick_open_move_preview(1, window, cx);
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }))
                // 点空白处关闭
                .child(
                    div()
                        .id("quick-open-scrim")
                        .absolute()
                        .size_full()
                        .on_click(cx.listener(|this, _, window, cx| this.close_quick_open(window, cx))),
                )
                .child(
                    // 挡住鼠标,别让点输入框漏到下面的遮罩上把浮层关了(同 ⌘⇧F、⌘Y)
                    v_flex()
                        .id("quick-open-panel")
                        .occlude()
                        .absolute()
                        .top(px(80.))
                        .left_1_2()
                        .ml(px(-300.))
                        .w(px(600.))
                        .rounded_lg()
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .shadow_lg()
                        .overflow_hidden()
                        .child(
                            h_flex()
                                .w_full()
                                .px_3()
                                .py_2()
                                .gap_2()
                                .items_center()
                                .border_b_1()
                                .border_color(border)
                                .child(licon(mode.icon()).size_4().flex_none().text_color(muted))
                                .child(div().flex_1().child(Input::new(&self.quick_input)))
                                .child(
                                    div()
                                        .flex_none()
                                        .px_1p5()
                                        .rounded_md()
                                        .bg(secondary)
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!("{} / {total}", hits.len())),
                                ),
                        )
                        .when(hits.is_empty(), |d| {
                            d.child(
                                h_flex()
                                    .w_full()
                                    .px_3()
                                    .py_4()
                                    .gap_2()
                                    .items_center()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(licon(if mode == Mode::Files { "file" } else { mode.icon() }).size_4().flex_none())
                                    .child(empty_msg.unwrap_or_else(|| {
                                        if command_mode {
                                            crate::i18n::t().plugins.no_matching_commands.to_string()
                                        } else {
                                            crate::i18n::t().find.no_matching_files.to_string()
                                        }
                                    })),
                            )
                        })
                        .when(!hits.is_empty(), |d| {
                            d.child(
                                div().h(px(list_h)).child(
                                    uniform_list("quick-open-list", hits.len(), {
                                        let hits = hits.clone();
                                        let view = cx.entity();
                                        move |range, window, _cx| {
                                            range
                                                .filter_map(|i| hits.get(i).map(|h| (i, h.clone())))
                                                .map(|(i, hit)| {
                                                    let on = i == cursor;
                                                    let view = view.clone();
                                                    let keys = match &hit.target {
                                                        Target::Command(a) => shortcut(a.as_ref(), window),
                                                        _ => None,
                                                    };
                                                    h_flex()
                                                        .id(("quick-hit", i))
                                                        .w_full()
                                                        .h(px(ROW_H))
                                                        .px_3()
                                                        .gap_2()
                                                        .items_center()
                                                        .when(on, |t| t.bg(accent))
                                                        .hover(|s| s.bg(accent))
                                                        .cursor_pointer()
                                                        .child(
                                                            licon(hit.icon)
                                                                .size_4()
                                                                .flex_none()
                                                                .text_color(muted),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .text_sm()
                                                                .text_color(fg)
                                                                .child(hit.name),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_xs()
                                                                .text_color(muted)
                                                                .child(hit.dir),
                                                        )
                                                        .when_some(keys, |d, k| {
                                                            d.child(div().flex_none().text_xs().text_color(muted).child(k))
                                                        })
                                                        .on_click(move |_, window, cx| {
                                                            view.update(cx, |this, cx| {
                                                                this.quick_cursor = i;
                                                                this.quick_open_confirm(window, cx);
                                                            });
                                                        })
                                                })
                                                .collect::<Vec<_>>()
                                        }
                                    })
                                    .h_full(),
                                ),
                            )
                        })
                        .child(
                            h_flex()
                                .w_full()
                                .px_3()
                                .py_1()
                                .gap_3()
                                .border_t_1()
                                .border_color(border)
                                .text_xs()
                                .text_color(muted)
                                .child(crate::i18n::t().find.key_select)
                                .child(if command_mode { crate::i18n::t().plugins.key_run } else { crate::i18n::t().find.key_open })
                                .child(crate::i18n::t().find.key_close)
                                // 几种前缀各是什么(只在找文件时提示,别的模式已经在用了)
                                .when(mode == Mode::Files, |d| {
                                    d.child(div().flex_1().min_w_0().truncate().text_right().child(crate::i18n::t().editor.prefix_hint))
                                }),
                        ),
                ),
        )
        .into_any_element()
    }
}

/// 浮层现在是哪种模式(看输入框开头的字)。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Files,
    Command,
    Line,
    Symbol,
    WsSymbol,
}

impl Mode {
    fn of(prefix: &str) -> Mode {
        match prefix.chars().next() {
            Some('>') => Mode::Command,
            Some(':') => Mode::Line,
            Some('@') => Mode::Symbol,
            Some('#') => Mode::WsSymbol,
            _ => Mode::Files,
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Mode::Files => "search",
            Mode::Command => "command",
            Mode::Line => "text-cursor-input",
            Mode::Symbol => "list-tree",
            Mode::WsSymbol => "hash",
        }
    }
}

/// ⌘P 文件模式结果缓存的键:查询串、哪个项目的哪份文件列表(地址 + 条数)、当前 worktree。
#[derive(PartialEq)]
pub(crate) struct QuickFilesKey {
    query: String,
    ws: EntityId,
    files: (usize, usize),
    wt: std::path::PathBuf,
}

/// 一条候选,预先拆好显示用的几段 —— 渲染闭包每帧都会跑,别在里面反复切字符串。
#[derive(Clone)]
pub(crate) struct Hit {
    target: Target,
    /// 文件名 / 命令名 / 符号名:要显眼
    name: String,
    /// 所在目录 / 符号种类与位置:辅助信息,灰着放后面(命令没有)
    dir: String,
    icon: &'static str,
}

pub(crate) enum Target {
    /// 文件,和要定位到的 (行, 列)(从 1 起)
    File(String, Option<(usize, Option<usize>)>),
    Command(Box<dyn Action>),
    /// 当前文件的 (行, 列)(从 1 起)
    Line(usize, Option<usize>),
    Symbol(gtree_core::symbols::Def),
}

impl Clone for Target {
    fn clone(&self) -> Self {
        match self {
            Target::File(p, at) => Target::File(p.clone(), *at),
            Target::Command(a) => Target::Command(a.boxed_clone()),
            Target::Line(l, c) => Target::Line(*l, *c),
            Target::Symbol(d) => Target::Symbol(d.clone()),
        }
    }
}

impl Hit {
    fn file(path: &str, at: Option<(usize, Option<usize>)>) -> Self {
        let (dir, name) = match path.rfind('/') {
            Some(i) => (path[..i].to_string(), path[i + 1..].to_string()),
            None => (String::new(), path.to_string()),
        };
        let icon = super::file::file_icon(&name);
        let name = match at {
            Some((l, Some(c))) => format!("{name}:{l}:{c}"),
            Some((l, None)) => format!("{name}:{l}"),
            None => name,
        };
        Self { icon, target: Target::File(path.to_string(), at), name, dir }
    }

    fn command(name: String, action: Box<dyn Action>) -> Self {
        Self { icon: "command", target: Target::Command(action), name, dir: String::new() }
    }

    /// 当前文件里的符号:后面灰着写种类和行号
    fn symbol_here(d: &gtree_core::symbols::Def) -> Self {
        Self {
            icon: super::editor_cmds::symbol_icon(d.kind),
            name: d.name.clone(),
            dir: format!("{} · {}", (crate::i18n::t().editor.kind)(d.kind), d.line + 1),
            target: Target::Symbol(d.clone()),
        }
    }

    /// 工作区里的符号:后面灰着写在哪个文件、哪一行
    fn symbol_in(d: &gtree_core::symbols::Def) -> Self {
        Self {
            icon: super::editor_cmds::symbol_icon(d.kind),
            name: d.name.clone(),
            dir: format!("{}:{}", d.path, d.line + 1),
            target: Target::Symbol(d.clone()),
        }
    }
}

/// 命令的快捷键,显示在行尾(同 VSCode)。同一个 action 绑了 ⌘ 和 ⌃ 两套时显示 ⌘ 那个 ——
/// ⌃ 那套是给 Windows / Linux 的习惯留的。
fn shortcut(action: &dyn Action, window: &Window) -> Option<String> {
    let bindings = window.bindings_for_action(action);
    let pick = bindings
        .iter()
        .filter(|b| b.keystrokes().len() == 1)
        .find(|b| b.keystrokes()[0].modifiers().platform)
        .or_else(|| bindings.last())?;
    let k = pick.keystrokes().first()?;
    Some(gpui_component::kbd::Kbd::format(k.as_keystroke()))
}
