//! AI tab 的主区域与「历史对话」弹窗(⌘Y)。
//! 主区域全是终端 —— 实时会话是跑着 claude 的内嵌终端(views/ai_terminal.rs),「只看」历史时是只显示的终端
//! (会话记录排成和 Claude Code 一样的终端文本,搜索词在里面高亮、定位)。
//! 历史对话是 AI 区顶部的小浮层(⌘Y,同 VS Code Quick Pick / ChatGPT ⌘K):搜索框 + 列表,不带预览 ——
//! ↩ 直接接着聊,想先看一眼用 ⌘↩「只看」在主区域打开回放。全程键盘可用。

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Input, InputState};
use gpui_component::scroll::ScrollableElement;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme};
use gpui_term::TerminalView;
use gtree_core::{SessionHit, SessionSummary};
use std::rc::Rc;

use super::common::{licon, relative_time};
use super::root::RootView;
use crate::state::history::HistoryState;
use gtree_core::claude_sessions::Agent;

fn agent_id_of(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "claude",
        Agent::Codex => "codex",
        Agent::Antigravity => "antigravity",
    }
}

fn agent_icon_name(agent: Agent) -> &'static str {
    crate::agent_providers::init_registry()
        .get(agent_id_of(agent))
        .map(|p| p.icon())
        .unwrap_or("bot")
}

fn agent_display_name(agent: Agent) -> &'static str {
    crate::agent_providers::init_registry()
        .get(agent_id_of(agent))
        .map(|p| p.name())
        .unwrap_or("Agent")
}

fn agent_brand_color(agent: Agent, fallback: Hsla) -> Hsla {
    super::common::agent_brand_color(Some(agent_id_of(agent)), fallback)
}

/// 浮层宽度(AI 区更窄时撑满,两边留 16)
const MODAL_W: f32 = 640.0;
/// 会话 / 分段标题行高(uniform_list 要求等高行)
const ROW_H: f32 = 32.0;
/// 搜索结果行:标题 + 一行命中片段
const HIT_H: f32 = 52.0;
/// 最多露出几行,再多就滚动
const MAX_ROWS: usize = 10;

/// 渲染 AI tab 主区域要用到的一切。
pub struct ChatRender {
    /// 「只看」的回放;None = 显示实时终端
    pub replay: Option<ReplayRender>,
    /// 实时会话区(内嵌终端,含头部)
    pub live: Option<AnyElement>,
}

/// 回放要用到的:回放终端(还在读 / 读失败 / 没内容时为 None)和能否续接。
pub struct ReplayRender {
    pub term: Option<Entity<TerminalView>>,
    /// 能否接着聊;Err 是不能的原因
    pub resume: Result<(), String>,
}

pub fn render(r: ChatRender, history: &Entity<HistoryState>, cx: &mut Context<RootView>) -> AnyElement {
    let live = r.live.unwrap_or_else(|| div().into_any_element());
    let Some(rr) = r.replay else { return live };
    let Some(replay) = replay_info(history, &rr, cx) else { return live };
    replay_pane(&replay, rr.term, cx)
}

/// 回放终端里的命中数与当前那处,连同会话摘要等,凑成头部 / 查找栏要的信息。
fn replay_info(history: &Entity<HistoryState>, rr: &ReplayRender, cx: &App) -> Option<Replay> {
    let (matches, current) = rr
        .term
        .as_ref()
        .map(|v| {
            let t = v.read(cx).terminal().read(cx);
            (t.match_count(), t.active_match())
        })
        .unwrap_or((0, None));
    let t = history.read(cx).transcript.as_ref()?;
    Some(Replay {
        summary: t.summary.clone(),
        loading: t.loading,
        error: t.error.clone(),
        query: t.query.clone(),
        matches,
        current,
        resume: rr.resume.clone(),
    })
}

/// 回放:头部 + (从搜索进来时)查找栏 + 只显示的终端。`in_modal` = 在历史弹窗的预览里。
fn replay_pane(r: &Replay, term: Option<Entity<TerminalView>>, cx: &mut Context<RootView>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let bg = cx.theme().background;
    v_flex()
        .size_full()
        .bg(bg)
        .child(replay_header(r, cx))
        .when(!r.query.is_empty(), |col| col.child(find_bar(r, cx)))
        .child(match term {
            // 留一点边:字贴着边框不好读(与实时终端一致)
            Some(v) => div().flex_1().min_h_0().pl_3().pt_2().child(v).into_any_element(),
            None => replay_empty(r, muted),
        })
        .into_any_element()
}

/// 渲染历史浮层要用到的一切。
pub struct ModalRender<'a> {
    pub history: &'a Entity<HistoryState>,
    pub history_scroll: &'a UniformListScrollHandle,
    pub search: &'a Entity<InputState>,
    /// 高亮的那条
    pub selected: Option<String>,
    /// 正开在 gtree 某个终端标签页里的会话(行尾「开着」,↩ 切过去)
    pub open_ids: std::collections::HashSet<String>,
    /// 开在 gtree 之外(iTerm 等)的会话(行尾「别处开着」,↩ 只能只看)
    pub elsewhere_ids: std::collections::HashSet<String>,
    /// 当前 worktree 的分支:行尾只在会话分支和它不同时才写分支
    pub branch: String,
    /// 「当前 worktree」开着
    pub only_wt: bool,
    /// 会话列表的行(按天分段)缓存:历史数据变了(RootView 观察 `HistoryState`)时清掉
    pub rows_cache: &'a std::cell::RefCell<SessionRowsCache>,
}

