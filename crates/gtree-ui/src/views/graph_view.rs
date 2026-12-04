//! Graph:GPU canvas 绘制的泳道提交图 + 右侧 Stash 抽屉 + 底部 commit 详情抽屉。
//!
//! 布局由 core 的 `graph::layout` 算好(每行自包含连线段),这里只负责画与交互。
//! 抽屉高度动画走阻尼插值,且必须放在虚拟列表**之外**(见 CLAUDE.md 动画准则)。
use gpui::prelude::*;
use gpui::*;
use gpui_component::input::Input;
use gpui_component::menu::ContextMenuExt;
use gpui_component::scroll::ScrollableElement;
use gpui_component::text::TextView;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme, Icon};

use crate::state::workspace::GitOp;
use super::common::*;
use super::root::*;
// commit 抽屉里的改动文件列表复用 Diff 的文件树渲染
use super::diff_view::*;

/// 提交图行高(单行,与 uniform_list 等高约束一致)。
pub(crate) const GRAPH_ROW_H: f32 = 30.0;

/// 泳道列间距。
pub(crate) const GRAPH_LANE_W: f32 = 16.0;

/// 最多绘制的列数(更深的合并历史裁剪到此,保证缩进可控)。
pub(crate) const GRAPH_MAX_LANES: usize = 14;

/// 泳道调色板见 `tokens::lane`(深浅各一套)。
fn lane_color(idx: usize) -> Hsla {
    super::tokens::lane(idx)
}

/// 单行提交图渲染数据(自包含,适配虚拟滚动)。
#[derive(Clone)]
pub(crate) struct GraphRowItem {
    edges: Vec<gtree_core::GraphEdge>,
    node_lane: usize,
    node_color: usize,
    is_head: bool,
    oid: String,
    /// 完整 oid(右键操作用)
    full_oid: String,
    /// ref 标签 + 该分支被哪个 worktree 签出(仅本地分支可能为 Some)
    /// (ref, 签出它的 worktree 名, 是否已合并进主分支)
    refs: Vec<(gtree_core::RefLabel, Option<String>, bool)>,
    message: String,
    author: String,
    ts: i64,
    /// 命中搜索 → 高亮背景
    hit: bool,
    /// 被高级筛选排除 → 淡化
    dim: bool,
}

/// 提交图逐行数据缓存的键:哪个 workspace、它 notify 过几次,加上各个筛选条件。
#[derive(PartialEq)]
pub(crate) struct GraphItemsKey {
    ws: EntityId,
    ws_gen: u64,
    query: String,
    author: String,
    time: Option<(i64, i64)>,
    show_tags: bool,
    hide_merged: bool,
}

/// 筛选按钮 / 分支下拉上写的分支现状;None = 全部分支都画着(不用提)。
fn graph_branch_part(ws: &crate::state::workspace::WorkspaceState) -> Option<String> {
    use crate::state::workspace::GraphBranchMode as Mode;
    let t = &crate::i18n::t().graph;
    match ws.graph_branch_mode {
        Mode::Manual => Some((t.br_manual_n)(ws.graph_shown().map(|v| v.len()).unwrap_or(0))),
        Mode::All => Some(t.all_branches.to_string()),
        Mode::Auto => ws.graph_shown().map(|v| (t.br_auto_n)(v.len(), ws.branch_choices().len())),
    }
}

/// 单行图形(泳道竖线 + 贝塞尔连线 + 节点圆点),用 GPU canvas 逐行切片绘制。
fn graph_canvas(
    edges: Vec<gtree_core::GraphEdge>,
    node_lane: usize,
    node_color: usize,
    is_head: bool,
    gutter: f32,
    bg: Hsla,
    muted: Hsla,
) -> impl IntoElement {
    canvas(
        move |_bounds, _window, _cx| {},
        move |bounds, _state, window, _cx| {
            let left = bounds.origin.x;
            let top = bounds.origin.y;
            let cl = |l: usize| l.min(GRAPH_MAX_LANES - 1);
            let lane_x =
                |l: usize| left + px(cl(l) as f32 * GRAPH_LANE_W + GRAPH_LANE_W / 2.0);
            let y_at = |t: f32| top + px(t * GRAPH_ROW_H);

            // 连线段(超出上限的线不画:挤到最后一列上会被看成一条连续的线)
            for e in edges.iter().filter(|e| e.from_lane < GRAPH_MAX_LANES && e.to_lane < GRAPH_MAX_LANES) {
                let x0 = lane_x(e.from_lane);
                let y0 = y_at(e.from_y);
                let x1 = lane_x(e.to_lane);
                let y1 = y_at(e.to_y);
                let mut pb = PathBuilder::stroke(px(2.0));
                pb.move_to(point(x0, y0));
                if e.from_lane == e.to_lane {
                    pb.line_to(point(x1, y1));
                } else {
                    // 竖直切线的 S 形三次贝塞尔:控制点取两端列、中点高度
                    let ctrl_y = y_at((e.from_y + e.to_y) / 2.0);
                    pb.cubic_bezier_to(point(x1, y1), point(x0, ctrl_y), point(x1, ctrl_y));
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, lane_color(e.color));
                }
            }

            // 线没画出来的提交:在最后一列外面画一个灰色空心小点,不冒充任何一条线
            if node_lane >= GRAPH_MAX_LANES {
                let cx0 = left + px(GRAPH_MAX_LANES as f32 * GRAPH_LANE_W + GRAPH_LANE_W / 2.0);
                let ncy = y_at(0.5);
                let (r, r2) = (3.5_f32, 2.0_f32);
                let ob = Bounds { origin: point(cx0 - px(r), ncy - px(r)), size: size(px(r * 2.0), px(r * 2.0)) };
                window.paint_quad(fill(ob, muted).corner_radii(Corners::all(px(r))));
                let ib = Bounds { origin: point(cx0 - px(r2), ncy - px(r2)), size: size(px(r2 * 2.0), px(r2 * 2.0)) };
                window.paint_quad(fill(ib, bg).corner_radii(Corners::all(px(r2))));
                return;
            }
            // 节点圆点
            let ncx = lane_x(node_lane);
            let ncy = y_at(0.5);
            let r = 4.5_f32;
            let nb = Bounds {
                origin: point(ncx - px(r), ncy - px(r)),
                size: size(px(r * 2.0), px(r * 2.0)),
            };
            window.paint_quad(fill(nb, lane_color(node_color)).corner_radii(Corners::all(px(r))));
            // HEAD 节点画成空心环
            if is_head {
                let r2 = 2.0_f32;
                let ib = Bounds {
                    origin: point(ncx - px(r2), ncy - px(r2)),
                    size: size(px(r2 * 2.0), px(r2 * 2.0)),
                };
                window.paint_quad(fill(ib, bg).corner_radii(Corners::all(px(r2))));
            }
        },
    )
    .w(px(gutter))
    .h(px(GRAPH_ROW_H))
    .flex_none()
}

