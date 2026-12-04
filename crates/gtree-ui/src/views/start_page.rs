//! 一条闲着的线的开始页:AI 视图里这个 worktree 没有开着的会话时显示(不再自动起 claude)。
//!
//! 回答「这条线现在什么状况、下一步干什么」:gtree logo + 分支名,下面一张卡片列出为真的事实,
//! 每条配一个动作(已合并 → 删除 worktree / 换新分支,未提交 → 看改动,远端有新提交 → 拉取,
//! 没推送 → 推送,没有 MR → 创建 MR,落后主分支 → 变基),再下面是「新开 Claude Code / Codex / 打开终端」
//! 和常用快捷键。形态是常见的 agent 工具空状态。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::*;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme};

use super::common::licon;
use super::root::RootView;
use crate::state::workspace::GitOp;

/// 和主分支比的结果多久重算一次(拉取 / 推送之后也会重算,见 `forget_line_vs`)
const VS_TTL: Duration = Duration::from_secs(30);

/// 内嵌的 gtree logo(和 Dock 图标同一份图),只解码一次。
pub(crate) fn gtree_logo() -> std::sync::Arc<Image> {
    static LOGO: std::sync::OnceLock<std::sync::Arc<Image>> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| {
        std::sync::Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../../../assets/icons/logo-256.png").to_vec()))
    })
    .clone()
}

/// 卡片里的一条事实:图标、文字、是否有风险(琥珀)、动作。
struct Fact {
    icon: &'static str,
    text: String,
    warn: bool,
    acts: Vec<Act>,
}

#[derive(Clone)]
enum Act {
    Git(GitOp, String),
    /// 需要输入 / 选分支的(新建分支):走右键菜单同一条路
    Menu(GitOp),
    CreateMr,
    /// 在浏览器打开这条分支的 MR
    OpenMr(String),
    /// 看改动(false,右面板「改动」标签)/ 看是哪些(true,同改清单目前在工作台)
    Overview(bool),
}

impl RootView {
    /// 这条线和主分支比(后台算,30 秒内不重算)。还没算出来返回 None,并发起计算。
    fn line_vs(&mut self, wd: &Path, cx: &mut Context<Self>) -> Option<Option<(String, u32, u32)>> {
        let fresh = self.line_vs.get(wd).filter(|(t, _)| t.elapsed() < VS_TTL).map(|(_, v)| v.clone());
        if fresh.is_none() && self.line_vs_pending.insert(wd.to_path_buf()) {
            let dir = wd.to_path_buf();
            cx.spawn(async move |this, cx| {
                let d = dir.clone();
                let (v, rewritten) = cx
                    .background_executor()
                    .spawn(async move { (gtree_core::git_ops::vs_default(&d), gtree_core::git_ops::rewritten_vs_upstream(&d)) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.line_vs_pending.remove(&dir);
                    this.line_rewritten.insert(dir.clone(), rewritten);
                    this.line_vs.insert(dir, (Instant::now(), v));
                    cx.notify();
                });
            })
            .detach();
        }
        // 过期的也先拿来显示(马上会被新结果替换),免得每 30 秒闪一下骨架
        fresh.or_else(|| self.line_vs.get(wd).map(|(_, v)| v.clone()))
    }

    /// 推送 / 拉取 / 变基**跑完之后**(`run_git_op` 收尾时调):标成过期,下次显示开始页时重算。
    /// 只标过期、不清掉 —— 清掉的话重算回来之前「没有 MR」「落后主分支」几行会先消失、换成「检查中」,
    /// 再整行回来,卡片高度来回变,居中排的整页跟着上下跳(用户报的「点拉取一跳一跳」)。
    /// 也别在点按钮时就标:那时 git 还没跑完,马上重算拿到的是旧结果,还会被当成新鲜的缓存 30 秒。
    pub(crate) fn forget_line_vs(&mut self) {
        let stale = Instant::now().checked_sub(VS_TTL).unwrap_or_else(Instant::now);
        for (t, _) in self.line_vs.values_mut() {
            *t = stale;
        }
    }