/// ⌘Y 会话列表的行缓存:(哪天 + 哪种界面语言算的, 会话, 行)。
/// 以前每次重画都把全部会话摘要复制一份、逐条解析两遍时间分段;现在只在历史变了 / 过了零点 / 换了语言时重算。
#[derive(Default)]
pub(crate) struct SessionRowsCache(Option<((i64, usize), Rc<Vec<SessionSummary>>, Rc<Vec<SessionRow>>)>);

impl SessionRowsCache {
    pub(crate) fn clear(&mut self) {
        self.0 = None;
    }

    /// 取缓存的行;key 对不上就用 `hist` 重算。
    fn get(&mut self, hist: &HistoryState, now: i64) -> (Rc<Vec<SessionSummary>>, Rc<Vec<SessionRow>>) {
        let key = (super::common::local_day(now), crate::i18n::t().ai.day_today.as_ptr() as usize);
        if let Some((k, s, r)) = &self.0 {
            if *k == key {
                return (s.clone(), r.clone());
            }
        }
        let sessions = Rc::new(hist.sessions.clone());
        let rows = Rc::new(session_rows(&sessions, now));
        self.0 = Some((key, sessions.clone(), rows.clone()));
        (sessions, rows)
    }
}

/// 选中一条按 ↩ 会怎样。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RowAction {
    /// 接着聊(新开一个标签页 `--resume`)
    Continue,
    /// 已经开在 gtree 的某个标签页里:切过去
    Switch,
    /// 开在别的终端里,两边写会交错:只能只看
    ViewOnly,
}

pub(crate) fn row_action(
    id: &str,
    open_ids: &std::collections::HashSet<String>,
    elsewhere_ids: &std::collections::HashSet<String>,
) -> RowAction {
    if open_ids.contains(id) {
        RowAction::Switch
    } else if elsewhere_ids.contains(id) {
        RowAction::ViewOnly
    } else {
        RowAction::Continue
    }
}