/// 单行提交(图形 + refs 标签 + message + 时间/作者/oid)。
#[allow(clippy::too_many_arguments)]
fn graph_row(
    it: GraphRowItem,
    gutter: f32,
    bg: Hsla,
    fg: Hsla,
    muted: Hsla,
    head_fg: Hsla,
    primary: Hsla,
    chip_bg: Hsla,
    hover_bg: Hsla,
    border: Hsla,
    hit_bg: Hsla,
    sel_bg: Hsla,
    idx: usize,
    wt_idx: usize,
    selected: bool,
    view: Entity<RootView>,
    mono: gpui::SharedString,
) -> gpui::AnyElement {
    let GraphRowItem {
        edges,
        node_lane,
        node_color,
        is_head,
        oid,
        full_oid,
        refs,
        message,
        author,
        ts,
        hit,
        dim,
    } = it;

    let view_main = view.clone();
    let view_more = view.clone();
    // 供行级菜单收编 ref 操作(含被「+N」折叠的)
    let menu_refs = refs.clone();

    h_flex()
        .id(("graph-row", idx))
        .w_full()
        .h(px(GRAPH_ROW_H))
        .items_center()
        .gap_2()
        .overflow_hidden()
        // 分隔线不用 border:边框占 1px,泳道画布就少 1px,每行交界处竖线断开、横线从泳道底下露出来(用户报过)。
        // 改成从泳道右边开始、不占高度的细条,泳道上下两行接得上
        .relative()
        .child(div().absolute().bottom_0().left(px(gutter)).right_0().h(px(1.)).bg(border))
        .cursor_pointer()
        .when(hit, |s| s.bg(hit_bg))
        .when(selected, |s| s.bg(sel_bg))
        .when(dim, |s| s.opacity(0.32))
        .hover(|s| s.bg(hover_bg))
        .on_click(move |_, _window, cx| {
            view_main.update(cx, |this, cx| this.toggle_commit_expand(idx, cx));
        })
        .child(graph_canvas(edges, node_lane, node_color, is_head, gutter, bg, muted))
        // refs 标签:HEAD chip 在前;最多内联 1 个,其余折叠为「+N」点击 popover 看全部
        .child({
            let chip_color = lane_color(node_color);
            let total = refs.len();
            const MAX_INLINE: usize = 1;
            let inline: Vec<(gtree_core::RefLabel, Option<String>, bool)> =
                refs.iter().take(MAX_INLINE).cloned().collect();
            let overflow = total.saturating_sub(MAX_INLINE);
            let view_chip = view.clone();
            h_flex()
                .flex_none()
                .h(px(GRAPH_ROW_H))
                .gap_1()
                .items_center()
                .when(is_head, |this| {
                    this.child(
                        div()
                            .px_1p5()
                            .rounded_sm()
                            .bg(primary)
                            .text_color(head_fg)
                            .text_xs()
                            .child("HEAD"),
                    )
                })
                .children(inline.into_iter().map(move |(r, wt, merged)| {
                    ref_chip(r, wt, merged, chip_color, chip_bg, hover_bg, true, wt_idx, view_chip.clone(), false)
                }))
                .when(overflow > 0, |this| {
                    // 「+N」固定高度 chip,点击展开底部抽屉(抽屉头展示全部 tag)
                    this.child(
                        div()
                            .id(SharedString::from(format!("refs-more-{oid}")))
                            .flex_none()
                            .px_1p5()
                            .rounded_sm()
                            .bg(chip_bg)
                            .border_1()
                            .border_color(chip_color)
                            .text_color(chip_color)
                            .text_xs()
                            .cursor_pointer()
                            .hover(|s| s.bg(hover_bg))
                            .child(format!("+{overflow}"))
                            .on_click(move |_, _window, cx| {
                                view_more
                                    .update(cx, |this, cx| this.toggle_commit_expand(idx, cx));
                            }),
                    )
                })
        })
        // message(单行截断;line-height = 行高,文字盒与行等高,基线居中对齐)
        // hover 展示完整提交信息(标题 + 正文),解决单行被省略号截断看不全的问题
        .child({
            // 单行主题被截断时(较长)挂 tooltip 显示完整主题;短主题不打扰。
            // 完整正文不放 tooltip(过长会下飘挡内容),点击行在抽屉里看完整信息。
            let needs_tip = message.chars().count() > 48;
            let tip = message.clone();
            div()
                .id(("graph-msg", idx))
                .flex_1()
                .min_w_0()
                .text_sm()
                .line_height(px(GRAPH_ROW_H))
                .text_color(fg)
                .truncate()
                .child(message)
                .when(needs_tip, move |this| {
                    let tip = tip.clone();
                    this.tooltip(move |window, cx| {
                        Tooltip::new(tip.clone()).build(window, cx)
                    })
                })
        })
        // 右侧 meta:固定列宽 + 右对齐,保证跨行对齐
        .child(
            h_flex()
                .flex_none()
                .gap_3()
                .pl_2()
                .pr_2()
                .child(
                    h_flex().w(px(64.)).justify_end().child(
                        div()
                            .text_xs()
                            .line_height(px(GRAPH_ROW_H))
                            .text_color(muted)
                            .child(relative_time(ts)),
                    ),
                )
                .child(
                    h_flex().w(px(104.)).justify_end().child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .line_height(px(GRAPH_ROW_H))
                            .text_color(muted)
                            .child(format!("@{author}")),
                    ),
                )
                .child(
                    h_flex().w(px(60.)).justify_end().child(
                        div()
                            .font_family(mono)
                            .text_xs()
                            .line_height(px(GRAPH_ROW_H))
                            .text_color(muted)
                            .child(oid),
                    ),
                ),
        )
        // 右键:对该 commit 的唯一弹出层 —— commit 操作 + 该提交上各 ref(分支/tag)
        // 的操作以子菜单收编于此(行内 chip 不再单独弹菜单,避免双弹层)
        .context_menu({
            let menu_refs = menu_refs.clone();
            move |menu, window, cx| {
                let mk = |kind: CommitKind| {
                    Box::new(CommitMenu {
                        wt: wt_idx,
                        oid: full_oid.clone(),
                        kind,
                    }) as Box<dyn gpui::Action>
                };
                let mut menu = menu
                    .menu_with_icon(crate::i18n::t().graph.copy_hash, licon("copy"), mk(CommitKind::CopyHash))
                    .separator()
                    .menu_with_icon(crate::i18n::t().graph.create_branch_here, licon("git-branch-plus"), mk(CommitKind::CreateBranch))
                    .menu_with_icon(crate::i18n::t().graph.add_tag_here, licon("tag"), mk(CommitKind::AddTag))
                    .separator()
                    .menu_with_icon(crate::i18n::t().graph.cherry_pick, licon("cherry"), mk(CommitKind::CherryPick))
                    .menu_with_icon(crate::i18n::t().graph.revert, licon("undo-2"), mk(CommitKind::Revert))
                    .menu_with_icon(crate::i18n::t().graph.rebase_onto, licon("list-restart"), mk(CommitKind::RebaseOnto))
                    .submenu_with_icon(Some(licon("rotate-ccw")), crate::i18n::t().graph.reset_to, window, cx, {
                        let full_oid = full_oid.clone();
                        move |m, _w, _c| {
                            let mk = |kind: CommitKind| {
                                Box::new(CommitMenu {
                                    wt: wt_idx,
                                    oid: full_oid.clone(),
                                    kind,
                                }) as Box<dyn gpui::Action>
                            };
                            m.menu("Reset --soft", mk(CommitKind::ResetSoft))
                                .menu("Reset --mixed", mk(CommitKind::ResetMixed))
                                .menu("Reset --hard", mk(CommitKind::ResetHard))
                        }
                    });

                // ── 该提交上的 refs:每个 ref 一个子菜单(分支/tag 操作)──
                if !menu_refs.is_empty() {
                    menu = menu.separator();
                }
                for (r, _, _) in menu_refs.iter().take(8) {
                    use gtree_core::RefKind;
                    let kind = r.kind;
                    let name = r.name.clone();
                    // 远程分支裸名(切换/删除用);merge/rebase 用全名,语义精确
                    let bare = if kind == RefKind::RemoteBranch {
                        name.splitn(2, '/').nth(1).unwrap_or(&name).to_string()
                    } else {
                        name.clone()
                    };
                    let icon = match kind {
                        RefKind::LocalBranch => "git-branch",
                        RefKind::RemoteBranch => "cloud",
                        RefKind::Tag => "tag",
                        RefKind::Agent => "bot",
                    };
                    menu = menu.submenu_with_icon(
                        Some(licon(icon)),
                        name.clone(),
                        window,
                        cx,
                        move |m, _w, _c| {
                            let mkr = |op: GitOp, n: String| {
                                Box::new(RefMenu { wt: wt_idx, name: n, op })
                                    as Box<dyn gpui::Action>
                            };
                            match kind {
                                RefKind::LocalBranch => m
                                    .menu_with_icon(crate::i18n::t().graph.switch_to_branch, licon("arrow-left-right"), mkr(GitOp::BranchSwitch, bare.clone()))
                                    .menu_with_icon(crate::i18n::t().graph.push_branch, licon("arrow-up-from-line"), mkr(GitOp::PushBranch, bare.clone()))
                                    .separator()
                                    .menu_with_icon(crate::i18n::t().graph.merge_into_current, licon("git-merge"), mkr(GitOp::Merge, name.clone()))
                                    .menu_with_icon(crate::i18n::t().graph.rebase_onto, licon("list-restart"), mkr(GitOp::Rebase, name.clone()))
                                    .separator()
                                    .menu_with_icon(crate::i18n::t().graph.delete_local_branch, licon("trash-2"), mkr(GitOp::BranchDelete, bare.clone()))
                                    .menu_with_icon(crate::i18n::t().graph.delete_remote_branch, licon("trash-2"), mkr(GitOp::BranchDeleteRemote, bare.clone()))
                                    .menu_with_icon(crate::i18n::t().graph.delete_local_remote, licon("trash-2"), mkr(GitOp::BranchDeleteBoth, bare.clone())),
                                RefKind::RemoteBranch => m
                                    .menu_with_icon(crate::i18n::t().graph.switch_to_branch, licon("arrow-left-right"), mkr(GitOp::BranchSwitch, bare.clone()))
                                    .separator()
                                    .menu_with_icon(crate::i18n::t().graph.merge_into_current, licon("git-merge"), mkr(GitOp::Merge, name.clone()))
                                    .menu_with_icon(crate::i18n::t().graph.rebase_onto, licon("list-restart"), mkr(GitOp::Rebase, name.clone()))
                                    .separator()
                                    .menu_with_icon(crate::i18n::t().graph.delete_remote_branch, licon("trash-2"), mkr(GitOp::BranchDeleteRemote, bare.clone())),
                                RefKind::Tag => m
                                    .menu_with_icon(crate::i18n::t().graph.push_tag, licon("arrow-up-from-line"), mkr(GitOp::PushTag, bare.clone()))
                                    .separator()
                                    .menu_with_icon(crate::i18n::t().graph.delete_tag, licon("trash-2"), mkr(GitOp::TagDelete, bare.clone()))
                                    .menu_with_icon(crate::i18n::t().graph.delete_remote_tag, licon("trash-2"), mkr(GitOp::TagDeleteRemote, bare.clone()))
                                    .menu_with_icon(crate::i18n::t().graph.delete_local_remote, licon("trash-2"), mkr(GitOp::TagDeleteBoth, bare.clone())),
                                // 检查点不是分支:没有切换 / 合并之类的操作(看改动点提交本身)
                                RefKind::Agent => m,
                            }
                        },
                    );
                }
                menu
            }
        })
        .into_any_element()
}