    pub(crate) fn render_start_page(&mut self, cwd: &Path, cx: &mut Context<Self>) -> AnyElement {
        let t = &crate::i18n::t().ai;
        let ws = self.workspace.read(cx);
        let Some((ix, w)) = ws.worktrees.iter().enumerate().find(|(_, w)| w.path == cwd).map(|(i, w)| (i, w.clone())) else {
            return div().into_any_element();
        };
        // 平台上查到的 MR(glab / gh);和 git 的判断不一致时以 MR 为准(squash 合并、还没拉取时 git 看不出来)
        let mr = (!w.is_main).then(|| ws.mrs.get(&w.branch).cloned()).flatten();
        let mr_merged = mr.as_ref().is_some_and(|m| m.state == gtree_core::mr::MrState::Merged);
        let merged = !w.is_main && !w.is_detached && (ws.merged_refs.contains(&w.branch) || mr_merged);
        let overlap = super::overview::same_files_of(&ws.overlaps, &w.name).map(|(_, _, n)| n).unwrap_or(0);
        let is_git = ws.is_git;
        // 普通文件夹(还不是 git 仓库)不用和主分支比
        let vs = if is_git { self.line_vs(cwd, cx) } else { Some(None) };
        let theme = cx.theme();
        let (fg, muted, border, accent, secondary, primary, primary_fg) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.accent,
            theme.secondary,
            theme.primary,
            theme.primary_foreground,
        );

        // 事实按「下一步最可能做什么」排:先还要不要这条线,再欠着的,再同步,最后交出去
        let dirty = w.change_count > 0;
        let mut facts: Vec<Fact> = Vec::new();
        if merged {
            // 已合并的 MR 不另起一行,并进这一条
            let (text, mut acts) = match mr.as_ref().filter(|_| mr_merged) {
                Some(m) => ((t.st_merged_via)(&m.label()), vec![Act::OpenMr(m.url.clone())]),
                None => (t.st_merged.to_string(), vec![]),
            };
            acts.extend([Act::Git(GitOp::WorktreeRemove, String::new()), Act::Menu(GitOp::BranchNew)]);
            facts.push(Fact { icon: "git-merge", text, warn: dirty, acts });
        }
        if overlap > 0 {
            facts.push(Fact { icon: "triangle-alert", text: (t.st_overlap)(overlap), warn: true, acts: vec![Act::Overview(true)] });
        }
        if dirty {
            let delta = super::common::line_delta(w.lines_added, w.lines_removed);
            let mut text = (t.st_uncommitted)(w.change_count as usize);
            if !delta.is_empty() {
                text = format!("{text} · {delta}");
            }
            facts.push(Fact { icon: "pencil-line", text, warn: merged, acts: vec![Act::Overview(false)] });
        }
        // 变基 / 改写过提交后和远端分叉、远端那些提交的改动本地都有:这时「拉取」会把旧提交合并回来、「推送」会被拒,
        // 合成一条,给「推送(覆盖远端)」(--force-with-lease,先确认)。远端有本地没有的改动时不算,照常拉取 / 推送
        let rewritten = w.ahead > 0 && w.behind > 0 && self.line_rewritten.get(cwd).copied().unwrap_or(false);
        if rewritten {
            facts.push(Fact { icon: "git-compare", text: t.st_rewritten.into(), warn: true, acts: vec![Act::Git(GitOp::PushForce, String::new())] });
        } else {
            if w.behind > 0 {
                facts.push(Fact { icon: "arrow-down-to-line", text: (t.st_behind_up)(w.behind), warn: false, acts: vec![Act::Git(GitOp::Pull, String::new())] });
            }
            if w.ahead > 0 {
                facts.push(Fact { icon: "arrow-up-from-line", text: (t.st_unpushed)(w.ahead), warn: false, acts: vec![Act::Git(GitOp::Push, String::new())] });
            }
        }
        if let Some(m) = mr.as_ref().filter(|_| !merged) {
            let closed = m.state == gtree_core::mr::MrState::Closed;
            let st = &crate::i18n::t().common;
            let text = (t.st_mr)(&m.label(), if closed { st.mr_closed } else { st.mr_open });
            let mut acts = vec![Act::OpenMr(m.url.clone())];
            if closed {
                acts.push(Act::CreateMr);
            }
            facts.push(Fact { icon: "git-pull-request", text, warn: false, acts });
        }
        // MR / 落后主分支:要等和主分支比的结果
        let mut main_name = String::new();
        if let Some(Some((main, ahead_main, behind_main))) = &vs {
            main_name = main.clone();
            // 查到了 MR 就不猜「还没有 MR」(关掉的也说出来,免得又建一个)
            if !merged && !w.is_main && *ahead_main > 0 && mr.is_none() {
                facts.push(Fact { icon: "git-pull-request", text: t.st_no_mr.into(), warn: false, acts: vec![Act::CreateMr] });
            }
            if !merged && !w.is_main && *behind_main > 0 {
                facts.push(Fact {
                    icon: "arrow-down-to-line",
                    text: (t.st_behind_main)(*behind_main, main),
                    warn: false,
                    acts: vec![Act::Git(GitOp::Rebase, format!("origin/{main}"))],
                });
            }
        }
        // 普通文件夹:git 那些事实都不适用,只说「还不是 Git 仓库」并给「创建 Git 仓库」
        if !is_git {
            facts = vec![Fact { icon: "git-branch-plus", text: t.st_not_git.into(), warn: false, acts: vec![Act::Git(GitOp::Init, String::new())] }];
        }
        let checking = vs.is_none();
        // 这条线上正在跑的 git 操作(按 worktree 记,切走再回来仍在):对应的按钮原地转圈 + 「正在拉取…」,
        // 其余 git 按钮禁用。行高、行数都不变,结果回来、重载读完后一次性变过去(见 RootView::settle_git_busy)
        let busy = self.git_busy.get(cwd).copied();
        let busy_label = |op: GitOp| match op {
            GitOp::Pull | GitOp::PullRebase => t.st_pulling.to_string(),
            GitOp::Push | GitOp::PushForce | GitOp::PushBranch => t.st_pushing.to_string(),
            GitOp::Rebase => t.st_rebasing.to_string(),
            other => (t.st_running)(other.label()),
        };

