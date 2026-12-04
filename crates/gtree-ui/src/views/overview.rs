//! 工作台:一屏看全所有 worktree 的状态。
//!
//! 卡片(分支 / ahead-behind / 未提交数 / agent 状态 / 冲突横幅)、右侧改动面板
//! (暂存与部分提交)、跨 worktree 重叠预警条。
use gpui::prelude::*;
use gpui::*;
use gpui_component::menu::ContextMenuExt;
use gpui_component::scroll::ScrollableElement;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme};

use crate::state::workspace::{GitOp, WorkspaceState};
use super::common::*;
use super::root::*;

/// 进行中状态(merge/rebase/cherry-pick)→ (冲突横幅文案, 中止操作, 继续操作)。
/// 返回 (横幅文案, 中止 op, 继续 op, 是否仍有未解决冲突)。
/// 有冲突 → UI 主按钮是「打开编辑器」去解决(继续必失败,不展示);
/// 已解决 → 主按钮「继续」。
/// 截断到 `max` 个字符(按字符,不切坏 UTF-8),超出加省略号。
pub(crate) fn clip(s: &str, max: usize) -> String {
    // 截出来的都是放进一行里显示的:先压成一行
    let s = &super::common::one_line(s);
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    format!("{cut}…")
}

/// 改动面板的行:区头(暂存区 / 更改)或文件行。单个 uniform_list 交错渲染两块。
pub(crate) enum StItem {
    /// 区头:staged=true → 暂存区,false → 更改;count = 该区文件数
    Header { staged: bool, count: usize },
    /// 文件行:in_staged 标明它属于哪一区(部分暂存的文件两区各出现一次)
    File { path: String, code: String, in_staged: bool },
}

/// 工作台列表的一行要用的数据。
pub(crate) struct WtRow {
    i: usize,
    name: String,
    branch: String,
    changes: u32,
    is_main: bool,
    is_locked: bool,
    is_active: bool,
    path: std::path::PathBuf,
    ahead: u32,
    behind: u32,
    /// 已合并进主分支(主工作树自己不算)
    merged: bool,
    /// HEAD 游离(没检出分支);这时 `branch` 是 `(短oid)`,显示时换成人话
    detached: bool,
    head: String,
    /// 进行中的 merge / rebase / cherry-pick:(说明, 中止, 继续, 还有冲突)
    pending: Option<(String, GitOp, GitOp, bool)>,
    /// (agent 状态, 在做什么, 只是轮到你说话)
    agent: Option<(gtree_core::AgentPhase, String, bool)>,
    /// 和别的 worktree 同时在改:(第一个对方, 另外还有几个, 文件数)
    same: Option<(String, usize, usize)>,
    ai_temp: bool,
}

impl WtRow {
    /// 该进「需要你」:agent 在等你 / 出错、卡在合并冲突里。
    /// 「别处也在改」不算 —— 琥珀是「有风险」不是「需要你」;算进来的话这一组每行都挂着同一句告警,
    /// 用户就不看了。它留在「其他」里排最前(见 [`Self::activity`])。
    fn needs_you(&self) -> bool {
        self.pending.is_some() || self.agent.as_ref().is_some_and(|a| a.0.needs_attention())
    }

    /// 「需要你」里的顺序:冲突 / 等授权 / 出错 → 轮到你说话 → 同时在改。
    fn urgency(&self) -> u8 {
        match &self.agent {
            _ if self.pending.is_some() => 0,
            Some((p, _, false)) if p.needs_attention() => 0,
            Some((p, _, true)) if p.needs_attention() => 1,
            _ => 2,
        }
    }

    /// 干净又没人在用(包括分支已合并的 —— 它已经没什么可看的了):默认折起来。
    /// 当前选中的总是露出来。已合并的被 agent 复用后会换上新分支,不再算「已合并」,自然回到列表里。
    fn is_quiet(&self) -> bool {
        !self.is_active
            && self.changes == 0
            && (self.ahead == 0 || self.merged)
            && self.agent.as_ref().is_none_or(|a| a.0 == gtree_core::AgentPhase::Idle)
    }

    /// 「其他」里的顺序:别处也在改的 → AI 在干活的 → 有改动的 → 其余(保持原顺序)。
    fn activity(&self) -> u8 {
        if self.same.is_some() {
            0
        } else if self.agent.as_ref().is_some_and(|a| a.0.is_busy()) {
            1
        } else if self.changes > 0 {
            2
        } else {
            3
        }
    }
}

fn debug_hover(name: &str) -> bool {
    cfg!(debug_assertions) && std::env::var("GTREE_DEBUG_HOVER").is_ok_and(|v| v == name)
}

/// `name` 和别的 worktree 同时在改的文件:只算**至少一边还没提交**的 —— 两边都已提交的
/// 只是各自走远了,合并时 git 自己会说,放在工作台上只会让每一行都挂着告警。
/// 返回 (第一个对方, 另外还有几个, 文件数)。
pub(crate) fn same_files_of(overlaps: &[gtree_core::OverlapEntry], name: &str) -> Option<(String, usize, usize)> {
    use gtree_core::OverlapSide as S;
    let mut others: Vec<String> = Vec::new();
    let mut files = 0;
    for e in overlaps {
        let Some(me) = e.parties.iter().find(|p| p.worktree == name) else { continue };
        let risky: Vec<&gtree_core::OverlapParty> = e
            .parties
            .iter()
            .filter(|p| p.worktree != name && (me.side == S::Dirty || p.side == S::Dirty))
            .collect();
        if risky.is_empty() {
            continue;
        }
        files += 1;
        for p in risky {
            if !others.contains(&p.worktree) {
                others.push(p.worktree.clone());
            }
        }
    }
    let first = others.first()?.clone();
    Some((first, others.len() - 1, files))
}

/// 右面板「改动」两块的小标题行高(上半「未提交改动」干净时就只剩这一行)
pub(crate) const SECTION_H: f32 = 28.;