/// 一个 ref 标签(分支/tag)。视觉语言按 kind 用 lucide 图标区分(不依赖颜色,色盲安全):
/// - 本地分支:git-branch 图标;若 synced(origin/同名 也指此 commit,两标签已在
///   core 合并)则尾部加淡化 cloud 图标 = 「远程已同步在此」,无云标 = 还没推。
/// - 远程分支:cloud 图标;显示名去掉 origin/ 前缀(空间还给分支名,
///   非 origin 的远程保留前缀以示来源)。
/// - tag:tag 图标。
/// 分支可双击切换;右键弹操作菜单。`wt` 为当前 active worktree。
/// `checked_out`:该分支被哪个 worktree 签出(Some = 尾部加 sprout + worktree 名)。
/// `with_menu`:是否带自身右键菜单。Graph 行内的 chip 传 false ——
/// 行级 commit 菜单是唯一弹出层(分支/tag 操作以子菜单收入其中),
/// 避免嵌套 context_menu 同时弹两个;抽屉头的 chip 传 true(无父级菜单)。
fn ref_chip(
    label: gtree_core::RefLabel,
    checked_out: Option<String>,
    merged: bool,
    color: Hsla,
    bg: Hsla,
    _hover_bg: Hsla,
    truncate: bool,
    wt: usize,
    view: Entity<RootView>,
    with_menu: bool,
) -> gpui::AnyElement {
    use gtree_core::RefKind;
    let name = label.name.clone();
    let kind = label.kind;
    // agent 检查点用 AI 色,和侧栏 / 工作台的 claude 状态同色,一眼和分支分开
    let color: Hsla = if kind == RefKind::Agent { super::tokens::ai() } else { color };
    // 远程分支裸名:去掉第一段(如 origin/feat/x → feat/x)
    let bare = if kind == RefKind::RemoteBranch {
        name.splitn(2, '/').nth(1).unwrap_or(&name).to_string()
    } else {
        name.clone()
    };
    // 显示名:origin/ 前缀以 cloud 图标替代;其他 remote(如 upstream/)保留前缀
    let display = if kind == RefKind::RemoteBranch {
        name.strip_prefix("origin/").unwrap_or(&name).to_string()
    } else {
        name.clone()
    };
    let is_branch = matches!(kind, RefKind::LocalBranch | RefKind::RemoteBranch);
    let mk = move |op: GitOp, n: String| {
        Box::new(RefMenu { wt, name: n, op }) as Box<dyn gpui::Action>
    };
    let bare_for_click = bare.clone();
    let name_full = name.clone(); // merge/rebase 目标用全名(远程含 origin/ 前缀)
    let view_click = view.clone();

    let chip = h_flex()
        .id(SharedString::from(format!("ref-{}", name)))
        .items_center()
        .gap_1()
        .px_1p5()
        .rounded_sm()
        .bg(bg)
        .border_1()
        // 已合并进主分支:整体淡化 + 尾部徽标,一眼区分「还活着的分支」
        .when(merged, |s| s.opacity(0.55))
        .border_color(color)
        .text_color(color)
        .text_xs()
        // 带 worktree 徽标时放宽截断宽度,给 worktree 名留空间
        .when(truncate, |s| {
            s.max_w(px(if checked_out.is_some() { 230. } else { 150. }))
        })
        .when(is_branch, |s| s.cursor_pointer())
        // kind 图标(lucide):git-branch 本地 / cloud 远程 / tag
        .child(
            Icon::default()
                .path(match kind {
                    RefKind::LocalBranch => "lucide/git-branch.svg",
                    RefKind::RemoteBranch => "lucide/cloud.svg",
                    RefKind::Tag => "lucide/tag.svg",
                    RefKind::Agent => "lucide/bot.svg",
                })
                .size_3()
                .text_color(color)
                .flex_none(),
        )
        .child(div().min_w_0().when(truncate, |s| s.truncate()).child({
            if with_menu {
                // 详情抽屉里的胶囊:文本用可选 TextView 渲染,支持鼠标拖选 + ⌘C 复制 tag / 分支名。
                // 用 html(而非 markdown)避免分支名里的下划线被当成斜体(如 feat/seo_locale_r)。
                let safe = display
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                TextView::html(SharedString::from(format!("ref-text-{name}")), SharedString::from(safe))
                    .selectable(true)
                    .into_any_element()
            } else {
                display.clone().into_any_element()
            }
        }))
        // 本地分支已与远程同步 → 尾部淡化云标
        .when(label.synced, |s| {
            s.child(
                Icon::default()
                    .path("lucide/cloud.svg")
                    .size_3()
                    .text_color(color.opacity(0.55))
                    .flex_none(),
            )
        })
        // 已合并徽标
        .when(merged, |s| {
            s.child(
                h_flex()
                    .flex_none()
                    .gap_0p5()
                    .items_center()
                    .child(licon("git-merge").size_3().flex_none())
                    .child(div().text_xs().child(crate::i18n::t().graph.merged)),
            )
        })
        // 该分支被某 worktree 签出 → 尾部 sprout + worktree 名(淡化)
        .when_some(checked_out, |s, wt_name| {
            s.child(
                h_flex()
                    .gap_0p5()
                    .items_center()
                    .flex_none()
                    .min_w_0()
                    .child(
                        Icon::default()
                            .path("lucide/sprout.svg")
                            .size_3()
                            .text_color(color.opacity(0.7))
                            .flex_none(),
                    )
                    .child(
                        div()
                            .max_w(px(90.))
                            .truncate()
                            .text_color(color.opacity(0.7))
                            .child(wt_name),
                    ),
            )
        })
        // 分支双击 → 切换
        .when(is_branch, |s| {
            s.on_click(move |ev: &ClickEvent, _w, cx| {
                cx.stop_propagation();
                if ev.click_count() >= 2 {
                    let bare = bare_for_click.clone();
                    view_click.update(cx, |this, cx| {
                        this.request_git_op(wt, GitOp::BranchSwitch, bare, None, _w, cx);
                    });
                }
            })
        })
        ;

    // Graph 行内 chip 不带自身菜单(行级 commit 菜单统一承载,见 graph_row)
    if !with_menu {
        return chip.into_any_element();
    }

    chip
        // 右键:branch-targeted 操作全集(切换/推送/merge/rebase;删除类沉底)。
        // merge/rebase 的目标用全名(远程为 origin/x,本地为 x),语义精确。
        .context_menu(move |menu, _w, _c| match kind {
            RefKind::LocalBranch => menu
                .menu_with_icon(crate::i18n::t().graph.switch_to_branch, licon("arrow-left-right"), mk(GitOp::BranchSwitch, bare.clone()))
                .menu_with_icon(crate::i18n::t().graph.push_branch, licon("arrow-up-from-line"), mk(GitOp::PushBranch, bare.clone()))
                .menu_with_icon(crate::i18n::t().graph.create_mr, licon("git-pull-request"), mk(GitOp::CreateMr, bare.clone()))
                .separator()
                .menu_with_icon(crate::i18n::t().graph.merge_into_current, licon("git-merge"), mk(GitOp::Merge, name_full.clone()))
                .menu_with_icon(crate::i18n::t().graph.rebase_onto, licon("list-restart"), mk(GitOp::Rebase, name_full.clone()))
                .separator()
                .menu_with_icon(crate::i18n::t().graph.delete_local_branch, licon("trash-2"), mk(GitOp::BranchDelete, bare.clone()))
                .menu_with_icon(crate::i18n::t().graph.delete_remote_branch, licon("trash-2"), mk(GitOp::BranchDeleteRemote, bare.clone()))
                .menu_with_icon(crate::i18n::t().graph.delete_local_remote, licon("trash-2"), mk(GitOp::BranchDeleteBoth, bare.clone())),
            RefKind::RemoteBranch => menu
                .menu_with_icon(crate::i18n::t().graph.switch_to_branch, licon("arrow-left-right"), mk(GitOp::BranchSwitch, bare.clone()))
                .menu_with_icon(crate::i18n::t().graph.create_mr, licon("git-pull-request"), mk(GitOp::CreateMr, bare.clone()))
                .separator()
                .menu_with_icon(crate::i18n::t().graph.merge_into_current, licon("git-merge"), mk(GitOp::Merge, name_full.clone()))
                .menu_with_icon(crate::i18n::t().graph.rebase_onto, licon("list-restart"), mk(GitOp::Rebase, name_full.clone()))
                .separator()
                .menu_with_icon(crate::i18n::t().graph.delete_remote_branch, licon("trash-2"), mk(GitOp::BranchDeleteRemote, bare.clone())),
            RefKind::Tag => menu
                .menu_with_icon(crate::i18n::t().graph.push_tag, licon("arrow-up-from-line"), mk(GitOp::PushTag, bare.clone()))
                .separator()
                .menu_with_icon(crate::i18n::t().graph.delete_tag, licon("trash-2"), mk(GitOp::TagDelete, bare.clone()))
                .menu_with_icon(crate::i18n::t().graph.delete_remote_tag, licon("trash-2"), mk(GitOp::TagDeleteRemote, bare.clone()))
                .menu_with_icon(crate::i18n::t().graph.delete_local_remote, licon("trash-2"), mk(GitOp::TagDeleteBoth, bare.clone())),
            RefKind::Agent => menu,
        })
        .into_any_element()
}

