//! 侧栏「队友」一节(todo E0 / R1):队友还在写、没交给团队的代码。
//!
//! 只在多人仓库出现(最近 30 天有别人的提交,机器人不算),不用团队功能的人看不到它。几种状态:
//! - 我没开:一句说明 +「开启」;有队友已经开了就改说「陈晨已开启 · 开启后就能看到…」(第一次发现靠队友);
//! - 点「开启」:就地展开确认 —— 如实说清会同步什么(没提交的、新建的文件、没发出去的提交)、谁看得到、
//!   什么不同步(.gitignore、AI 临时工作区),不弹窗;
//! - 开了:标题下常驻「你也在分享 · 关闭」(开没开、怎么关一眼看得到),同步失败就说出来;
//!   按人归组,每人下面列分支「分支 · 几个文件 · 多久前」,一天没更新的标「可能已过时」;
//!   点分支在「改动」里只读看,侧栏高亮正在看的那条;还没有队友开时写「队友开启后会出现在这里」。
//!
//! 和上面的 worktree 列表用分隔线隔开、名字前放首字头像 —— 一眼看出这是别人,不是自己的工作区。
//! 推送 / 拉取、ref 这些机制都不上界面。

use gpui::prelude::*;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex, ActiveTheme, Sizable};

use super::common::*;
use super::root::*;

impl RootView {
    pub(crate) fn render_team_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let team = self.workspace.read(cx).team.clone();
        if !team.multi_person {
            return None;
        }
        let theme = cx.theme();
        let (fg, muted, accent, link, border, danger) = (
            theme.sidebar_foreground,
            theme.muted_foreground,
            theme.sidebar_accent,
            theme.info,
            theme.sidebar_border,
            theme.danger,
        );
        let sb = &crate::i18n::t().sidebar;
        // 正在「改动」里看的那条:按 Diff 右端是不是它来认,用户换了对比就自然不亮
        let viewing = {
            let ws = self.workspace.read(cx);
            (self.active_tab == ActiveTab::Diff).then(|| ws.diff_right_rev.clone())
        };

        // 一段灰色说明文字(可换行),缩进和项目里的行对齐
        let note = |text: String| div().flex_none().ml(px(super::sidebar::WT_INDENT)).px_2().pb_1().text_xs().text_color(muted).child(text);
        let text_link = |id: &'static str, label: &'static str| {
            div().id(id).flex_none().cursor_pointer().text_xs().text_color(link).hover(|s| s.underline()).child(label)
        };

        let mut col = v_flex()
            .flex_none()
            .mt_2()
            .ml(px(super::sidebar::WT_INDENT))
            .border_t_1()
            .border_color(border)
            .pt_1()
            .child(div().flex_none().h(px(24.)).px_2().flex().items_center().text_xs().text_color(muted).child(sb.team));
        // 下面的行自己带了 ml(18),这里整体已经缩进过 —— 抵掉
        let note = move |text: String| note(text).ml_0();

        if !team.enabled {
            if self.team_confirm {
                col = col.child(note(sb.team_confirm.into())).child(
                    h_flex()
                        .flex_none()
                        .px_2()
                        .pt_1()
                        .pb_2()
                        .gap_2()
                        .child(
                            Button::new("team-confirm-yes")
                                .small()
                                .primary()
                                .label(sb.team_confirm_yes)
                                .on_click(cx.listener(|this, _, _w, cx| {
                                    this.team_confirm = false;
                                    this.workspace.update(cx, |ws, cx| ws.set_team_sharing(true, cx));
                                })),
                        )
                        .child(Button::new("team-confirm-no").small().ghost().label(sb.team_confirm_no).on_click(cx.listener(
                            |this, _, _w, cx| {
                                this.team_confirm = false;
                                cx.notify();
                            },
                        ))),
                );
            } else {
                // 有人已经开了:拿对方当理由;否则一句平常的说明。没开时只露名字,不给看内容
                let hint = match team.enabled_names.first() {
                    Some(name) => (sb.team_others_on)(name, team.enabled_names.len()),
                    None => sb.team_off_hint.into(),
                };
                if team.withdraw_pending {
                    col = col.child(note(sb.team_withdraw_pending.into()).text_color(danger));
                }
                col = col.child(note(hint)).child(
                    div().flex_none().px_2().pb_1().child(text_link("team-enable", sb.team_enable).on_click(cx.listener(
                        |this, _, _w, cx| {
                            this.team_confirm = true;
                            cx.notify();
                        },
                    ))),
                );
            }
            return Some(col.into_any_element());
        }

        // 有人用过我的邮箱注册了别的钥匙:告诉本人(被冒充的人最该知道)
        if let Some(fp) = team.squatted.clone() {
            col = col.child(note((sb.team_squatted)(&fp)).text_color(danger)).child(
                div().flex_none().px_2().pb_2().child(Button::new("team-squat-ok").small().label(sb.team_squatted_ok).on_click(
                    cx.listener(|this, _, _w, cx| this.workspace.update(cx, |ws, cx| ws.dismiss_squatted(cx))),
                )),
            );
        }

