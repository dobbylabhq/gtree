//! 跨文件搜索(Cmd+Shift+F)。文件里的搜索(Cmd+F)用文件视图里代码编辑器自带的。
//!
//! 输入即搜:`git grep` 要起子进程(实测 100~400ms),停顿 [`DEBOUNCE`] 再发起,过期的结果丢掉。
//! 结果按文件分组(文件一行 + 命中各一行,等高行的 `uniform_list`),命中的词高亮。
//! 快捷键:`↑↓` 选择、`↩` 打开(文件行上是展开 / 收起)、`⌘G`/`⌘⇧G` 在命中间跳、`esc` 关闭。

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement;
use gpui_component::{h_flex, v_flex, ActiveTheme, Sizable};
use gtree_core::{FileGitStatus, SearchOpts, SearchResult};

use super::common::licon;
use super::file::file_icon;
use super::root::{ActiveTab, RootView};

/// 列表最多同时露出几行。
const VISIBLE_ROWS: usize = 16;
const ROW_H: f32 = 26.;
/// 打字停顿多久再搜
const DEBOUNCE: Duration = Duration::from_millis(250);

/// 全局搜索的状态。
#[derive(Default)]
pub(crate) struct FindState {
    pub result: SearchResult,
    /// 结果对应的「查询 + 选项 + 目录」;和现在的不一样 = 结果过期了
    pub done_key: String,
    /// 每发起一次搜索(含排队等停顿的)加一;回来的结果不是最新一次的就丢掉
    pub generation: u64,
    pub running: bool,
    pub error: Option<String>,
    /// 当前光标在第几行(文件行和命中行都算)
    pub cursor: usize,
    /// 收起的文件
    pub collapsed: HashSet<String>,
    pub scroll: UniformListScrollHandle,
    pub case_sensitive: bool,
    pub whole_word: bool,
    /// 按正则搜(「.*」开关)
    pub regex: bool,
    /// 正则写错了:git 给的原因。结果保留上一次的(变淡),框下提示一句
    pub bad_regex: Option<String>,
    pub changed_only: bool,
    /// 命中文件的 git 状态(结果回来时从文件清单里取)
    pub status: HashMap<String, FileGitStatus>,
    /// 搜的是哪个 worktree(显示用)
    pub worktree: String,
}

/// 列表里的一行。
#[derive(Clone)]
enum Row {
    /// 文件:路径、命中数
    File(String, usize),
    /// 命中:`result.hits` 的下标
    Hit(usize),
}

impl FindState {
    fn rows(&self) -> Vec<Row> {
        let hits = &self.result.hits;
        let mut rows = Vec::new();
        let mut i = 0;
        while i < hits.len() {
            let path = &hits[i].path;
            let n = hits[i..].iter().take_while(|h| &h.path == path).count();
            rows.push(Row::File(path.clone(), n));
            if !self.collapsed.contains(path) {
                rows.extend((i..i + n).map(Row::Hit));
            }
            i += n;
        }
        rows
    }

    fn file_count(&self) -> usize {
        let hits = &self.result.hits;
        hits.iter().enumerate().filter(|(i, h)| *i == 0 || hits[i - 1].path != h.path).count()
    }
}