/// Stash 列表的一行:描述 + 时间 + 应用/弹出/丢弃。
#[allow(clippy::too_many_arguments)]
fn stash_row(
    reflog: String,
    message: String,
    date: String,
    wt_idx: usize,
    fg: Hsla,
    muted: Hsla,
    border: Hsla,
    accent: Hsla,
    hover_bg: Hsla,
    primary: Hsla,
    view: Entity<RootView>,
) -> gpui::AnyElement {
    // 操作小按钮
    let op_btn = |id: gpui::SharedString, label: &'static str, op: GitOp, color: Hsla, reflog: String, view: Entity<RootView>| {
        div()
            .id(id)
            .px_1p5()
            .py_0p5()
            .rounded_md()
            .text_xs()
            .text_color(color)
            .cursor_pointer()
            .hover(|s| s.bg(accent))
            .child(label)
            .on_click(move |_, window, cx| {
                let reflog = reflog.clone();
                view.update(cx, |this, cx| {
                    this.request_git_op(wt_idx, op, reflog, None, window, cx);
                });
            })
    };

    v_flex()
        .w_full()
        .px_3()
        .py_2()
        .gap_1()
        .border_b_1()
        .border_color(border)
        .hover(|s| s.bg(hover_bg))
        .child(div().text_sm().text_color(fg).truncate().child(message))
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .text_xs()
                .child(div().text_color(muted).flex_1().min_w_0().truncate().child(date))
                .child(op_btn(format!("stash-apply-{reflog}").into(), crate::i18n::t().graph.stash_apply, GitOp::StashApply, primary, reflog.clone(), view.clone()))
                .child(op_btn(format!("stash-pop-{reflog}").into(), crate::i18n::t().graph.stash_pop, GitOp::StashPop, fg, reflog.clone(), view.clone()))
                .child(op_btn(format!("stash-drop-{reflog}").into(), crate::i18n::t().graph.stash_drop, GitOp::StashDrop, super::tokens::danger(), reflog.clone(), view.clone())),
        )
        .into_any_element()
}