        // 身份变了的队友:红字说明 + 指纹 + 「确认是本人」(确认前不显示、不接收对方的任何东西)
        for (ci, (pinned, seen)) in team.changed.iter().cloned().enumerate() {
            let fp = (sb.team_fingerprint)(&gtree_net::team_crypto::fingerprint(&pinned), &gtree_net::team_crypto::fingerprint(&seen));
            col = col
                .child(note((sb.team_identity_changed)(&gtree_net::team::clean(&seen.name, 40, false))).text_color(danger))
                .child(note(fp))
                .child(
                    div().flex_none().px_2().pb_2().child(
                        Button::new(("team-accept-id", ci))
                            .small()
                            .label(sb.team_identity_accept)
                            .on_click(cx.listener(move |this, _, _w, cx| {
                                let seen = seen.clone();
                                this.workspace.update(cx, |ws, cx| ws.accept_teammate_identity(seen, cx));
                            })),
                    ),
                );
        }

        // 开着:常驻一行「你正在分享 · 关闭」,同步失败时换成红字
        col = col.child(
            h_flex()
                .flex_none()
                .px_2()
                .pb_1()
                .gap_1()
                .text_xs()
                .child(match team.share_error {
                    None => div().text_color(muted).child(sb.team_sharing),
                    Some(e) => {
                        use gtree_net::team::ShareError;
                        let text = match e {
                            ShareError::NoEmail => sb.team_no_email,
                            ShareError::NoRemote => sb.team_no_remote,
                            ShareError::Failed => sb.team_share_failed,
                        };
                        div().flex_1().min_w_0().text_color(danger).child(text)
                    }
                })
                .child(div().text_color(muted).child("·"))
                .child(
                    div()
                        .id("team-off")
                        .cursor_pointer()
                        .text_color(muted)
                        .hover(move |s| s.text_color(fg).underline())
                        .child(sb.team_turn_off)
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.workspace.update(cx, |ws, cx| ws.set_team_sharing(false, cx));
                        })),
                ),
        );

        // AI 在等谁回复;最近不经确认就交给 AI 的回复(给人留个能回看的地方)
        for who in &team.waiting {
            col = col.child(note((sb.team_waiting_for)(who)));
        }
        for (name, text, ts) in &team.replies {
            let short: String = gtree_net::team::clean(text, 80, false);
            col = col.child(note((sb.team_reply_recent)(name, &short, &relative_time(*ts))));
        }

        if team.teammates.is_empty() {
            return Some(col.child(note(sb.team_waiting.into())).into_any_element());
        }
        // 按人归组,保持「最近更新的人在前」(列表本来就按时间倒序)
        let mut people: Vec<(String, Vec<gtree_net::team::Teammate>)> = Vec::new();
        for t in team.teammates {
            match people.iter_mut().find(|(who, _)| *who == t.who) {
                Some((_, list)) => list.push(t),
                None => people.push((t.who.clone(), vec![t])),
            }
        }
        let now = gtree_net::ledger::now_secs();
        for (pi, (_, branches)) in people.into_iter().enumerate() {
            let name = branches[0].name.clone();
            let email = branches[0].email.clone();
            let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            col = col.child(
                h_flex()
                    .flex_none()
                    .h(px(26.))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .size(px(18.))
                            .rounded_full()
                            .bg(accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(fg)
                            .child(initial),
                    )
                    .child(div().flex_none().max_w(px(110.)).truncate().text_sm().text_color(fg).child(name))
                    // 邮箱和签名绑着,名字谁都能起 —— 一起显示,同名的人靠它分清
                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(email)),
            );
            for (bi, t) in branches.into_iter().enumerate() {
                // 一天没更新的:不写多久前,直接写「可能已过时」并整行调淡 —— 放在后面会被截断看不见
                let old = now - t.updated_at > gtree_net::team::OLD_SECS;
                let ago = if old { sb.team_old.to_string() } else { relative_time(t.updated_at) };
                let on = viewing.as_deref() == Some(t.oid.as_str());
                col = col.child(
                    div()
                        .id(("teammate", pi * 1000 + bi))
                        .flex_none()
                        .ml(px(26.))
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(muted)
                        .flex()
                        .items_center()
                        .gap_1()
                        .when(old && !on, |d| d.opacity(0.6))
                        .when(on, |d| d.bg(accent).text_color(fg))
                        .when(!on, |d| d.hover(move |s| s.bg(accent)))
                        // 分支名可以截断;右边「文件数 · 多久前 / 可能已过时」固定不截,状态一定看得见
                        .child(div().flex_1().min_w_0().truncate().child(t.branch.clone()))
                        .child(
                            h_flex()
                                .flex_none()
                                .gap_0p5()
                                .items_center()
                                .child(licon("file").size_3())
                                .child(t.files.len().to_string())
                                .child(format!(" · {ago}")),
                        )
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            let sb = &crate::i18n::t().sidebar;
                            let left = (t.base.clone(), sb.team_diff_base.to_string());
                            let right = (t.oid.clone(), (sb.team_diff_head)(&t.name, &t.branch));
                            this.workspace.update(cx, |ws, cx| ws.show_pair_diff(left, right, None, cx));
                            this.active_tab = ActiveTab::Diff;
                            cx.notify();
                        })),
                );
            }
        }
        Some(col.into_any_element())
    }
}
