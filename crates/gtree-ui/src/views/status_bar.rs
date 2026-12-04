//! 底部状态栏:当前分支、提交数、脏标记、上次拉取时间、agent 状态。
use gpui::prelude::*;
use gpui::*;
use gpui_component::{h_flex, v_flex, ActiveTheme};

use super::common::*;
use super::root::*;

impl RootView {
    // ───────────────────────── StatusBar ─────────────────────────
    pub(crate) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let ws = self.workspace.read(cx);
        let (bg, fg, muted, border, primary) = (
            theme.secondary,
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.primary,
        );

        let info = ws.active_worktree_info();
        let branch = info.map(|w| w.branch.clone()).unwrap_or_else(|| "—".into());
        let dirty = info.map(|w| w.is_dirty).unwrap_or(false);
        let loading = ws.loading;
        let fetching = ws.fetching;
        let last_fetch_at = ws.last_fetch_at;
        let notice = ws.notice.clone();
        // 当前 worktree 的进行中冲突状态(merge/rebase/cherry-pick)→ 醒目横幅 + 中止/继续
        let active_wt = ws.active_worktree;
        let pending = ws
            .pending
            .get(active_wt)
            .and_then(|p| p.as_ref())
            .map(pending_banner_info);
        // 这个 worktree 上开在别处的 AI(不在本窗口的终端 tab 里),按开在哪个程序归组。
        // 侧栏的机器人图标数的是全部会话,这里说清楚另外那些在哪儿
        let wt_path = info.map(|w| w.path.clone());
        let elsewhere = wt_path.as_deref().map(|wt| elsewhere_groups(&ws.agent_sessions, wt)).unwrap_or_default();
        let menu_open = self.ai_elsewhere_menu;

