//! 时间线 tab:agent 在当前 worktree 上的每一轮(账本里的记录 + 检查点的改动),
//! 以及旧版快照(每 worktree 环形 5 轮的未提交改动)的只读入口。
use gpui::prelude::*;
use gpui::*;
use gpui_component::scroll::ScrollableElement;
use gpui_component::{h_flex, v_flex, ActiveTheme};

use super::common::*;
use super::root::*;
use super::diff_view::FileListItem;
// snapshot 复用 diff 的文件列表与内容渲染

impl RootView {
    // ───────────────────────── 旧版快照(gtree snapshot 记的 5 轮)─────────────────────────
    fn render_legacy_snapshot(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, accent, primary, secondary, mono) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.accent,
            theme.primary,
            theme.secondary,
            theme.mono_font_family.clone(),
        );
        let ws = self.workspace.read(cx);
        let wt_name = ws
            .active_worktree_info()
            .map(|w| w.name.clone())
            .unwrap_or_default();
        let loading = ws.snap_loading;
        let inspect = ws.snap_inspect;
        let is_current = ws.snap_inspect_current;

        let rounds: Vec<(usize, usize, bool)> = ws
            .snapshots
            .iter()
            .enumerate()
            .map(|(i, s)| (i, s.changed_count(), !is_current && i == inspect))
            .collect();
        let n = rounds.len();

        if n == 0 {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(muted)
                .child(div().text_color(fg).child((crate::i18n::t().timeline.no_snapshots)(&wt_name)))
                .child(crate::i18n::t().timeline.snapshots_hint)
                .child(crate::i18n::t().timeline.install_hint)
                .into_any_element();
        }

        let cur = ws.snapshots.get(inspect);
        let cur_label = cur
            .map(|s| {
                if s.label.trim().is_empty() {
                    crate::i18n::t().timeline.no_label.to_string()
                } else {
                    s.label.clone()
                }
            })
            .unwrap_or_default();
        let cur_ts = cur.map(|s| s.ts).unwrap_or(0);

        // 复用 diff 文件列表/内容
        let files: Vec<FileListItem> = ws
            .snap_files
            .iter()
            .enumerate()
            .map(|(i, f)| {
                (i, f.path.clone(), f.status, f.insertions, f.deletions, Some(i) == ws.snap_selected, f.side)
            })
            .collect();
        let total_files = ws.snap_files.len();
        let diff_rows = self.diff_rows(&ws.snap_files, ws.snap_selected, false);

        // 时间线 chips
        let timeline = h_flex()
            .id("snap-timeline")
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .overflow_x_scroll()
            .border_b_1()
            .border_color(border)
            .child(div().flex_none().text_xs().text_color(muted).child((crate::i18n::t().timeline.rounds)(&wt_name)))
            .children(rounds.into_iter().map(|(i, count, is_sel)| {
                h_flex()
                    .id(("snap-round", i))
                    .px_2()
                    .py_1()
                    .gap_1()
                    .rounded_md()
                    .cursor_pointer()
                    .border_1()
                    .border_color(if is_sel { primary } else { border })
                    .when(is_sel, |t| t.bg(accent))
                    .when(!is_sel, |t| t.hover(|s| s.bg(accent)))
                    .child(div().text_sm().text_color(fg).child(format!("#{}", i + 1)))
                    .child(div().text_xs().text_color(muted).child(format!("{count}f")))
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.workspace.update(cx, |ws, cx| ws.inspect_snapshot(i, cx));
                    }))
            }))
            .child(div().text_xs().text_color(muted).child("→"))
            // 「当前」节点:对比实时工作区 vs 最近一轮
            .child(
                h_flex()
                    .id("snap-current")
                    .px_2()
                    .py_1()
                    .gap_1()
                    .rounded_md()
                    .cursor_pointer()
                    .border_1()
                    .border_color(if is_current { primary } else { border })
                    .when(is_current, |t| t.bg(accent))
                    .when(!is_current, |t| t.hover(|s| s.bg(accent)))
                    .child(div().text_sm().text_color(fg).child(crate::i18n::t().timeline.current))
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.workspace.update(cx, |ws, cx| ws.inspect_current(cx));
                    })),
            );

        // 详情条:当前模式 vs 某轮模式
        let detail = if is_current {
            h_flex()
                .w_full()
                .px_3()
                .py_2()
                .gap_3()
                .items_center()
                .border_b_1()
                .border_color(border)
                .child(div().flex_none().text_sm().text_color(primary).child(crate::i18n::t().timeline.current_worktree))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .child((crate::i18n::t().timeline.live_vs_round)(inspect + 1)),
                )
        } else {
            h_flex()
                .w_full()
                .px_3()
                .py_2()
                .gap_3()
                .items_center()
                .border_b_1()
                .border_color(border)
                .child(div().flex_none().text_sm().text_color(fg).child((crate::i18n::t().timeline.round_n)(inspect + 1)))
                .child(div().flex_none().text_xs().text_color(muted).child(if inspect == 0 {
                    crate::i18n::t().timeline.first_round.to_string()
                } else {
                    (crate::i18n::t().timeline.vs_round)(inspect)
                }))
                .child(div().text_xs().text_color(muted).child(relative_time(cur_ts)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(fg)
                        .truncate()
                        .child(h_flex().gap_1().items_center().child(licon("bot").size_3p5().flex_none()).child(cur_label.clone())),
                )
                .child(
                    h_flex()
                        .id("snap-rollback")
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(secondary)
                        .border_1()
                        .border_color(border)
                        .text_sm()
                        .text_color(fg)
                        .cursor_pointer()
                        .hover(|s| s.bg(accent))
                        .child(licon("undo-2").size_3p5().flex_none()).child(crate::i18n::t().timeline.rollback_here)
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.workspace
                                .update(cx, |ws, cx| ws.rollback_snapshot(inspect, cx));
                        })),
                )
        };

        let body = h_flex()
            .items_stretch()
            .flex_1()
            .min_h_0()
            .child(self.render_diff_file_list(files, total_files, false, loading, true, Some(inspect), cx))
            .child(self.render_diff_content(diff_rows, loading, mono, cx));

        v_flex()
            .size_full()
            .child(timeline)
            .child(detail)
            .child(body)
            .into_any_element()
    }
}