/// 历史对话浮层:AI 区顶部居中、宽 640,搜索框 + 列表 + 一行提示。只给 AI 区一层很淡的遮罩,
/// 侧栏和文件面板不盖。↑↓ / 悬停 选,↩ / 单击 打开,⌘↩ 只看,esc / ⌘W / ⌘Y / 点外面 关。
pub fn render_history_modal(r: ModalRender, cx: &mut Context<RootView>) -> AnyElement {
    let ModalRender { history, history_scroll, search, selected, open_ids, elsewhere_ids, branch, only_wt, rows_cache } = r;
    let theme = cx.theme();
    let (border, popover, muted, fg, bg, accent) =
        (theme.border, theme.popover, theme.muted_foreground, theme.foreground, theme.background, theme.accent);
    let scrim = if theme.is_dark() { rgba(0x00000033) } else { rgba(0x00000014) };
    let hist = history.read(cx);
    let searching = !hist.query.trim().is_empty();
    let t = &crate::i18n::t().ai;

    let ctx = RowCtx { selected: selected.clone(), open_ids: open_ids.clone(), elsewhere_ids: elsewhere_ids.clone(), branch };
    let (body, n_rows, row_h) = if searching {
        let groups = hit_groups(hist);
        let n = groups.len();
        (hit_list(groups, &hist.query.trim().to_string(), ctx, history_scroll, cx), n, HIT_H)
    } else {
        let (sessions, rows) = rows_cache.borrow_mut().get(hist, now_secs());
        let loading = hist.loading;
        let n = rows.len();
        (session_list(sessions, rows, loading, ctx, history_scroll, cx), n, ROW_H)
    };
    // 虚拟列表不自撑高度(见 CLAUDE.md):按条数给死,最多 10 行
    let list_h = (n_rows.clamp(1, MAX_ROWS) as f32) * row_h + 8.;

    let action = selected.as_deref().map(|id| row_action(id, &open_ids, &elsewhere_ids));
    let hint = match action {
        Some(RowAction::Switch) => t.hint_switch,
        Some(RowAction::ViewOnly) => t.hint_view,
        _ => t.hint_continue,
    };

    let search_box = h_flex()
        .w_full()
        .flex_none()
        .h(px(40.))
        .px_3()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(border)
        .child(licon("search").size_4().flex_none().text_color(muted))
        .child(div().flex_1().min_w_0().child(Input::new(search).cleanable(true).appearance(false)))
        // 只看当前 worktree:开着是选中底色 + 正文色,关着灰字;点它不抢搜索框的焦点
        .child(
            div()
                .id("history-only-wt")
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .when(only_wt, |d| d.bg(accent).text_color(fg))
                .when(!only_wt, |d| d.text_color(muted))
                .hover(move |s| s.bg(accent).text_color(fg))
                .cursor_pointer()
                .child(licon("git-branch").size_3p5())
                .child(t.only_worktree)
                .tooltip(|window, cx| Tooltip::new(crate::i18n::t().ai.only_worktree_tip).build(window, cx))
                .on_click(cx.listener(|this, _, _w, cx| this.toggle_history_only_wt(cx))),
        );

    let (active_agent, total_all, agent_counts) = {
        let h = history.read(cx);
        (h.agent_filter, h.total_before_agent, h.agent_counts.clone())
    };
    let chip = |id: SharedString, icon: Option<(&'static str, Hsla)>, label: &'static str, count: usize, selected: bool, target: Option<Agent>, cx: &mut Context<RootView>| {
        h_flex()
            .id(id)
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .py_0p5()
            .rounded_md()
            .text_xs()
            .cursor_pointer()
            .when(selected, |d| d.bg(accent).text_color(fg).font_weight(FontWeight::MEDIUM))
            .when(!selected, |d| d.text_color(muted))
            .hover(move |s| s.bg(accent).text_color(fg))
            .when_some(icon, |d, (ic, col)| d.child(licon(ic).size_3().flex_none().text_color(col)))
            .child(label)
            .when(count > 0, |d| d.child(div().text_color(muted).child(count.to_string())))
            .on_click(cx.listener(move |this, _, _w, cx| this.set_history_agent_filter(target, cx)))
    };
    let agent_chips: Vec<_> = agent_counts
        .into_iter()
        .map(|(a, count)| {
            chip(
                SharedString::from(format!("history-agent-{}", agent_id_of(a))),
                Some((agent_icon_name(a), agent_brand_color(a, muted))),
                agent_display_name(a),
                count,
                active_agent == Some(a),
                Some(a),
                cx,
            )
        })
        .collect();
    let agent_bar = h_flex()
        .w_full()
        .flex_none()
        .px_3()
        .py_1p5()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(border)
        .child(chip("history-agent-all".into(), None, t.all_agents, total_all, active_agent.is_none(), None, cx))
        .children(agent_chips);

    div()
        .absolute()
        .inset_0()
        .occlude()
        // ↑↓、esc、⌘↩:搜索框会吃掉这些键,所以挂在外层(同 ⌘P 浮层);↩ 走搜索框的回车事件
        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            let k = &ev.keystroke;
            match k.key.as_str() {
                "escape" => this.close_history_modal(cx),
                "up" => this.history_move(-1, cx),
                "down" => this.history_move(1, cx),
                "enter" if k.modifiers.platform => this.history_confirm(true, window, cx),
                "e" if k.modifiers.platform => this.toggle_history_only_wt(cx),
                _ => return,
            }
            cx.stop_propagation();
        }))
        .child(
            div()
                .id("history-scrim")
                .absolute()
                .inset_0()
                .bg(scrim)
                .on_click(cx.listener(|this, _, _w, cx| this.close_history_modal(cx))),
        )
        .child(
            v_flex().absolute().top(px(8.)).left_0().right_0().px_4().items_center().child(
                v_flex()
                    .id("history-modal")
                    // 挡住鼠标:不挡的话点搜索框这类自己不处理点击的地方,点击漏到下面的遮罩上,
                    // 被当成「点外面」把浮层关了(用户报过;⌘⇧F 浮层也栽过)
                    .occlude()
                    .w_full()
                    .max_w(px(MODAL_W))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(border)
                    .bg(popover)
                    .shadow_lg()
                    .overflow_hidden()
                    .child(search_box)
                    .child(agent_bar)
                    .child(div().w_full().h(px(list_h)).py_1().child(body))
                    .child(
                        h_flex()
                            .w_full()
                            .flex_none()
                            .px_3()
                            .py_1p5()
                            .justify_end()
                            .border_t_1()
                            .border_color(border)
                            .bg(bg.opacity(0.5))
                            .text_xs()
                            .text_color(muted)
                            .child(hint),
                    )
                    .text_color(fg),
            ),
        )
        .into_any_element()
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// 每行都要的:高亮哪条、哪些开着 / 别处开着、当前分支。
#[derive(Clone)]
struct RowCtx {
    selected: Option<String>,
    open_ids: std::collections::HashSet<String>,
    elsewhere_ids: std::collections::HashSet<String>,
    branch: String,
}

impl RowCtx {
    /// 行尾的灰字:分支(和当前不同才写)· 开着 / 别处开着 · 多久前
    fn meta(&self, s: &SessionSummary) -> (Option<String>, Option<&'static str>, String) {
        let t = &crate::i18n::t().ai;
        let mut branches: Vec<&String> = s.branches.iter().filter(|b| b.as_str() != "HEAD").collect();
        branches.sort();
        let branch = (!s.branches.contains(&self.branch)).then(|| branches.first().map(|b| b.to_string())).flatten();
        // 无头模式(`claude -p`)的会话标「后台」:Claude Code 不给它们起标题,不标的话和用户自己聊的分不开
        let mark = if self.open_ids.contains(&s.session_id) {
            Some(t.open_marker)
        } else if self.elsewhere_ids.contains(&s.session_id) {
            Some(if s.headless { t.headless_running } else { t.open_elsewhere })
        } else if s.headless {
            Some(t.headless)
        } else {
            None
        };
        let when = gtree_core::claude_sessions::unix_secs(&s.ended).map(relative_time).unwrap_or_default();
        (branch, mark, when)
    }
}