        h_flex()
            .w_full()
            .h(px(28.))
            .px_3()
            .gap_4()
            .items_center()
            .bg(bg)
            .border_t_1()
            .border_color(border)
            .text_xs()
            .text_color(muted)
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .text_color(fg)
                    .child(licon("git-branch").size_3().flex_none())
                    .child(branch),
            )
            .child(if dirty {
                h_flex()
                    .gap_1()
                    .text_color(primary)
                    .child("●")
                    .child(crate::i18n::t().status.dirty)
            } else {
                h_flex().gap_1().items_center().child(licon("check").size_3().flex_none()).child(crate::i18n::t().status.clean)
            })
            // 中继:配了才显示。连上是灰字,没连上用琥珀(手机在外面连不进来,但不是出错)
            .when_some(crate::remote::relay_status(cx), |this, st| {
                use gtree_remote::tunnel::Status;
                let ok = st == Status::Connected;
                let s = &crate::i18n::t().status;
                this.child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .when(!ok, |d| d.text_color(super::tokens::warn()))
                        .child(licon("cloud").size_3().flex_none())
                        .child(if ok { s.relay_on } else { s.relay_off }),
                )
            })
            // 有手机连着:灰字提示(远程控制没有加密,开着的时候要看得见)
            .when(crate::remote::phones(cx) > 0, |this| {
                this.child(
                    h_flex().gap_1().items_center().child(licon("smartphone").size_3().flex_none()).child(crate::i18n::t().status.phone_connected),
                )
            })
            .when(loading, |this| {
                this.child(
                    h_flex()
                        .gap_1()
                        .text_color(primary)
                        .child(licon("loader-circle").size_3().flex_none())
                        .child(crate::i18n::t().status.loading),
                )
            })
            .when(fetching, |this| {
                this.child(
                    h_flex()
                        .gap_1()
                        .text_color(primary)
                        .child(licon("arrow-down-to-line").size_3().flex_none())
                        .child(crate::i18n::t().status.fetching),
                )
            })
            .when(!fetching && last_fetch_at.is_some(), |this| {
                let ago = relative_time(last_fetch_at.unwrap());
                this.child(
                    // 只是个事实,灰字就够 —— 绿底会被当成「有好事发生」去看
                    h_flex()
                        .px_2()
                        .py_0p5()
                        .gap_1()
                        .child(licon("history").size_3().flex_none())
                        .child((crate::i18n::t().status.last_updated)(&ago)),
                )
            })
            // 冲突横幅:醒目红底 + 中止/继续按钮
            .when_some(pending, |this, (text, abort_op, cont_op, has_conflicts)| {
                let danger = super::tokens::danger();
                this.child(
                    h_flex()
                        .px_2()
                        .py_0p5()
                        .gap_2()
                        .items_center()
                        .rounded_md()
                        .bg(super::tokens::tint(danger))
                        .border_1()
                        .border_color(danger.opacity(0.4))
                        .text_color(danger)
                        .child(licon("triangle-alert").size_3().flex_none())
                        .child(text)
                        .child(
                            div()
                                .id("sb-pending-abort")
                                .px_1p5()
                                .rounded_sm()
                                .border_1()
                                .border_color(danger.opacity(0.4))
                                .cursor_pointer()
                                .hover(move |s| s.bg(danger.opacity(0.15)))
                                .child(crate::i18n::t().status.abort)
                                .on_click(cx.listener(move |this, _ev, window, cx| {
                                    this.request_git_op(
                                        active_wt, abort_op, String::new(), None, window, cx,
                                    );
                                })),
                        )
                        .when(has_conflicts, |row| {
                            row.child(
                                div()
                                    .id("sb-pending-cont2")
                                    .px_1p5()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(danger.opacity(0.4))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(danger.opacity(0.15)))
                                    .child(crate::i18n::t().status.resolved_continue)
                                    .on_click(cx.listener(move |this, _ev, window, cx| {
                                        this.request_git_op(
                                            active_wt, cont_op, String::new(), None, window, cx,
                                        );
                                    })),
                            )
                        })
                        .child(
                            div()
                                .id("sb-pending-cont")
                                .px_1p5()
                                .rounded_sm()
                                // 「继续」不是删东西:主操作的主色;横幅本身的红已经说明了「要你处理」
                                .bg(cx.theme().primary)
                                .text_color(cx.theme().primary_foreground)
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .child(if has_conflicts { crate::i18n::t().status.open_editor_to_resolve } else { crate::i18n::t().status.continue_ })
                                .on_click(cx.listener(move |this, _ev, window, cx| {
                                    if has_conflicts {
                                        if let Some(p) = this
                                            .workspace
                                            .read(cx)
                                            .worktrees
                                            .get(active_wt)
                                            .map(|w| w.path.clone())
                                        {
                                            open_in_editor(&p);
                                        }
                                    } else {
                                        this.request_git_op(
                                            active_wt, cont_op, String::new(), None, window, cx,
                                        );
                                    }
                                })),
                        ),
                )
            })
            .child(div().flex_1())
            // 点一下在它上方弹出这一组的会话列表,选一个去对应的终端(见 `render_ai_elsewhere_menu`)
            .children(elsewhere.into_iter().enumerate().map(|(i, g)| {
                let open = menu_open == Some(i);
                let n = g.sessions.len();
                h_flex()
                    .id(("sb-ai-elsewhere", i))
                    .relative()
                    .gap_1()
                    .items_center()
                    .flex_none()
                    .cursor_pointer()
                    .when(open, |d| d.text_color(fg))
                    .hover(move |s| s.text_color(fg))
                    .child(licon("bot").size_3().flex_none())
                    .child((crate::i18n::t().status.ai_elsewhere)(&g.label, n))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ai_elsewhere_menu = if this.ai_elsewhere_menu == Some(i) { None } else { Some(i) };
                        cx.notify();
                    }))
                    .when(open, |d| {
                        let wd = wt_path.clone().unwrap_or_default();
                        // 锚在这一项的右上角往上长;anchored 才能跳出状态栏的裁剪、贴着窗口边不出界
                        d.child(
                            div().absolute().top_0().right_0().size_0().child(
                                deferred(
                                    anchored()
                                        .anchor(Anchor::BottomRight)
                                        .offset(point(px(0.), px(-6.)))
                                        .snap_to_window_with_margin(px(8.))
                                        .child(self.render_ai_elsewhere_menu(g, wd, cx)),
                                )
                                .with_priority(1),
                            ),
                        )
                    })
            }))
            .when_some(notice, |this, msg| {
                this.child(
                    h_flex()
                        .gap_1()
                        .text_color(primary)
                        .child(licon("triangle-alert").size_3().flex_none())
                        .child(msg),
                )
            })
    }
}

/// 状态栏上「开在别处的 AI」的一组:同一个程序里的会话。
pub(crate) struct ElsewhereGroup {
    /// 怎么称呼那个程序:`iTerm`、「别的终端」「另一个 gtree 窗口」
    label: String,
    /// 能切过去的 .app(gtree 自己的不算 —— 切过去还是这个程序)
    app: Option<String>,
    /// 最近动过的在前
    sessions: Vec<gtree_core::AgentState>,
}