impl RootView {
    /// ⌘G / ⌘⇧G:在全局搜索的命中间跳。
    /// 搜索标签开着时,⌘G / ⌘⇧G 直接打开下一条 / 上一条命中。焦点在文件页编辑器 / 它的查找条里时
    /// 走不到这里 —— 编辑器外面那层(`FileEditor`)先接住,交给 [`Self::file_find_step`]。
    pub(crate) fn find_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        // 终端查找条开着:⌘G 往下一处、⌘⇧G 往上一处
        if self.term_find_step(delta as isize, cx) {
            return;
        }
        if self.search_showing() {
            self.global_find_step(delta, true, cx);
            self.global_find_confirm(cx);
        }
    }

    /// 文件页编辑器里的 ⌘G / ⌘⇧G(同 VS Code):查找条开着时等于在框里按 ↩ / ⇧↩;
    /// 关着时按上次查的词,从光标 / 选区处往后(往前)找下一处并选中,到头绕回;从没查过就打开查找条。
    /// 编辑器自带的查找条不认 ⌘G(只绑了 ↩ / ⇧↩),所以由 gtree 在编辑器外层接住。
    pub(crate) fn file_find_step(&mut self, key: &super::file_tab::TabKey, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.file_tabs.get(key).map(|t| t.editor.clone()) else { return };
        let open_panel = editor.update(cx, |e, cx| {
            let s = e.search_session();
            if s.open {
                let r = if delta > 0 { e.next_search_match(cx) } else { e.previous_search_match(cx) };
                tracing::debug!(?r, delta, "file find step (find bar open)");
                return false;
            }
            if s.query.is_empty() {
                return true;
            }
            let (query, ci) = (s.query.clone(), s.case_insensitive);
            let text = e.value();
            let r = next_match(&text, &query, ci, e.selected_range(), delta > 0);
            if let Some(r) = r.clone() {
                e.set_selected_range(r, cx);
            }
            tracing::debug!(?r, delta, query = %query, selected = ?e.selected_range(), "file find step");
            false
        });
        if open_panel {
            // 从没查过:打开查找条(等于 ⌘F)。在动作里不能再同步派动作,推到这一轮之后
            let h = editor.read(cx).focus_handle(cx);
            window.focus(&h, cx);
            window.defer(cx, |window, cx| window.dispatch_action(Box::new(gpui_component::input::Search), cx));
        }
    }

    /// 右面板现在显示的是「搜索」标签。
    pub(crate) fn search_showing(&self) -> bool {
        self.right_tab == super::root::RightTab::Search && self.files_panel.open && self.files_panel_applies()
    }

    // ───────────────────────── 全局搜索(Cmd+Shift+F)─────────────────────────

    /// ⌘⇧F:打开右面板的「搜索」标签,把光标放进搜索框、全选上次的词(同 VS Code 的侧栏搜索)。
    /// 以前是居中的浮层,挡住正在看的代码,点一条结果浮层就关了、要再按一次才看得到别的命中(用户要求挪到右面板)。
    /// 没有右面板的视图(提交历史、Diff…)按了先切到文件页 —— 打开结果本来也要去那里。
    pub(crate) fn toggle_global_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reopen = !self.search_showing();
        if !self.files_panel_applies() {
            self.set_tab(ActiveTab::Chat, cx);
        }
        self.show_right_tab(super::root::RightTab::Search, cx);
        let input = self.global_find_input.clone();
        window.focus(&input.read(cx).focus_handle(cx), cx);
        input.update(cx, |i, cx| i.select_all(window, cx));
        if reopen {
            // 关着的时候可能换了 worktree / 文件变了:选项相同也重搜一次,结果总是新的
            self.gfind.done_key.clear();
            self.run_global_find(cx);
        }
        cx.notify();
    }

    /// esc / ⌘W:离开搜索框,焦点回到主区(文件页回编辑器)。面板和结果留着。
    pub(crate) fn leave_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.cur_editor(cx) {
            let h = e.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        } else {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    fn global_find_query(&self, cx: &App) -> (String, SearchOpts, std::path::PathBuf, String) {
        let q = self.global_find_input.read(cx).value().to_string();
        let ws = self.workspace.read(cx);
        let only = self.gfind.changed_only.then(|| {
            ws.files
                .iter()
                .filter(|n| !n.is_dir && n.status != FileGitStatus::Clean)
                .map(|n| n.path.clone())
                .collect()
        });
        let opts = SearchOpts {
            case_sensitive: self.gfind.case_sensitive,
            whole_word: self.gfind.whole_word,
            regex: self.gfind.regex,
            files: self.global_find_files.read(cx).value().to_string(),
            only,
        };
        let dir = ws.repo_path.clone();
        let key = format!(
            "{}\0{q}\0{}\0{}{}{}{}",
            dir.display(),
            opts.files,
            opts.case_sensitive as u8,
            opts.whole_word as u8,
            opts.regex as u8,
            self.gfind.changed_only as u8
        );
        (q, opts, dir, key)
    }

    /// 打字时:等一下再搜,停顿期间又打了字就作废这一次。
    pub(crate) fn schedule_global_find(&mut self, cx: &mut Context<Self>) {
        self.gfind.generation += 1;
        let generation = self.gfind.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            this.update(cx, |this, cx| {
                if this.gfind.generation == generation {
                    this.run_global_find(cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// 立刻发起一次搜索(结果已经是这个查询的就不重复搜)。放后台跑,回来再写结果。
    pub(crate) fn run_global_find(&mut self, cx: &mut Context<Self>) {
        let (q, opts, dir, key) = self.global_find_query(cx);
        if key == self.gfind.done_key && !self.gfind.running {
            return;
        }
        self.gfind.generation += 1;
        let generation = self.gfind.generation;
        if q.trim().is_empty() {
            self.gfind.result = SearchResult::default();
            self.gfind.error = None;
            self.gfind.bad_regex = None;
            self.gfind.running = false;
            self.gfind.done_key = key;
            cx.notify();
            return;
        }
        self.gfind.running = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { gtree_core::search::search(&dir, &q, &opts) })
                .await;
            this.update(cx, |this, cx| {
                // 期间又发起了新的搜索:这份结果过期了
                if this.gfind.generation != generation {
                    return;
                }
                let f = &mut this.gfind;
                f.running = false;
                f.done_key = key;
                // 正则写错:不弹窗、不清空,上一次的结果留着(变淡),框下说一句哪里不对
                if let Some(bad) = result.as_ref().err().and_then(|e| e.downcast_ref::<gtree_core::search::BadPattern>()) {
                    f.bad_regex = Some(bad.0.clone());
                    cx.notify();
                    return;
                }
                f.bad_regex = None;
                f.collapsed.clear();
                match result {
                    Ok(r) => {
                        f.result = r;
                        f.error = None;
                    }
                    Err(e) => {
                        f.result = SearchResult::default();
                        f.error = Some(e.to_string());
                    }
                }
                // 光标落在第一处命中上(第 0 行是它所在的文件)
                f.cursor = if f.result.hits.is_empty() { 0 } else { 1 };
                f.scroll.scroll_to_item(0, ScrollStrategy::Top);
                let ws = this.workspace.read(cx);
                let paths: HashSet<&str> = this.gfind.result.hits.iter().map(|h| h.path.as_str()).collect();
                let status = ws
                    .files
                    .iter()
                    .filter(|n| !n.is_dir && n.status != FileGitStatus::Clean && paths.contains(n.path.as_str()))
                    .map(|n| (n.path.clone(), n.status))
                    .collect();
                // 显示名:worktree 名;拿不到像样的(从 `--repo .` 启动时是「.」)就用目录名
                let worktree = ws
                    .active_worktree_info()
                    .map(|w| w.name.clone())
                    .filter(|n| !n.is_empty() && n != ".")
                    .or_else(|| {
                        let dir = ws.repo_path.canonicalize().unwrap_or_else(|_| ws.repo_path.clone());
                        dir.file_name().map(|n| n.to_string_lossy().into_owned())
                    })
                    .unwrap_or_default();
                this.gfind.status = status;
                this.gfind.worktree = worktree;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// ↩:结果跟上了就打开选中的那条;还没跟上(刚打完字)就立刻搜。
    pub(crate) fn global_find_enter(&mut self, cx: &mut Context<Self>) {
        let (_, _, _, key) = self.global_find_query(cx);
        if key != self.gfind.done_key || self.gfind.running {
            self.run_global_find(cx);
            return;
        }
        self.global_find_confirm(cx);
    }

    fn global_find_toggle_opt(&mut self, f: impl FnOnce(&mut FindState), cx: &mut Context<Self>) {
        f(&mut self.gfind);
        self.run_global_find(cx);
        cx.notify();
    }

    /// 移动光标。`hits_only`:跳过文件行(⌘G 在命中间跳)。
    pub(crate) fn global_find_step(&mut self, delta: i32, hits_only: bool, cx: &mut Context<Self>) {
        let rows = self.gfind.rows();
        let n = rows.len() as i32;
        if n == 0 {
            return;
        }
        let mut c = self.gfind.cursor.min(rows.len() - 1) as i32;
        for _ in 0..n {
            c = (c + delta).rem_euclid(n);
            if !hits_only || matches!(rows[c as usize], Row::Hit(_)) {
                break;
            }
        }
        self.gfind.cursor = c as usize;
        self.gfind.scroll.scroll_to_item(c as usize, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// 打开当前选中的命中:切到文件视图、打开文件、滚到那一行。选中的是文件行就展开 / 收起它。
    pub(crate) fn global_find_confirm(&mut self, cx: &mut Context<Self>) {
        let rows = self.gfind.rows();
        let Some(row) = rows.get(self.gfind.cursor).cloned() else { return };
        let hit = match row {
            Row::File(path, _) => {
                if !self.gfind.collapsed.remove(&path) {
                    self.gfind.collapsed.insert(path);
                }
                cx.notify();
                return;
            }
            Row::Hit(i) => self.gfind.result.hits[i].clone(),
        };
        // 结果留在右面板里(同 VS Code),接着点别的命中不用重搜
        // 文件是异步读的,这里先记下目标行,内容到位后由 `render_file_view` 滚过去
        self.open_file_in_main(hit.path.clone(), Some((hit.line.saturating_sub(1), None)), cx);
        cx.notify();
    }

    /// 输入框右边的选项开关(Aa / ab / 已改动)。
    fn find_opt(&self, id: &'static str, label: &'static str, tip: &'static str, on: bool, cx: &App) -> Stateful<Div> {
        let theme = cx.theme();
        div()
            .id(id)
            .flex_none()
            .h(px(22.))
            .px_1p5()
            .flex()
            .items_center()
            .rounded_md()
            .border_1()
            .text_xs()
            .cursor_pointer()
            .when(on, |d| d.border_color(theme.primary).bg(theme.primary.opacity(0.12)).text_color(theme.primary))
            .when(!on, |d| d.border_color(gpui::transparent_black()).text_color(theme.muted_foreground))
            .hover(|s| s.bg(theme.accent))
            .child(label)
            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
    }

    /// 全局搜索浮层。
    /// 右面板「搜索」标签的内容:搜索框 + 范围 + 结果列表(铺满面板剩下的高度)+ 汇总。
    pub(crate) fn render_search_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::i18n::t();
        let theme = cx.theme();
        let (fg, muted, border, accent, secondary, primary) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.accent,
            theme.secondary,
            theme.primary,
        );
        let mark = theme.warning.opacity(0.35);
        let f = &self.gfind;
        let rows = f.rows();
        let hits = f.result.hits.clone();
        let cursor = f.cursor.min(rows.len().saturating_sub(1));
        let running = f.running;
        let (_, _, _, key) = self.global_find_query(cx);
        // 改了查询、新结果还没回来:旧结果淡一点,别让人当成新的
        let stale = running || key != f.done_key || f.bad_regex.is_some();
        let query_empty = self.global_find_input.read(cx).value().trim().is_empty();
        let status = f.status.clone();
        let collapsed = f.collapsed.clone();

        let summary = if f.result.hits.is_empty() {
            String::new()
        } else {
            format!(
                "{} · {}",
                (t.find.summary)(
                    f.result.total,
                    f.result.total >= gtree_core::search::MAX_COUNT,
                    f.file_count(),
                    f.result.truncated()
                ),
                (t.find.scope)(&f.worktree)
            )
        };

        let header = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(licon("search").size_4().flex_none().text_color(muted))
            .child(div().flex_1().min_w_0().child(Input::new(&self.global_find_input)))
            .child(
                self.find_opt("gf-case", "Aa", t.find.opt_case, f.case_sensitive, cx)
                    .on_click(cx.listener(|this, _, _w, cx| {
                        this.global_find_toggle_opt(|f| f.case_sensitive = !f.case_sensitive, cx)
                    })),
            )
            .child(
                self.find_opt("gf-word", "ab", t.find.opt_word, f.whole_word, cx)
                    .underline()
                    .on_click(cx.listener(|this, _, _w, cx| {
                        this.global_find_toggle_opt(|f| f.whole_word = !f.whole_word, cx)
                    })),
            )
            .child(
                self.find_opt("gf-regex", ".*", t.find.opt_regex, f.regex, cx)
                    .font_weight(FontWeight::BOLD)
                    .on_click(cx.listener(|this, _, _w, cx| this.global_find_toggle_opt(|f| f.regex = !f.regex, cx))),
            );
        // 正则写错:紧贴搜索框下面一行小字,不挡结果
        let bad_regex = f.bad_regex.as_ref().map(|why| {
            h_flex()
                .w_full()
                .flex_none()
                .px_3()
                .py_1()
                .gap_1p5()
                .border_b_1()
                .border_color(border)
                .text_xs()
                .text_color(super::tokens::danger())
                .child(licon("circle-alert").size_3().flex_none())
                .child(div().flex_1().min_w_0().child((t.find.bad_regex)(why)))
        });
        let scope_bar = h_flex()
            .w_full()
            .px_3()
            .py_1p5()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(licon("folder").size_3p5().flex_none().text_color(muted))
            .child(
                div()
                    .id("gf-files")
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.global_find_files).small())
                    .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(t.find.files_tip).build(window, cx)),
            )
            .child(
                self.find_opt("gf-changed", t.find.opt_changed, t.find.opt_changed_tip, f.changed_only, cx)
                    .on_click(cx.listener(|this, _, _w, cx| {
                        this.global_find_toggle_opt(|f| f.changed_only = !f.changed_only, cx)
                    })),
            );

        let message = if f.bad_regex.is_some() && hits.is_empty() {
            // 框下已经说了哪里不对;这里再说「没有匹配」反而误导
            None
        } else if let Some(e) = &f.error {
            Some((t.find.failed)(e))
        } else if hits.is_empty() {
            Some(
                if running {
                    t.find.searching
                } else if query_empty {
                    t.find.type_to_search
                } else {
                    t.find.no_match
                }
                .to_string(),
            )
        } else {
            None
        };

        let list = (!hits.is_empty()).then(|| {
            let view = cx.entity();
            div()
                .relative()
                // 铺满面板剩下的高度(面板本身高度确定,flex_1 不会被压成 0)
                .flex_1()
                .min_h_0()
                .when(stale, |d| d.opacity(0.5))
                .child(
                    uniform_list("global-find-list", rows.len(), move |range, _window, _cx| {
                        range
                            .filter_map(|i| rows.get(i).cloned().map(|r| (i, r)))
                            .map(|(i, row)| {
                                let on = i == cursor;
                                let view = view.clone();
                                let base = h_flex()
                                    .id(("global-find-row", i))
                                    .w_full()
                                    .h(px(ROW_H))
                                    .flex_none()
                                    .px_3()
                                    .gap_2()
                                    .items_center()
                                    .when(on, |d| d.bg(accent))
                                    .hover(|s| s.bg(accent))
                                    .cursor_pointer()
                                    .on_click(move |_, _w, cx| {
                                        view.update(cx, |this, cx| {
                                            this.gfind.cursor = i;
                                            this.global_find_confirm(cx);
                                        });
                                    });
                                match row {
                                    Row::File(path, n) => {
                                        let (dir, name) = match path.rsplit_once('/') {
                                            Some((d, n)) => (d.to_string(), n.to_string()),
                                            None => (String::new(), path.clone()),
                                        };
                                        // 状态色同文件树:黄=改过 / 绿=已暂存 / 灰=未跟踪 / 红=冲突
                                        let dot: Option<Hsla> = match status.get(&path) {
                                            Some(FileGitStatus::Untracked) => Some(muted),
                                            Some(FileGitStatus::Staged) => Some(super::tokens::ok()),
                                            Some(FileGitStatus::Modified) => Some(super::tokens::warn()),
                                            Some(FileGitStatus::Conflicted) => Some(super::tokens::danger()),
                                            _ => None,
                                        };
                                        base.child(
                                            licon(if collapsed.contains(&path) { "chevron-right" } else { "chevron-down" })
                                                .size_3()
                                                .flex_none()
                                                .text_color(muted),
                                        )
                                        .child(licon(file_icon(&name)).size_3p5().flex_none().text_color(muted))
                                        .child(
                                            div()
                                                .flex_initial()
                                                .min_w_0()
                                                .truncate()
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(fg)
                                                .child(name),
                                        )
                                        .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(dir))
                                        .when_some(dot, |d, c| d.child(div().flex_none().size(px(6.)).rounded_full().bg(c)))
                                        .child(
                                            div()
                                                .flex_none()
                                                .px_1p5()
                                                .rounded_md()
                                                .bg(secondary)
                                                .text_xs()
                                                .text_color(muted)
                                                .child(n.to_string()),
                                        )
                                    }
                                    Row::Hit(h) => {
                                        let hit = &hits[h];
                                        let highlights = hit
                                            .ranges
                                            .iter()
                                            .map(|&(s, e)| {
                                                (s..e, HighlightStyle { background_color: Some(mark), ..Default::default() })
                                            })
                                            .collect::<Vec<_>>();
                                        base.pl(px(26.))
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .w(px(30.))
                                                    .text_xs()
                                                    .font_family("monospace")
                                                    .text_color(muted)
                                                    .text_right()
                                                    .child(hit.line.to_string()),
                                            )
                                            // 命中那一行(已截成以命中为中心的一段,命中的词一定在里面)
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .font_family("monospace")
                                                    .text_color(fg)
                                                    .child(StyledText::new(hit.text.clone()).with_highlights(highlights)),
                                            )
                                    }
                                }
                            })
                            .collect::<Vec<_>>()
                    })
                    .track_scroll(&f.scroll)
                    .size_full(),
                )
                .vertical_scrollbar(&f.scroll)
        });

        let has_message = message.is_some();
        let footer = h_flex()
            .w_full()
            .flex_none()
            .px_3()
            .py_1()
            .border_t_1()
            .border_color(border)
            .text_xs()
            .text_color(muted)
            .child(div().flex_1().min_w_0().truncate().child(if running { t.find.searching.to_string() } else { summary }));

        v_flex()
            .id("search-panel")
            .size_full()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => {
                        this.leave_search(window, cx);
                        cx.stop_propagation();
                    }
                    "up" => {
                        this.global_find_step(-1, false, cx);
                        cx.stop_propagation();
                    }
                    "down" => {
                        this.global_find_step(1, false, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .child(header)
            .children(bad_regex)
            .child(scope_bar)
            .when_some(message, |d, m| d.child(div().w_full().px_3().py_4().text_sm().text_color(muted).child(m)))
            .children(list)
            .when(f.result.truncated(), |d| {
                d.child(
                    div()
                        .w_full()
                        .flex_none()
                        .px_3()
                        .py_1()
                        .border_t_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(primary)
                        .child((t.find.truncated)(gtree_core::search::MAX_HITS)),
                )
            })
            .when(!has_message, |d| d.child(footer))
            .into_any_element()
    }
}

/// 文本里 `query` 的下一处(`forward`)/ 上一处:往后找起点不早于选区末尾的第一处,往前找终点不晚于
/// 选区起点的最后一处,找不到就绕回另一头。`ci` 时按 ASCII 忽略大小写(和编辑器查找条一致)。
pub(crate) fn next_match(
    text: &str,
    query: &str,
    ci: bool,
    sel: std::ops::Range<usize>,
    forward: bool,
) -> Option<std::ops::Range<usize>> {
    let (t, q) = (text.as_bytes(), query.as_bytes());
    if q.is_empty() || q.len() > t.len() {
        return None;
    }
    let eq = |a: &[u8]| if ci { a.eq_ignore_ascii_case(q) } else { a == q };
    let mut all = Vec::new();
    let mut i = 0;
    while i + q.len() <= t.len() {
        if eq(&t[i..i + q.len()]) {
            all.push(i..i + q.len());
            i += q.len();
        } else {
            i += 1;
        }
    }
    if forward {
        all.iter().find(|r| r.start >= sel.end).or(all.first()).cloned()
    } else {
        all.iter().rev().find(|r| r.end <= sel.start).or(all.last()).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::next_match;

    #[test]
    fn 查找下一处_上一处_到头绕回() {
        let t = "foo bar Foo baz foo";
        // 光标在开头:下一处是第一个
        assert_eq!(next_match(t, "foo", true, 0..0, true), Some(0..3));
        // 选中第一个:下一处是忽略大小写的 Foo
        assert_eq!(next_match(t, "foo", true, 0..3, true), Some(8..11));
        assert_eq!(next_match(t, "foo", false, 0..3, true), Some(16..19), "区分大小写跳过 Foo");
        // 最后一个之后绕回开头
        assert_eq!(next_match(t, "foo", true, 16..19, true), Some(0..3));
        // 往前:选中第二个,上一处是第一个;第一个再往前绕到最后
        assert_eq!(next_match(t, "foo", true, 8..11, false), Some(0..3));
        assert_eq!(next_match(t, "foo", true, 0..3, false), Some(16..19));
        assert_eq!(next_match(t, "zzz", true, 0..0, true), None);
        assert_eq!(next_match(t, "", true, 0..0, true), None);
        // 多字节文字前后的偏移是字节
        let t = "中文 foo";
        assert_eq!(next_match(t, "FOO", true, 0..0, true), Some(7..10));
    }
}