/// 一行会话(或命中)外壳:圆角块,高亮 / 悬停跟着走,单击打开,悬停时行尾出「只看」。
fn row_shell(id: ElementId, sid: String, is_sel: bool, view: Entity<RootView>, accent: Hsla) -> Stateful<Div> {
    let (hover_id, click_id) = (sid.clone(), sid.clone());
    let view_hover = view.clone();
    div()
        .id(id)
        .group("history-row")
        .relative()
        .size_full()
        .px_3()
        .rounded_md()
        .cursor_pointer()
        .when(is_sel, |d| d.bg(accent))
        // 悬停只移高亮,不滚动(同 ⌘P / Quick Pick);鼠标真的移动了才算 —— ↑↓ 滚动列表时
        // 停着的鼠标下面换了一行,不能把选中抢走(见 `common::when_pointer_moved`)
        .on_mouse_move(super::common::when_pointer_moved(move |_, _w, cx| {
            let id = hover_id.clone();
            view_hover.update(cx, |this, cx| this.history_hover(id, cx));
        }))
        .on_click(move |_, window, cx| {
            let id = click_id.clone();
            view.update(cx, |this, cx| {
                this.history_sel = Some(id);
                this.history_confirm(false, window, cx);
            });
        })
}

/// 行尾悬停时出现的「只看」小按钮。
fn view_only_btn(ix: usize, sid: String, view: Entity<RootView>, muted: Hsla, fg: Hsla, chip: Hsla) -> impl IntoElement {
    div()
        .id(("history-view-only", ix))
        .flex_none()
        .invisible()
        .group_hover("history-row", |s| s.visible())
        .px_1p5()
        .rounded_sm()
        .bg(chip)
        .text_xs()
        .text_color(muted)
        .hover(move |s| s.text_color(fg))
        .child(crate::i18n::t().ai.view_only)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            let id = sid.clone();
            view.update(cx, |this, cx| {
                this.history_sel = Some(id);
                this.history_confirm(true, window, cx);
            });
        })
}

fn session_list(
    sessions: Rc<Vec<SessionSummary>>,
    rows: Rc<Vec<SessionRow>>,
    loading: bool,
    ctx: RowCtx,
    scroll: &UniformListScrollHandle,
    cx: &mut Context<RootView>,
) -> AnyElement {
    let theme = cx.theme();
    let (fg, muted, accent, popover, chip) = (theme.foreground, theme.muted_foreground, theme.accent, theme.popover, theme.secondary);
    if sessions.is_empty() {
        // 空状态:还在读 / 这个仓库还没有对话(给出下一步:⌘T 新开)
        let t = &crate::i18n::t().ai;
        return h_flex()
            .px_4()
            .h(px(ROW_H))
            .gap_2()
            .text_sm()
            .text_color(muted)
            .child(if loading { t.reading } else { t.no_sessions_yet })
            .when(!loading, |d| d.child(div().text_xs().child(t.no_sessions_hint)))
            .into_any_element();
    }
    let view = cx.entity();
    // 吸顶的分段标题(见 [`sticky_day`]);分段标题行和会话行同高,字占满整行
    let scrolled = -f32::from(scroll.0.borrow().base_handle.offset().y);
    let sticky = sticky_day(&rows, scrolled, ROW_H, ROW_H);
    div()
        .relative()
        .size_full()
        .child(
            uniform_list("history-sessions", rows.len(), move |range, _w, _cx| {
                range
                    .map(|r| {
                        let i = match rows[r] {
                            SessionRow::Day(label) => {
                                return h_flex()
                                    .w_full()
                                    .h(px(ROW_H))
                                    .px_4()
                                    .items_end()
                                    .pb_1()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(muted)
                                    .child(label)
                                    .into_any_element();
                            }
                            SessionRow::Session(i) => i,
                        };
                        let s = &sessions[i];
                        let is_sel = ctx.selected.as_deref() == Some(s.session_id.as_str());
                        let (branch, mark, when) = ctx.meta(s);
                        let shell = row_shell(("history-session", i).into(), s.session_id.clone(), is_sel, view.clone(), accent);
                        div().w_full().h(px(ROW_H)).px_1p5().child(
                            shell.child(
                                h_flex()
                                    .size_full()
                                    .gap_2()
                                    .items_center()
                                    .child(licon(agent_icon_name(s.agent)).size_3p5().flex_none().text_color(agent_brand_color(s.agent, muted)))
                                    .child(div().flex_1().min_w_0().truncate().text_sm().text_color(fg).child(session_title(s)))
                                    .child(view_only_btn(i, s.session_id.clone(), view.clone(), muted, fg, chip))
                                    .when_some(branch, |d, b| {
                                        d.child(div().flex_none().max_w(px(120.)).truncate().text_xs().text_color(muted).child(b))
                                    })
                                    .when_some(mark, |d, m| d.child(div().flex_none().text_xs().text_color(muted).child(m)))
                                    .child(div().flex_none().text_xs().text_color(muted).child(when)),
                            ),
                        )
                        .into_any_element()
                    })
                    .collect()
            })
            .track_scroll(scroll)
            .size_full(),
        )
        .vertical_scrollbar(scroll)
        .when_some(sticky, |d, (label, shift)| {
            d.child(
                h_flex()
                    .absolute()
                    .top(px(shift))
                    .left_0()
                    .right(px(12.))
                    .h(px(ROW_H))
                    .px_4()
                    .items_end()
                    .pb_1()
                    .bg(popover)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted)
                    .child(label),
            )
        })
        .into_any_element()
}