/// 这个 worktree 上开在本窗口以外的会话,按开在哪个程序归组。
/// 侧栏的机器人图标数的是全部会话,状态栏说清楚另外那些在哪儿。
fn elsewhere_groups(all: &[gtree_core::AgentState], wt: &std::path::Path) -> Vec<ElsewhereGroup> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    // 没记进程号(旧版 hook 写的)又早已失联的,查不了死活,多半是终端被直接关掉留下的,不算
    let alive = |s: &gtree_core::AgentState| s.pid != 0 || !s.tab.is_empty() || !s.is_stale(now);
    let mut out: Vec<ElsewhereGroup> = Vec::new();
    for st in all.iter().filter(|s| s.workdir == wt && !gtree_core::agent::in_this_process(s) && alive(s)) {
        let name = gtree_core::agent::host_name(st);
        let app = name.as_ref().and(st.host.ends_with(".app").then(|| st.host.clone()));
        let label = name.unwrap_or_else(|| {
            let t = crate::i18n::t();
            if st.host.is_empty() && st.tab.is_empty() { t.status.other_terminal } else { t.status.other_gtree }.to_string()
        });
        match out.iter_mut().find(|g| g.label == label) {
            Some(g) => g.sessions.push(st.clone()),
            None => out.push(ElsewhereGroup { label, app, sessions: vec![st.clone()] }),
        }
    }
    for g in &mut out {
        g.sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    }
    out
}

impl RootView {
    /// 「别处开着的 AI」浮层:列出这一组的每个会话(问的什么、在干什么、多久前、进程号)。
    /// 点一行:认得出 .app 的切到那个程序,认不出的打开那段对话的回放(只读);
    /// 认得出的行尾另有「看对话」,同一个程序开着好几个窗口时切过去不一定是那一个。
    /// 条数 = 同一 worktree 上开着的会话数,很少,普通 children 即可。
    fn render_ai_elsewhere_menu(&self, g: ElsewhereGroup, wd: std::path::PathBuf, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent) =
            (theme.foreground, theme.muted_foreground, theme.border, theme.secondary, theme.accent);
        let t = crate::i18n::t();
        let ElsewhereGroup { label, app, sessions } = g;
        v_flex()
            .id("ai-elsewhere-menu")
            .occlude()
            .w(px(340.))
            .bg(secondary)
            .rounded_lg()
            .border_1()
            .border_color(border)
            .shadow_lg()
            .p_1()
            .gap_px()
            .child(div().px_2().pt_1p5().pb_1().text_xs().text_color(muted).child((t.status.ai_elsewhere)(&label, sessions.len())))
            .children(sessions.into_iter().enumerate().map(|(i, st)| {
                let title = if st.prompt.trim().is_empty() { t.status.no_prompt.to_string() } else { super::common::one_line(&st.prompt) };
                // 长的「在干什么」放最后,截断时只截它
                let mut meta = vec![relative_time(st.updated_at)];
                if st.pid != 0 {
                    meta.push((t.status.pid)(st.pid));
                }
                if st.phase.is_busy() && !st.detail.is_empty() {
                    meta.push(crate::i18n::agent_detail(&st.detail));
                }
                let session = st.session.clone();
                let (wd1, wd2) = (wd.clone(), wd.clone());
                let (app1, s2) = (app.clone(), session.clone());
                h_flex()
                    .id(("ai-elsewhere-row", i))
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |s| s.bg(accent))
                    .child(licon("bot").size_3p5().text_color(muted).flex_none())
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().text_color(fg).truncate().child(title))
                            .child(div().text_xs().text_color(muted).truncate().child(meta.join(" · "))),
                    )
                    .when_some(app.clone(), |d, _| {
                        d.child(
                            div()
                                .id(("ai-elsewhere-look", i))
                                .flex_none()
                                .p_1()
                                .rounded_sm()
                                .text_color(muted)
                                .hover(move |s| s.text_color(fg))
                                .child(licon("eye").size_3p5())
                                .tooltip(|window, cx| {
                                    gpui_component::tooltip::Tooltip::new(crate::i18n::t().status.view_transcript).build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.ai_elsewhere_menu = None;
                                    this.jump_to(wd2.clone(), None, Some(s2.clone()), window, cx);
                                })),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ai_elsewhere_menu = None;
                        match &app1 {
                            Some(app) => {
                                let _ = std::process::Command::new("open").arg(app).spawn();
                                cx.notify();
                            }
                            None => this.jump_to(wd1.clone(), None, Some(session.clone()), window, cx),
                        }
                    }))
            }))
            .into_any_element()
    }

    /// 「别处开着的 AI」浮层的点击遮罩(点空白处关闭);浮层本体挂在状态栏那一项上。
    pub(crate) fn render_ai_elsewhere_backdrop(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.ai_elsewhere_menu?;
        Some(
            div()
                .id("ai-elsewhere-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ai_elsewhere_menu = None;
                    cx.notify();
                }))
                .into_any_element(),
        )
    }
}