impl RootView {
    // ───────────────────────── Overview 工作台 ─────────────────────────
    // 一屏展示所有 worktree 的未提交改动概况(指挥中心)。
    pub(crate) fn render_overview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, accent, primary) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.accent,
            theme.primary,
        );
        let (danger, warn) = (super::tokens::danger(), super::tokens::warn());
        let t = &crate::i18n::t().overview;
        let ws = self.workspace.read(cx);
        let active = ws.active_worktree;
        let loading = ws.loading;
        let wt_total = ws.worktrees.len();

        // 每个 worktree 一行要用的全部信息(先算好,结束对 workspace 的借用)
        let rows: Vec<WtRow> = ws
            .worktrees
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let (phase, _) = self.wt_agent(&w.path, cx);
                let agent = phase.map(|phase| {
                    let hook = ws.agent_of(&w.path).map(|(_, st)| st);
                    // 「答完了,在等你」只是轮到你说话,不是卡住:不用红色(见 tokens)
                    let your_turn = phase == gtree_core::AgentPhase::Waiting
                        && hook.is_some_and(|st| st.detail == "Claude is waiting for your input");
                    // 空闲时 detail 为空,退回最近一次 prompt —— 仍能回答「这里的 AI 最近在忙什么」。
                    // 没有 hook 上报时用终端标题里的话题
                    let raw = match hook {
                        _ if your_turn => t.your_turn.to_string(),
                        Some(st) if !st.detail.is_empty() => crate::i18n::agent_detail(&st.detail),
                        Some(st) if !st.prompt.is_empty() => st.prompt.clone(),
                        _ => self.ai_terminal_topic(&w.path, cx),
                    };
                    (phase, clip(&raw, 48), your_turn)
                });
                WtRow {
                    i,
                    name: w.name.clone(),
                    branch: w.branch.clone(),
                    changes: w.change_count,
                    is_main: w.is_main,
                    is_locked: w.is_locked,
                    is_active: i == active,
                    path: w.path.clone(),
                    ahead: w.ahead,
                    behind: w.behind,
                    merged: !w.is_main && is_branch_merged(&ws.merged_refs, &w.branch),
                    detached: w.is_detached,
                    head: w.head.clone(),
                    pending: ws.pending.get(i).and_then(|p| p.as_ref().map(pending_banner_info)),
                    agent,
                    same: same_files_of(&ws.overlaps, &w.name),
                    ai_temp: w.is_ai_temp(),
                }
            })
            .collect();

        // AI 工具临时建的 worktree 默认不出现(选中的那个除外),列表底部一行「另有 N 个 · 显示」
        let temp_open = self.ai_temp_open;
        let temp_total = rows.iter().filter(|r| r.ai_temp).count();
        let temp_hidden = rows.iter().filter(|r| r.ai_temp && !r.is_active).count();
        let rows: Vec<WtRow> = rows.into_iter().filter(|r| temp_open || !r.ai_temp || r.is_active).collect();

        // 按紧急度分组:需要你 → 其他(在干活的、有改动的在前)→ 干净又空闲的折起来
        let (mut needs, rest): (Vec<WtRow>, Vec<WtRow>) = rows.into_iter().partition(WtRow::needs_you);
        needs.sort_by_key(|r| r.urgency());
        let (mut others, quiet): (Vec<WtRow>, Vec<WtRow>) = rest.into_iter().partition(|r| !r.is_quiet());
        others.sort_by_key(|r| r.activity());
        // 卡住等你(授权 / 出错 / 冲突,红色)和只是轮到你说话(中性色)分开数
        let waiting_n = needs
            .iter()
            .filter(|r| r.pending.is_some() || r.agent.as_ref().is_some_and(|a| a.0.needs_attention() && !a.2))
            .count();
        let turn_n = needs.iter().filter(|r| r.pending.is_none() && r.agent.as_ref().is_some_and(|a| a.2)).count();
        let same_n = needs.iter().chain(&others).filter(|r| r.same.is_some()).count();
        let dirty_n = needs.iter().chain(&others).filter(|r| r.changes > 0).count();
        // 调试版截图验收用:GTREE_DEBUG_QUIET_OPEN=1 让折起来的那组展开
        let quiet_open = self.ov_quiet_open
            || (cfg!(debug_assertions) && std::env::var_os("GTREE_DEBUG_QUIET_OPEN").is_some());
        let quiet_n = quiet.len();

        // 有人点了行内的「同改」才展开文件清单(带对比 / 标记优先)
        let overlap_list = self.render_overlap_banner(None, cx);
        // Claude Code 集成没装 / 需要更新时的提示条(可关)
        let claude_hint = super::claude_section::render_hint(cx);
        // 右侧改动面板先构建(下方列表的闭包会拿走 cx)

        // 顶部:总数 + 三个计数(只列不为零的)。计数用文字 + 语义色,不加底色
        let counter = |icon: Option<&'static str>, text: String, color: Hsla| {
            h_flex()
                .flex_none()
                .gap_1p5()
                .items_center()
                .text_sm()
                .text_color(color)
                .child(match icon {
                    Some(icon) => licon(icon).size_3p5().flex_none().into_any_element(),
                    // 未提交:和行里一样的小圆点
                    None => div().flex_none().size(px(6.)).rounded_full().bg(color).into_any_element(),
                })
                .child(text)
        };
        // 计数放不下时按整项折行(每项 flex_none),不截半个
        let header = h_flex()
            .w_full()
            .px_4()
            .py_3()
            .gap_x_4()
            .gap_y_1()
            .flex_wrap()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(div().flex_none().text_color(fg).font_weight(FontWeight::MEDIUM).child(if wt_total == 0 && loading {
                crate::i18n::t().overview.reading_repo.to_string()
            } else {
                (t.worktree_count)(wt_total)
            }))
            .when(waiting_n > 0, |d| d.child(counter(Some("bell-ring"), (t.count_waiting)(waiting_n), danger)))
            .when(turn_n > 0, |d| d.child(counter(Some("message-square-text"), (t.count_your_turn)(turn_n), fg)))
            .when(same_n > 0, |d| d.child(counter(Some("triangle-alert"), (t.count_same_files)(same_n), warn)))
            .when(dirty_n > 0, |d| d.child(counter(None, (t.count_dirty)(dirty_n), warn)));

        // 分组标题:「需要你 2」。flex_none:不然列表一长就被压扁、被下一行盖住
        let group_title = |label: &'static str, n: usize, first: bool| {
            div()
                .flex_none()
                .h(px(24.))
                .px_3()
                .when(!first, |d| d.mt_3())
                .mt_1()
                .flex()
                .items_center()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted)
                .child(format!("{label} {n}"))
        };

        let mut list = v_flex()
            .id("overview-list")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .px_2()
            .gap_0p5()
            .pb_3();
        // 第一次打开、worktree 还没读出来:几行骨架
        if wt_total == 0 && loading {
            list = list.child(div().p_2().child(skeleton_list(6, 36., false, false)));
        }
        let has_needs = !needs.is_empty();
        if has_needs {
            list = list.child(group_title(t.group_needs_you, needs.len(), true));
            list = list.children(needs.into_iter().map(|r| self.render_wt_row(r, wt_total, cx)));
        }
        if !others.is_empty() || quiet_n > 0 {
            list = list.child(group_title(t.group_others, others.len() + quiet_n, !has_needs));
        }
        list = list.children(others.into_iter().map(|r| self.render_wt_row(r, wt_total, cx)));
        if quiet_open {
            list = list.children(quiet.into_iter().map(|r| self.render_wt_row(r, wt_total, cx)));
        }
        let small_link = |id: &'static str, text: String| {
            div()
                .id(id)
                .flex_none()
                .h(px(28.))
                .px_3()
                .flex()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .text_xs()
                .text_color(muted)
                .hover(move |s| s.bg(accent))
                .child(text)
        };
        if quiet_n > 0 {
            list = list.child(
                small_link("ov-quiet", if quiet_open { t.fold.to_string() } else { (t.folded)(quiet_n) })
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        this.ov_quiet_open = !quiet_open;
                        cx.notify();
                    })),
            );
        }
        if temp_total > 0 && (temp_open || temp_hidden > 0) {
            list = list.child(
                small_link(
                    "ov-ai-temp",
                    if temp_open { t.ai_temp_hide.to_string() } else { (t.ai_temp_show)(temp_hidden) },
                )
                .on_click(cx.listener(move |this, _, _w, cx| {
                    this.ai_temp_open = !temp_open;
                    let to = this.ai_temp_open;
                    this.slide_to(|t| &mut t.ai_temp_reveal.slide, to, cx);
                })),
            );
        }
        let _ = primary;

        v_flex()
            .size_full()
            .child(header)
            .children(claude_hint)
            .children(overlap_list)
            .child(
                h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    // 未提交改动(暂存 / 提交)挪到右面板的「改动」标签了(方案 D 第 2 步)
                    .child(list),
            )
    }

    /// 工作台的一行,两行字(设计验收过的规格,见 docs/ui.md「工作台」):
    /// ```text
    /// feat/discover-web-vitals-20261012            轮到你了   ← 分支(主文字)······ 状态词(最多一个)
    /// feat-feed                       2 处未提交  ↑1 ↓113    ← worktree 名(先截)·· 事实(永不截)
    /// ```
    /// 一行里只有一段文字伸缩(`flex_1().min_w_0()`),另一段一律 `flex_none` —— 两段都能缩时
    /// GPUI 会画出某次窄试探的「…」(CLAUDE.md「截断文字」)。agent 在做什么不进列表,悬停状态词看。
    /// 悬停操作叠在第二行右端(`absolute`),不占布局、不出行框。
    fn render_wt_row(&self, r: WtRow, wt_count: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, accent, primary, bg) =
            (theme.foreground, theme.muted_foreground, theme.accent, theme.primary, theme.background);
        let (danger, warn) = (super::tokens::danger(), super::tokens::warn());
        let ai = super::tokens::ai();
        let t = &crate::i18n::t().overview;
        let i = r.i;
        let group: SharedString = format!("wt-row-{i}").into();
        let code_path = r.path.clone();
        let is_active = r.is_active;
        // 悬停底色:比选中浅一级。算成不透明的 —— 悬停按钮组要用同一个底色盖住下面的字,
        // 半透明的话会透出字来,还会和行的底色叠出一块更深的
        let hover_bg = bg.blend(accent.opacity(0.45));
        let hovered = debug_hover(&r.name);

        // ── 第一行右端的状态词:同时最多一个 ──
        let status: Option<(&'static str, Hsla)> = if r.pending.is_some() {
            Some((t.st_conflict, danger))
        } else {
            match &r.agent {
                Some((_, _, true)) => Some((t.your_turn, fg)),
                Some((gtree_core::AgentPhase::Error, _, _)) => Some((t.st_error, danger)),
                Some((p, _, _)) if p.needs_attention() => Some((t.st_waiting, danger)),
                Some((p, _, _)) if p.is_busy() => Some((t.st_busy, ai)),
                _ => None,
            }
        };
        // agent 在做什么:只放在状态词的悬停提示里
        let doing = r.agent.as_ref().map(|a| a.1.clone()).filter(|d| !d.is_empty());
        let status_el = status.map(|(word, color)| {
            let tip = doing.clone();
            div()
                .id(("ov-status", i))
                .flex_none()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(word)
                .when_some(tip, |d, tip| d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
        });

        // 游离 HEAD:不显示 git 的「(b388d78)」,说人话
        let branch_full = if r.detached { (t.detached_tip)(&r.head) } else { r.branch.clone() };
        // 同一段文字(同字号、同基线),只是都用灰色;拆成两段不同字号的会上下错开
        let branch_text: AnyElement = if r.detached {
            div().text_color(muted).child(format!("{}  {}", t.no_branch, r.head)).into_any_element()
        } else {
            div().child(r.branch.clone()).into_any_element()
        };
        let line1 = h_flex()
            .w_full()
            .h(px(20.))
            .gap_3()
            .items_center()
            .child(
                div()
                    .id(("ov-branch", i))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    // 已合并:分支名也灰下去
                    .text_color(if r.merged { muted } else { fg })
                    .child(branch_text)
                    .tooltip(move |window, cx| Tooltip::new(branch_full.clone()).build(window, cx)),
            )
            .children(status_el);

        // ── 第二行:worktree 名(先截)+ 事实(永不截)──
        let mut facts = h_flex().flex_none().gap_3().items_center().text_xs();
        if let Some((who, more, files)) = &r.same {
            let tip = (t.same_files)(who, *more, *files);
            facts = facts.child(
                div()
                    .id(("ov-same", i))
                    .flex_none()
                    .text_color(warn)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child((t.same_files_short)(*files))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(|this, _, _w, cx| {
                        cx.stop_propagation();
                        this.overlap_expanded = !this.overlap_expanded;
                        let open = this.overlap_expanded;
                        this.slide_to(|t| &mut t.overlap_reveal.slide, open, cx);
                    })),
            );
        }
        if r.changes > 0 {
            facts = facts.child(div().flex_none().text_color(warn).child((t.changes_n)(r.changes as usize)));
        }
        if r.merged {
            facts = facts.child(div().flex_none().text_color(muted).child(t.merged_cleanup));
        }
        if r.ahead > 0 || r.behind > 0 {
            let mut s = String::new();
            if r.ahead > 0 {
                s.push_str(&format!("↑{}", r.ahead));
            }
            if r.behind > 0 {
                if !s.is_empty() {
                    s.push(' ');
                }
                s.push_str(&format!("↓{}", r.behind));
            }
            let tip = [
                (r.ahead > 0).then(|| (t.unpushed)(r.ahead as usize)),
                (r.behind > 0).then(|| (t.to_pull)(r.behind as usize)),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            facts = facts.child(
                div()
                    .id(("ov-sync", i))
                    .flex_none()
                    .text_color(muted)
                    .child(s)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
            );
        }
        let line2 = h_flex()
            .w_full()
            .h(px(18.))
            .gap_3()
            .items_center()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .items_center()
                    .when(r.is_locked, |d| d.child(licon("lock").size_3().flex_none().text_color(muted)))
                    // 只有名字能缩;「· 主工作区」单独一段不缩 —— 拼在一起截会截成「主工…」
                    // 名字不撑满(flex_initial:不长、能缩),标记才能紧跟在名字后面;
                    // 只有它一段能缩,不会两段都缩成「…」(CLAUDE.md「截断文字」)
                    .child(div().flex_initial().min_w_0().truncate().text_xs().text_color(muted).child(r.name.clone()))
                    .when(r.is_main, |d| {
                        d.child(div().flex_none().text_xs().text_color(muted).child(format!("· {}", t.main_tag)))
                    }),
            )
            // 悬停时事实组让位给操作按钮(只是看不见,位置还占着,布局不动)。
            // 不让按钮直接盖在上面:盖住半截字(「1 处未」)看着像坏了
            .child(
                facts
                    .when(hovered, |d| d.invisible())
                    .group_hover(group.clone(), |s| s.invisible()),
            );

        let action = |id: (&'static str, usize), icon: &'static str, tip: &'static str| {
            div()
                .id(id)
                .flex_none()
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .text_color(muted)
                .cursor_pointer()
                .hover(move |s| s.bg(accent).text_color(fg))
                .child(licon(icon).size_3p5())
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        };
        // 悬停才出现的操作:叠在第二行右端,盖住事实组(底色同行的底色),不占布局、不出行框
        let row_bg = if is_active { accent } else { hover_bg };
        let actions = h_flex()
            .absolute()
            .right(px(8.))
            .bottom(px(4.))
            .pl_3()
            .gap_0p5()
            .rounded_md()
            .bg(row_bg)
            // 调试版截图验收用:GTREE_DEBUG_HOVER=<worktree 名> 让那一行按悬停的样子画(截图拍不到悬停)
            .when(!hovered, |d| d.invisible())
            .group_hover(group.clone(), |s| s.visible())
            .child(action(("ov-mr", i), "git-pull-request", t.open_mr).on_click(cx.listener(
                move |this, _ev: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.create_mr_flow(i, String::new(), window, cx);
                },
            )))
            .child(action(("ov-code", i), "code-xml", t.open_in_editor).on_click(move |_ev, _w, cx| {
                cx.stop_propagation();
                open_in_editor(&code_path);
            }))
            // 这个 worktree 在 gtree 里的内嵌终端(AI tab,里面跑着 claude)
            .child(action(("ov-term", i), "terminal", t.terminal).on_click(cx.listener(
                move |this, _ev: &ClickEvent, _window, cx| {
                    cx.stop_propagation();
                    this.workspace.update(cx, |ws, cx| ws.switch_worktree(i, cx));
                    this.select_history(None, false, cx);
                    this.active_tab = ActiveTab::Chat;
                    this.ai_focus_pending = true;
                    cx.notify();
                },
            )));

        let row = v_flex()
            .id(("ov-row", i))
            .group(group)
            .relative()
            .overflow_hidden()
            .w_full()
            .h(px(56.))
            .flex_none()
            .px_3()
            .py_2()
            .gap_0p5()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .when(is_active, |d| d.bg(accent))
            .when(!is_active, |d| d.hover(move |s| s.bg(hover_bg)))
            .when(!is_active && hovered, |d| d.bg(hover_bg))
            // 当前选中的:行内左边一道主色竖条
            .when(is_active, |d| {
                d.child(div().absolute().left_0().top(px(8.)).bottom(px(8.)).w(px(2.)).rounded_full().bg(primary))
            })
            .child(line1)
            .child(line2)
            .child(actions)
            .on_click(cx.listener(move |this, ev: &ClickEvent, _window, cx| {
                this.workspace.update(cx, |ws, cx| ws.switch_worktree(i, cx));
                // 双击:直接进入 Graph 并定位到该 worktree 分支
                // 走 set_tab:「上次看线的那一页」、改动停在哪一段、下次打开回到哪页都要记上
                if ev.click_count() >= 2 {
                    this.set_tab(ActiveTab::Graph, cx);
                    this.graph_locate_head.set(true);
                }
                cx.notify();
            }));
        let is_main = r.is_main;

        v_flex()
            .w_full()
            .flex_none()
            .child(row)
            .when_some(r.pending, |d, (text, abort_op, cont_op, has_conflicts)| {
                d.child(self.render_pending_bar(i, text, abort_op, cont_op, has_conflicts, cx))
            })
            // 右键菜单:Git 操作(侧栏 worktree 行用同一份,见 `wt_git_menu`)
            .context_menu(move |menu, window, cx| wt_git_menu(menu, i, wt_count, is_main, window, cx))
            .into_any_element()
    }

    /// 行下面的进行中冲突条(merge / rebase / cherry-pick):说明 + 中止 / 继续。
    fn render_pending_bar(
        &self,
        i: usize,
        text: String,
        abort_op: GitOp,
        cont_op: GitOp,
        has_conflicts: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let danger = super::tokens::danger();
        let s = &crate::i18n::t().status;
        let btn = |id: (&'static str, usize), icon: &'static str, label: &'static str| {
            h_flex()
                .id(id)
                .flex_none()
                .px_2()
                .py_0p5()
                .gap_1()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(danger.opacity(0.4))
                .text_xs()
                .text_color(danger)
                .cursor_pointer()
                .hover(move |st| st.bg(super::tokens::tint(danger)))
                .child(licon(icon).size_3().flex_none())
                .child(label)
        };
        h_flex()
            .mx_2()
            .mb_2()
            .px_2()
            .py_1()
            .gap_2()
            .items_center()
            .rounded_md()
            .bg(super::tokens::tint(danger))
            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(danger).child(text))
            .child(btn(("ov-pending-abort", i), "x", s.abort).on_click(cx.listener(move |this, _ev, window, cx| {
                cx.stop_propagation();
                this.request_git_op(i, abort_op, String::new(), None, window, cx);
            })))
            // 有冲突时的次级「继续」:在编辑器解决完直接点,自动 add -A;若实际未解决,git 会拒绝并 toast 报错
            .when(has_conflicts, |row| {
                row.child(btn(("ov-pending-cont2", i), "check", s.resolved_continue).on_click(cx.listener(
                    move |this, _ev, window, cx| {
                        cx.stop_propagation();
                        this.request_git_op(i, cont_op, String::new(), None, window, cx);
                    },
                )))
            })
            .child(
                btn(
                    ("ov-pending-cont", i),
                    if has_conflicts { "code-xml" } else { "check" },
                    if has_conflicts { s.open_editor_to_resolve } else { s.continue_ },
                )
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    cx.stop_propagation();
                    if has_conflicts {
                        // 有冲突:在编辑器中打开该 worktree 解决
                        if let Some(p) = this.workspace.read(cx).worktrees.get(i).map(|w| w.path.clone()) {
                            open_in_editor(&p);
                        }
                    } else {
                        this.request_git_op(i, cont_op, String::new(), None, window, cx);
                    }
                })),
            )
            .into_any_element()
    }

    // ───────────────────────── 工作台改动面板(stage / unstage / 部分提交)──────
    /// active worktree 的工作区状态列表:复选框式 stage/unstage(行点击切换),
    /// 底部提交信息输入 + 「提交已暂存」。行等高,uniform_list 虚拟滚动。
    /// 当前 worktree 的未提交改动:暂存 / 取消 / 丢弃 / 提交。放在右面板的「改动」标签里(`render_file_panel`)。
    pub(crate) fn render_changes_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, border, accent, primary, secondary) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.accent,
            theme.primary,
            theme.secondary,
        );
        let primary_fg = theme.primary_foreground;
        let (add_c, mod_c) = (super::tokens::ok(), super::tokens::warn());
        let ws = self.workspace.read(cx);
        let active = ws.active_worktree;
        let loading = ws.status_loading;
        // 第一次打开、还没读出任何 worktree:骨架,别说「工作区干净」
        let first_load = ws.loading && ws.worktrees.is_empty();
        // 拆「暂存区 / 更改」两块(部分暂存的文件两块各出现一次);单 uniform_list 用
        // 「区头行 + 文件行」交错渲染(行等高 26px,保留虚拟滚动)。
        // 每组只显示自己那一边的状态码(同 VS Code):部分暂存的文件两组各一行,以前两组都写「MM」,
        // 20px 宽的格子放不下、折成上下两个 M
        let code_of = |e: &gtree_core::git_ops::StatusEntry, staged: bool| -> String {
            if e.untracked {
                // 未跟踪 = 新增文件,用 git 的 A(Added)字形,而非原始 porcelain 的 ??
                "A".to_string()
            } else if e.conflicted {
                "UU".to_string()
            } else {
                (if staged { e.index } else { e.worktree }).to_string()
            }
        };
        let staged_count = ws.status_entries.iter().filter(|e| e.staged()).count();
        let unstaged_count = ws.status_entries.iter().filter(|e| e.unstaged()).count();
        let mut items: Vec<StItem> = Vec::new();
        if staged_count > 0 {
            items.push(StItem::Header { staged: true, count: staged_count });
            for e in ws.status_entries.iter().filter(|e| e.staged()) {
                items.push(StItem::File { path: e.path.clone(), code: code_of(e, true), in_staged: true });
            }
        }
        if unstaged_count > 0 {
            items.push(StItem::Header { staged: false, count: unstaged_count });
            for e in ws.status_entries.iter().filter(|e| e.unstaged()) {
                items.push(StItem::File { path: e.path.clone(), code: code_of(e, false), in_staged: false });
            }
        }
        let total = ws.status_entries.len();
        let row_total = items.len();
        let header_bg = secondary;
        let msg = self.commit_msg_input.read(cx).value().trim().to_string();
        // 这条线有 git 操作在跑(按 worktree 记):提交按钮禁用;跑的就是提交时原地转圈 +「正在提交…」
        let busy_op = ws.worktrees.get(active).and_then(|w| self.git_busy.get(&w.path)).copied();
        let committing = busy_op == Some(GitOp::CommitStaged);
        let can_commit = staged_count > 0 && !msg.is_empty() && busy_op.is_none();
        let ov = &crate::i18n::t().overview;
        // 小标题(和下半「AI 每一轮」同一种):11px 半粗灰
        let heading = |text: &'static str| div().flex_none().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(muted).child(text);
        // 工作区干净:只留一行小标题,高度全给下面的「AI 每一轮」(以前是半个面板的空白 + 一个 ✓)
        if row_total == 0 && !first_load {
            return h_flex()
                .w_full()
                .h(px(SECTION_H))
                .px_3()
                .gap_2()
                .items_center()
                .child(heading(ov.changes_heading))
                .child(div().flex_1())
                .child(div().text_xs().text_color(muted).child(if loading { ov.refreshing } else { ov.clean_short }))
                .into_any_element();
        }

        let small_btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_2()
                .py_0p5()
                .rounded_md()
                .border_1()
                .border_color(border)
                .text_xs()
                .text_color(fg)
                .cursor_pointer()
                .hover(move |s| s.bg(accent))
                .child(label)
        };

        // 按内容定高(外面限最多占面板 55%):头部、提交区不缩,文件列表按行数给高度、放不下时缩、在里面滚
        v_flex()
            .w_full()
            .min_h_0()
            .child(
                // 头部:标题独占一行,按钮另起一行。挤在同一行时英文 / 日文标题会被压成「Change…」「変…」
                // (面板窄,按钮又有三个),固定两行比「塞不下再折行」稳定,位置也不飘
                v_flex()
                    .w_full()
                    .px_3()
                    .py_2()
                    .gap_1p5()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(20.))
                            .gap_1p5()
                            .items_center()
                            .child(heading(ov.changes_heading))
                            .child(div().text_xs().text_color(muted).child(format!("{total}")))
                            .child(div().flex_1())
                            // 「全部丢弃」收进「⋯」:红字常驻太扎眼,红色只留给「需要你」的时候(仍走二次确认)
                            .child({
                                use gpui_component::button::{Button, ButtonVariants};
                                use gpui_component::menu::{DropdownMenu, PopupMenuItem};
                                use gpui_component::Sizable;
                                let view = cx.entity();
                                Button::new("st-more")
                                    .ghost()
                                    .xsmall()
                                    .icon(licon("ellipsis"))
                                    .tooltip(ov.more_actions)
                                    .dropdown_menu(move |menu, _w, _cx| {
                                        let v = view.clone();
                                        menu.item(PopupMenuItem::new(crate::i18n::t().overview.discard_all).icon(licon("trash-2")).on_click(
                                            move |_, window, cx| {
                                                v.update(cx, |this, cx| this.request_git_op(active, GitOp::Discard, String::new(), None, window, cx));
                                            },
                                        ))
                                    })
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(small_btn("st-stage-all", crate::i18n::t().overview.stage_all).flex_none().on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.workspace.update(cx, |ws, cx| ws.stage_all(true, cx));
                                },
                            )))
                            .child(small_btn("st-unstage-all", crate::i18n::t().overview.unstage_all).flex_none().on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.workspace.update(cx, |ws, cx| ws.stage_all(false, cx));
                                },
                            )))
                    ),
            )
            .child(
                // 文件列表(uniform_list 虚拟滚动,行等高 26px)。高度按行数自己算(虚拟列表不会自己撑高)
                div()
                    .relative()
                    .h(px(row_total.max(1) as f32 * 26. + 8.))
                    .flex_shrink(1.)
                    // 放不下时缩,但至少留 3 行:别让变高的提交信息框把文件全挤没
                    .min_h(px(row_total.clamp(1, 3) as f32 * 26. + 8.))
                    .child(
                    if row_total == 0 && first_load {
                        div().px_3().pt_2().child(skeleton_list(6, 26., false, false)).into_any_element()
                    } else if row_total == 0 {
                        v_flex()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .text_xs()
                            .text_color(muted)
                            .child(licon("check").size_4().flex_none())
                            .child(if loading { crate::i18n::t().overview.refreshing } else { crate::i18n::t().overview.working_tree_clean })
                            .into_any_element()
                    } else {
                        uniform_list("status-files", row_total, {
                            let view = cx.entity();
                            // 文件行能拖进主区域打开(落点见 views/panes.rs)
                            let drag_wt = self.workspace.read(cx).active_worktree_info().map(|w| w.path.clone()).unwrap_or_default();
                            move |range, _window, _cx| {
                                let view = view.clone();
                                range
                                    .map(|i| match &items[i] {
                                        // ── 区头:暂存区 / 更改 ──
                                        StItem::Header { staged, count } => {
                                            let label = if *staged { crate::i18n::t().overview.staged } else { crate::i18n::t().overview.changes };
                                            h_flex()
                                                .id(("st-sec", i))
                                                .w_full()
                                                .h(px(26.))
                                                .px_2()
                                                .gap_1()
                                                .items_center()
                                                .bg(header_bg)
                                                .child(
                                                    licon(if *staged { "check" } else { "pencil-line" })
                                                        .size_3()
                                                        .text_color(muted)
                                                        .flex_none(),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(fg)
                                                        .child(format!("{label} ({count})")),
                                                )
                                                .into_any_element()
                                        }
                                        // ── 文件行 ──
                                        StItem::File { path, code, in_staged } => {
                                            let path = path.clone();
                                            let code = code.clone();
                                            let in_staged = *in_staged;
                                            let (dir, file) = split_path(&path);
                                            // 新增(未跟踪 A / 已暂存的 A_)= 绿;冲突 UU = 红;其余(改动)= 黄
                                            let code_color: Hsla = if code.trim() == "A" {
                                                add_c
                                            } else if code == "UU" {
                                                super::tokens::danger()
                                            } else {
                                                mod_c
                                            };
                                            let p_click = path.clone();
                                            let view_row = view.clone();
                                            let mut row = h_flex()
                                                .id(("st-file", i))
                                                .on_drag(
                                                    super::panes::FileRowDrag { wt: drag_wt.clone(), rel: path.clone() },
                                                    |d, _, _, cx| cx.new(|_| d.clone()),
                                                )
                                                .w_full()
                                                .h(px(26.))
                                                .pl_4()
                                                .pr_2()
                                                .gap_2()
                                                .items_center()
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(accent))
                                                .child(
                                                    div()
                                                        .w(px(20.))
                                                        .flex_none()
                                                        .text_xs()
                                                        .text_color(code_color)
                                                        .child(code),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_xs()
                                                        .text_color(fg)
                                                        .truncate()
                                                        .child(file),
                                                )
                                                .when(!dir.is_empty(), |row| {
                                                    row.child(
                                                        // 目录是次要的:右面板窄,先截它、文件名尽量完整
                                                        div()
                                                            .max_w(px(80.))
                                                            .flex_none()
                                                            .text_xs()
                                                            .text_color(muted)
                                                            .truncate()
                                                            .child(dir),
                                                    )
                                                });
                                            // 更改区:暂存(+) + 丢弃(橡皮擦);暂存区:取消暂存(−)
                                            if in_staged {
                                                let p2 = path.clone();
                                                let v2 = view.clone();
                                                row = row.child(
                                                    div()
                                                        .id(("st-unstage", i))
                                                        .flex_none()
                                                        .px_1()
                                                        .rounded_sm()
                                                        .text_color(muted)
                                                        .cursor_pointer()
                                                        .hover(|s| s.text_color(super::tokens::warn()))
                                                        .child(licon("minus").size_3().flex_none())
                                                        .on_click(move |_ev, _w, cx| {
                                                            cx.stop_propagation();
                                                            let p2 = p2.clone();
                                                            v2.update(cx, |this, cx| {
                                                                this.workspace.update(cx, |ws, cx| {
                                                                    ws.toggle_stage(p2, false, cx);
                                                                });
                                                            });
                                                        }),
                                                );
                                            } else {
                                                let p2 = path.clone();
                                                let v2 = view.clone();
                                                let p3 = path.clone();
                                                let v3 = view.clone();
                                                row = row
                                                    .child(
                                                        div()
                                                            .id(("st-stage", i))
                                                            .flex_none()
                                                            .px_1()
                                                            .rounded_sm()
                                                            .text_color(muted)
                                                            .cursor_pointer()
                                                            .hover(|s| s.text_color(super::tokens::ok()))
                                                            .child(licon("plus").size_3().flex_none())
                                                            .on_click(move |_ev, _w, cx| {
                                                                cx.stop_propagation();
                                                                let p2 = p2.clone();
                                                                v2.update(cx, |this, cx| {
                                                                    this.workspace.update(cx, |ws, cx| {
                                                                        ws.toggle_stage(p2, true, cx);
                                                                    });
                                                                });
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(("st-discard", i))
                                                            .flex_none()
                                                            .px_1()
                                                            .rounded_sm()
                                                            .text_color(muted)
                                                            .cursor_pointer()
                                                            .hover(|s| s.text_color(super::tokens::danger()))
                                                            .child(licon("eraser").size_3().flex_none())
                                                            .on_click(move |_ev, window, cx| {
                                                                cx.stop_propagation();
                                                                let p3 = p3.clone();
                                                                v3.update(cx, |this, cx| {
                                                                    this.request_git_op(active, GitOp::DiscardFile, p3, None, window, cx);
                                                                });
                                                            }),
                                                    );
                                            }
                                            // 整行点击:在主区域看这个文件的 diff(同 VS Code 源代码管理);暂存 / 取消只走行尾的 + / −。
                                            // 以前整行点击是暂存 / 取消,用户想看改动一点就把文件暂存了(用户报过)
                                            // 「暂存区」里点的选已暂存那份,「更改」里点的选未暂存那份(部分暂存的文件 diff 里两份都有)
                                            row.on_click(move |_ev, _window, cx| {
                                                let side = in_staged.then_some(gtree_core::DiffSide::Staged);
                                                let key = gtree_core::diff::diff_key(&p_click, side);
                                                view_row.update(cx, |this, cx| this.open_changes(Some(key), cx));
                                            })
                                            .into_any_element()
                                        }
                                    })
                                    .collect()
                            }
                        })
                        .track_scroll(&self.status_scroll)
                        .size_full()
                        .into_any_element()
                    },
                )
                .vertical_scrollbar(&self.status_scroll),
            )
            .child(
                // 底部:提交信息 + 提交已暂存
                v_flex()
                    .w_full()
                    .p_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(border)
                    .child(gpui_component::input::Textarea::new(&self.commit_msg_input))
                    .child(
                        h_flex()
                            .id("st-commit")
                            .w_full()
                            .py_1()
                            .gap_1p5()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .text_sm()
                            .when(can_commit, |b| {
                                b.bg(primary)
                                    .text_color(primary_fg)
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.9))
                            })
                            .when(!can_commit, |b| b.bg(secondary).text_color(muted))
                            .when(!committing, |b| b.child(licon("git-commit-horizontal").size_3p5().flex_none()))
                            .when(committing, |b| b.child(super::common::animated_icon("st-commit-spin", "loader-circle", muted)))
                            .child(if committing {
                                crate::i18n::t().overview.committing.to_string()
                            } else {
                                (crate::i18n::t().overview.commit_staged)(staged_count)
                            })
                            .on_click(cx.listener(move |this, _ev, window, cx| {
                                let msg = this
                                    .commit_msg_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .to_string();
                                if msg.is_empty() {
                                    return;
                                }
                                let staged = this
                                    .workspace
                                    .read(cx)
                                    .status_entries
                                    .iter()
                                    .any(|e| e.staged());
                                if !staged {
                                    return;
                                }
                                this.run_git_op(
                                    active,
                                    GitOp::CommitStaged,
                                    msg,
                                    None,
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
            .into_any_element()
    }

    /// 同时在改的文件清单:点行内「与 X 同改 N 个文件」才展开,再点或点「收起」关掉。
    /// 只列**至少一边还没提交**的(两边都已提交的不在工作台出现,见 [`same_files_of`])。
    /// ≤20 条,数据量小,普通 children;超出截断显示 +N。
    /// `only`:只列和这条 worktree(按名字)有关的(开始页用;工作台列全部)。
    pub(crate) fn render_overlap_banner(&self, only: Option<&str>, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.overlap_reveal.hidden() {
            return None;
        }
        let theme = cx.theme();
        let (fg, muted, border) = (theme.foreground, theme.muted_foreground, theme.border);
        let warn = super::tokens::warn();
        let warn_bg = super::tokens::tint(warn);
        let danger = super::tokens::danger();
        let danger_bg = super::tokens::tint(danger);
        let mono = theme.mono_font_family.clone();

        // 先把渲染所需数据克隆出来,结束对 workspace 的借用(后面要用 cx.listener)
        let (rows, total) = {
            let ws = self.workspace.read(cx);
            let risky: Vec<_> = ws
                .overlaps
                .iter()
                .filter(|e| e.kind != gtree_core::OverlapKind::CommittedCommitted)
                .filter(|e| only.is_none_or(|name| e.parties.iter().any(|p| p.worktree == name)))
                .cloned()
                .collect();
            if risky.is_empty() {
                return None;
            }
            let total = risky.len();
            (risky.into_iter().take(20).collect::<Vec<_>>(), total)
        };
        let expanded = true;
        let hidden = total.saturating_sub(rows.len());

        // 头部:标题 + 收起
        let header = h_flex()
            .id("overlap-banner-head")
            .w_full()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .cursor_pointer()
            .child(licon("triangle-alert").size_4().text_color(warn).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(fg)
                    .child((crate::i18n::t().overview.same_files_title)(total)),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(crate::i18n::t().overview.collapse)
                    .child(licon("chevron-up").size_3().flex_none()),
            )
            .on_click(cx.listener(|this, _, _window, cx| {
                this.overlap_expanded = false;
                this.slide_to(|t| &mut t.overlap_reveal.slide, false, cx);
            }));

        let mut banner = v_flex()
            .w_full()
            .flex_none()
            .bg(warn_bg)
            .border_b_1()
            .border_color(border)
            .child(header);

        if expanded {
            for (ri, e) in rows.iter().enumerate() {
                let kind = e.kind;
                let (kc, kbg) = match kind {
                    gtree_core::OverlapKind::DirtyDirty => (danger, danger_bg),
                    gtree_core::OverlapKind::DirtyCommitted => (warn, warn_bg),
                    gtree_core::OverlapKind::CommittedCommitted => (muted, theme.secondary.into()),
                };

                // 参与方 chips:`name·未提交` / `name·已提交`
                let parties = e.parties.clone();
                // 两行:上面「类型 · 文件路径 · 对比」,下面参与方。参与方放同一行的话,
                // 开始页只有 560 宽,英文的「xxx·uncommitted」会把路径挤成 0 宽
                let mut row = h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    // 类型 chip
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(kbg)
                            .text_xs()
                            .text_color(kc)
                            .flex_none()
                            .child(crate::i18n::t().overview.overlap_kind(kind)),
                    )
                    // 文件路径
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(fg)
                            .child(e.path.clone()),
                    );

                // 参与方:哪条线、改了还是已提交(谁先改由 agent 之间自己商量,不再手动标「优先」)
                let mut who = h_flex().w_full().flex_wrap().gap_1();
                for p in parties.iter() {
                    let side_label = match p.side {
                        gtree_core::OverlapSide::Dirty => crate::i18n::t().overview.side_dirty,
                        gtree_core::OverlapSide::Committed => crate::i18n::t().overview.side_committed,
                    };
                    who = who.child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_md()
                            .bg(theme.secondary)
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{}·{side_label}", p.worktree)),
                    );
                }

                // 查看对比 → Diff tab
                let entry = e.clone();
                row = row.child(
                    h_flex()
                        .id(("ovlp-cmp", ri))
                        .px_2()
                        .py_0p5()
                        .gap_1()
                        .items_center()
                        .rounded_md()
                        .text_xs()
                        .text_color(fg)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.accent))
                        .child(licon("git-compare").size_3().flex_none())
                        .child(crate::i18n::t().overview.compare)
                        .on_click(cx.listener(move |this, _, _window, cx| {
                            cx.stop_propagation();
                            this.open_overlap_diff(entry.clone(), cx);
                        })),
                );

                banner = banner.child(
                    v_flex()
                        .w_full()
                        .px_4()
                        .py_1p5()
                        .gap_1()
                        .border_t_1()
                        .border_color(border)
                        .child(row)
                        .child(who),
                );

            }

            if hidden > 0 {
                banner = banner.child(
                    div()
                        .w_full()
                        .px_4()
                        .py_1()
                        .border_t_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(muted)
                        .child((crate::i18n::t().overview.more_hidden)(hidden)),
                );
            }
        }

        Some(banner.into_any_element())
    }

    /// 重叠条目「查看对比」:
    /// - committed 类参与方 → 切到 Diff tab,左右设为两个 worktree 的分支
    ///   (复用跨分支 Diff;dirty 方的未提交改动不在分支 diff 内,但能看到对方
    ///   已提交的冲突源);
    /// - dirty × dirty(双方都没有可对比的 rev)→ 取舍:切到第一个 dirty 方
    ///   worktree,在 Diff tab 展示其「工作区 vs HEAD」未提交改动并定位该文件。
    pub(crate) fn open_overlap_diff(&mut self, entry: gtree_core::OverlapEntry, cx: &mut Context<Self>) {
        use gtree_core::{OverlapKind, OverlapSide};
        let path = entry.path.clone();
        match entry.kind {
            OverlapKind::DirtyDirty => {
                let Some(name) = entry
                    .parties
                    .iter()
                    .find(|p| p.side == OverlapSide::Dirty)
                    .map(|p| p.worktree.clone())
                else {
                    return;
                };
                let idx = self
                    .workspace
                    .read(cx)
                    .worktrees
                    .iter()
                    .position(|w| w.name == name);
                let Some(idx) = idx else { return };
                self.workspace.update(cx, |ws, cx| {
                    ws.switch_worktree(idx, cx);
                    ws.show_working_diff(Some(path), cx);
                });
                self.active_tab = ActiveTab::Diff;
                cx.notify();
            }
            _ => {
                // 左 = dirty 方(若有),右 = committed 方;都取 worktree 的分支 rev
                let mut parties = entry.parties.clone();
                parties.sort_by_key(|p| match p.side {
                    OverlapSide::Dirty => 0,
                    OverlapSide::Committed => 1,
                });
                let pair = {
                    let ws = self.workspace.read(cx);
                    let lookup = |name: &str| {
                        ws.worktrees
                            .iter()
                            .find(|w| w.name == name)
                            .map(WorkspaceState::worktree_target)
                    };
                    match (parties.first(), parties.get(1)) {
                        (Some(a), Some(b)) => {
                            lookup(&a.worktree).zip(lookup(&b.worktree))
                        }
                        _ => None,
                    }
                };
                let Some((left, right)) = pair else { return };
                self.workspace
                    .update(cx, |ws, cx| ws.show_pair_diff(left, right, Some(path), cx));
                self.active_tab = ActiveTab::Diff;
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    // 别 `use super::*`:会带进 gpui 的 `test` 宏,盖掉标准 #[test]
    use super::same_files_of;
    use gtree_core::{OverlapEntry, OverlapKind, OverlapParty, OverlapSide as S};

    fn entry(path: &str, kind: OverlapKind, parties: &[(&str, S)]) -> OverlapEntry {
        OverlapEntry {
            path: path.into(),
            kind,
            parties: parties
                .iter()
                .map(|(w, side)| OverlapParty { worktree: w.to_string(), branch: String::new(), side: *side })
                .collect(),
        }
    }

    #[test]
    fn 同改只算至少一边还没提交的() {
        let ov = [
            entry("a.rs", OverlapKind::DirtyDirty, &[("me", S::Dirty), ("x", S::Dirty)]),
            entry("b.rs", OverlapKind::DirtyCommitted, &[("me", S::Committed), ("y", S::Dirty)]),
            // 两边都已提交:只是各自走远了,不算
            entry("c.rs", OverlapKind::CommittedCommitted, &[("me", S::Committed), ("z", S::Committed)]),
            entry("d.rs", OverlapKind::DirtyDirty, &[("x", S::Dirty), ("y", S::Dirty)]),
        ];
        assert_eq!(same_files_of(&ov, "me"), Some(("x".into(), 1, 2)));
        assert_eq!(same_files_of(&ov, "z"), None);
    }
}

/// worktree 的右键 Git 菜单(工作台的行、侧栏的 worktree 行共用)。
pub(crate) fn wt_git_menu(
    menu: gpui_component::menu::PopupMenu,
    i: usize,
    wt_count: usize,
    is_main: bool,
    window: &mut Window,
    cx: &mut Context<gpui_component::menu::PopupMenu>,
) -> gpui_component::menu::PopupMenu {
    // 作用域原则:此菜单只放「作用于这个 worktree 自身」的操作
    // (推拉当前分支 / 工作区提交 / 切换 checkout / worktree 增删)。
    // Fetch 是仓库级(所有 worktree 共享 .git)→ 顶部 tab 栏;
    // 针对某分支(merge/rebase/push/删除)→ Graph 分支标签右键;
    // 针对某 commit(reset/revert/cherry-pick)→ Graph commit 右键。
    let t = &crate::i18n::t().overview;
    let menu = menu
        // ── 同步(当前分支)──
        .submenu_with_icon(Some(licon("arrow-up-from-line")), t.m_push_sub, window, cx, move |m, _w, _c| {
            m.menu_with_icon(t.m_push, licon("arrow-up-from-line"), Box::new(GitMenu { idx: i, op: GitOp::Push }))
                .menu_with_icon(t.m_push_force, licon("triangle-alert"), Box::new(GitMenu { idx: i, op: GitOp::PushForce }))
        })
        .menu_with_icon(t.m_pull, licon("arrow-down-to-line"), Box::new(GitMenu { idx: i, op: GitOp::Pull }))
        .menu_with_icon(t.m_pull_rebase, licon("arrow-down-to-line"), Box::new(GitMenu { idx: i, op: GitOp::PullRebase }))
        .menu_with_icon(t.m_create_mr, licon("git-pull-request"), Box::new(GitMenu { idx: i, op: GitOp::CreateMr }))
        .separator()
        // ── 工作区提交 / 集成 ──
        .menu_with_icon(t.m_commit_all, licon("git-commit-horizontal"), Box::new(GitMenu { idx: i, op: GitOp::Commit }))
        .menu_with_icon(t.m_amend, licon("pencil-line"), Box::new(GitMenu { idx: i, op: GitOp::Amend }))
        .menu_with_icon(t.m_rebase, licon("list-restart"), Box::new(GitMenu { idx: i, op: GitOp::Rebase }))
        .separator()
        // ── checkout / worktree 结构 ──
        .menu_with_icon(t.m_switch_branch, licon("arrow-left-right"), Box::new(GitMenu { idx: i, op: GitOp::BranchSwitch }))
        .menu_with_icon(t.m_new_branch, licon("git-branch-plus"), Box::new(GitMenu { idx: i, op: GitOp::BranchNew }))
        .menu_with_icon(t.m_new_worktree, licon("sprout"), Box::new(GitMenu { idx: i, op: GitOp::WorktreeAdd }))
        .separator()
        // ── 危险区(永远在底部)──
        .menu_with_icon(t.m_discard, licon("eraser"), Box::new(GitMenu { idx: i, op: GitOp::Discard }));
    // 仅当存在多个 worktree 且非主工作树才允许删除
    if wt_count > 1 && !is_main {
        menu.menu_with_icon(t.m_remove_worktree, licon("trash-2"), Box::new(GitMenu { idx: i, op: GitOp::WorktreeRemove }))
    } else {
        menu
    }
}