/// 搜索结果:一个会话一行,标题 + 一行命中片段(命中词加粗,不上彩色)。
fn hit_list(groups: Vec<GroupRow>, query: &str, ctx: RowCtx, scroll: &UniformListScrollHandle, cx: &mut Context<RootView>) -> AnyElement {
    let theme = cx.theme();
    let (fg, muted, accent, chip) = (theme.foreground, theme.muted_foreground, theme.accent, theme.secondary);
    if groups.is_empty() {
        return h_flex()
            .px_4()
            .h(px(HIT_H))
            .text_sm()
            .text_color(muted)
            .child((crate::i18n::t().ai.no_results_for)(query))
            .into_any_element();
    }
    let view = cx.entity();
    let mark = HighlightStyle { color: Some(fg), font_weight: Some(FontWeight::BOLD), ..Default::default() };
    div()
        .relative()
        .size_full()
        .child(
            uniform_list("history-hits", groups.len(), move |range, _w, _cx| {
                range
                    .map(|i| {
                        let g = &groups[i];
                        let s = &g.summary;
                        let is_sel = ctx.selected.as_deref() == Some(s.session_id.as_str());
                        let (branch, mk, when) = ctx.meta(s);
                        let shell = row_shell(("history-hit", i).into(), s.session_id.clone(), is_sel, view.clone(), accent);
                        div().w_full().h(px(HIT_H)).px_1p5().child(
                            shell.child(
                                v_flex()
                                    .size_full()
                                    .justify_center()
                                    .gap_0p5()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .gap_2()
                                            .items_center()
                                            .child(licon(agent_icon_name(s.agent)).size_3p5().flex_none().text_color(agent_brand_color(s.agent, muted)))
                                            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(fg).child(session_title(s)))
                                            .child(view_only_btn(i, s.session_id.clone(), view.clone(), muted, fg, chip))
                                            .when_some(branch, |d, b| {
                                                d.child(div().flex_none().max_w(px(120.)).truncate().text_xs().text_color(muted).child(b))
                                            })
                                            .when_some(mk, |d, m| d.child(div().flex_none().text_xs().text_color(muted).child(m)))
                                            .child(div().flex_none().text_xs().text_color(muted).child(when)),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_xs()
                                            .text_color(muted)
                                            .line_clamp(1)
                                            .text_ellipsis()
                                            .child(StyledText::new(super::common::one_line(&g.latest.snippet)).with_highlights(
                                                one_line_highlight(&g.latest.snippet, &g.latest.highlight).map(|r| (r, mark)),
                                            )),
                                    ),
                            ),
                        )
                        .into_any_element()
                    })
                    .collect()
            })
            .track_scroll(scroll)
            .size_full(),
        )
        .vertical_scrollbar(scroll)
        .into_any_element()
}

/// 片段压成一行后,命中区间对应的新位置(压行只会把连续空白换成一个空格,命中词本身不含空白时位置可算)。
fn one_line_highlight(snippet: &str, hl: &std::ops::Range<usize>) -> Option<std::ops::Range<usize>> {
    let (Some(before), Some(word)) = (snippet.get(..hl.start), snippet.get(hl.clone())) else { return None };
    let start = super::common::one_line(&format!("{before}x")).len() - 1;
    let line = super::common::one_line(snippet);
    let word = super::common::one_line(word);
    line.get(start..start + word.len()).filter(|w| *w == word).map(|_| start..start + word.len())
}

/// 搜索结果(按会话分组)配上会话摘要。按 id 查,查不到(列表还没跟上这次刷新)就用命中里的信息凑一个
fn hit_groups(hist: &HistoryState) -> Vec<GroupRow> {
    let by_id: std::collections::HashMap<&str, &SessionSummary> =
        hist.sessions.iter().map(|s| (s.session_id.as_str(), s)).collect();
    hist.groups
        .iter()
        .map(|g| {
            let latest = g.latest().clone();
            let summary = by_id
                .get(g.session_id.as_str())
                .map_or_else(|| summary_from_hit(&latest), |s| (*s).clone());
            GroupRow { summary, latest }
        })
        .collect()
}

/// 按 id 拿会话摘要(列表里没有就从搜索命中凑一个,够预览用)。
pub(crate) fn summary_for(hist: &HistoryState, id: &str) -> Option<SessionSummary> {
    hist.sessions
        .iter()
        .find(|s| s.session_id == id)
        .cloned()
        .or_else(|| hist.groups.iter().find(|g| g.session_id == id).map(|g| summary_from_hit(g.latest())))
}