/// 时间线左栏一行的高度(uniform_list 要求等高)
const TURN_ROW_H: f32 = 48.;
/// 「AI 每一轮」收起状态存在偏好里的键
pub(crate) const TURNS_COLLAPSED_KEY: &str = "turns_collapsed";

/// 一段文字取第一行非空内容(提问常带换行)。
fn first_line(s: &str) -> String {
    s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string()
}

/// 某个 `<tag>…</tag>` 里的内容。
fn tag_text<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let start = s.find(&open)? + open.len();
    let end = s[start..].find(&format!("</{tag}>"))? + start;
    Some(s[start..end].trim())
}

/// 去掉所有 `<...>` 标签,只留文字。
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// 「提问」给人看的样子。账本里存的是 Claude Code 收到的原文,有些不是用户打的字:
/// 后台任务结束的通知(`<task-notification>`)、子 agent 交回的消息(`<agent-message>`)
/// 都以标签开头 —— 原样摆出来,用户看到的是一屏 XML,不知道这是什么。
/// 贴图的 `[Image #2]` 占位也去掉(图本身这里看不到)。
pub(crate) fn display_prompt(raw: &str) -> String {
    let s = raw.trim();
    if s.starts_with("<task-notification>") {
        let summary = tag_text(s, "summary").unwrap_or("");
        return (crate::i18n::t().timeline.task_done)(summary);
    }
    let s = if s.starts_with('<') { strip_tags(s) } else { s.to_string() };
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(i) = rest.find("[Image #") {
        out.push_str(&rest[..i]);
        rest = match rest[i..].find(']') {
            Some(j) => &rest[i + j + 1..],
            None => "",
        };
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// 回复里的 Markdown 记号(`**粗体**`、`` `代码` ``、`#` 标题)在这里不渲染,去掉免得满屏星号。
pub(crate) fn strip_markdown(s: &str) -> String {
    s.lines()
        .map(|l| l.trim_start_matches('#').trim_start().replace("**", "").replace("__", "").replace('`', ""))
        .collect::<Vec<_>>()
        .join("\n")
}

impl RootView {
    pub(crate) fn render_snapshot(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.workspace.read(cx).timeline_legacy {
            return self.render_timeline(cx).into_any_element();
        }
        let theme = cx.theme();
        let (muted, border, fg) = (theme.muted_foreground, theme.border, theme.foreground);
        let back = h_flex()
            .w_full()
            .flex_none()
            .px_3()
            .py_1p5()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .text_xs()
            .text_color(muted)
            .child(
                h_flex()
                    .id("timeline-back")
                    .gap_1()
                    .items_center()
                    .cursor_pointer()
                    .hover(move |s| s.text_color(fg))
                    .child(licon("arrow-left").size_3())
                    .child(crate::i18n::t().timeline.back_to_timeline)
                    .on_click(cx.listener(|this, _, _w, cx| {
                        this.workspace.update(cx, |ws, cx| ws.set_timeline_legacy(false, cx));
                    })),
            )
            .child(div().flex_1())
            .child(crate::i18n::t().timeline.legacy_note);
        v_flex()
            .size_full()
            .child(back)
            .child(div().flex_1().min_h_0().child(self.render_legacy_snapshot(cx)))
            .into_any_element()
    }

    // ───────────────────────── 时间线:agent 的每一轮 ─────────────────────────
    /// 旧的整页时间线(「旧版快照」返回时用):左列表 + 右详情。
    fn render_timeline(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .size_full()
            .items_stretch()
            .child(div().w(px(300.)).flex_none().h_full().border_r_1().border_color(cx.theme().border).child(self.render_turn_list(false, cx)))
            .child(div().flex_1().min_w_0().h_full().child(self.render_turn_detail(false, cx)))
    }

    /// 每一轮的列表(右面板「改动」标签下半)。点一轮 = 在主区域打开它的详情(`turn_open`)。
    /// `collapsible`:在右面板里,标题能点着收起 / 展开(旧版整页里不能收)。
    pub(crate) fn render_turn_list(&self, collapsible: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, border, accent) = (theme.foreground, theme.muted_foreground, theme.border, theme.accent);
        let legacy_link = |cx: &mut Context<Self>| {
            div()
                .id("timeline-legacy")
                .text_xs()
                .text_color(muted)
                .cursor_pointer()
                .hover(move |s| s.text_color(fg))
                .child(crate::i18n::t().timeline.legacy)
                .on_click(cx.listener(|this, _, _w, cx| {
                    this.workspace.update(cx, |ws, cx| ws.set_timeline_legacy(true, cx));
                    // 旧版快照是整页的(只有这条路能到 Snapshot 视图了)
                    this.set_tab(ActiveTab::Snapshot, cx);
                }))
        };
        let link_empty = legacy_link(cx);
        // 完全收起时只画标题行(空状态也不画,省得收起来了还占一大块);收起 / 展开的动画途中照常画,外面按进度裁
        let collapsed = collapsible && self.turns_panel.progress() < 0.001;
        let target_shut = collapsible && self.turns_collapsed;
        let ws = self.workspace.read(cx);
        let wt_name = ws.active_worktree_info().map(|w| w.name.clone()).unwrap_or_default();

        if ws.turns.is_empty() && !collapsed {
            let loading = ws.turns_loading;
            // 没连上 Claude Code 就不会有记录:直接说清楚并给「连上」,别让人以为坏了。
            // 「旧版快照」只给连上过的人留着(新用户没有旧快照,多一个入口只会让人困惑)
            let connected = super::claude_section::connected(cx);
            if !loading && !connected {
                return v_flex()
                    .size_full()
                    .px_6()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .text_xs()
                    .text_center()
                    .text_color(muted)
                    .child(licon("history").size_5().text_color(muted))
                    .child(div().text_sm().text_color(fg).child(crate::i18n::t().timeline.connect_title))
                    .child(crate::i18n::t().timeline.connect_hint)
                    .child(div().pt_2().child(super::claude_section::connect_button("timeline-connect", cx)))
                    .into_any_element();
            }
            return v_flex()
                .size_full()
                .px_6()
                .items_center()
                .justify_center()
                .gap_2()
                .text_xs()
                .text_center()
                .text_color(muted)
                .child(licon("bot").size_5().text_color(muted))
                .child(div().text_sm().text_color(fg).child(if loading {
                    crate::i18n::t().timeline.reading.to_string()
                } else {
                    (crate::i18n::t().timeline.no_turns)(&wt_name)
                }))
                .child(crate::i18n::t().timeline.turns_hint)
                .child(div().text_xs().child(crate::i18n::t().timeline.turns_hint2))
                .child(div().pt_2().child(link_empty))
                .into_any_element();
        }

        // ── 左栏:轮次列表(最近在前)──
        // 这页的用处是「AI 改了什么、能退回去」:默认只列改了文件的轮次。纯问答占大多数,
        // 全列出来满屏「没改文件」,真正有用的几轮反而被淹没;要看再展开
        let changed = ws.turns.iter().filter(|t| !t.checkpoint.is_empty()).count();
        let qa = ws.turns.len() - changed;
        let show_qa = self.timeline_show_qa;
        // (session, 标题, 时间, 文件数, 第一个文件名, 选中, 在 ws.turns 里的下标)
        let rows: std::rc::Rc<Vec<(String, String, String, usize, String, bool, usize)>> = std::rc::Rc::new(
            ws.turns
                .iter()
                .enumerate()
                .filter(|(_, t)| show_qa || !t.checkpoint.is_empty())
                .map(|(i, t)| {
                    let title = first_line(&display_prompt(&t.prompt));
                    let title = if title.is_empty() { crate::i18n::t().timeline.no_prompt.to_string() } else { title };
                    let first = t.files.first().map(|f| f.rsplit('/').next().unwrap_or(f).to_string()).unwrap_or_default();
                    (t.session.clone(), title, relative_time(t.ts), t.files.len(), first, Some(i) == ws.turn_selected, i)
                })
                .collect(),
        );
        let count = rows.len();
        let workspace = self.workspace.clone();
        let view = cx.entity();
        // 每轮两行:提问(行尾是时间)/「3 个文件 · root.rs 等」。不同会话之间画一条分隔线,同一会话的几轮连在一起 ——
        // 以前是每行左边一条按会话分配的彩色竖条,颜色没有意义(绿只给「已暂存」、深青是 AI 在干活),用户嫌配色奇怪
        let sel_bg = cx.theme().primary.opacity(0.1);
        let list = uniform_list("timeline-turns", count, {
            let rows = rows.clone();
            move |range, _w, _cx| {
                range
                    .map(|i| {
                        let (session, title, when, files, first, is_sel, turn_ix) = &rows[i];
                        let new_session = i > 0 && rows[i - 1].0 != *session;
                        let turn_ix = *turn_ix;
                        let workspace = workspace.clone();
                        let view = view.clone();
                        let detail = if *files == 0 {
                            crate::i18n::t().timeline.no_files.to_string()
                        } else {
                            (crate::i18n::t().timeline.files_and)(*files, first)
                        };
                        div()
                            .w_full()
                            .h(px(TURN_ROW_H))
                            .px_1p5()
                            .py_0p5()
                            .relative()
                            // 换了会话:顶上一条线。画成不占位置的绝对定位 —— 用边框会让这一行高出 1px,
                            // uniform_list 按第一行的高度排所有行,后面的行整体错位、线压在下一行的字上(用户报过)
                            .when(new_session, |d| d.child(div().absolute().top_0().left_3().right_3().h_px().bg(border)))
                            .child(
                                v_flex()
                                    .id(("turn", i))
                                    .size_full()
                                    .px_1p5()
                                    .justify_center()
                                    .gap_0p5()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(*is_sel, |t| t.bg(sel_bg))
                                    .when(!*is_sel, |t| t.hover(|s| s.bg(accent)))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_2()
                                            .items_center()
                                            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(fg).child(title.clone()))
                                            .child(div().flex_none().text_xs().text_color(muted).child(when.clone())),
                                    )
                                    .child(div().w_full().truncate().text_xs().text_color(muted).child(detail))
                                    .on_click({
                                        let view = view.clone();
                                        move |_, _w, cx| {
                                            workspace.update(cx, |ws, cx| ws.select_turn(turn_ix, cx));
                                            view.update(cx, |this, cx| this.open_turn(cx));
                                        }
                                    }),
                            )
                    })
                    .collect()
            }
        })
        .track_scroll(&self.timeline_scroll)
        .size_full();

        // 小标题行(和上半「未提交改动」同一种):「AI 每一轮 15」+「⋯」。说明文字只在列表空时出现;
        // 「显示没改文件的轮」「旧版快照」都是少用的,收进「⋯」
        let menu = {
            use gpui_component::button::{Button, ButtonVariants};
            use gpui_component::menu::{DropdownMenu, PopupMenuItem};
            use gpui_component::Sizable;
            let view = cx.entity();
            Button::new("timeline-more")
                .ghost()
                .xsmall()
                .icon(licon("ellipsis"))
                .tooltip(crate::i18n::t().overview.more_actions)
                .dropdown_menu(move |menu, _w, _cx| {
                    let t = &crate::i18n::t().timeline;
                    let (v1, v2) = (view.clone(), view.clone());
                    let menu = if qa > 0 {
                        let label = if show_qa { t.hide_qa.to_string() } else { (t.show_qa)(qa) };
                        menu.item(PopupMenuItem::new(label).icon(licon(if show_qa { "eye-off" } else { "eye" })).on_click(move |_, _w, cx| {
                            v1.update(cx, |this, cx| {
                                this.timeline_show_qa = !this.timeline_show_qa;
                                cx.notify();
                            });
                        }))
                    } else {
                        menu
                    };
                    menu.item(PopupMenuItem::new(t.legacy).icon(licon("history")).on_click(move |_, _w, cx| {
                        v2.update(cx, |this, cx| {
                            this.workspace.update(cx, |ws, cx| ws.set_timeline_legacy(true, cx));
                            // 旧版快照是整页的(只有这条路能到 Snapshot 视图了)
                            this.set_tab(ActiveTab::Snapshot, cx);
                        });
                    }))
                })
        };
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .h(px(super::overview::SECTION_H))
                    .px_3()
                    .gap_1p5()
                    .items_center()
                    .child(
                        h_flex()
                            .id("timeline-toggle")
                            .flex_1()
                            .h_full()
                            .gap_1p5()
                            .items_center()
                            .when(collapsible, |d| {
                                d.cursor_pointer()
                                    .child(licon(if target_shut { "chevron-right" } else { "chevron-down" }).size_3().flex_none().text_color(muted))
                                    .on_click(cx.listener(|this, _, _w, cx| {
                                        this.turns_collapsed = !this.turns_collapsed;
                                        crate::prefs::set_i64(TURNS_COLLAPSED_KEY, this.turns_collapsed as i64);
                                        let open = !this.turns_collapsed;
                                        this.slide_to(|t| &mut t.turns_panel, open, cx);
                                    }))
                            })
                            .child(div().flex_none().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(muted).child(crate::i18n::t().timeline.turns_heading))
                            .child(div().text_xs().text_color(muted).child(format!("{changed}"))),
                    )
                    .when(!target_shut, |d| d.child(menu)),
            )
            .when(collapsed, |d| d.h(px(super::overview::SECTION_H)))
            .when(!collapsed, |d| d.child(if count == 0 {
                div()
                    .flex_1()
                    .p_4()
                    .text_sm()
                    .text_color(muted)
                    .child(crate::i18n::t().timeline.no_changed_turns)
                    .into_any_element()
            } else {
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .vertical_scrollbar(&self.timeline_scroll)
                    .into_any_element()
            }))
            .into_any_element()
    }

    /// 这条线的未提交改动(工作区 vs HEAD):顶上「← 回到会话」+ 小标题,下面左文件、右 diff(和 Diff 视图同一套)。
    pub(crate) fn render_changes_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, mono) = (theme.muted_foreground, theme.mono_font_family.clone());
        let ws = self.workspace.read(cx);
        let files: Vec<FileListItem> = ws
            .diff_files
            .iter()
            .enumerate()
            .map(|(i, f)| (i, f.path.clone(), f.status, f.insertions, f.deletions, Some(i) == ws.diff_selected, f.side))
            .collect();
        // 部分暂存的文件在列表里有两行(已暂存 / 未暂存),「N 个文件」按路径数
        let total = ws.diff_file_count();
        let (truncated, loading) = (ws.diff_truncated, ws.diff_loading);
        let lines = self.diff_rows(&ws.diff_files, ws.diff_selected, ws.diff_keep_scroll);
        // 标题(「未提交改动 N」)在这一块的标签上
        let body = if !loading && total == 0 {
            div().flex_1().p_4().text_sm().text_color(muted).child(crate::i18n::t().overview.working_tree_clean).into_any_element()
        } else {
            h_flex()
                .items_stretch()
                .flex_1()
                .min_h_0()
                // 分屏后块窄了:左边的文件列表让位给 diff(diff 里每个文件有自己的标题行),不然 diff 只剩一条缝
                .when(!self.doc_narrow, |d| d.child(self.render_diff_file_list(files, total, truncated, loading, false, None, cx)))
                .child(self.render_diff_content(lines, loading, mono, cx))
                .into_any_element()
        };
        v_flex().size_full().child(body).into_any_element()
    }

    /// 选中那一轮的提问 / 回复 / 改动 /「恢复到这一轮」。`back` = 在 AI 视图主区域打开的,顶上加「← 返回」。
    pub(crate) fn render_turn_detail(&self, back: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, border, accent, secondary, mono) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.accent,
            theme.secondary,
            theme.mono_font_family.clone(),
        );
        let (danger, danger_fg) = (theme.danger, theme.danger_foreground);
        let ws = self.workspace.read(cx);
        let Some(sel) = ws.turn_selected.and_then(|i| ws.turns.get(i).map(|t| (i, t))) else {
            return div().size_full().into_any_element();
        };
        let (sel_ix, turn) = sel;
        let armed = ws.turn_restore_armed == Some(turn.id);
        let has_ckpt = !turn.checkpoint.is_empty();
        // 会话 id、检查点 hash 对用户没有意义,不摆出来
        let mut meta = vec![relative_time(turn.ts)];
        if !turn.branch.is_empty() {
            meta.push(turn.branch.clone());
        }

        let restore = h_flex()
            .id("turn-restore")
            .flex_none()
            .px_3()
            .py_1()
            .gap_1()
            .items_center()
            .rounded_md()
            .border_1()
            .text_sm()
            .cursor_pointer()
            .when(armed, |t| t.bg(danger).border_color(danger).text_color(danger_fg))
            .when(!armed, |t| t.bg(secondary).border_color(border).text_color(fg).hover(|s| s.bg(accent)))
            .child(licon("undo-2").size_3p5().flex_none())
            .child(if armed { crate::i18n::t().timeline.confirm_restore } else { crate::i18n::t().timeline.restore })
            .on_click(cx.listener(move |this, _, _w, cx| {
                this.workspace.update(cx, |ws, cx| ws.restore_turn(sel_ix, cx));
            }));

        let prompt = display_prompt(&turn.prompt);
        let prompt = if prompt.is_empty() { crate::i18n::t().timeline.no_prompt.to_string() } else { prompt };
        let summary = strip_markdown(turn.summary.trim());
        let header = v_flex()
            .w_full()
            .flex_none()
            .px_4()
            .py_3()
            .gap_2()
            .border_b_1()
            .border_color(border)
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_start()
                    .child(div().flex_1().min_w_0().text_color(fg).line_clamp(3).child(prompt))
                    .when(has_ckpt && !turn.files.is_empty(), |t| t.child(restore)),
            )
            // AI 的回复:默认只露 4 行(`line_clamp` 管不住真换行 —— 回复里常有表格、列表,整段铺开会把下面的改动挤没,
            // 用户报过),多了给「展开全部」;展开后最多 320 高、在里面滚,下面的改动始终看得见
            .when(!summary.is_empty(), |t| {
                const LINE: f32 = 20.;
                const SHUT: f32 = LINE * 4.;
                const MAX: f32 = 320.;
                let long = summary.lines().count() > 4 || summary.chars().count() > 240;
                let open = self.turn_reply.open;
                let p = self.turn_reply.progress();
                // 全文多高:量出来之前先按收起的高度算(第一帧就是收起的,不影响)
                let full = self.turn_reply_h.get().max(SHUT);
                let h = SHUT + (full.min(MAX) - SHUT) * p;
                let scroll = p >= 1. && full > MAX;
                let measured = self.turn_reply_h.clone();
                t.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_start()
                        .child(licon("bot").size_3p5().mt_0p5().flex_none().text_color(muted))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .id("turn-reply")
                                        .w_full()
                                        .text_sm()
                                        .line_height(px(LINE))
                                        .text_color(muted)
                                        .when(long, |d| d.h(px(h)))
                                        .when(long && !scroll, |d| d.overflow_hidden())
                                        .when(scroll, |d| d.overflow_y_scroll())
                                        .child(
                                            // 全文按自然高度排,外面的框按动画进度裁;透明 canvas 量出全文高度
                                            div().relative().w_full().child(summary).child(
                                                canvas(
                                                    move |b, window, _cx| {
                                                        let h: f32 = b.size.height.into();
                                                        if (measured.get() - h).abs() > 0.5 {
                                                            measured.set(h);
                                                            window.refresh();
                                                        }
                                                    },
                                                    |_, _, _, _| {},
                                                )
                                                .absolute()
                                                .size_full(),
                                            ),
                                        ),
                                )
                                .when(long, |d| {
                                    d.child(
                                        div()
                                            .id("turn-reply-toggle")
                                            .text_xs()
                                            .text_color(muted)
                                            .cursor_pointer()
                                            .hover(move |s| s.text_color(fg))
                                            .child(if open { crate::i18n::t().timeline.reply_less } else { crate::i18n::t().timeline.reply_more })
                                            .on_click(cx.listener(|this, _, _w, cx| {
                                                let to = !this.turn_reply.open;
                                                this.slide_to(|t| &mut t.turn_reply, to, cx);
                                            })),
                                    )
                                }),
                        ),
                )
            })
            .child(div().text_xs().text_color(muted).child(meta.join(" · ")))
            .when(armed, |t| {
                t.child(div().text_xs().text_color(danger).child((crate::i18n::t().timeline.restore_warning)(turn.files.len())))
            });

        let loading = ws.snap_loading;
        let body = if let Some(err) = ws.turn_error.clone() {
            div().flex_1().p_4().text_sm().text_color(muted).child(err).into_any_element()
        } else if !has_ckpt {
            div().flex_1().p_4().text_sm().text_color(muted).child(crate::i18n::t().timeline.turn_no_files).into_any_element()
        } else {
            let files: Vec<FileListItem> = ws
                .snap_files
                .iter()
                .enumerate()
                .map(|(i, f)| (i, f.path.clone(), f.status, f.insertions, f.deletions, Some(i) == ws.snap_selected, f.side))
                .collect();
            let total = ws.snap_files.len();
            let diff_rows = self.diff_rows(&ws.snap_files, ws.snap_selected, false);
            h_flex()
                .items_stretch()
                .flex_1()
                .min_h_0()
                .child(self.render_diff_file_list(files, total, false, loading, true, None, cx))
                .child(self.render_diff_content(diff_rows, loading, mono, cx))
                .into_any_element()
        };

        // 开在主区域的一块里:标题在标签上,关掉用标签的 × / ⌘W
        let _ = back;
        v_flex().size_full().child(header).child(body).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // 别 `use super::*`:会带进 gpui 的 `test` 宏(见 CLAUDE.md)
    use super::{display_prompt, strip_markdown};

    #[test]
    fn 后台任务通知显示成人话() {
        let raw = "<task-notification>\n<task-id>b81z</task-id>\n<status>completed</status>\n\
                   <summary>Background command \"Run cleanup\" completed</summary>\n</task-notification>";
        let want = (crate::i18n::t().timeline.task_done)("Background command \"Run cleanup\" completed");
        assert_eq!(display_prompt(raw), want);
    }

    #[test]
    fn 其他标签开头的消息只留文字() {
        assert_eq!(display_prompt("<agent-message from=\"a1\">交回结果</agent-message>"), "交回结果");
    }

    #[test]
    fn 去掉贴图占位() {
        assert_eq!(display_prompt("[Image #2] 这个动画怎么会这样"), "这个动画怎么会这样");
        assert_eq!(display_prompt("看 [Image #1] 和 [Image #3]"), "看  和");
    }

    #[test]
    fn 普通提问原样保留() {
        assert_eq!(display_prompt("  a < b 吗  "), "a < b 吗");
    }

    #[test]
    fn 回复去掉_markdown_记号() {
        assert_eq!(strip_markdown("## 结论\n用了 **9.7GB**,跑 `mo clean`"), "结论\n用了 9.7GB,跑 mo clean");
    }
}