impl RootView {
    // ───────────────────────── Graph 内容 ─────────────────────────
    /// 提交历史页。打开的是普通文件夹(还不是 git 仓库)时,没有提交可画:说明一句 + 「创建 Git 仓库」。
    pub(crate) fn render_graph(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.workspace.read(cx).is_git {
            return self.render_graph_inner(cx).into_any_element();
        }
        let theme = cx.theme();
        let (fg, muted, primary, primary_fg) = (theme.foreground, theme.muted_foreground, theme.primary, theme.primary_foreground);
        let t = &crate::i18n::t().graph;
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .px_8()
            .child(licon("git-branch-plus").size_8().text_color(muted))
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).text_color(fg).child(t.not_git_title))
            .child(div().max_w(px(460.)).text_sm().text_color(muted).text_center().child(t.not_git_desc))
            .child(
                h_flex()
                    .id("graph-git-init")
                    .mt_2()
                    .h(px(36.))
                    .px_4()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .bg(primary)
                    .text_color(primary_fg)
                    .text_sm()
                    .cursor_pointer()
                    .child(licon("git-branch-plus").size_4())
                    .child(GitOp::Init.label())
                    .on_click(cx.listener(|this, _, window, cx| this.request_git_op(0, GitOp::Init, String::new(), None, window, cx))),
            )
            .into_any_element()
    }

    fn render_graph_inner(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let ws = self.workspace.read(cx);
        let (fg, muted, border, mono, bg) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.mono_font_family.clone(),
            theme.background,
        );
        let head_fg = theme.primary_foreground;
        let primary = theme.primary;
        let chip_bg = theme.secondary;
        let hover_bg = theme.muted;
        // 搜索命中的底色:琥珀淡底(和编辑器里查找高亮一个意思)
        let hit_bg: Hsla = super::tokens::warn().opacity(0.22);

        // ── 筛选条件 ──
        let query = self.graph_search.read(cx).value().trim().to_lowercase();
        let author_q = self.graph_author.read(cx).value().trim().to_lowercase();
        let time_win = self.graph_time_filter.window_secs();
        let now = {
            use std::time::{SystemTime, UNIX_EPOCH};
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        };
        let has_search = !query.is_empty();
        let has_dim = !author_q.is_empty() || time_win.is_some();
        // 当前 active worktree 的 HEAD oid(图中以空心环标记 + 进入时定位到它)
        let wt_head = ws
            .active_worktree_info()
            .map(|w| w.head.clone())
            .unwrap_or_default();

        // 通过 author + time 筛选?
        let passes = |n: &gtree_core::CommitNode| -> bool {
            (author_q.is_empty() || n.author.to_lowercase().contains(&author_q))
                && time_win.map(|w| n.timestamp >= now - w).unwrap_or(true)
        };
        // 命中搜索词?(message / oid / 作者 / 分支标签)
        let hits = |n: &gtree_core::CommitNode| -> bool {
            has_search
                && (n.message.to_lowercase().contains(&query)
                    || n.oid.to_lowercase().contains(&query)
                    || n.author.to_lowercase().contains(&query)
                    || n.refs.iter().any(|r| r.name.to_lowercase().contains(&query)))
        };

        // 组装逐行渲染数据(图形布局来自 core::layout,与 graph_nodes 对齐)。
        // 按 (workspace 及其变更次数, 筛选条件) 缓存:以前每帧都复制每条提交的连线 / 信息 / 标签和整个已合并集合,
        // 搜索时每条再小写化 4 次 —— 鼠标一动、终端一输出就是一遍。workspace 一 notify(`on_workspace_changed`)就算变了
        let show_tags = self.graph_show_tags;
        let hide_merged = self.graph_hide_merged;
        let cache_key = GraphItemsKey {
            ws: self.workspace.entity_id(),
            ws_gen: self.ws_gen,
            query: query.clone(),
            author: author_q.clone(),
            // 时间筛选跟着「现在」走:按分钟算一次就够
            time: time_win.map(|w| (w, now / 60)),
            show_tags,
            hide_merged,
        };
        let cached = self.graph_items_cache.borrow().as_ref().filter(|(k, _)| *k == cache_key).map(|(_, v)| v.clone());
        let items: std::rc::Rc<Vec<GraphRowItem>> = match cached {
            Some(v) => v,
            None => {
                let merged_set = &ws.merged_refs;
                // 分支 → 签出它的 worktree 名(分支标签上展示「在哪个 worktree」)
                let wt_by_branch: std::collections::HashMap<String, String> = ws
                    .worktrees
                    .iter()
                    .map(|w| (w.branch.clone(), w.name.clone()))
                    .collect();
                let items: Vec<GraphRowItem> = ws
                    .graph_nodes
                    .iter()
                    .enumerate()
                    .map(|(idx, n)| {
                        let row = ws.graph_rows.get(idx);
                        let pass = passes(n);
                        GraphRowItem {
                            edges: row.map(|r| r.edges.clone()).unwrap_or_default(),
                            node_lane: row.map(|r| r.node_lane).unwrap_or(0),
                            node_color: row.map(|r| r.node_color).unwrap_or(0),
                            is_head: !wt_head.is_empty() && n.oid.starts_with(&wt_head),
                            oid: n.oid.chars().take(7).collect(),
                            full_oid: n.oid.clone(),
                            refs: {
                                let enrich = |r: &gtree_core::RefLabel| {
                                    let wt = (r.kind == gtree_core::RefKind::LocalBranch)
                                        .then(|| wt_by_branch.get(&r.name).cloned())
                                        .flatten();
                                    let merged = merged_set.contains(&r.name);
                                    (r.clone(), wt, merged)
                                };
                                // 隐藏 tag 时行内只留分支标签;开启「隐藏已合并」时
                                // 滤掉已并入主分支的分支标签(降噪;commit 抽屉仍显示全部)
                                n.refs
                                    .iter()
                                    .filter(|r| show_tags || r.kind != gtree_core::RefKind::Tag)
                                    .filter(|r| {
                                        !hide_merged
                                            || r.kind == gtree_core::RefKind::Tag
                                            || !merged_set.contains(&r.name)
                                    })
                                    .map(enrich)
                                    .collect()
                            },
                            message: n.message.clone(),
                            author: n.author.clone(),
                            ts: n.timestamp,
                            hit: pass && hits(n),
                            dim: has_dim && !pass,
                        }
                    })
                    .collect();
                let items = std::rc::Rc::new(items);
                *self.graph_items_cache.borrow_mut() = Some((cache_key, items.clone()));
                items
            }
        };

        // 进入 Graph 时定位到当前 worktree 的 HEAD 行。
        //
        // **只有定位成功才清标志**。切 worktree 会异步重载图,而 `active_worktree`
        // 是同步就改掉的 —— 于是数据回来之前会先渲染一帧:新的 HEAD 配旧的 graph_rows,
        // 必然找不到。以前在这里无条件清标志,等真数据到了反而不再定位了。
        // 加载中就留着标志等下一帧;加载完仍找不到才放弃(HEAD 不在已加载范围内)。
        if self.graph_locate_head.get() {
            if let Some(i) = items.iter().position(|it| it.is_head) {
                self.graph_scroll.scroll_to_item(i, ScrollStrategy::Center);
                self.graph_locate_head.set(false);
            } else if !ws.loading && !items.is_empty() {
                self.graph_locate_head.set(false);
            }
        }

        // 搜索命中的行索引(供导航 + 计数)
        let match_indices: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, it)| it.hit)
            .map(|(i, _)| i)
            .collect();
        let match_total = match_indices.len();
        let cursor = if match_total == 0 {
            0
        } else {
            self.graph_match_cursor % match_total
        };

        let loading = ws.loading;
        let max_lanes = ws
            .graph_rows
            .iter()
            .map(|r| r.lane_count)
            .max()
            .unwrap_or(1)
            .max(1);
        // 超出上限的线不画,线没画出来的提交在最后一列外面留一个小点:那时多留一列
        let gutter = max_lanes.min(GRAPH_MAX_LANES) as f32 * GRAPH_LANE_W
            + if max_lanes > GRAPH_MAX_LANES { GRAPH_LANE_W } else { 0.0 }
            + 8.0;
        let count = items.len();
        let has_more = ws.graph_has_more;
        let ws_entity = self.workspace.clone();
        let scroll = self.graph_scroll.clone();

        // ── 工具栏:搜索 + 匹配导航 + 筛选开关 ──
        // 提交人 / 时间开着几项;分支另说(自动挑选不算用户加的筛选,不高亮)
        let other_filters = (!author_q.is_empty() as usize) + (time_win.is_some() as usize);
        let branch_part = graph_branch_part(ws);
        let manual = ws.graph_branch_mode == crate::state::workspace::GraphBranchMode::Manual;
        let filter_label = {
            let t = &crate::i18n::t().graph;
            match (&branch_part, other_filters) {
                (Some(b), 0) => format!("{} · {b}", t.filter),
                (Some(b), n) => format!("{} · {b} · {}", t.filter, (t.filter_more)(n)),
                (None, 0) => t.filter.to_string(),
                (None, n) => (t.filter_n)(n),
            }
        };
        let filter_lit = manual || other_filters > 0;
        let stash_count = ws.stashes.len();
        let toolbar = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(div().flex_1().child(Input::new(&self.graph_search)))
            .when(has_search, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(if match_total == 0 {
                            crate::i18n::t().graph.no_match.to_string()
                        } else {
                            format!("{}/{}", cursor + 1, match_total)
                        }),
                )
                .child(nav_btn("graph-prev", "chevron-up", fg, hover_bg, cx.listener(|this, _, _, cx| {
                    this.graph_nav_match(-1, cx);
                })))
                .child(nav_btn("graph-next", "chevron-down", fg, hover_bg, cx.listener(|this, _, _, cx| {
                    this.graph_nav_match(1, cx);
                })))
            })
            .child(
                h_flex()
                    .id("graph-filter-toggle")
                    .gap_1()
                    .items_center()
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(if self.graph_filter_open || filter_lit {
                        primary
                    } else {
                        border
                    })
                    .text_sm()
                    .text_color(fg)
                    .cursor_pointer()
                    .hover(|s| s.bg(hover_bg))
                    .child(filter_label)
                    .child(licon("chevron-down").size_3().flex_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.graph_filter_open = !this.graph_filter_open;
                        this.graph_branch_pick = false;
                        this.graph_time_pick = false;
                        cx.notify();
                    })),
            )
            // Tag 标签显隐开关(亮边框 = 显示中;tag 多的仓库可关掉降噪)
            .child(
                h_flex()
                    .id("graph-tags-toggle")
                    .px_2p5()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .border_color(if self.graph_show_tags { primary } else { border })
                    .text_sm()
                    .text_color(if self.graph_show_tags { fg } else { muted })
                    .cursor_pointer()
                    .hover(|s| s.bg(hover_bg))
                    .child(Icon::default().path("lucide/tag.svg").size_3p5().flex_none())
                    .child(crate::i18n::t().graph.tb_tags)
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new(crate::i18n::t().graph.tb_tags_tip).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.graph_show_tags = !this.graph_show_tags;
                        cx.notify();
                    })),
            )
            // agent 泳道显隐(最近 3 天的检查点;亮 = 显示中)。会重新加载分支图
            .child({
                let on = self.workspace.read(cx).graph_agent_lanes;
                h_flex()
                    .id("graph-agent-toggle")
                    .px_2p5()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .border_color(if on { primary } else { border })
                    .text_sm()
                    .text_color(if on { fg } else { muted })
                    .cursor_pointer()
                    .hover(|s| s.bg(hover_bg))
                    .child(Icon::default().path("lucide/bot.svg").size_3p5().flex_none())
                    .child(crate::i18n::t().graph.tb_ai_turns)
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new(crate::i18n::t().graph.lanes_tip).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.workspace.update(cx, |ws, cx| ws.set_agent_lanes(!on, cx));
                        cx.notify();
                    }))
            })
            // 已合并分支标签显隐(亮 = 显示中,带「已合并」徽标;关 = 隐藏降噪)
            .child(
                h_flex()
                    .id("graph-merged-toggle")
                    .px_2p5()
                    .py_1()
                    .gap_1()
                    .items_center()
                    .rounded_md()
                    .border_1()
                    .border_color(if !self.graph_hide_merged { primary } else { border })
                    .text_sm()
                    .text_color(if !self.graph_hide_merged { fg } else { muted })
                    .cursor_pointer()
                    .hover(|s| s.bg(hover_bg))
                    .child(licon("git-merge").size_3p5().flex_none())
                    .child(crate::i18n::t().graph.tb_merged)
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new(crate::i18n::t().graph.tb_merged_tip).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.graph_hide_merged = !this.graph_hide_merged;
                        cx.notify();
                    })),
            )
            // 📦 Stash:切换右侧抽屉
            .child(
                h_flex()
                    .id("graph-stash-toggle")
                    .gap_1()
                    .items_center()
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(if self.graph_stash_open { primary } else { border })
                    .text_sm()
                    .text_color(fg)
                    .cursor_pointer()
                    .hover(|s| s.bg(hover_bg))
                    .child(licon("package").size_3p5().flex_none())
                    .child((crate::i18n::t().graph.tb_stash)(stash_count))
                    .tooltip(|window, cx| {
                        gpui_component::tooltip::Tooltip::new(crate::i18n::t().graph.tb_stash_tip).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_stash_drawer(cx);
                    })),
            );

        let view = cx.entity();
        let expanded = self.graph_expanded;
        let active_wt = ws.active_worktree;
        let dirty_count = ws.active_worktree_info().map(|w| w.change_count).unwrap_or(0);
        let sel_bg = theme.accent;
        let list = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                uniform_list("graph-list", count, move |range, _window, cx| {
                    if has_more && range.end + 30 >= count {
                        ws_entity.update(cx, |ws, cx| ws.load_more_graph(cx));
                    }
                    range
                        .map(|idx| {
                            let it = items[idx].clone();
                            let selected = expanded == Some(idx);
                            graph_row(it, gutter, bg, fg, muted, head_fg, primary, chip_bg, hover_bg, border, hit_bg, sel_bg, idx, active_wt, selected, view.clone(), mono.clone())
                        })
                        .collect()
                })
                .track_scroll(&scroll)
                .size_full(),
            )
            .vertical_scrollbar(&scroll);

        // 左侧:工具栏 + 筛选 + 提交图 + 底部文件抽屉
        let working_view = cx.entity();
        let main_col = v_flex()
            .flex_1()
            .min_w_0()
            .child(toolbar)
            .when(self.graph_filter_open, |this| {
                this.child(self.render_graph_filter_panel(cx))
            })
            // 当前 worktree 未提交改动入口 → 点击在 Diff tab 查看
            .when(dirty_count > 0, |this| {
                this.child(
                    h_flex()
                        .id("graph-working-changes")
                        .w_full()
                        .flex_none()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .items_center()
                        .border_b_1()
                        .border_color(border)
                        .bg(super::tokens::tint(super::tokens::warn()))
                        .cursor_pointer()
                        .hover(|s| s.bg(hover_bg))
                        .child(div().text_color(super::tokens::warn()).child("●"))
                        .child(
                            div()
                                .flex_1()
                                .text_sm()
                                .text_color(fg)
                                .child((crate::i18n::t().graph.uncommitted_files)(dirty_count as usize)),
                        )
                        .child(div().flex_none().text_xs().text_color(muted).child(crate::i18n::t().graph.view_in_diff))
                        .on_click({
                            let view = working_view.clone();
                            move |_, _w, cx| {
                                view.update(cx, |this, cx| {
                                    this.active_tab = ActiveTab::Diff;
                                    this.workspace
                                        .update(cx, |ws, cx| ws.show_working_diff(None, cx));
                                    cx.notify();
                                });
                            }
                        }),
                )
            })
            .when(count == 0 && loading, |this| {
                this.child(div().flex_1().min_h_0().overflow_hidden().px_4().pt_1().child(skeleton_list(18, 30., false, false)))
            })
            .when(count == 0 && !loading, |this| {
                this.child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .text_color(muted)
                        .child(crate::i18n::t().graph.no_commits),
                )
            })
            .when(count > 0, |this| this.child(list))
            .when_some(self.render_graph_drawer(cx), |this, d| this.child(d));

        // 右侧:Stash 抽屉(横向阻尼动画挤压 graph;切 tab 时已隐藏)
        h_flex()
            .size_full()
            .items_stretch()
            .child(main_col)
            .when_some(self.render_stash_drawer(cx), |this, d| this.child(d))
            .into_any_element()
    }

    /// Graph 右侧 Stash 抽屉:列出当前 worktree 的 stash 栈 + 暂存/应用/弹出/丢弃。
    fn render_stash_drawer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.graph_stash_open && self.graph_stash_progress <= 0.001 {
            return None;
        }
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent, primary) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.secondary,
            theme.accent,
            theme.primary,
        );
        let head_fg = theme.primary_foreground;
        let hover_bg = theme.muted;
        let ws = self.workspace.read(cx);
        let wt_idx = ws.active_worktree;
        let wt_name = ws
            .active_worktree_info()
            .map(|w| w.branch.clone())
            .unwrap_or_default();
        let dirty = ws.active_worktree_info().map(|w| w.is_dirty).unwrap_or(false);
        let loading = ws.stash_loading;
        let stashes: Vec<(String, String, String)> = ws
            .stashes
            .iter()
            .map(|s| (s.reflog.clone(), s.message.clone(), s.date.clone()))
            .collect();
        let count = stashes.len();

        const STASH_W: f32 = 340.0;
        let w = px(STASH_W * self.graph_stash_progress.clamp(0.0, 1.0));
        let view = cx.entity();
        let scroll = self.graph_stash_scroll.clone();

        // 头部:标题 + 关闭
        let header = h_flex()
            .w_full()
            .flex_none()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(licon("package").size_3p5().text_color(fg).flex_none())
            .child(div().flex_1().min_w_0().truncate().text_sm().text_color(fg).child((crate::i18n::t().graph.stash_title)(&wt_name)))
            .child(div().text_xs().text_color(muted).child(format!("{count}")))
            .child(
                div()
                    .id("stash-close")
                    .px_1p5()
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(|s| s.text_color(fg))
                    .child(licon("x").size_3().flex_none())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_stash_drawer(cx))),
            );

        // 暂存当前改动(dirty 时可点)
        let create = h_flex()
            .w_full()
            .flex_none()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .id("stash-create")
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .text_sm()
                    .text_center()
                    .when(dirty, |s| s.bg(primary).text_color(head_fg).cursor_pointer())
                    .when(!dirty, |s| s.bg(secondary).text_color(muted))
                    .child(if dirty { crate::i18n::t().graph.stash_create } else { crate::i18n::t().graph.stash_nothing })
                    .when(dirty, |s| {
                        s.on_click(cx.listener(move |this, _, window, cx| {
                            this.request_git_op(wt_idx, GitOp::StashPush, String::new(), None, window, cx);
                        }))
                    }),
            );

        // stash 列表
        let body: AnyElement = if loading {
            v_flex().flex_1().items_center().justify_center().text_color(muted).text_sm().child(crate::i18n::t().graph.loading).into_any_element()
        } else if count == 0 {
            v_flex().flex_1().items_center().justify_center().text_color(muted).text_sm().child(crate::i18n::t().graph.no_stash).into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    uniform_list("stash-list", count, move |range, _w, _cx| {
                        range
                            .map(|i| {
                                let (reflog, message, date) = stashes[i].clone();
                                stash_row(reflog, message, date, wt_idx, fg, muted, border, accent, hover_bg, primary, view.clone())
                            })
                            .collect()
                    })
                    .track_scroll(&scroll)
                    .size_full(),
                )
                .vertical_scrollbar(&scroll)
                .into_any_element()
        };

        Some(
            v_flex()
                .w(w)
                .h_full()
                .flex_none()
                .overflow_hidden()
                .border_l_1()
                .border_color(border)
                .bg(theme.background)
                .child(header)
                .child(create)
                .child(body)
                .into_any_element(),
        )
    }

    /// 底部改动文件抽屉(阻尼动画展开/收起;tree / 平铺切换;文件列表虚拟滚动)。
    fn render_graph_drawer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.graph_expanded.is_none() && self.graph_drawer_progress <= 0.001 {
            return None;
        }
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent, mono) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.secondary,
            theme.accent,
            theme.mono_font_family.clone(),
        );
        let (add_color, del_color) = (Rgba::from(super::tokens::ok()), Rgba::from(super::tokens::danger()));
        let ws = self.workspace.read(cx);
        let idx = self.graph_expanded?;
        let node = ws.graph_nodes.get(idx);
        let title = node.map(|n| n.message.clone()).unwrap_or_default();
        let full_message = node.map(|n| n.full_message.clone()).unwrap_or_default();
        // 含正文(多行)才有「完整信息」可展开;单行主题头部已显示
        let has_body = full_message.contains('\n');
        let msg_open = self.graph_drawer_msg_open;
        let short_oid: String = node.map(|n| n.oid.chars().take(9).collect()).unwrap_or_default();
        let commit_refs: Vec<gtree_core::RefLabel> = node.map(|n| n.refs.clone()).unwrap_or_default();
        let drawer_merged = ws.merged_refs.clone();
        let ref_color = lane_color(ws.graph_rows.get(idx).map(|r| r.node_color).unwrap_or(0));
        let chip_bg = secondary;
        let chip_hover = theme.muted;
        let drawer_wt = ws.active_worktree;
        // 分支 → 签出它的 worktree 名(抽屉里的分支标签同样展示)
        let wt_by_branch: std::collections::HashMap<String, String> = ws
            .worktrees
            .iter()
            .map(|w| (w.branch.clone(), w.name.clone()))
            .collect();
        let loading = ws.commit_files_loading;
        let files = &ws.commit_files;
        let total = files.len();
        let (ins, del): (u32, u32) = files
            .iter()
            .fold((0, 0), |(a, d), f| (a + f.insertions, d + f.deletions));

        const DRAWER_MAX: f32 = 300.0;
        let h = px(DRAWER_MAX * self.graph_drawer_progress.clamp(0.0, 1.0));
        let tree_mode = self.graph_file_tree;
        let view = cx.entity();

        // 文件行数据:tree 模式构建目录树,total 模式平铺
        let rows: Vec<FileRow> = if tree_mode {
            build_file_tree(files)
        } else {
            files
                .iter()
                .map(|f| FileRow {
                    depth: 0,
                    is_dir: false,
                    name: f.path.clone(),
                    full_path: f.path.clone(),
                    status: Some(f.status),
                    ins: f.insertions,
                    del: f.deletions,
                })
                .collect()
        };
        let row_count = rows.len();
        let drawer_scroll = self.graph_drawer_scroll.clone();

        let toggle = |label: &'static str, active: bool, tree: bool, view: Entity<RootView>| {
            div()
                .id(label)
                .px_2()
                .py_0p5()
                .rounded_md()
                .text_xs()
                .text_color(if active { fg } else { muted })
                .when(active, |s| s.bg(secondary))
                .cursor_pointer()
                .child(label)
                .on_click(move |_, _w, cx| {
                    view.update(cx, |this, cx| {
                        this.graph_file_tree = tree;
                        cx.notify();
                    });
                })
        };

        let header = h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .font_family(mono.clone())
                    .text_xs()
                    .text_color(muted)
                    .child(short_oid),
            )
            .child({
                let d = div().id("graph-drawer-title").flex_1().min_w_0().text_sm().text_color(fg).truncate().child(title.clone());
                // 标题被截断时挂 tooltip 看完整主题(完整正文在下方 message 块展示)
                if title.chars().count() > 48 {
                    let tip = title.clone();
                    d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                } else {
                    d
                }
            })
            // 完整提交信息:有正文时显示切换按钮,点击展开/收起下方 message 块
            .when(has_body, |this| {
                let vmsg = view.clone();
                this.child(
                    h_flex()
                        .id("graph-drawer-msg-toggle")
                        .flex_none()
                        .gap_1()
                        .items_center()
                        .px_1p5()
                        .py_0p5()
                        .rounded_md()
                        .border_1()
                        .border_color(if msg_open { accent } else { border })
                        .text_xs()
                        .text_color(if msg_open { fg } else { muted })
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.muted))
                        .child(licon("message-square-text").size_3().flex_none())
                        .child(licon(if msg_open { "chevron-up" } else { "chevron-down" }).size_3().flex_none())
                        .on_click(move |_, _w, cx| {
                            vmsg.update(cx, |this, cx| {
                                this.graph_drawer_msg_open = !this.graph_drawer_msg_open;
                                cx.notify();
                            });
                        }),
                )
            })
            .child(div().text_xs().text_color(muted).child((crate::i18n::t().graph.n_files)(total)))
            .child(div().text_xs().text_color(add_color).child(format!("+{ins}")))
            .child(div().text_xs().text_color(del_color).child(format!("-{del}")))
            // tree / total 切换
            .child(
                h_flex()
                    .gap_1()
                    .child(toggle(crate::i18n::t().graph.tree, tree_mode, true, view.clone()))
                    .child(toggle(crate::i18n::t().graph.list, !tree_mode, false, view.clone())),
            )
            // 关闭
            .child(
                div()
                    .id("graph-drawer-close")
                    .px_1p5()
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(|s| s.text_color(fg))
                    .child(licon("x").size_3().flex_none())
                    .on_click({
                        let view = view.clone();
                        move |_, _w, cx| {
                            view.update(cx, |this, cx| this.toggle_commit_expand(idx, cx));
                        }
                    }),
            );

        let hover_bg = theme.muted;
        // 该 commit 的 oid + 首父(点文件跳 Diff tab 用)
        let commit_oid = node.map(|n| n.oid.clone()).unwrap_or_default();
        let commit_parent = node.and_then(|n| n.parents.first().cloned());
        let body = if loading {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(muted)
                .text_sm()
                .child(crate::i18n::t().graph.loading_changes)
                .into_any_element()
        } else if row_count == 0 {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(muted)
                .text_sm()
                .child(crate::i18n::t().graph.no_file_changes)
                .into_any_element()
        } else {
            let view2 = view.clone();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    uniform_list("graph-drawer-files", row_count, move |range, _w, _cx| {
                        range
                            .map(|i| {
                                file_row(i, &rows[i], fg, muted, hover_bg, add_color, del_color, mono.clone(), commit_oid.clone(), commit_parent.clone(), view2.clone())
                            })
                            .collect()
                    })
                    .track_scroll(&drawer_scroll)
                    .size_full(),
                )
                .vertical_scrollbar(&drawer_scroll)
                .into_any_element()
        };

        Some(
            v_flex()
                .w_full()
                .h(h)
                .flex_none()
                .overflow_hidden()
                .border_t_1()
                .border_color(accent)
                .bg(theme.background)
                .child(header)
                // 该 commit 的全部 tag / branch(可换行,完整名)
                .when(!commit_refs.is_empty(), |this| {
                    this.child(
                        div()
                            .w_full()
                            .flex_none()
                            .px_3()
                            .py_1p5()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .border_b_1()
                            .border_color(border)
                            .children({
                                let vr = view.clone();
                                commit_refs.into_iter().map(move |r| {
                                    let wt = (r.kind == gtree_core::RefKind::LocalBranch)
                                        .then(|| wt_by_branch.get(&r.name).cloned())
                                        .flatten();
                                    {
                                        let merged = drawer_merged.contains(&r.name);
                                        ref_chip(r, wt, merged, ref_color, chip_bg, chip_hover, false, drawer_wt, vr.clone(), true)
                                    }
                                })
                            }),
                    )
                })
                // 完整提交信息(标题 + 正文):头部按钮展开时显示,限高可滚,
                // 不挤占文件列表;单行主题已在头部展示,不重复。
                .when(has_body && msg_open, |this| {
                    // 用可选 TextView(markdown)渲染:支持鼠标拖选 + ⌘C 复制 / 全选,
                    // 正文按 markdown 渲染(与 GitHub 提交信息一致,bullet 列表更清晰)。
                    this.child(
                        div()
                            .id("graph-drawer-msg")
                            .w_full()
                            .flex_none()
                            .max_h(px(120.))
                            .overflow_y_scroll()
                            .px_3()
                            .py_2()
                            .border_b_1()
                            .border_color(border)
                            .text_sm()
                            .text_color(fg)
                            .child(
                                TextView::markdown("graph-drawer-msg-text", full_message.clone())
                                    .selectable(true),
                            ),
                    )
                })
                .child(body)
                .into_any_element(),
        )
    }

    /// 高级筛选面板:提交人 / 分支 / 时间段 + 清除。
    fn render_graph_filter_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent) = (
            theme.foreground,
            theme.muted_foreground,
            theme.border,
            theme.secondary,
            theme.accent,
        );
        let ws = self.workspace.read(cx);
        let branch_label = graph_branch_part(ws).unwrap_or_else(|| crate::i18n::t().graph.all_branches.to_string());

        v_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .border_b_1()
            .border_color(border)
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_none().text_xs().text_color(muted).child(crate::i18n::t().graph.author))
                            .child(div().w(px(160.)).child(Input::new(&self.graph_author))),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_none().text_xs().text_color(muted).child(crate::i18n::t().graph.branch))
                            // relative 容器:下拉浮层 absolute 锚定其下方,deferred 保证浮于 graph 之上
                            .child(
                                div()
                                    .relative()
                                    .child(filter_dropdown(
                                        "graph-branch-dd",
                                        branch_label,
                                        self.graph_branch_pick,
                                        fg,
                                        muted,
                                        border,
                                        secondary,
                                        accent,
                                        cx.listener(|this, _, _, cx| {
                                            this.graph_branch_pick = !this.graph_branch_pick;
                                            this.graph_time_pick = false;
                                            cx.notify();
                                        }),
                                    ))
                                    .when(self.graph_branch_pick, |d| {
                                        d.child(deferred(
                                            div()
                                                .absolute()
                                                .top(px(30.))
                                                .left_0()
                                                .child(self.render_graph_branch_options(cx)),
                                        ))
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_none().text_xs().text_color(muted).child(crate::i18n::t().graph.time))
                            .child(
                                div()
                                    .relative()
                                    .child(filter_dropdown(
                                        "graph-time-dd",
                                        self.graph_time_filter.label().to_string(),
                                        self.graph_time_pick,
                                        fg,
                                        muted,
                                        border,
                                        secondary,
                                        accent,
                                        cx.listener(|this, _, _, cx| {
                                            this.graph_time_pick = !this.graph_time_pick;
                                            this.graph_branch_pick = false;
                                            cx.notify();
                                        }),
                                    ))
                                    .when(self.graph_time_pick, |d| {
                                        d.child(deferred(
                                            div()
                                                .absolute()
                                                .top(px(30.))
                                                .left_0()
                                                .child(self.render_graph_time_options(cx)),
                                        ))
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("graph-filter-clear")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .text_sm()
                            .text_color(muted)
                            .cursor_pointer()
                            .hover(|s| s.text_color(fg))
                            .child(crate::i18n::t().graph.clear_filters)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.graph_author
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                this.graph_time_filter = GraphTimeFilter::All;
                                this.graph_branch_pick = false;
                                this.graph_time_pick = false;
                                this.workspace.update(cx, |ws, cx| {
                                    ws.clear_graph_branch_filter(cx);
                                });
                                cx.notify();
                            })),
                    ),
            )
    }

    /// 分支筛选:顶上选模式(自动挑选 / 显示全部;手动时是「按你的勾选显示 · 恢复自动」),
    /// 下面是分支列表(图上显示的在前、打勾;未显示的按最近提交排),勾一下就转成手动。
    fn render_graph_branch_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::state::workspace::GraphBranchMode as Mode;
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent, primary) =
            (theme.foreground, theme.muted_foreground, theme.border, theme.secondary, theme.accent, theme.primary);
        let t = &crate::i18n::t().graph;
        let ws = self.workspace.read(cx);
        let mode = ws.graph_branch_mode;
        let current = ws.current_branch();
        let main = ws.main_branch_name();
        let choices = ws.branch_choices();
        let shown = ws.graph_shown();
        let overflow = gtree_core::graph::max_lanes(&ws.graph_rows) > GRAPH_MAX_LANES;

        // 列表项:None = 分组标题(文字放在第二项),Some = 分支 (名字, 勾没勾)
        let mut items: Vec<(Option<(String, bool)>, &'static str)> = Vec::new();
        match &shown {
            None => items.extend(choices.iter().map(|b| (Some((b.name.clone(), true)), ""))),
            Some(list) => {
                items.push((None, t.group_shown));
                items.extend(list.iter().map(|b| (Some((b.clone(), true)), "")));
                items.push((None, t.group_hidden));
                let mut rest: Vec<_> = choices.iter().filter(|b| !list.contains(&b.name)).collect();
                rest.sort_by_key(|b| std::cmp::Reverse(b.time));
                items.extend(rest.into_iter().map(|b| (Some((b.name.clone(), false)), "")));
            }
        }
        let count = items.len();
        let view = cx.entity();
        let scroll = self.graph_filter_branch_scroll.clone();

        let radio = |id: &'static str, label: &'static str, desc: Option<&'static str>, on: bool, target: Mode| {
            let view = view.clone();
            h_flex()
                .id(id)
                .w_full()
                .px_3()
                .py_1p5()
                .gap_2()
                .items_start()
                .cursor_pointer()
                .hover(|s| s.bg(accent))
                .child(
                    div()
                        .mt(px(3.))
                        .size(px(12.))
                        .flex_none()
                        .rounded_full()
                        .border_1()
                        .border_color(if on { primary } else { muted })
                        .when(on, |d| d.child(div().m(px(2.)).size(px(6.)).rounded_full().bg(primary))),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .child(div().text_sm().text_color(fg).child(label))
                        .children(desc.map(|d| div().text_xs().text_color(muted).child(d))),
                )
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.workspace.update(cx, |ws, cx| ws.set_graph_branch_mode(target, cx));
                        cx.notify();
                    });
                })
        };
        let header = if mode == Mode::Manual {
            let view = view.clone();
            h_flex()
                .px_3()
                .py_2()
                .gap_1()
                .items_center()
                .text_sm()
                .child(div().text_color(muted).child(format!("{} ·", t.manual_banner)))
                .child(
                    div()
                        .id("graph-branch-back-auto")
                        .text_color(primary)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child(t.back_to_auto)
                        .on_click(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.workspace.update(cx, |ws, cx| ws.set_graph_branch_mode(Mode::Auto, cx));
                                cx.notify();
                            });
                        }),
                )
                .into_any_element()
        } else {
            v_flex()
                .py_1()
                .child(radio("graph-branch-auto", t.pick_auto, Some(t.pick_auto_desc), mode == Mode::Auto, Mode::Auto))
                .child(radio("graph-branch-all", t.pick_all, None, mode == Mode::All, Mode::All))
                .into_any_element()
        };

        v_flex()
            .w(px(380.))
            .border_1()
            .border_color(border)
            .rounded_md()
            .bg(secondary)
            .shadow_lg()
            .overflow_hidden()
            .child(div().flex_none().border_b_1().border_color(border).child(header))
            .child(
                div().relative().h(px(260.)).child(
                    uniform_list("graph-branch-opts", count, move |range, _window, _cx| {
                        range
                            .map(|i| {
                                let (item, title) = items[i].clone();
                                let Some((name, checked)) = item else {
                                    return h_flex()
                                        .id(("gbo", i))
                                        .w_full()
                                        .h(px(30.))
                                        .px_3()
                                        .items_end()
                                        .pb_1()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(title);
                                };
                                let locked = current.as_deref() == Some(name.as_str());
                                let tag = if locked {
                                    Some(crate::i18n::t().graph.tag_current)
                                } else if main.as_deref() == Some(name.as_str()) {
                                    Some(crate::i18n::t().graph.tag_main)
                                } else {
                                    None
                                };
                                let view = view.clone();
                                h_flex()
                                    .id(("gbo", i))
                                    .w_full()
                                    .h(px(30.))
                                    .px_3()
                                    .items_center()
                                    .gap_2()
                                    .text_sm()
                                    .text_color(if checked { fg } else { muted })
                                    .when(!locked, |d| d.cursor_pointer().hover(|s| s.bg(accent)))
                                    .child(div().w(px(12.)).flex_none().when(checked, |d| d.child(licon("check").size_3())))
                                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                                    .children(tag.map(|t| div().flex_none().text_xs().text_color(muted).child(t)))
                                    .on_click(move |_, _window, cx| {
                                        if locked {
                                            return;
                                        }
                                        let name = name.clone();
                                        view.update(cx, |this, cx| {
                                            this.workspace.update(cx, |ws, cx| ws.toggle_graph_branch_filter(name, cx));
                                            cx.notify();
                                        });
                                    })
                            })
                            .collect()
                    })
                    .track_scroll(&scroll)
                    .size_full(),
                )
                .vertical_scrollbar(&scroll),
            )
            .when(overflow && mode != Mode::Auto, |d| {
                d.child(
                    div().flex_none().px_3().py_2().border_t_1().border_color(border).text_xs().text_color(muted).child(t.too_many_lines),
                )
            })
    }

    /// 时间段筛选选项。
    fn render_graph_time_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, secondary, accent) =
            (theme.foreground, theme.muted_foreground, theme.border, theme.secondary, theme.accent);
        let current = self.graph_time_filter;

        v_flex()
            .w(px(180.))
            .border_1()
            .border_color(border)
            .rounded_md()
            .bg(secondary)
            .shadow_lg()
            .py_1()
            .children(GraphTimeFilter::all().into_iter().enumerate().map(|(i, tf)| {
                let selected = tf == current;
                h_flex()
                    .id(("gto", i))
                    .w_full()
                    .px_3()
                    .py_1p5()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(if selected { fg } else { muted })
                    .cursor_pointer()
                    .hover(|s| s.bg(accent))
                    .child(div().w(px(12.)).when(selected, |d| d.child(licon("check").size_3())))
                    .child(tf.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.graph_time_filter = tf;
                        this.graph_time_pick = false;
                        cx.notify();
                    }))
            }))
    }

    /// 搜索匹配的上/下一个导航(delta=±1),滚动定位。
    pub(crate) fn graph_nav_match(&mut self, delta: i32, cx: &mut Context<Self>) {
        let query = self.graph_search.read(cx).value().trim().to_lowercase();
        if query.is_empty() {
            return;
        }
        let ws = self.workspace.read(cx);
        let now = {
            use std::time::{SystemTime, UNIX_EPOCH};
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        };
        let author_q = self.graph_author.read(cx).value().trim().to_lowercase();
        let time_win = self.graph_time_filter.window_secs();
        let matches: Vec<usize> = ws
            .graph_nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                let pass = (author_q.is_empty() || n.author.to_lowercase().contains(&author_q))
                    && time_win.map(|w| n.timestamp >= now - w).unwrap_or(true);
                pass && (n.message.to_lowercase().contains(&query)
                    || n.oid.to_lowercase().contains(&query)
                    || n.author.to_lowercase().contains(&query)
                    || n.refs.iter().any(|r| r.name.to_lowercase().contains(&query)))
            })
            .map(|(i, _)| i)
            .collect();
        if matches.is_empty() {
            return;
        }
        let total = matches.len();
        let next = ((self.graph_match_cursor as i32 + delta).rem_euclid(total as i32)) as usize;
        self.graph_match_cursor = next;
        self.graph_scroll
            .scroll_to_item(matches[next], ScrollStrategy::Center);
        cx.notify();
    }

    /// 点击 commit 行:展开/收起底部改动文件抽屉。
    fn toggle_commit_expand(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.graph_expanded == Some(idx) {
            // 收起
            self.graph_drawer_target = 0.0;
        } else {
            // 展开(或切到另一个 commit)
            self.graph_expanded = Some(idx);
            self.graph_drawer_target = 1.0;
            self.graph_drawer_file = None; // 回到文件列表
            let ws = self.workspace.read(cx);
            if let Some(node) = ws.graph_nodes.get(idx) {
                let oid = node.oid.clone();
                let parent = node.parents.first().cloned();
                self.workspace
                    .update(cx, |ws, cx| ws.load_commit_files(oid, parent, cx));
            }
        }
        self.start_drawer_anim(cx);
        cx.notify();
    }

    fn start_drawer_anim(&mut self, cx: &mut Context<Self>) {
        if self.graph_drawer_animating {
            return;
        }
        self.graph_drawer_animating = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                let done = this
                    .update(cx, |this, cx| {
                        let d = this.graph_drawer_target - this.graph_drawer_progress;
                        if d.abs() < 0.004 {
                            this.graph_drawer_progress = this.graph_drawer_target;
                            this.graph_drawer_animating = false;
                            // 收起到底 → 清空展开状态与文件
                            if this.graph_drawer_target == 0.0 {
                                this.graph_expanded = None;
                                this.workspace.update(cx, |ws, cx| ws.clear_commit_files(cx));
                            }
                            cx.notify();
                            true
                        } else {
                            // 阻尼系数 0.22:临界阻尼般的自然减速
                            this.graph_drawer_progress += d * 0.22;
                            cx.notify();
                            false
                        }
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        })
        .detach();
    }

    /// 切换 Graph 右侧 Stash 抽屉(横向阻尼动画,挤压 graph)。
    fn toggle_stash_drawer(&mut self, cx: &mut Context<Self>) {
        self.graph_stash_open = !self.graph_stash_open;
        self.graph_stash_target = if self.graph_stash_open { 1.0 } else { 0.0 };
        if self.graph_stash_open {
            self.workspace.update(cx, |ws, cx| ws.reload_stashes(cx));
        }
        self.start_stash_anim(cx);
        cx.notify();
    }

    /// 关闭 Stash 抽屉(切 tab 时调用)。
    pub(crate) fn close_stash_drawer(&mut self, cx: &mut Context<Self>) {
        if !self.graph_stash_open && self.graph_stash_progress == 0.0 {
            return;
        }
        self.graph_stash_open = false;
        self.graph_stash_target = 0.0;
        self.graph_stash_progress = 0.0; // 切 tab:立即隐藏,不留动画
        cx.notify();
    }

    fn start_stash_anim(&mut self, cx: &mut Context<Self>) {
        if self.graph_stash_animating {
            return;
        }
        self.graph_stash_animating = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                let done = this
                    .update(cx, |this, cx| {
                        let d = this.graph_stash_target - this.graph_stash_progress;
                        if d.abs() < 0.004 {
                            this.graph_stash_progress = this.graph_stash_target;
                            this.graph_stash_animating = false;
                            cx.notify();
                            true
                        } else {
                            this.graph_stash_progress += d * 0.22;
                            cx.notify();
                            false
                        }
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        })
        .detach();
    }
}