/// 弹窗列表里能选的会话,按显示顺序(搜索时是结果的顺序)。↑↓ 在这里面走。
pub(crate) fn visible_ids(hist: &HistoryState) -> Vec<String> {
    if hist.query.trim().is_empty() {
        hist.sessions.iter().map(|s| s.session_id.clone()).collect()
    } else {
        hist.groups.iter().map(|g| g.session_id.clone()).collect()
    }
}

/// 某个会话在列表里是第几行(会话列表里含分段标题行),滚动定位用。
pub(crate) fn row_of(hist: &HistoryState, id: &str) -> Option<usize> {
    if hist.query.trim().is_empty() {
        let i = hist.sessions.iter().position(|s| s.session_id == id)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        session_rows(&hist.sessions, now).iter().position(|r| matches!(r, SessionRow::Session(j) if *j == i))
    } else {
        hist.groups.iter().position(|g| g.session_id == id)
    }
}

/// 回放中的会话(右侧头部、查找栏要的信息)。
struct Replay {
    summary: SessionSummary,
    loading: bool,
    error: Option<String>,
    /// 从搜索进来时的搜索词;空 = 不显示查找栏
    query: String,
    /// 回放终端里的命中数,与当前是第几处(0 起)
    matches: usize,
    current: Option<usize>,
    resume: Result<(), String>,
}

/// 左栏搜索结果的一行 = 一个会话。
struct GroupRow {
    summary: SessionSummary,
    /// 最近的一处命中(展示它的片段)
    latest: SessionHit,
}

/// 命中所属的 session 不在当前列表里(列表还没跟上刷新)时,用命中的信息凑一个摘要,
/// 够回放用就行:回放只需要文件和标题。
fn summary_from_hit(h: &SessionHit) -> SessionSummary {
    SessionSummary {
        session_id: h.session_id.clone(),
        agent: h.agent,
        file: h.file.clone(),
        title: h.title.clone(),
        first_prompt: None,
        started: h.ts.clone(),
        ended: h.ts.clone(),
        branches: Default::default(),
        cwds: Default::default(),
        last_cwd: None,
        start_cwd: None,
        headless: false,
        prompts: 0,
        total_prompts: 0,
    }
}

/// 会话列表里一行的标题:Claude Code 生成的标题 → 首条提问里最有信息量的一句(跳过「你在 …工作」
/// 这类开场白,见 `claude_sessions::headline`)→ 占位。
/// **压成一行**:首条提问常带换行(粘贴进去的一段话),`truncate` 只截宽度、不管换行,
/// 标题会折成两行,把固定高度行里的第二行挤出去、和下一行叠在一起。
fn session_title(s: &SessionSummary) -> String {
    let raw = match (&s.title, &s.first_prompt) {
        (Some(t), _) => t.clone(),
        (None, Some(p)) => gtree_core::claude_sessions::headline(p),
        (None, None) => String::new(),
    };
    let line = super::common::one_line(&raw);
    if line.is_empty() {
        crate::i18n::t().ai.untitled.into()
    } else {
        line
    }
}

/// 第二行:多久以前 · 提问数 · 分支。分支放最后:名字长,截断只该截它,别把问数挤没。
/// 只有一部分在本仓库的 session 显示「本仓库 / 全部」,免得「78 问」让人以为全是在这里聊的。
fn session_meta(s: &SessionSummary) -> String {
    let mut parts = Vec::new();
    if let Some(t) = gtree_core::claude_sessions::unix_secs(&s.ended) {
        parts.push(relative_time(t));
    }
    parts.push(if s.prompts == s.total_prompts {
        (crate::i18n::t().ai.prompts)(s.prompts as usize)
    } else {
        (crate::i18n::t().ai.prompts_of)(s.prompts as usize, s.total_prompts as usize)
    });
    // `HEAD` 是 detached 时的记法,信息量最少 —— 有真实分支名就先显示分支名
    // (按字母序它反而排第一,大写在前)
    let mut branches: Vec<&String> = s.branches.iter().collect();
    branches.sort_by_key(|b| b.as_str() == "HEAD");
    if let Some(first) = branches.first() {
        let more = branches.len() - 1;
        parts.push(if more > 0 { format!("{first} +{more}") } else { first.to_string() });
    }
    parts.join(" · ")
}

/// 会话列表里的一行:日期分段的标题,或一个会话(`sessions` 的下标)。
#[derive(Clone, Copy)]
pub(crate) enum SessionRow {
    Day(&'static str),
    Session(usize),
}


/// 滚动了 `scrolled` 像素时,顶上该吸着哪一段的标题,以及它往上推出去了多少(≤ 0)。
/// - 这一段自己的标题行还看得见(没滚出顶部)时不吸 —— 免得同一个字出现两遍;
/// - 下一段的标题顶上来时,把吸着的那条往上推走,两条不叠在一起。
/// 分段标题行和会话行同高(`row_h`),标题字贴在行底、占 `label_h`。
fn sticky_day(rows: &[SessionRow], scrolled: f32, row_h: f32, label_h: f32) -> Option<(&'static str, f32)> {
    if scrolled <= 0.0 {
        return None;
    }
    // 标题字(在行底)的上沿,相对视野顶部
    let label_top = |i: usize| i as f32 * row_h + (row_h - label_h) - scrolled;
    let days: Vec<(usize, &'static str)> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| match r {
            SessionRow::Day(l) => Some((i, *l)),
            _ => None,
        })
        .collect();
    // 当前这一段 = 标题字已经滚出顶部的最后一段;一段都没滚出去就不吸(免得同一个字出现两遍)
    let k = days.iter().rposition(|&(i, _)| label_top(i) < 0.0)?;
    let label = days[k].1;
    // 下一段的标题字顶上来了:往上推
    let shift = days.get(k + 1).map(|&(i, _)| (label_top(i) - label_h).min(0.0)).unwrap_or(0.0);
    Some((label, shift))
}