        let view = cx.entity();
        let act_btn = |id: (&'static str, usize), act: Act, label: String, disabled_tip: Option<&'static str>, spin: bool, off: bool| {
            let view = view.clone();
            let enabled = disabled_tip.is_none() && !spin && !off;
            h_flex()
                .id(id)
                .flex_none()
                .gap_1()
                .items_center()
                .px_2()
                .py_0p5()
                .rounded_md()
                .border_1()
                .border_color(border)
                .text_xs()
                .when(enabled, |d| d.text_color(fg).cursor_pointer().hover(move |s| s.bg(accent)))
                .when(spin, |d| d.text_color(muted))
                .when(!enabled && !spin, |d| d.text_color(muted).opacity(0.6))
                .when_some(disabled_tip, |d, tip| d.tooltip(move |window, cx| Tooltip::new(tip).build(window, cx)))
                // 转圈和图标同高(size_3),按钮高度不变
                .when(spin, |d| d.child(super::common::animated_icon(id, "loader-circle", muted).into_any_element()))
                .child(label)
                .when(enabled, |d| {
                    d.on_click(move |_, window, cx| {
                        let act = act.clone();
                        view.update(cx, |this, cx| this.start_page_act(ix, act, window, cx));
                    })
                })
        };
        let rows: Vec<AnyElement> = facts
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let c = if f.warn { super::tokens::warn() } else { fg };
                h_flex()
                    .w_full()
                    .h(px(40.))
                    .px_3()
                    .gap_2()
                    .items_center()
                    .when(i > 0, |d| d.border_t_1().border_color(border))
                    .child(licon(f.icon).size_4().flex_none().text_color(if f.warn { c } else { muted }))
                    .child(div().flex_1().min_w_0().truncate().text_sm().text_color(c).child(f.text))
                    .children(f.acts.into_iter().enumerate().map(|(j, a)| {
                        // 这条线有 git 操作在跑:跑的那个按钮转圈,其余会动 git 的按钮禁用
                        let git_op = match &a {
                            Act::Git(op, _) => Some(*op),
                            Act::CreateMr => Some(GitOp::CreateMr),
                            Act::Menu(op) => Some(*op),
                            _ => None,
                        };
                        let spin = busy.is_some() && git_op == busy;
                        let off = busy.is_some() && git_op.is_some() && !spin;
                        let (label, blocked) = match &a {
                            Act::Git(GitOp::WorktreeRemove, _) => (t.st_delete_wt.to_string(), None),
                            Act::Menu(_) => (t.st_new_branch.to_string(), None),
                            Act::Git(GitOp::Pull, _) => (t.st_pull.to_string(), None),
                            Act::Git(GitOp::Push, _) => (t.st_push.to_string(), None),
                            Act::Git(GitOp::PushForce, _) => (t.st_push_force.to_string(), None),
                            Act::Git(GitOp::Init, _) => (GitOp::Init.label().to_string(), None),
                            // 有没提交的改动时 git 不让变基:按钮置灰,悬停说为什么
                            Act::Git(_, _) => ((t.st_rebase_main)(&main_name), dirty.then_some(t.st_rebase_blocked)),
                            Act::CreateMr => (t.st_create_mr.to_string(), None),
                            Act::OpenMr(_) => (t.st_open_mr.to_string(), None),
                            Act::Overview(which) => (if *which { t.st_which } else { t.st_view_changes }.to_string(), None),
                        };
                        let label = if spin { busy.map(busy_label).unwrap_or(label) } else { label };
                        act_btn(("start-act", i * 10 + j), a, label, blocked, spin, off).into_any_element()
                    }))
                    .into_any_element()
            })
            .collect();
        let facts_card = v_flex().w_full().rounded_lg().border_1().border_color(border).children(rows).when(
            // 和主分支比的结果还没回来时不说「是最新的」
            checking,
            |d| {
                d.child(
                    h_flex()
                        .h(px(40.))
                        .px_3()
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .text_color(muted)
                        .child(licon("loader-circle").size_4().flex_none())
                        .child(t.st_checking),
                )
            },
        );
        let all_good = is_git && !checking && !merged && overlap == 0 && !dirty && w.behind == 0 && w.ahead == 0
            && !matches!(&vs, Some(Some((_, a, b))) if !w.is_main && (*a > 0 || *b > 0));
        let facts_card = facts_card.when(all_good, |d| {
            d.child(
                h_flex()
                    .h(px(40.))
                    .px_3()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .text_color(muted)
                    .child(licon("check").size_4().flex_none())
                    .child(t.st_all_good),
            )
        });

        use gpui_component::button::{Button, ButtonVariants};
        use gpui_component::menu::{DropdownMenu, PopupMenuItem};

        let start_btn = |id: SharedString, icon: &'static str, label: String| {
            h_flex()
                .id(id)
                .flex_none()
                .h(px(36.))
                .px_3()
                .gap_2()
                .items_center()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .border_1()
                .border_color(border)
                .text_color(fg)
                .hover(move |s| s.bg(accent))
                .child(licon(icon).size_4())
                .child(label)
        };
        let providers = crate::agent_providers::visible_providers(cx);
        let default_p = crate::agent_providers::default_agent(cx);
        let default_id = default_p.id();
        let default_label = (t.new_with_agent)(default_p.name());
        let (c_primary, c_menu, c_term) = (cwd.to_path_buf(), cwd.to_path_buf(), cwd.to_path_buf());
        let view = cx.entity();
        let manage_label = t.manage_agents;
        let menu_items: Vec<(&'static str, &'static str, Hsla, String)> = providers
            .iter()
            .map(|p| (p.id(), p.icon(), super::common::agent_brand_color(Some(p.id()), fg), (t.new_with_agent)(p.name())))
            .collect();
        let default_icon_color = super::common::agent_brand_color(Some(default_id), primary_fg);
        // 开始页始终保持一行 3 个主入口(Split Button 选 Agent + 打开终端 + 打开文件),
        // 哪怕启用 10 个 Agent 也不会撑爆成按钮墙:点左半边直接起常用 Agent,点右半边小箭头切换其他已启用的 Agent 或管理 Agent
        let agent_split = h_flex()
            .flex_none()
            .h(px(36.))
            .rounded_md()
            .bg(primary)
            .text_color(primary_fg)
            .items_stretch()
            .child(
                h_flex()
                    .id("start-agent-primary")
                    .h_full()
                    .pl_3()
                    .pr_2p5()
                    .gap_2()
                    .items_center()
                    .rounded_l_md()
                    .text_sm()
                    .cursor_pointer()
                    .hover(move |s| s.opacity(0.88))
                    .child(licon(default_p.icon()).size_4().text_color(default_icon_color))
                    .child(default_label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.spawn_agent_terminal(&c_primary, default_id, None, None, true, window, cx);
                    })),
            )
            .child(div().my_auto().w(px(1.)).h(px(18.)).bg(primary_fg.opacity(0.25)))
            .child(
                // 用 primary 变体 + 撑满 36px 高度;GPUI 的 overflow_hidden 只按矩形裁不按圆角裁,
                // 右半边必须显式 rounded_r_md() 才和外层圆角一致
                Button::new("start-agent-choose")
                    .primary()
                    .h_full()
                    .w(px(30.))
                    .px_0()
                    .rounded_none()
                    .rounded_r_md()
                    .border_0()
                    .shadow_none()
                    .icon(licon("chevron-down").size_3p5().text_color(primary_fg))
                    .dropdown_menu(move |menu, _w, _cx| {
                        let menu = menu_items.iter().fold(menu, |menu, (id, icon, color, label)| {
                            let (v, c, aid) = (view.clone(), c_menu.clone(), *id);
                            menu.item(PopupMenuItem::new(label.clone()).icon(licon(icon).text_color(*color)).on_click(move |_, window, cx| {
                                v.update(cx, |this, cx| {
                                    this.spawn_agent_terminal(&c, aid, None, None, true, window, cx);
                                });
                            }))
                        });
                        menu.separator().item(PopupMenuItem::new(manage_label).icon(licon("sliders-horizontal")).on_click(
                            |_, _, cx| {
                                super::settings::open_at(super::settings::Section::Agent, cx);
                            },
                        ))
                    }),
            );
        // 分屏后终端那块可能只有 320 宽:放不下时整组折行居中
        let start = h_flex()
            .w_full()
            .flex_wrap()
            .justify_center()
            .gap_2()
            .child(agent_split)
            .child(start_btn("start-term".into(), "terminal", t.st_open_terminal.into()).on_click(cx.listener(move |this, _, window, cx| {
                this.spawn_shell_terminal(&c_term, &c_term, window, cx);
            })))
            // 打开文件:用 gtree 自己的编辑器 —— 右边摊开文件树,再弹出 ⌘P 找文件(挑一个就在主区域打开、能改能存)
            .child(start_btn("start-editor".into(), "file-text", t.st_open_editor.into()).on_click(cx.listener(move |this, _, window, cx| {
                this.show_right_tab(super::root::RightTab::Files, cx);
                if !this.quick_open {
                    this.toggle_quick_open(window, cx);
                }
            })));

        let key = |k: &'static str| {
            div()
                .flex_none()
                .min_w(px(22.))
                .h(px(22.))
                .px_1()
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .border_1()
                .border_color(border)
                .bg(secondary)
                .text_xs()
                .text_color(muted)
                .child(k)
        };
        let shortcut = |label: &'static str, keys: &[&'static str]| {
            h_flex()
                .w_full()
                .h(px(28.))
                .items_center()
                .child(div().flex_1().text_sm().text_color(muted).child(label))
                .child(h_flex().gap_1().children(keys.iter().copied().map(key)))
        };
        let title = if !is_git {
            w.name.clone()
        } else if w.is_detached {
            t.st_detached.to_string()
        } else {
            w.branch.clone()
        };
        let sub = if !is_git {
            t.st_plain_folder.to_string()
        } else if w.is_main {
            (t.st_main_wt)(&w.name)
        } else {
            w.name.clone()
        };

        div()
            .id("start-page")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(
                // 宽的时候 560,分屏后块窄了跟着窄(内容按块宽排,不被两边裁掉)。
                // 竖向用 `my_auto` 居中而不是 `justify_center`:块矮了放不下时后者把顶上一截推到可滚范围外(看不到也滚不到)
                v_flex()
                    .flex_none()
                    .my_auto()
                    .w_full()
                    .max_w(px(560.))
                    .px_4()
                    .py_8()
                    .items_center()
                    .gap_5()
                    // 没连上 Claude Code / 需要更新时的提示条(原来在工作台顶上)
                    .children(super::claude_section::render_hint_card(cx))
                    .child(
                        v_flex()
                            .items_center()
                            .gap_1()
                            // gtree 的 logo(圆角已经画在图里,见 CLAUDE.md「macOS 自定义图标不会自动加圆角」)
                            .child(img(gtree_logo()).size(px(88.)))
                            .child(div().mt_2().text_xl().font_weight(FontWeight::SEMIBOLD).text_color(fg).child(title))
                            .child(div().text_sm().text_color(muted).child(sub)),
                    )
                    .child(facts_card)
                    // 「看是哪些」展开的同改清单(和原来工作台里的一样)
                    // 只列和这条线有关的;这条线没有同改就不显示(展开状态是全局的,换到别的线不能把别人的清单带过去)
                    .when(overlap > 0, |d| {
                        d.children(
                            self.render_overlap_banner(Some(&w.name), cx)
                                .and_then(|b| self.overlap_reveal.wrap(div().w_full().rounded_lg().border_1().border_color(border).overflow_hidden().child(b))),
                        )
                    })
                    .child(start)
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(360.))
                            .pt_2()
                            .child(shortcut(t.st_key_new, &["⌘", "T"]))
                            .child(shortcut(t.st_key_history, &["⌘", "Y"]))
                            .child(shortcut(t.st_key_files, &["⌥", "⌘", "B"]))
                            .child(shortcut(t.st_key_changes, &["⌃", "⇧", "G"])),
                    ),
            )
            .into_any_element()
    }

    /// 调试版验收用(GTREE_DEBUG_START_ACTS,见 app.rs):选中名叫 `wt` 的 worktree,替用户按开始页上的一个按钮。
    /// 按钮:push / pushforce / pull / rebase / remove / mr / changes / which / files;select = 只选中不按 —— 和点按钮走同一个 `start_page_act`。
    pub(crate) fn debug_start_act(&mut self, wt: &str, act: &str, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.workspace.read(cx).worktrees.iter().position(|w| w.name == wt);
        let Some(ix) = found else {
            eprintln!("[start-acts] 找不到 worktree {wt}");
            return;
        };
        self.workspace.update(cx, |ws, cx| ws.switch_worktree(ix, cx));
        let path = self.workspace.read(cx).worktrees[ix].path.clone();
        let act = match act {
            "push" => Act::Git(GitOp::Push, String::new()),
            "pushforce" => Act::Git(GitOp::PushForce, String::new()),
            "pull" => Act::Git(GitOp::Pull, String::new()),
            "rebase" => Act::Git(GitOp::Rebase, format!("origin/{}", gtree_core::git_ops::default_branch(&path))),
            "remove" => Act::Git(GitOp::WorktreeRemove, String::new()),
            "mr" => Act::CreateMr,
            "changes" => Act::Overview(false),
            "which" => Act::Overview(true),
            "select" => {
                self.close_changes(cx);
                return;
            }
            "files" => {
                self.show_right_tab(super::root::RightTab::Files, cx);
                if !self.quick_open {
                    self.toggle_quick_open(window, cx);
                }
                eprintln!("[start-acts] {wt}:files → 右面板={:?} ⌘P 开着={}", self.right_tab, self.quick_open);
                return;
            }
            other => {
                eprintln!("[start-acts] 不认识的按钮 {other}");
                return;
            }
        };
        eprintln!("[start-acts] {wt}:{}", match &act { Act::Git(op, _) => op.label().to_string(), Act::CreateMr => "CreateMr".into(), Act::Overview(w) => format!("Overview({w})"), _ => "?".into() });
        self.start_page_act(ix, act, window, cx);
        eprintln!("[start-acts]   → 右面板={:?} 同改清单展开={}", self.right_tab, self.overlap_expanded);
    }

    fn start_page_act(&mut self, ix: usize, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            // 推送 / 拉取 / 变基都会改变和主分支的差距:跑完时 run_git_op 会标过期重算
            Act::Git(op, arg) => self.request_git_op(ix, op, arg, None, window, cx),
            Act::Menu(op) => self.handle_git_menu(ix, op, window, cx),
            Act::CreateMr => self.create_mr_flow(ix, String::new(), window, cx),
            Act::OpenMr(url) => cx.open_url(&url),
            // 看改动:右面板切到「改动」,主区域直接打开 diff(只切右面板的话,中间什么都没变,用户看不到改了什么)
            Act::Overview(false) => {
                self.show_right_tab(super::root::RightTab::Changes, cx);
                self.open_changes(None, cx);
            }
            // 同改清单就地展开在开始页上(工作台取消了)
            Act::Overview(true) => {
                self.overlap_expanded = !self.overlap_expanded;
                let open = self.overlap_expanded;
                self.slide_to(|t| &mut t.overlap_reveal.slide, open, cx);
                cx.notify();
            }
        }
    }
}

/// 开始页要用到的路径集合(给 RootView 字段用的类型别名)。
pub(crate) type LineVs = std::collections::HashMap<PathBuf, (Instant, Option<(String, u32, u32)>)>;