/// 按「今天 / 昨天 / 近 7 天 / 更早」分段(会话已按结束时间倒序)。空的段不出现。
fn session_rows(sessions: &[SessionSummary], now: i64) -> Vec<SessionRow> {
    let t = crate::i18n::t();
    let today = super::common::local_day(now);
    let mut rows = Vec::new();
    let mut last = None;
    for (i, s) in sessions.iter().enumerate() {
        let age = gtree_core::claude_sessions::unix_secs(&s.ended).map_or(i64::MAX, |ts| today - super::common::local_day(ts));
        let label = match age {
            ..=0 => t.ai.day_today,
            1 => t.ai.day_yesterday,
            2..=6 => t.ai.day_week,
            _ => t.ai.day_older,
        };
        if last != Some(label) {
            rows.push(SessionRow::Day(label));
            last = Some(label);
        }
        rows.push(SessionRow::Session(i));
    }
    rows
}

/// 回放上方的查找栏:「搜索词 · 第几处 / 共几处 · ↑ ↓」,在回放终端的命中之间跳。
fn find_bar(r: &Replay, cx: &mut Context<RootView>) -> AnyElement {
    let theme = cx.theme();
    let (fg, muted, border, secondary) =
        (theme.foreground, theme.muted_foreground, theme.border, theme.secondary);
    let n = r.matches;
    let pos = match (r.loading, r.current) {
        (true, _) => crate::i18n::t().ai.locating.to_string(),
        (false, Some(i)) if n > 0 => format!("{} / {n}", i + 1),
        _ => (crate::i18n::t().ai.hits)(0),
    };
    let nav = |id: &'static str, icon: &'static str, delta: isize, cx: &mut Context<RootView>| {
        div()
            .id(id)
            .flex_none()
            .p_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|s| s.bg(secondary))
            .child(licon(icon).size_3p5().text_color(fg))
            .on_click(cx.listener(move |this, _, _w, cx| {
                this.replay_step(delta, cx);
            }))
    };
    h_flex()
        .w_full()
        .flex_none()
        .px_4()
        .py_1p5()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(border)
        .bg(secondary)
        .child(licon("search").size_3p5().flex_none().text_color(muted))
        .child(div().flex_1().min_w_0().truncate().text_sm().text_color(fg).child(r.query.clone()))
        .child(div().flex_none().text_xs().text_color(muted).child(pos))
        .when(n > 1, |t| {
            t.child(nav("chat-find-prev", "chevron-up", -1, cx))
                .child(nav("chat-find-next", "chevron-down", 1, cx))
        })
        .into_any_element()
}

/// 回放时的头部:哪个 session、什么时候、在哪些分支,以及「这是只读的」。
fn replay_header(r: &Replay, cx: &mut Context<RootView>) -> AnyElement {
    let theme = cx.theme();
    let (fg, muted, border, secondary) = (
        theme.foreground,
        theme.muted_foreground,
        theme.border,
        theme.secondary,
    );
    let s = &r.summary;
    h_flex()
        .w_full()
        .px_4()
        .py_2()
        .gap_3()
        .items_center()
        .border_b_1()
        .border_color(border)
        .child(licon(agent_icon_name(s.agent)).size_4().flex_none().text_color(agent_brand_color(s.agent, muted)))
        // 标题与元信息分两行(同左侧列表的行):右栏只有六百多像素宽,挤在一行里
        // 标题只剩两三个字,而标题才是认出「这是哪次对话」的东西。
        // (试过一行内按内容比例收缩:带 truncate 的文字基准宽度会解析成 0,全缩成「…」。)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().w_full().truncate().text_color(fg).child(session_title(s)))
                .child(div().w_full().truncate().text_xs().text_color(muted).child(session_meta(s))),
        )
        // 能续接就给主按钮;不能就还是「只读」,悬停说明原因 —— 不藏按钮,
        // 免得用户以为这里本来就不支持
        .child(match &r.resume {
            Ok(()) => h_flex()
                .id("chat-replay-resume")
                .flex_none()
                .gap_1()
                .px_2()
                .py_0p5()
                .rounded_md()
                // 主操作:组件库的主色(按钮底色不用状态色,见 tokens.rs)
                .bg(cx.theme().primary)
                .text_xs()
                .text_color(cx.theme().primary_foreground)
                .cursor_pointer()
                .hover(|st| st.opacity(0.9))
                .child(licon("message-square-text").size_3())
                .child(crate::i18n::t().ai.continue_session)
                .on_click(cx.listener(|this, _, window, cx| this.continue_history(window, cx)))
                .into_any_element(),
            Err(why) => {
                let why = why.clone();
                div()
                    .id("chat-replay-readonly")
                    .flex_none()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .bg(secondary)
                    .text_xs()
                    .text_color(muted)
                    .child(crate::i18n::t().ai.read_only)
                    .tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx))
                    .into_any_element()
            }
        })
        // 回到实时终端
        .child(
            div()
                .id("chat-replay-back")
                .flex_none()
                .px_2()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .text_color(muted)
                .cursor_pointer()
                .hover(|st| st.bg(secondary))
                .child(crate::i18n::t().ai.back_to_current)
                .on_click(cx.listener(|this, _, _w, cx| this.select_history(None, false, cx))),
        )
        .into_any_element()
}

/// 回放内容为空时:还在读 / 读失败 / 确实没有可显示的内容。
fn replay_empty(r: &Replay, muted: Hsla) -> AnyElement {
    let msg = if r.loading {
        crate::i18n::t().ai.reading.to_string()
    } else if let Some(e) = &r.error {
        e.clone()
    } else {
        crate::i18n::t().ai.nothing_to_show.to_string()
    };
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .text_color(muted)
        .child(msg)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // 别 `use super::*`:会带进 gpui 的 `test` 宏,盖掉标准 #[test]
    use super::{session_rows, session_title, sticky_day, SessionRow};
    use gtree_core::claude_sessions::{unix_secs, SessionSummary};

    fn ended(ts: &str) -> SessionSummary {
        SessionSummary {
            session_id: String::new(),
            agent: Default::default(),
            file: Default::default(),
            title: None,
            first_prompt: None,
            started: ts.into(),
            ended: ts.into(),
            branches: Default::default(),
            cwds: Default::default(),
            last_cwd: None,
            start_cwd: None,
            headless: false,
            prompts: 0,
            total_prompts: 0,
        }
    }

    #[test]
    fn 历史会话按今天_昨天_近7天_更早分段() {
        let t = crate::i18n::t();
        let sessions = [
            ended("2026-07-15T12:00:00Z"),
            ended("2026-07-15T11:00:00Z"),
            ended("2026-07-14T12:00:00Z"),
            ended("2026-07-11T12:00:00Z"),
            ended("2026-07-10T12:00:00Z"),
            ended("2026-06-15T12:00:00Z"),
        ];
        let now = unix_secs("2026-07-15T12:00:00Z").unwrap();
        let got: Vec<String> = session_rows(&sessions, now)
            .into_iter()
            .map(|r| match r {
                SessionRow::Day(l) => l.to_string(),
                SessionRow::Session(i) => i.to_string(),
            })
            .collect();
        let want = [t.ai.day_today, "0", "1", t.ai.day_yesterday, "2", t.ai.day_week, "3", "4", t.ai.day_older, "5"];
        assert_eq!(got, want);
    }

    #[test]
    fn 标题里的换行压成一行() {
        let mut s = ended("2026-07-15T12:00:00Z");
        s.first_prompt = Some("人刚刚在 Slack 里对你说：\n\n  帮我看下这个报错\n".into());
        assert_eq!(session_title(&s), "人刚刚在 Slack 里对你说： 帮我看下这个报错");
        s.first_prompt = Some(" \n ".into());
        assert_eq!(session_title(&s), crate::i18n::t().ai.untitled);
    }

    #[test]
    fn 无标题会话跳过派活的开场白() {
        let mut s = ended("2026-07-15T12:00:00Z");
        s.first_prompt = Some("你在 /Users/a/gtree-perf(分支 perf/m)工作,由 PMO 会话 663c09ca 派来。\n任务:查内存占用".into());
        assert_eq!(session_title(&s), "查内存占用");
        // 有 Claude Code 起的标题就用标题
        s.title = Some("内存排查".into());
        assert_eq!(session_title(&s), "内存排查");
    }

    #[test]
    fn 分段标题吸顶_下一段顶上来时推走() {
        // 行:今天 · 0 · 1 · 昨天 · 2 · 3 · 4;行高 50,标题字贴行底、高 20
        let rows = [
            SessionRow::Day("今天"),
            SessionRow::Session(0),
            SessionRow::Session(1),
            SessionRow::Day("昨天"),
            SessionRow::Session(2),
            SessionRow::Session(3),
            SessionRow::Session(4),
        ];
        let at = |y: f32| sticky_day(&rows, y, 50.0, 20.0);
        assert_eq!(at(0.0), None, "没滚动:标题就在原位");
        assert_eq!(at(20.0), None, "「今天」那行的字还看得见");
        assert_eq!(at(40.0), Some(("今天", 0.0)), "字滚出顶部了:吸住");
        // 「昨天」的字在 3*50+30 = 180;吸顶条高 20,滚到 160 之后开始被推
        assert_eq!(at(150.0), Some(("今天", 0.0)));
        assert_eq!(at(170.0), Some(("今天", -10.0)), "被顶上来的「昨天」推走一半");
        assert_eq!(at(190.0), Some(("昨天", 0.0)), "换成吸「昨天」");
    }
}
