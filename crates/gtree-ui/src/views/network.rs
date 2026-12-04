//! 「协作」视图:一张图看清所有项目、worktree、agent,以及 agent 之间的往来;
//! 图上任何一个 worktree 都能直接开始工作(新开 claude 会话,或问它现有的 agent)。
//!
//! - 左边是关系图:项目是卡片(依赖边连起来,被依赖的在右边),卡片里一行一个 worktree,
//!   行首是 claude 状态图标(和侧栏同一套);agent 之间最近的「看 / 问 / 托」画成连线,
//!   进行中的线加粗、目标端一个实心点(静态,不做逐帧动画)。
//! - 点一行 → 底部浮出输入框:「新开会话」在那里起一个 claude 并带上这句话、
//!   「问现有 agent」由它的会话分身回答、不打扰它。
//! - 右边是往来列表(调用链),点一条看完整的问题和回答。
//!
//! 数据在 `state/network.rs`,设计见 docs/agent-network.md。

use gpui::prelude::*;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;
use gpui_component::Sizable;
use gpui_component::{h_flex, v_flex, ActiveTheme, WindowExt};
use gtree_net::ledger::{Link, LinkAction, LinkStatus};
use std::path::{Path, PathBuf};

use super::common::*;
use super::root::*;
use crate::state::network::{PathCanon, ProjectNode};

/// 委派记录在待处理页挂多久(之后在协作图 / 历史里看)。
const DELEGATE_SHOWN_SECS: i64 = 6 * 3600;

const CARD_W: f32 = 264.;
const HEAD_H: f32 = 54.;
const ROW_H: f32 = 48.;
const PAD_B: f32 = 8.;
const COL_GAP: f32 = 80.;
/// 网格(没有依赖边)时卡片之间的间距
const GRID_GAP: f32 = 24.;
const ROW_GAP: f32 = 28.;
const ORIGIN: f32 = 32.;
/// 卡片从多高开始排:顶上留给图例
const TOP: f32 = 64.;
/// 往来线显示多久内的
const RECENT_SECS: i64 = 20 * 60;
/// 报「在干活」却这么久(分钟)没有任何更新,列进「也许要留意」。和 `agent::STALE_SECS` 一致:
/// 过了这个时间别处已按失联显示成空闲
const QUIET_MINS: i64 = gtree_core::agent::STALE_SECS / 60;
/// 待处理里「两条线改了同一批文件」最多列几组,多的收成一行「还有 N 组」
const MAX_OVERLAP_GROUPS: usize = 3;
/// 关系图缩放范围(自动适应也在这个范围里:宽高都按视口算,放不下就缩,缩到底再平移)
const ZOOM_MIN: f32 = 0.4;
const ZOOM_MAX: f32 = 1.6;
/// 关系图顶上留给图例的高度(图例不随缩放变大变小)
const LEGEND_H: f32 = 60.;

/// 顶部 agent 卡片


/// 卡片位置(相对画布左上角)。
#[derive(Clone, Copy)]
struct Card {
    x: f32,
    y: f32,
    h: f32,
}

struct Layout {
    cards: Vec<Card>,
    w: f32,
    h: f32,
}

/// 卡片里默认显示几个 worktree(其余收进「还有 N 个」,点开展开)
const MAX_ROWS: usize = 6;

/// 一张卡片里显示哪些 worktree(按下标,值得看的排前面)、还藏了几个。
/// 主工作树永远第一个,其余按「有 agent 在干活 > 开着 agent > 有改动 / 未推送 > 其他」排,同档保持原顺序。
fn visible_rows(p: &ProjectNode, expanded: bool, canon: &PathCanon) -> (Vec<usize>, usize) {
    let score = |w: &gtree_net::look::WorktreeEntry| -> u8 {
        if canon.same(&w.path, &p.project.root) {
            0
        } else if w.agent.as_ref().is_some_and(|a| a.phase != gtree_core::AgentPhase::Idle) {
            1
        } else if w.agent.is_some() {
            2
        } else if w.change_count > 0 || w.ahead > 0 {
            3
        } else {
            4
        }
    };
    let mut ix: Vec<usize> = (0..p.worktrees.len()).collect();
    ix.sort_by_key(|&i| score(&p.worktrees[i]));
    if expanded || ix.len() <= MAX_ROWS {
        return (ix, 0);
    }
    let hidden = ix.len() - MAX_ROWS;
    ix.truncate(MAX_ROWS);
    (ix, hidden)
}

/// 排版:有依赖关系的项目按「依赖链长度」分列排在上面(被依赖的往右);
/// 和谁都不相连的项目排成网格放在下面(列数按可用宽度算)。
/// `rows[i]` 是第 i 张卡片里的行数(含「还有 N 个 / 收起」那行)。
fn layout(projects: &[ProjectNode], rows: &[usize], deps: &[gtree_net::ledger::DepEdge], board_w: f32, canon: &PathCanon) -> Layout {
    let n = projects.len();
    let height = |i: usize| HEAD_H + rows[i].max(1) as f32 * ROW_H + PAD_B;
    let idx = |root: &Path| projects.iter().position(|p| canon.same(&p.project.root, root));
    let edges: Vec<(usize, usize)> = deps
        .iter()
        .filter_map(|e| Some((idx(&e.from)?, idx(&e.to)?)))
        .filter(|(a, b)| a != b)
        .collect();
    let connected: Vec<bool> = (0..n).map(|i| edges.iter().any(|&(a, b)| a == i || b == i)).collect();
    let mut cards = vec![Card { x: 0., y: 0., h: 0. }; n];

    // 有依赖关系的:分层
    let mut bottom = TOP;
    if connected.iter().any(|c| *c) {
        // rank[被依赖方] ≥ rank[依赖方] + 1;最多松弛 n 轮,有环也能停
        let mut rank = vec![0usize; n];
        for _ in 0..n {
            let mut changed = false;
            for &(a, b) in &edges {
                if rank[b] < rank[a] + 1 && rank[a] + 1 < n {
                    rank[b] = rank[a] + 1;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // 列号压紧:有环(A 依赖 B、B 也依赖 A,实测 npm 依赖会这样)时松弛会把两边的列号一直往上抬,
        // 排到第 3、4 列,前面空出几列 —— 图凭空变宽,自动缩放缩到底也放不下,被图区右边裁掉
        let mut used: Vec<usize> = (0..n).filter(|&i| connected[i]).map(|i| rank[i]).collect();
        used.sort_unstable();
        used.dedup();
        for i in 0..n {
            rank[i] = used.iter().position(|&r| r == rank[i]).unwrap_or(0);
        }
        let mut col_y = vec![TOP; n.max(1)];
        for i in (0..n).filter(|&i| connected[i]) {
            let c = rank[i];
            let h = height(i);
            cards[i] = Card { x: ORIGIN + c as f32 * (CARD_W + COL_GAP), y: col_y[c], h };
            col_y[c] += h + ROW_GAP;
        }
        bottom = col_y.iter().copied().fold(TOP, f32::max) + ROW_GAP;
    }

    // 不相连的:网格,往最矮的那列放
    let cols = (((board_w - ORIGIN * 2. + GRID_GAP) / (CARD_W + GRID_GAP)).floor() as usize).clamp(1, n.max(1));
    let mut col_y = vec![bottom; cols];
    for i in (0..n).filter(|&i| !connected[i]) {
        let c = (0..cols).min_by(|a, b| col_y[*a].total_cmp(&col_y[*b])).unwrap_or(0);
        let h = height(i);
        cards[i] = Card { x: ORIGIN + c as f32 * (CARD_W + GRID_GAP), y: col_y[c], h };
        col_y[c] += h + GRID_GAP;
    }
    let w = cards.iter().map(|c| c.x + CARD_W).fold(0., f32::max) + ORIGIN;
    let h = cards.iter().map(|c| c.y + c.h).fold(0., f32::max) + ORIGIN + 160.;
    Layout { cards, w, h }
}

/// 连线(相对画布左上角的坐标)。
enum Wire {
    /// 项目依赖:从依赖方卡片右边连到被依赖方卡片左边
    Dep { from: Point<Pixels>, to: Point<Pixels>, manual: bool },
    /// agent 之间的往来:行到行。`loop_right`:两端在同一列,从右侧绕出去再回来
    Link { from: Point<Pixels>, to: Point<Pixels>, color: Hsla, running: bool, loop_right: bool },
}

fn bezier(from: Point<Pixels>, to: Point<Pixels>) -> (Point<Pixels>, Point<Pixels>) {
    let dx = ((to.x - from.x).abs() * 0.5).max(px(48.));
    let sign = if to.x >= from.x { 1. } else { -1. };
    (point(from.x + dx * sign, from.y), point(to.x - dx * sign, to.y))
}

/// 同一列两行之间的连线:两个控制点都往右伸出去,画成向外绕的弧,不穿过卡片。
fn loop_out(from: Point<Pixels>, to: Point<Pixels>) -> (Point<Pixels>, Point<Pixels>) {
    // 伸得太远会钻到隔壁一列的卡片底下:封顶在列间距以内
    let out = (px(56.) + (to.y - from.y).abs() * 0.15).min(px(COL_GAP * 0.9));
    (point(from.x + out, from.y), point(to.x + out, to.y))
}

/// shell 单引号转义:'…' 里的 ' 写成 '\''。
pub(crate) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 事情列表里的一行,键盘操作用(每次渲染时记下,按显示顺序)。
#[derive(Clone)]
pub(crate) struct NetRow {
    pub(crate) key: String,
    open: Option<PathBuf>,
    /// 这件事是哪个会话的:点了切到 gtree 里开着它的那个标签页
    session: Option<String>,
    expand: Option<i64>,
    dismissable: bool,
    msg: Option<(usize, String)>,
}

impl RootView {
    /// ⌘= / ⌘- 按倍数缩放关系图,⌘0(`None`)回到自动适应。只在协作视图里起作用。
    pub(crate) fn net_zoom_key(&mut self, factor: Option<f32>, cx: &mut Context<Self>) {
        if self.active_tab != ActiveTab::Network {
            return;
        }
        self.net_zoom = factor.map(|f| (self.net_zoom_now * f).clamp(ZOOM_MIN, ZOOM_MAX));
        cx.notify();
    }

    /// 缩放到 `next`,让指针(`anchor`,窗口坐标)底下那一点不动 —— 地图的习惯,捏合 / ⌘+滚轮用。
    pub(crate) fn net_zoom_at(&mut self, next: f32, anchor: Point<Pixels>, cx: &mut Context<Self>) {
        let (z0, z1) = (self.net_zoom_now, next.clamp(ZOOM_MIN, ZOOM_MAX));
        if let Some(b) = self.net_view_bounds.get() {
            // 画布坐标 c = (p - offset) / z;缩放后让同一个 c 还落在 p 上
            let p = anchor - b.origin;
            let off = self.net_board_scroll.offset();
            let k = z1 / z0.max(0.01);
            let next_off = point(p.x - (p.x - off.x) * k, p.y - (p.y - off.y) * k);
            self.net_board_scroll.set_offset(point(next_off.x.min(px(0.)), next_off.y.min(px(0.))));
        }
        self.net_zoom = Some(z1);
        self.net_zoom_now = z1;
        cx.notify();
    }

    /// 进出协作视图时开 / 停后台刷新。
    pub(crate) fn network_visibility(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.network.update(cx, |n, cx| n.set_active(visible, cx));
    }

    /// 队友的留言「交给我的 AI」:本人确认过了才送。送到哪:这个项目里正在干活的 AI 优先
    /// (它下一次跑工具时看到),其次最近的会话 —— 它停在 gtree 的内嵌终端里就直接当一条提问送进去
    /// (停着的 AI 自己不会醒);一个 AI 都没有就新开一个,首条消息就是这段话。
    pub(crate) fn deliver_team_message(&mut self, wi: usize, m: gtree_net::team::TeamMessage, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = self.workspaces.get(wi).cloned() else { return };
        let text = gtree_net::team::message_for_agent(&m);
        let (root, sessions) = {
            let w = ws.read(cx);
            let mut s: Vec<gtree_core::AgentState> = w
                .agent_sessions
                .iter()
                .filter(|a| !a.session.is_empty() && !gtree_core::worktree::is_ai_temp_path(&a.workdir))
                .cloned()
                .collect();
            s.sort_by_key(|a| (!a.phase.is_busy(), std::cmp::Reverse(a.updated_at)));
            (w.root.clone(), s)
        };
        let t = &crate::i18n::t().network;
        let wt_name = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let note = match sessions.first() {
            Some(a) if !a.phase.is_busy() && self.paste_into_claude(&a.workdir, &text, cx) => (t.msg_typed)(&wt_name(&a.workdir)),
            Some(a) => {
                let (wd, session, from) = (a.workdir.clone(), a.session.clone(), m.from_name.clone());
                let q = text.clone();
                cx.background_executor()
                    .spawn(async move {
                        if let Ok(l) = gtree_net::ledger::Ledger::open_default() {
                            let _ = l.start_link(
                                LinkAction::Tell,
                                LinkStatus::Pending,
                                &gtree_net::ledger::NewLink {
                                    from_session: format!("{}{from}", gtree_net::guard::TEAM_FROM),
                                    from_workdir: wd.clone(),
                                    to_session: session,
                                    to_workdir: wd,
                                    question: q,
                                },
                            );
                        }
                    })
                    .detach();
                (t.msg_queued)(&wt_name(&a.workdir))
            }
            None => {
                self.net_start_session(root.clone(), text, window, cx);
                (t.msg_new)(&wt_name(&root))
            }
        };
        ws.update(cx, |ws, cx| ws.finish_team_message(m.id.clone(), "delivered", cx));
        window.push_notification(note, cx);
    }

    /// 「新开会话」:切到那个项目和 worktree,在它的 AI tab 里起一个 claude,首条消息就是这句话。
    fn net_start_session(&mut self, workdir: PathBuf, prompt: String, window: &mut Window, cx: &mut Context<Self>) {
        // 项目根从协作数据里查(刷新时已经知道),不在主线程跑 git
        if let Some(root) = self.network.read(cx).project_root_of(&workdir) {
            self.open_workspace(root, window, cx);
        }
        // worktree 列表可能还在后台加载:记下来,加载好了再切(见 `apply_pending_worktree`)
        self.pending_worktree = Some(workdir.clone());
        self.apply_pending_worktree(cx);
        self.spawn_ai_terminal_with(&workdir, None, Some(&prompt), true, window, cx);
        // 记一笔「你 → 托 → 那里」,往来列表和图上能看到是从哪开的工
        let wd = workdir.clone();
        cx.background_executor()
            .spawn(async move {
                if let Ok(l) = gtree_net::ledger::Ledger::open_default() {
                    if let Ok(id) = l.start_link(
                        LinkAction::Delegate,
                        LinkStatus::Done,
                        &gtree_net::ledger::NewLink { to_workdir: wd, question: prompt, ..Default::default() },
                    ) {
                        let _ = l.finish_link(id, LinkStatus::Done, "已在这里新开 claude 会话", 0, 0.0, "");
                    }
                }
            })
            .detach();
        self.set_tab(ActiveTab::Chat, cx);
    }

    /// 跳到某个 worktree 的某个视图(agent 卡片:点卡片进它的 AI tab,「时间线」进时间线)。
    fn net_open(&mut self, workdir: PathBuf, tab: ActiveTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = self.network.read(cx).project_root_of(&workdir) {
            self.open_workspace(root, window, cx);
        }
        self.pending_worktree = Some(workdir);
        self.apply_pending_worktree(cx);
        self.set_tab(tab, cx);
    }

    /// 第一屏「待处理」:只回答「现在有没有要我处理的事?没有的话 AI 们在干什么?」
    /// (行设计与文案由产品子 agent 定稿、按截图验收,见 docs/ui.md「待处理」)
    ///
    /// - 在等你 / 出错了 / 和队友撞到同一处 / 队友留话:红色浅底,进侧栏角标。
    /// - 也许要留意:两条线都在改同一批文件、在干活却很久没动静、一个 AI 等另一个 AI 回答太久、
    ///   你在图上问的 AI 回答了(点开就地看)。都能「知道了」收起,不进角标。
    /// - 正在干活:一行一个;它正在问别的 AI、别人给它留了话,挂在这一行下面(AI 之间的往来只在这里出现,
    ///   不再单列一栏 —— 协调挂在当事那一行上,「互相看得见」才一眼可见)。
    /// - **整行可点**(去它的会话);次要操作是悬停才出现的图标按钮。↑↓ 选行、↩ 进去、⌫ 收起。
    /// - 没连上 Claude Code 时不说「一切正常」,那是骗人;给「连上」。
    fn render_net_inbox(&self, width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, accent, primary, secondary) =
            (theme.foreground, theme.muted_foreground, theme.accent, theme.primary, theme.secondary);
        let (danger, warn, ai) = (super::tokens::danger(), super::tokens::warn(), super::tokens::ai());
        let t = &crate::i18n::t().network;
        let net = self.network.read(cx);
        let now = gtree_net::ledger::now_secs();
        let short = |q: &str| super::overview::clip(&human_line(q), 60);

        // ── 收集 ──
        struct Item {
            key: String,
            icon: &'static str,
            color: Hsla,
            text: String,
            /// 挂在下面的灰字(它在问谁、谁给它留了话)
            subs: Vec<String>,
            since: Option<i64>,
            /// 点整行去哪(它的会话)
            open: Option<PathBuf>,
            /// 是哪个会话的(点了切到开着它的那个标签页,不只是那个 worktree)
            session: Option<String>,
            /// 点整行就地展开的内容(你问的 AI 的回答):(往来 id, 回答)
            expand: Option<(i64, String)>,
            overlap: Option<(usize, gtree_core::OverlapEntry)>,
            /// 队友撞车:「看对方的改动」(哪个项目, 撞上的那条)
            team: Option<(usize, gtree_net::team::Collision)>,
            /// 队友的留言:「交给我的 AI」/「知道了」(哪个项目, 那条留言)
            msg: Option<(usize, gtree_net::team::TeamMessage)>,
            /// 红色浅底(在等你那一组)
            urgent: bool,
            dismissable: bool,
            /// 悬停提示:去回复它 / 去看看
            tip: &'static str,
        }
        let item = |key: String, icon: &'static str, color: Hsla, text: String| Item {
            key,
            icon,
            color,
            text,
            subs: Vec::new(),
            since: None,
            open: None,
            session: None,
            expand: None,
            overlap: None,
            team: None,
            msg: None,
            urgent: false,
            dismissable: true,
            tip: t.row_tip_view,
        };
        // AI 之间正在进行的往来 / 留话,按两端的 worktree 挂到对应那一行下面
        let place_of = |id: i64| net.places.get(&id).cloned().unwrap_or_default();
        let subs_for = |path: &Path| -> Vec<String> {
            let mut out = Vec::new();
            for l in &net.links {
                let (from, to) = place_of(l.id);
                let from = if l.from_workdir.as_os_str().is_empty() { t.you.to_string() } else { from };
                match l.action {
                    LinkAction::Ask
                        if crate::state::network::NetworkState::is_running(l, now)
                            && net.canon.same(&l.from_workdir, path) =>
                    {
                        out.push((t.sub_asking)(&to, &short(&l.question)));
                    }
                    LinkAction::Tell if net.canon.same(&l.to_workdir, path) => match l.status {
                        // 收件会话已经结束的永远送不到(这一行上现在跑的是另一个会话),别挂在它下面
                        LinkStatus::Pending if net.live_sessions.contains(&l.to_session) => {
                            out.push((t.sub_tell_pending)(&from, &short(&l.question)))
                        }
                        LinkStatus::Done if now - l.ts < RECENT_SECS => {
                            out.push((t.sub_tell_done)(&from, &short(&l.question)))
                        }
                        _ => {}
                    },
                    // 委派(agent 把活交给别的线、用户批准过的):最近 6 小时内的,两头各挂一行
                    LinkAction::Delegate if now - l.ts < DELEGATE_SHOWN_SECS => {
                        if net.canon.same(&l.to_workdir, path) {
                            out.push((t.sub_delegated_from)(&from, &short(&l.question)));
                        } else if !l.from_workdir.as_os_str().is_empty() && net.canon.same(&l.from_workdir, path) {
                            out.push((t.sub_delegated_to)(&to, &short(&l.question)));
                        }
                    }
                    _ => {}
                }
            }
            out
        };
        let mut urgent: Vec<Item> = Vec::new();
        // 进了「待处理」的被迫停下:(种类 + 恢复时刻, 会话名, 那一句),用来把同一种额度 / 账号问题合成一行
        let mut stops: Vec<(Option<(gtree_core::InterruptKind, Option<i64>)>, String, String)> = Vec::new();
        let mut watch: Vec<Item> = Vec::new();
        let mut busy: Vec<Item> = Vec::new();
        for p in &net.projects {
            for w in &p.worktrees {
                if gtree_core::worktree::is_ai_temp_path(&w.path) {
                    continue;
                }
                let place = format!("{} / {}", p.project.name, w.name);
                let (phase, _) = self.net_agent(w, cx);
                let st = w.agent.as_ref().map(|a| &a.state);
                let updated = st.map(|s| s.updated_at).unwrap_or(0);
                match phase {
                    Some(gtree_core::AgentPhase::Waiting) => {
                        let what = st.map(|s| crate::i18n::agent_detail(&s.detail)).unwrap_or_default();
                        urgent.push(Item {
                            since: (updated > 0).then_some(updated),
                            open: Some(w.path.clone()),
                            session: st.map(|s| s.session.clone()),
                            subs: subs_for(&w.path),
                            urgent: true,
                            // 在等你的 AI 不能「知道了」—— 它真的在等,收起来它也还在等
                            dismissable: false,
                            tip: t.row_tip_reply,
                            ..item(format!("wait|{}|{updated}", w.path.display()), "bell-ring", danger, (t.waiting_line)(&place, &what))
                        });
                    }
                    // 被迫停下(额度用完、断网、要重新登录……):要你处理的进「待处理」;断网、额度还没到点的是琥珀,
                    // 放在「也许要留意」、不算数(见 views/stopped.rs)
                    Some(gtree_core::AgentPhase::Error) => match self.net_stop(w, cx) {
                        Some(i) if !super::stopped::urgent(&i, now) => watch.push(Item {
                            open: Some(w.path.clone()),
                            session: st.map(|s| s.session.clone()),
                            dismissable: false,
                            ..item(format!("stop|{}|{}", w.path.display(), i.at), super::stopped::icon(&i), warn, (t.error_line)(&place, &super::stopped::subtitle(&i, now)))
                        }),
                        stop => {
                            let what = stop.as_ref().map(|i| super::stopped::subtitle(i, now)).unwrap_or_else(|| crate::i18n::t().stop.tag_other.to_string());
                            let icon = stop.as_ref().map_or("circle-alert", super::stopped::icon);
                            stops.push((stop.map(|i| (i.kind, i.resets_at)), place.clone(), what.clone()));
                            urgent.push(Item {
                                since: (updated > 0).then_some(updated),
                                open: Some(w.path.clone()),
                                session: st.map(|s| s.session.clone()),
                                urgent: true,
                                ..item(format!("err|{}|{updated}", w.path.display()), icon, danger, (t.error_line)(&place, &what))
                            })
                        }
                    },
                    Some(ph) if ph.is_busy() => {
                        let doing = st
                            .map(|s| {
                                let p = human_line(&s.prompt);
                                if p.is_empty() { crate::i18n::agent_detail(&s.detail) } else { super::overview::clip(&p, 80) }
                            })
                            .unwrap_or_default();
                        let text = if doing.is_empty() { place.clone() } else { format!("{place}  {doing}") };
                        busy.push(Item {
                            open: Some(w.path.clone()),
                            session: st.map(|s| s.session.clone()),
                            subs: subs_for(&w.path),
                            dismissable: false,
                            ..item(format!("busy|{}", w.path.display()), "loader-circle", ai, text)
                        });
                    }
                    _ => {
                        // 报的是「在干活」却 10 分钟以上没有任何更新:界面别处已经按失联当空闲显示
                        // (`AgentState::effective_phase`),这里照实说出来 —— 可能是长构建,也可能进程没了
                        if let Some(s) = st.filter(|s| s.phase.is_busy() && s.updated_at > 0) {
                            let quiet = (now - s.updated_at) / 60;
                            if quiet >= QUIET_MINS {
                                watch.push(Item {
                                    open: Some(w.path.clone()),
                                    session: Some(s.session.clone()),
                                    ..item(format!("quiet|{}|{}", w.path.display(), s.updated_at), "timer", warn, (t.quiet_line)(&place, quiet))
                                });
                            }
                        }
                    }
                }
            }
        }
        for l in &net.links {
            let (from, to) = place_of(l.id);
            let from_you = l.from_workdir.as_os_str().is_empty();
            match crate::state::network::NetworkState::shown(l, now) {
                // 一个 AI 在等另一个 AI 回答,太久了(一小时内的)
                crate::state::network::Shown::Lost if l.action == LinkAction::Ask && now - l.ts < 3600 => {
                    let who = if from_you { t.you.to_string() } else { from };
                    watch.push(Item {
                        open: (!from_you).then(|| l.from_workdir.clone()),
                        ..item(format!("lost|{}", l.id), "message-circle-question-mark", warn, (t.waiting_on_ai)(&who, &to, (now - l.ts) / 60))
                    });
                }
                // 你在图上问的 AI 回答了:点开就地看(一天内的)
                crate::state::network::Shown::Done | crate::state::network::Shown::Failed
                    if from_you && l.action == LinkAction::Ask && now - l.ts < 86_400 =>
                {
                    watch.push(Item {
                        since: Some(l.ts),
                        expand: Some((l.id, l.answer.clone())),
                        ..item(format!("ans|{}", l.id), "message-square-text", fg, (t.answer_ready)(&to))
                    });
                }
                _ => {}
            }
        }
        // 留了话但对方一直没收到(超过 10 分钟),而对方又不在上面任何一行里(空闲的会话不跑工具,
        // 挂在行下的话就哪儿都看不到):单独一行。只说值得你去催的:
        // - gtree 代发的自动通知(「我这一轮做完了」「我刚改了你也改过的…」)不算 —— AI 之间顺手告知一声,
        //   对方下次开口时自然收到,用不着你;
        // - 对方会话已经结束的不算 —— 再也送不到,点进去也只有一个空的开始页(用户报过)
        let shown_paths: Vec<PathBuf> = urgent.iter().chain(&busy).filter_map(|i| i.open.clone()).collect();
        for l in &net.links {
            if l.action == LinkAction::Tell
                && l.status == LinkStatus::Pending
                && now - l.ts >= 10 * 60
                && !gtree_net::guard::is_auto(&l.question)
                && net.live_sessions.contains(&l.to_session)
                && !shown_paths.iter().any(|p| net.canon.same(p, &l.to_workdir))
            {
                let (from, to) = place_of(l.id);
                let from = if l.from_workdir.as_os_str().is_empty() { t.you.to_string() } else { from };
                watch.push(Item {
                    open: Some(l.to_workdir.clone()),
                    session: Some(l.to_session.clone()),
                    ..item(format!("tell|{}", l.id), "message-square-text", warn, (t.tell_stuck)(&from, &to, &short(&l.question)))
                });
            }
        }
        // 两条线改了同一个文件 —— 只要**两边都还在改(都没提交)**的:两个人 / 两个 AI 正并行动同一个文件,
        // 以后必然冲突、也可能在重复干活,这才是「现在要留意」的撞车。一边已提交的,到合并时 git 自然会说;
        // 两边都已提交只是两条分支各自走远了(长期分支之间动辄几十个文件)。这两类留在工作台的重叠预警里,
        // 不进待处理。按「哪几条线」合成一行(一个文件一行会把第一屏淹没),最多 3 组
        use gtree_core::overlap::OverlapKind;
        let ov = &crate::i18n::t().overview;
        struct Group {
            wi: usize,
            root: String,
            who: String,
            kind: OverlapKind,
            files: Vec<String>,
            first: gtree_core::OverlapEntry,
        }
        let mut groups: Vec<Group> = Vec::new();
        for (wi, ws) in self.workspaces.iter().enumerate() {
            let ws = ws.read(cx);
            let project = ws.root_name();
            for e in &ws.overlaps {
                // 两边都没提交才算。不按「已合并」过滤:刚切出来、只有未提交改动的分支在 git 看来也「已合并」
                // (tip 就是主分支),那恰恰是最常见的撞车
                if e.kind != OverlapKind::DirtyDirty {
                    continue;
                }
                let mut names: Vec<&str> = e.parties.iter().map(|p| p.worktree.as_str()).collect();
                names.sort_unstable();
                let who = names.iter().map(|n| format!("{project} / {n}")).collect::<Vec<_>>().join(ov.list_sep);
                match groups.iter_mut().find(|g| g.wi == wi && g.who == who) {
                    Some(g) => g.files.push(e.path.clone()),
                    None => groups.push(Group {
                        wi,
                        root: ws.root.display().to_string(),
                        who,
                        kind: e.kind,
                        files: vec![e.path.clone()],
                        first: e.clone(),
                    }),
                }
            }
        }
        // 文件多的在前
        groups.sort_by_key(|g| std::cmp::Reverse(g.files.len()));
        // 「知道了」的键带着文件数和情况:又多改了文件、或另一边也开始改了,会重新出现
        groups.retain(|g| !self.net_dismissed.contains(&format!("ovg|{}|{}|{}|{:?}", g.root, g.who, g.files.len(), g.kind)));
        let more_overlaps = groups.len().saturating_sub(MAX_OVERLAP_GROUPS);
        for g in groups.into_iter().take(MAX_OVERLAP_GROUPS) {
            watch.push(Item {
                overlap: Some((g.wi, g.first)),
                ..item(
                    format!("ovg|{}|{}|{}|{:?}", g.root, g.who, g.files.len(), g.kind),
                    "triangle-alert",
                    warn,
                    (t.overlap_line)(&g.who, &g.files[0], g.files.len(), ov.overlap_kind(g.kind)),
                )
            });
        }
        // 队友(别的电脑上)和我改到了一起:改到同一处的算「在等你」(合并时必冲突,越早商量越好),
        // 同一文件不同地方只是「可能要留意」。「知道了」按「人 + 分支 + 文件」记,对方再推送不会重新冒出来
        for (wi, ws) in self.workspaces.iter().enumerate() {
            let ws = ws.read(cx);
            for c in &ws.team.collisions {
                let it = Item {
                    since: Some(c.teammate.updated_at),
                    team: Some((wi, c.clone())),
                    urgent: c.same_place,
                    ..item(
                        format!("team|{}|{}|{}|{}", c.teammate.who, c.teammate.branch, c.path, c.same_place),
                        "triangle-alert",
                        if c.same_place { danger } else { warn },
                        if c.same_place {
                            (t.team_same_line)(&c.teammate.name, &c.path, &(t.team_lines)(&c.theirs))
                        } else {
                            (t.team_file_line)(&c.teammate.name, &c.path)
                        },
                    )
                };
                if c.same_place { urgent.push(it) } else { watch.push(it) }
            }
            // 队友的留言:有人在等你回话,算「在等你」
            for m in &ws.team.inbox {
                urgent.push(Item {
                    since: Some(m.sent_at),
                    msg: Some((wi, m.clone())),
                    urgent: true,
                    // 名字后面带邮箱:名字谁都能起,邮箱和签名绑着
                    ..item(format!("msg|{}", m.id), "message-square-text", danger, (t.msg_line)(&format!("{} <{}>", m.from_name, m.from_email), &m.text))
                });
            }
        }
        // 交回:原 agent 恢复了、接手方空闲(views/handoff_card.rs)。不弹红、不推手机,放「也许要留意」;点它去那条线,
        // 接手方终端下方有「交回 / 留给」两个按钮
        for (wt, taker, from) in self.hand_back_offers(cx) {
            watch.push(Item { open: Some(wt), ..item(format!("back|{taker}"), "rotate-ccw", super::tokens::ai(), (crate::i18n::t().handoff.back_row)(from)) });
        }
        urgent.retain(|i| !self.net_dismissed.contains(&i.key));
        watch.retain(|i| !self.net_dismissed.contains(&i.key));
        // 等得越久越靠前
        // 同一种额度 / 账号问题同时出现在几个会话上:合成一行「3 个 agent 额度用完 · 5:00 恢复」(点它去第一个)
        for (g, _, what) in &stops {
            let Some(g) = g.filter(|(k, _)| super::stopped::account_like(*k)) else { continue };
            let n = stops.iter().filter(|(x, _, _)| *x == Some(g)).count();
            if n < 2 {
                continue;
            }
            let line = (crate::i18n::t().stop.merged)(n, what);
            let mut first = true;
            urgent.retain_mut(|it| {
                if !it.key.starts_with("err|") || !stops.iter().any(|(x, place, w)| *x == Some(g) && it.text == (t.error_line)(place, w)) {
                    return true;
                }
                if std::mem::take(&mut first) {
                    it.text = line.clone();
                    return true;
                }
                false
            });
        }
        urgent.sort_by_key(|i| i.since.unwrap_or(i64::MAX));

        // 键盘:所有行按显示顺序编号,↑↓ 移动、↩ 进去、⌫ 收起(见 net_inbox_key)
        let all: Vec<&Item> = urgent.iter().chain(&watch).chain(&busy).collect();
        *self.net_rows.borrow_mut() = all
            .iter()
            .map(|it| NetRow {
                key: it.key.clone(),
                open: it.open.clone(),
                session: it.session.clone(),
                expand: it.expand.as_ref().map(|e| e.0),
                dismissable: it.dismissable,
                msg: it.msg.as_ref().map(|(wi, m)| (*wi, m.id.clone())),
            })
            .collect();
        // 调试版截图验收用:GTREE_DEBUG_NET_CURSOR=<行号> 模拟键盘选中,GTREE_DEBUG_HOVER=<行号> 模拟悬停
        let debug_num = |k: &str| cfg!(debug_assertions).then(|| std::env::var(k).ok().and_then(|v| v.parse::<usize>().ok())).flatten();
        let cursor: Option<String> = self
            .net_cursor
            .clone()
            .filter(|_| self.net_focus.is_focused(window))
            .or_else(|| debug_num("GTREE_DEBUG_NET_CURSOR").and_then(|i| all.get(i).map(|it| it.key.clone())));
        let debug_hover = debug_num("GTREE_DEBUG_HOVER");
        let expanded = self.net_answer_open;

        // ── 一行 ──
        let row = |i: usize, it: Item, cx: &mut Context<Self>| {
            let key = it.key.clone();
            let msg_ref = it.msg.as_ref().map(|(wi, m)| (*wi, m.id.clone()));
            let group: SharedString = format!("net-row-{i}").into();
            let clickable = it.open.is_some() || it.expand.is_some();
            let open_path = it.open.clone();
            let open_session = it.session.clone();
            let click_key = key.clone();
            let expand_id = it.expand.as_ref().map(|e| e.0);
            let open_answer = it.expand.as_ref().filter(|(id, _)| expanded == Some(*id)).map(|(_, a)| a.clone());
            let tip = it.tip;
            let urgent_row = it.urgent;
            let on = cursor.as_deref() == Some(key.as_str());
            let icon_btn = |id: (&'static str, usize), icon: &'static str, tip: &'static str| {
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
                    .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
            };
            let has_actions = it.overlap.is_some() || it.team.is_some() || it.msg.is_some() || it.dismissable;
            // 悬停才出现的次要操作,顶替时间的位置(位置一直占着,不挤动别的)
            let hovered = debug_hover == Some(i);
            let mut actions = h_flex()
                .flex_none()
                .gap_0p5()
                .when(!hovered, |d| d.invisible())
                .group_hover(group.clone(), |s| s.visible());
            if let Some((wi, entry)) = it.overlap {
                actions = actions.child(icon_btn(("net-row-cmp", i), "git-compare", t.compare).on_click(cx.listener(
                    move |this, _, _w, cx| {
                        cx.stop_propagation();
                        this.switch_ws(wi, cx);
                        this.open_overlap_diff(entry.clone(), cx);
                    },
                )));
            }
            if let Some((wi, c)) = it.team {
                actions = actions.child(icon_btn(("net-row-team", i), "git-compare", t.view_theirs).on_click(cx.listener(
                    move |this, _, _w, cx| {
                        cx.stop_propagation();
                        this.switch_ws(wi, cx);
                        let sb = &crate::i18n::t().sidebar;
                        let tm = &c.teammate;
                        let left = (tm.base.clone(), sb.team_diff_base.to_string());
                        let right = (tm.oid.clone(), (sb.team_diff_head)(&tm.name, &tm.branch));
                        let path = c.path.clone();
                        this.workspace.update(cx, |ws, cx| ws.show_pair_diff(left, right, Some(path), cx));
                        this.active_tab = ActiveTab::Diff;
                        cx.notify();
                    },
                )));
            }
            if let Some((wi, m)) = it.msg.clone() {
                actions = actions.child(icon_btn(("net-row-msg", i), "bot", t.hand_to_ai).on_click(cx.listener(
                    move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.deliver_team_message(wi, m.clone(), window, cx);
                    },
                )));
            }
            if it.dismissable {
                actions = actions.child(icon_btn(("net-row-dismiss", i), "check", t.dismiss).on_click(cx.listener(
                    move |this, _, _w, cx| {
                        cx.stop_propagation();
                        this.net_dismiss(key.clone(), msg_ref.clone(), cx);
                    },
                )));
            }
            let time = it.since.map(|ts| {
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(muted)
                    .when(has_actions && hovered, |d| d.invisible())
                    .when(has_actions, |d| d.group_hover(group.clone(), |s| s.invisible()))
                    .child(crate::i18n::t().common.relative_time(ts))
            });
            v_flex()
                .id(("net-inbox", i))
                .group(group.clone())
                .relative()
                .flex_none()
                .w_full()
                .px_3()
                .py_2()
                .gap_0p5()
                .rounded_md()
                // 边框一直是 2px(平时透明 / 浅色):选中时只换颜色,不换粗细,内容才不会被挤动
                .border_2()
                .when(urgent_row, |d| d.bg(super::tokens::tint(danger)).border_color(danger.opacity(0.25)))
                .when(!urgent_row, |d| d.border_color(transparent_black()))
                .when(on, |d| d.border_color(primary))
                .when(hovered && clickable, |d| d.bg(if urgent_row { super::tokens::tint(danger).opacity(1.6) } else { secondary }))
                .when(clickable, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(if urgent_row { super::tokens::tint(danger).opacity(1.6) } else { secondary }))
                        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.net_cursor = Some(click_key.clone());
                    if let Some(id) = expand_id {
                        this.net_answer_open = if this.net_answer_open == Some(id) { None } else { Some(id) };
                        cx.notify();
                    } else if let Some(path) = open_path.clone() {
                        this.net_go(path, open_session.clone(), window, cx);
                    }
                }))
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .child(super::common::animated_icon(("net-row-icon", i), it.icon, it.color))
                        // 留言显示全文(本人要看完才能决定交不交给 AI),其他的一行截断
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(fg)
                                .when(it.msg.is_none(), |d| d.truncate())
                                .child(it.text),
                        )
                        .child(
                            div()
                                .relative()
                                .flex_none()
                                .h(px(24.))
                                .flex()
                                .items_center()
                                .justify_end()
                                .children(time)
                                .when(has_actions, |d| d.child(div().absolute().right_0().top_0().child(actions))),
                        ),
                )
                // 挂在下面的:它在问谁、谁给它留了话(灰字,和图标对齐到文字那一列)
                .children(it.subs.into_iter().map(|s| {
                    div().pl(px(28.)).text_xs().text_color(muted).truncate().child(format!("└ {s}"))
                }))
                .when_some(open_answer, |d, a| {
                    d.child(
                        v_flex()
                            .ml(px(28.))
                            .mt_1()
                            .p_2()
                            .gap_1()
                            .rounded_md()
                            .bg(cx.theme().secondary)
                            // 回答可能很长:限高、在里面滚,别把整个列表撑开
                            .child(
                                div()
                                    .id(("net-answer", i))
                                    .max_h(px(240.))
                                    .overflow_y_scroll()
                                    .text_sm()
                                    .text_color(fg)
                                    .child(a.clone()),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().flex_1().text_xs().text_color(muted).child(t.fork_note))
                                    .child(Button::new(("net-answer-copy", i)).xsmall().ghost().label(t.copy_answer).on_click(
                                        move |_, _w, cx| {
                                            cx.stop_propagation();
                                            cx.write_to_clipboard(ClipboardItem::new_string(a.clone()));
                                        },
                                    )),
                            ),
                    )
                })
        };

        let connected = super::claude_section::connected(cx);
        let mut col = v_flex()
            .id("net-inbox-list")
            .track_focus(&self.net_focus)
            .on_key_down(cx.listener(Self::net_inbox_key))
            // 限宽:行铺满一千多像素时,时间离正文太远,视线要横跨整屏
            .w(px(width.min(880. + ORIGIN * 2.)))
            .px(px(ORIGIN))
            .pt_6()
            .pb_4()
            .gap_1();
        let n_urgent = urgent.len();
        let has_watch = !watch.is_empty();
        let n_busy = busy.len();
        let section = |label: String, first: bool| {
            div()
                .flex_none()
                .when(!first, |d| d.mt_4())
                .mb_1()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted)
                .child(label)
        };
        let mut i = 0;
        if n_urgent > 0 {
            col = col.child(div().flex_none().mb_1().text_base().font_weight(FontWeight::SEMIBOLD).text_color(fg).child((t.n_waiting)(n_urgent)));
            for it in urgent {
                col = col.child(row(i, it, cx));
                i += 1;
            }
        }
        if has_watch {
            col = col.child(section(t.maybe_watch.to_string(), n_urgent == 0));
            for it in watch {
                col = col.child(row(i, it, cx));
                i += 1;
            }
            if more_overlaps > 0 {
                col = col.child(
                    // 以前点了去工作台看全部;工作台取消后各条线的同改在侧栏 △ 和开始页上,这里只报个数
                    div().flex_none().px_3().text_sm().text_color(muted).child((t.more_overlaps)(more_overlaps)),
                );
            }
        }
        if n_urgent == 0 && !has_watch {
            // 空状态:没连上就别说「一切正常」
            let (title, sub, note) = if !connected {
                (t.not_connected_title.to_string(), t.not_connected_hint.to_string(), None)
            } else if n_busy == 0 {
                (t.all_good.to_string(), t.all_good_idle.to_string(), Some(t.all_good_note))
            } else {
                (t.all_good.to_string(), (t.all_good_busy)(n_busy), Some(t.all_good_note))
            };
            col = col.child(
                v_flex()
                    .py_6()
                    .gap_1()
                    .items_center()
                    .child(licon(if connected { "circle-check" } else { "plug" }).size_6().text_color(if connected { super::tokens::ok() } else { muted }))
                    .child(div().pt_1().text_base().font_weight(FontWeight::SEMIBOLD).text_color(fg).child(title))
                    .child(div().text_sm().text_color(muted).child(sub))
                    .when_some(note, |d, n| d.child(div().text_xs().text_color(muted).child(n)))
                    .when(!connected, |d| d.child(div().pt_2().child(super::claude_section::connect_button("net-connect", cx))))
                    .when(connected && n_busy == 0, |d| {
                        d.child(
                            Button::new("net-go-ai")
                                .small()
                                .ghost()
                                .label(t.go_ai)
                                .on_click(cx.listener(|this, _, _w, cx| this.set_tab(ActiveTab::Chat, cx))),
                        )
                    }),
            );
        }
        // 正在干活:和上面同样的整行
        if n_busy > 0 {
            col = col.child(section(t.working_now.to_string(), false));
            for it in busy {
                col = col.child(row(i, it, cx));
                i += 1;
            }
        }
        // 展开 / 收起项目关系图:同一个名字,箭头表示开合
        let open = self.net_graph_open;
        col.child(
            h_flex()
                .id("net-graph-toggle")
                .flex_none()
                .mt_4()
                .gap_1()
                .items_center()
                .cursor_pointer()
                .text_sm()
                .text_color(muted)
                .hover(move |s| s.text_color(fg))
                .child(licon(if open { "chevron-down" } else { "chevron-right" }).size_4())
                .child(if open { t.hide_graph } else { t.show_graph })
                .on_click(cx.listener(move |this, _, _w, cx| {
                    this.net_graph_open = !open;
                    cx.notify();
                })),
        )
        .into_any_element()
    }

    /// 点「在等你 / 正在干活」的行:去它的会话 —— gtree 内嵌终端里开着的切到那个终端标签,
    /// 跑在用户自己终端里的打开只读回放;都没有就切到那个 worktree 的 AI 页。
    fn net_go(&mut self, path: PathBuf, session: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.net_jump_target(&path, cx).is_some() {
            // 这件事是哪个会话的,就切到 gtree 里开着它的那个标签页(一个 worktree 常开着好几个)
            match session.filter(|s| !s.is_empty()) {
                Some(s) => {
                    let root = self.network.read(cx).project_root_of(&path);
                    self.jump_to_session(path, root, Some(s), window, cx);
                }
                None => self.net_jump(path, window, cx),
            }
        } else {
            self.net_open(path, ActiveTab::Chat, window, cx);
        }
    }

    /// 「知道了」:队友留言 = 处理完(远端那条也删掉);其他的只是在界面上收起。
    fn net_dismiss(&mut self, key: String, msg: Option<(usize, String)>, cx: &mut Context<Self>) {
        if let Some((wi, id)) = msg {
            if let Some(ws) = self.workspaces.get(wi).cloned() {
                ws.update(cx, |ws, cx| ws.finish_team_message(id, "dismissed", cx));
            }
        } else {
            self.net_dismissed.insert(key);
        }
        cx.notify();
    }

    /// 事情列表的键盘:↑↓ 选行、↩ 等于点这一行、⌫ 收起(只对能收起的行)。
    fn net_inbox_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.net_rows.borrow().clone();
        if rows.is_empty() {
            return;
        }
        let n = rows.len();
        let cur = self.net_cursor.as_ref().and_then(|k| rows.iter().position(|r| &r.key == k)).unwrap_or(usize::MAX);
        let key_at = |i: usize| rows.get(i).map(|r| r.key.clone());
        match e.keystroke.key.as_str() {
            "down" => self.net_cursor = key_at(if cur >= n { 0 } else { (cur + 1).min(n - 1) }),
            "up" => self.net_cursor = key_at(if cur >= n { 0 } else { cur.saturating_sub(1) }),
            "enter" => {
                let Some(r) = rows.get(cur).cloned() else { return };
                if let Some(id) = r.expand {
                    self.net_answer_open = if self.net_answer_open == Some(id) { None } else { Some(id) };
                } else if let Some(path) = r.open {
                    self.net_go(path, r.session, window, cx);
                }
            }
            "backspace" | "delete" => {
                let Some(r) = rows.get(cur).cloned() else { return };
                if r.dismissable {
                    self.net_dismiss(r.key, r.msg, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// 这个 worktree 上有没有能「去看看」的 claude:内嵌终端里开着的,或 hook 报上来、
    /// 跑在用户自己终端里的会话(返回它的会话 id,内嵌的不需要)。空闲的也算 —— 看看它
    /// 上一轮聊了什么同样有用。
    fn net_jump_target(&self, workdir: &Path, cx: &App) -> Option<Option<String>> {
        if self.ai_terminal_status(workdir, cx).0.is_some() {
            return Some(None);
        }
        self.net_session_of(workdir, cx).map(Some)
    }

    /// 协作数据里这个 worktree 上(最该看的那个)会话的 id。
    fn net_session_of(&self, workdir: &Path, cx: &App) -> Option<String> {
        let net = self.network.read(cx);
        let w = net.projects.iter().flat_map(|p| p.worktrees.iter()).find(|w| net.canon.same(&w.path, workdir))?;
        w.agent.as_ref().map(|a| a.state.session.clone()).filter(|s| !s.is_empty())
    }

    /// 「去看看」:跳到那个 worktree 上的 claude。内嵌终端里的切到那个 tab;
    /// 跑在用户自己终端里的(gtree 不知道是哪个窗口)按会话 id 打开对话回放,只读。
    pub(crate) fn net_jump(&mut self, workdir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.net_jump_target(&workdir, cx) else { return };
        // 内嵌终端里开着:会话 id 对得上某个标签就切到它,对不上按「等你 > 干活」挑(别为它打开回放)
        let target = target.or_else(|| self.net_session_of(&workdir, cx).filter(|s| self.session_tab_at(&workdir, s).is_some()));
        let root = self.network.read(cx).project_root_of(&workdir);
        self.jump_to_session(workdir, root, target, window, cx);
    }

    /// 跳到某个会话所在的地方:开在 gtree 哪个终端标签里就切到那个标签(分屏下连带它所在的块设为焦点、给它键盘);
    /// 不在 gtree 里(别的终端、老 hook 没带 tab 标记)的打开对话回放;没有会话 id 就切到这条线,
    /// 在它的终端里按「等你 > 干活 > 开着」挑一个。侧栏、待处理、通知、协作视图「去看看」都走这里。
    pub(crate) fn jump_to_session(&mut self, workdir: PathBuf, root: Option<PathBuf>, session: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let session = session.filter(|s| !s.is_empty());
        match session.as_deref().map(|s| self.session_tab_at(&workdir, s)) {
            Some(Some(ix)) => {
                self.jump_to(workdir.clone(), root, None, window, cx);
                self.reveal_term(&workdir, ix);
            }
            // 会话不在 gtree 的终端里:这条线还开着 claude 也不能冒充它(那是另一段对话)
            Some(None) => self.jump_to(workdir, root, session, window, cx),
            None => self.jump_to(workdir, root, None, window, cx),
        }
        cx.notify();
    }

    /// 跳到某个 worktree 的 AI 会话:先打开它所在的项目(`root`),`target` = None 是开在 gtree 内嵌终端里的
    /// (切到那个终端标签),Some(会话 id) 是跑在别处终端里的(打开对话回放,只读)。
    pub(crate) fn jump_to(&mut self, workdir: PathBuf, root: Option<PathBuf>, target: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = root {
            self.open_workspace(root, window, cx);
        }
        self.pending_worktree = Some(workdir.clone());
        self.apply_pending_worktree(cx);
        self.net_selected = None;
        // 切 tab 会刷新历史列表:外部会话刚开的话,这一轮刷新就能把它带回来
        self.set_tab(ActiveTab::Chat, cx);
        match target {
            None => {
                self.select_history(None, false, cx);
                self.focus_claude_tab(&workdir, cx);
            }
            Some(session) => {
                // 在主区域「只看」(不开历史弹窗)
                self.replay_term = None;
                self.history.update(cx, |h, cx| h.open_by_id(session, cx));
            }
        }
        cx.notify();
    }

    /// 打开某个项目后,等它的 worktree 列表加载出来再切到指定的 worktree。
    pub(crate) fn apply_pending_worktree(&mut self, cx: &mut Context<Self>) {
        let Some(want) = self.pending_worktree.clone() else { return };
        let ix = self
            .workspace
            .read(cx)
            .worktrees
            .iter()
            .position(|w| gtree_net::look::same_path(&w.path, &want));
        if let Some(ix) = ix {
            self.pending_worktree = None;
            self.workspace.update(cx, |ws, cx| ws.switch_worktree(ix, cx));
        }
    }

    pub(crate) fn net_submit(&mut self, ask: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workdir) = self.net_selected.clone() else { return };
        let text = self.net_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            self.net_error = Some(crate::i18n::t().network.need_question.into());
            cx.notify();
            return;
        }
        self.net_error = None;
        if ask {
            self.network.update(cx, |n, cx| n.ask(workdir, text, cx));
            self.net_input.update(cx, |i, cx| i.set_value("", window, cx));
            cx.notify();
        } else {
            self.net_input.update(cx, |i, cx| i.set_value("", window, cx));
            self.net_selected = None;
            self.net_start_session(workdir, text, window, cx);
        }
    }

    /// 协作视图时标题栏的内容:标题 + 一行概况(几个项目、几个 worktree、几个 agent 在干活)。
    pub(crate) fn render_network_title(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted) = (theme.foreground, theme.muted_foreground);
        let net = self.network.read(cx);
        let wts: usize = net.projects.iter().map(|p| p.worktrees.len()).sum();
        let busy = net
            .projects
            .iter()
            .flat_map(|p| p.worktrees.iter())
            .filter(|w| !gtree_core::worktree::is_ai_temp_path(&w.path))
            // 只数真在干活的,和下面「正在干活」一致(在等你的不算干活)
            .filter(|w| self.net_agent(w, cx).0.is_some_and(|p| p.is_busy()))
            .count();
        let mut summary = (crate::i18n::t().network.summary)(net.projects.len(), wts);
        if busy > 0 {
            summary.push_str(&(crate::i18n::t().network.summary_busy)(busy));
        }
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .items_center()
            .pl_1()
            .child(div().flex_none().text_sm().text_color(fg).child(crate::i18n::t().network.inbox_title))
            .child(div().flex_1().min_w_0().text_sm().text_color(muted).truncate().child(summary))
            .into_any_element()
    }

    /// 一个 worktree 上 claude 的状态:hook 上报的 + 内嵌终端标题的(同侧栏的合并规则)。
    /// 这条线被迫停下的原因(取 agent_watch 那份,同 [`Self::net_agent`])。
    fn net_stop(&self, w: &gtree_net::look::WorktreeEntry, cx: &App) -> Option<gtree_core::Interruption> {
        if !self.agent_watch_ready {
            return w.agent.as_ref().and_then(|a| a.state.interruption.clone());
        }
        self.agent_watch
            .get(&w.path)
            .or_else(|| {
                let net = self.network.read(cx);
                let raw = self.agent_watch_canon.get(net.canon.canon(&w.path))?;
                self.agent_watch.get(raw)
            })
            .and_then(|a| a.stop.clone())
    }

    fn net_agent(&self, w: &gtree_net::look::WorktreeEntry, cx: &App) -> (Option<gtree_core::AgentPhase>, bool) {
        // hook 状态以常驻的 agent_watch 为准(2 秒一扫,侧栏「待处理」的数字也数它)。`w.agent` 是协作视图
        // 自己的快照,只在这个视图开着时 10 秒一刷 —— 切回来的头几秒还是上次离开时的样子,
        // 列表和角标对不上(实测角标 1、列表先显示 4 条再变 2 条)
        // 写法不同的同一目录:按扫描时规范化好的路径查(渲染时不碰文件系统,见 `PathCanon`)
        let hook = if self.agent_watch_ready {
            self.agent_watch
                .get(&w.path)
                .or_else(|| {
                    let net = self.network.read(cx);
                    let raw = self.agent_watch_canon.get(net.canon.canon(&w.path))?;
                    self.agent_watch.get(raw)
                })
                .map(|a| a.phase)
        } else {
            w.agent.as_ref().map(|a| a.phase)
        };
        let (title, alive) = self.ai_terminal_status(&w.path, cx);
        let phase = match (hook, title) {
            (Some(h), _) if h.needs_attention() || h.is_busy() => Some(h),
            (_, Some(t)) => Some(t),
            (h, None) => h,
        };
        (phase, alive)
    }

    pub(crate) fn render_network(&mut self, avail_w: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (fg, muted, border, bg, secondary, accent, sidebar_bg) =
            (theme.foreground, theme.muted_foreground, theme.border, theme.background, theme.secondary, theme.accent, theme.sidebar);
        let net = self.network.read(cx);
        let now = gtree_net::ledger::now_secs();
        let projects = net.projects.clone();
        let deps = net.deps.clone();
        let links = net.links.clone();
        let live_sessions = net.live_sessions.clone();
        let loading = net.loading;
        let error = net.error.clone();
        let is_running = |l: &Link| crate::state::network::NetworkState::is_running(l, now);
        let dep_desc = net.dep_desc.clone();
        let canon = net.canon.clone();

        let shown: Vec<(Vec<usize>, usize)> = projects
            .iter()
            .map(|p| visible_rows(p, self.net_expanded.contains(&p.project.root), &canon))
            .collect();
        let row_counts: Vec<usize> = projects
            .iter()
            .zip(&shown)
            .map(|(p, (v, hidden))| v.len() + usize::from(*hidden > 0 || (p.worktrees.len() > MAX_ROWS)))
            .collect();
        // 一条往来都没有时不留右栏(空着一大块像是坏了),图区占满;收起时随动画让出宽度
        let board_avail = avail_w;
        // 缩放:没手动调过就自动适应 —— 依赖链排成的几列比图区宽时缩到放得下。
        // 不缩的话被依赖的那列落在视野外(甚至压在往来栏下面),连线看起来连向一片空白
        // 宽高一起算:上一帧量到的关系图视口(第一帧还没量到就只按宽)
        let fit_lay = layout(&projects, &row_counts, &deps, board_avail, &canon);
        let fit_w = board_avail / fit_lay.w;
        let fit_h = self
            .net_view_bounds
            .get()
            .map(|b| f32::from(b.size.height) / ((fit_lay.h - TOP) + LEGEND_H).max(1.))
            .unwrap_or(1.);
        let fit = fit_w.min(fit_h).clamp(ZOOM_MIN, 1.);
        let z = self.net_zoom.unwrap_or(fit);
        self.net_zoom_now = z;
        let lay = layout(&projects, &row_counts, &deps, board_avail / z, &canon);
        // 排版坐标 → 画布坐标:整体乘缩放倍率,顶上留出图例的高度
        let tp = move |x: f32, y: f32| point(px(x * z), px((y - TOP) * z + LEGEND_H));
        let sc = move |v: f32| px(v * z);
        let board_h = (lay.h - TOP) * z + LEGEND_H;
        // 每个 worktree 行的左右锚点(收起的 worktree 连到卡片头上)
        let mut rows: Vec<(PathBuf, Point<Pixels>, Point<Pixels>)> = Vec::new();
        for ((p, c), (vis, _)) in projects.iter().zip(&lay.cards).zip(&shown) {
            for (k, w) in p.worktrees.iter().enumerate() {
                let y = match vis.iter().position(|&x| x == k) {
                    Some(j) => c.y + HEAD_H + j as f32 * ROW_H + ROW_H / 2.,
                    None => c.y + HEAD_H / 2.,
                };
                rows.push((w.path.clone(), tp(c.x, y), tp(c.x + CARD_W, y)));
            }
        }
        let row_of = |p: &Path| -> Option<(Point<Pixels>, Point<Pixels>)> {
            if p.as_os_str().is_empty() {
                return None;
            }
            rows.iter()
                .filter(|(wp, _, _)| canon.same(wp, p) || p.starts_with(wp))
                .max_by_key(|(wp, _, _)| wp.as_os_str().len())
                .map(|(_, l, r)| (*l, *r))
        };
        let mut wires: Vec<Wire> = Vec::new();
        for e in &deps {
            let find = |r: &Path| projects.iter().position(|p| canon.same(&p.project.root, r));
            if let (Some(a), Some(b)) = (find(&e.from), find(&e.to)) {
                let (ca, cb) = (lay.cards[a], lay.cards[b]);
                let (from, to) = if cb.x > ca.x {
                    (tp(ca.x + CARD_W, ca.y + HEAD_H / 2.), tp(cb.x, cb.y + HEAD_H / 2.))
                } else {
                    (tp(ca.x, ca.y + HEAD_H / 2.), tp(cb.x + CARD_W, cb.y + HEAD_H / 2.))
                };
                wires.push(Wire::Dep { from, to, manual: e.kind == gtree_net::ledger::DepKind::Manual });
            }
        }
        // 同一对两端的多条往来(先看后问)错开几像素,别叠成一条
        let mut pair_seen: std::collections::HashMap<(i32, i32, i32, i32), f32> = Default::default();
        // 只画**正在进行**的「问 / 留话」(AI 色),结束了线就消失;「看」、查资料这类是 AI 自己的事,不画
        // 委派(用户批准过的「A 把活交给 B」):最近几小时内的画一条静止的线
        let now_s = gtree_net::ledger::now_secs();
        for l in links.iter().filter(|l| {
            (matches!(l.action, LinkAction::Ask | LinkAction::Tell)
                && (is_running(l)
                    || (l.action == LinkAction::Tell && l.status == LinkStatus::Pending && live_sessions.contains(&l.to_session))))
                || (l.action == LinkAction::Delegate && !l.from_workdir.as_os_str().is_empty() && now_s - l.ts < DELEGATE_SHOWN_SECS)
        }) {
            let (Some(a), Some(b)) = (row_of(&l.from_workdir), row_of(&l.to_workdir)) else { continue };
            // 从发起方的右侧连到对方的左侧;同一列里就从右边绕出去再回来
            let (mut from, mut to, loop_right) =
                if b.0.x > a.1.x { (a.1, b.0, false) } else if b.1.x < a.0.x { (a.0, b.1, false) } else { (a.1, b.1, true) };
            if from == to {
                continue;
            }
            let key = (f32::from(from.x) as i32, f32::from(from.y) as i32, f32::from(to.x) as i32, f32::from(to.y) as i32);
            let k = pair_seen.entry(key).or_insert(0.);
            from.y += px(*k);
            to.y += px(*k);
            *k += 5.;
            // 委派:进行中的线在流动,做完 / 失败 / 被拒的静止
            let running = l.action != LinkAction::Delegate || l.status == LinkStatus::Running;
            wires.push(Wire::Link { from, to, color: super::tokens::ai(), running, loop_right });
        }
        let dep_color = muted.opacity(0.55);
        let graph_canvas = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let o = bounds.origin;
                for w in &wires {
                    match w {
                        Wire::Dep { from, to, manual } => {
                            let (from, to) = (*from + o, *to + o);
                            let (c1, c2) = bezier(from, to);
                            let mut pb = PathBuilder::stroke(px(1.5));
                            if *manual {
                                pb = pb.dash_array(&[px(5.), px(4.)]);
                            }
                            pb.move_to(from);
                            pb.cubic_bezier_to(to, c1, c2);
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, dep_color);
                            }
                            // 箭头指向被依赖的一方
                            let dir = if to.x >= from.x { -1. } else { 1. };
                            let mut ab = PathBuilder::fill();
                            ab.move_to(to);
                            ab.line_to(point(to.x + px(8. * dir), to.y - px(4.5)));
                            ab.line_to(point(to.x + px(8. * dir), to.y + px(4.5)));
                            ab.close();
                            if let Ok(path) = ab.build() {
                                window.paint_path(path, dep_color);
                            }
                        }
                        Wire::Link { from, to, color, running, loop_right } => {
                            let (from, to) = (*from + o, *to + o);
                            let (c1, c2) = if *loop_right { loop_out(from, to) } else { bezier(from, to) };
                            // 进行中:加粗、不透明,目标端一个实心点。不做流动动画 —— GPUI 里
                            // 「请求下一帧」唤醒的是整个根视图,进行中就整窗按刷新率重画、占满一个核
                            let mut pb = PathBuilder::stroke(px(if *running { 2.5 } else { 1.5 }));
                            pb.move_to(from);
                            pb.cubic_bezier_to(to, c1, c2);
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, color.opacity(if *running { 1. } else { 0.45 }));
                            }
                            if *running {
                                window.paint_quad(
                                    fill(Bounds::new(point(to.x - px(4.), to.y - px(4.)), size(px(8.), px(8.))), *color)
                                        .corner_radii(px(4.)),
                                );
                            }
                        }
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .w(px(lay.w * z))
        .h(px(board_h));

        // 卡片
        let selected = self.net_selected.clone();
        let mut board = div().relative().w(px((lay.w * z).max(400.))).h(px(board_h)).child(graph_canvas);
        for (i, (p, c)) in projects.iter().zip(&lay.cards).enumerate() {
            let dep_line = dep_desc.get(&p.project.root).cloned();
            let mut card = v_flex()
                .id(("net-card", i))
                .block_mouse_except_scroll()
                .absolute()
                .left(sc(c.x))
                .top(px((c.y - TOP) * z + LEGEND_H))
                .w(sc(CARD_W))
                .h(sc(c.h))
                .rounded(sc(8.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .shadow_sm()
                .overflow_hidden()
                .child(
                    h_flex()
                        .h(sc(HEAD_H))
                        .flex_none()
                        .px(sc(12.))
                        .gap(sc(8.))
                        .items_center()
                        .border_b_1()
                        .border_color(border)
                        .bg(secondary)
                        .child(licon("folder-open").size(sc(16.)).flex_none().text_color(muted))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_size(sc(14.)).font_weight(FontWeight::SEMIBOLD).text_color(fg).truncate().child(p.project.name.clone()))
                                .child(
                                    div()
                                        .text_size(sc(12.))
                                        .text_color(muted)
                                        .truncate()
                                        .child(dep_line.unwrap_or_else(|| (crate::i18n::t().network.n_worktrees)(p.worktrees.len()))),
                                ),
                        ),
                );
            if p.worktrees.is_empty() {
                card = card.child(div().h(sc(ROW_H)).px(sc(12.)).flex().items_center().text_size(sc(12.)).text_color(muted).child(crate::i18n::t().network.no_worktrees));
            }
            let (vis, hidden) = shown[i].clone();
            for (j, w) in vis.iter().map(|&k| (k, &p.worktrees[k])) {
                let (phase, alive) = self.net_agent(w, cx);
                let icon = agent_status_icon(("net-agent", i * 1000 + j), phase, alive, muted, false)
                    .unwrap_or_else(|| div().size(sc(14.)).flex_none().into_any_element());
                let on = selected.as_ref().is_some_and(|s| canon.same(s, &w.path));
                let can_jump = self.net_jump_target(&w.path, cx).is_some();
                let path = w.path.clone();
                let mut stats: Vec<(String, Hsla)> = Vec::new();
                if w.change_count > 0 {
                    stats.push(((crate::i18n::t().network.n_changes)(w.change_count as usize), super::tokens::warn()));
                }
                if w.ahead > 0 {
                    stats.push((format!("↑{}", w.ahead), muted));
                }
                if w.behind > 0 {
                    stats.push((format!("↓{}", w.behind), muted));
                }
                let detail = w.agent.as_ref().filter(|a| a.phase != gtree_core::AgentPhase::Idle).map(|a| crate::i18n::agent_detail(&a.state.detail)).filter(|d| !d.is_empty());
                card = card.child(
                    h_flex()
                        .id(("net-wt", i * 1000 + j))
                        .group("net-row")
                        .relative()
                        .flex_none()
                        .h(sc(ROW_H))
                        .mx(sc(6.))
                        .px(sc(8.))
                        .gap(sc(8.))
                        .items_center()
                        .rounded(sc(6.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(accent))
                        .when(!on, |d| d.hover(move |s| s.bg(accent)))
                        .child(icon)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_size(sc(14.)).text_color(fg).truncate().child(w.name.clone()))
                                .child(
                                    h_flex()
                                        .gap(sc(8.))
                                        .text_size(sc(12.))
                                        .child(div().flex_1().min_w_0().text_color(muted).truncate().child(detail.unwrap_or_else(|| w.branch.clone())))
                                        // 数字跟分支在同一行,名字独占第一行、不被挤成「…」;
                                        // 悬停时让位给「在这开工」
                                        .child(
                                            h_flex()
                                                .flex_none()
                                                .gap(sc(6.))
                                                .group_hover("net-row", |s| s.invisible())
                                                .children(stats.into_iter().map(|(s, c)| div().text_color(c).child(s))),
                                        ),
                                ),
                        )
                        // 悬停时在行尾浮出动作:这个视图最重要的动作,不能只靠变底色暗示。
                        // 有 claude 开着的是「去看看」(自己能点,跳过去);没有的是「在这开工」
                        // (只是提示,点整行就弹出输入框)
                        .when(!on, |d| {
                            let pill = h_flex()
                                .id(("net-pill", i * 1000 + j))
                                .absolute()
                                .right(sc(8.))
                                .bottom(sc(5.))
                                .h(sc(22.))
                                .px(sc(8.))
                                .gap(sc(4.))
                                .items_center()
                                .rounded(sc(6.))
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .text_size(sc(12.))
                                .text_color(fg)
                                .invisible()
                                .group_hover("net-row", |s| s.visible());
                            d.child(if can_jump {
                                let path = path.clone();
                                pill.hover(move |s| s.bg(secondary))
                                    .child(licon("eye").size(sc(12.)))
                                    .child(crate::i18n::t().network.go_look)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.net_jump(path.clone(), window, cx);
                                    }))
                            } else {
                                pill.child(licon("send").size(sc(12.))).child(crate::i18n::t().network.start_here)
                            })
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.net_error = None;
                            if this.net_selected.as_ref().is_some_and(|s| gtree_net::look::same_path(s, &path)) {
                                this.net_selected = None;
                            } else {
                                this.net_selected = Some(path.clone());
                                window.focus(&this.net_input.focus_handle(cx), cx);
                            }
                            cx.notify();
                        })),
                );
            }
            if p.worktrees.len() > MAX_ROWS {
                let root = p.project.root.clone();
                let expanded = hidden == 0;
                card = card.child(
                    h_flex()
                        .id(("net-more", i))
                        .flex_none()
                        .h(sc(ROW_H))
                        .mx(sc(6.))
                        .px(sc(8.))
                        .gap(sc(8.))
                        .items_center()
                        .rounded(sc(6.))
                        .cursor_pointer()
                        .text_size(sc(12.))
                        .text_color(muted)
                        .hover(move |s| s.bg(accent).text_color(fg))
                        .child(licon(if expanded { "chevron-up" } else { "chevron-down" }).size(sc(14.)))
                        .child(if expanded { crate::i18n::t().network.collapse.to_string() } else { (crate::i18n::t().network.more_worktrees)(hidden) })
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            if !this.net_expanded.remove(&root) {
                                this.net_expanded.insert(root.clone());
                            }
                            cx.notify();
                        })),
                );
            }
            board = board.child(card);
        }

        // 底部浮出的输入框:在选中的 worktree 上开始工作。居中的浮层面板(不撑满整个图区),
        // ↩ 新开会话、⌘↩ 问它的 agent、esc 关闭
        let composer = self.net_selected.clone().map(|wd| {
            let net = self.network.read(cx);
            let place = net.place(&wd);
            let can_ask = net.askable.contains(&wd) || self.ai_terminal_status(&wd, cx).0.is_some();
            let asking = net.asking.contains(&wd);
            let can_jump = self.net_jump_target(&wd, cx).is_some();
            let error = self.net_error.clone().or(net.ask_error.clone());
            let theme = cx.theme();
            let (popover, danger) = (theme.popover, theme.danger);
            let hint = if let Some(e) = &error {
                e.clone()
            } else if asking {
                crate::i18n::t().network.asking.into()
            } else if can_ask {
                crate::i18n::t().network.hint_can_ask.into()
            } else {
                crate::i18n::t().network.hint_no_session.into()
            };
            div()
                .absolute()
                .bottom_4()
                .left_0()
                .right_0()
                .px_4()
                .flex()
                .justify_center()
                .child(
                    v_flex()
                        .w_full()
                        .max_w(px(560.))
                        .p_3()
                        .gap_2()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(border)
                        .bg(popover)
                        .shadow_xl()
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| {
                            if ev.keystroke.key == "escape" {
                                this.net_selected = None;
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .text_sm()
                                .text_color(fg)
                                .child(licon("terminal").size_3p5().text_color(muted))
                                .child(div().flex_1().min_w_0().truncate().child((crate::i18n::t().network.start_work_in)(&place)))
                                .child(
                                    div()
                                        .id("net-composer-close")
                                        .p_0p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_color(muted)
                                        .hover(move |s| s.bg(secondary).text_color(fg))
                                        .child(licon("x").size_3p5())
                                        .on_click(cx.listener(|this, _, _w, cx| {
                                            this.net_selected = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(Input::new(&self.net_input))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(if error.is_some() { danger } else { muted })
                                        .truncate()
                                        .child(hint),
                                )
                                .when(can_jump, |h| {
                                    let wd = wd.clone();
                                    h.child(
                                        Button::new("net-jump")
                                            .ghost()
                                            .small()
                                            .icon(licon("eye"))
                                            .label(crate::i18n::t().network.go_look)
                                            .on_click(cx.listener(move |this, _, window, cx| this.net_jump(wd.clone(), window, cx))),
                                    )
                                })
                                .when(can_ask, |h| {
                                    h.child(
                                        Button::new("net-ask")
                                            .outline()
                                            .small()
                                            .icon(licon("message-square-text"))
                                            .label(crate::i18n::t().network.ask_agent)
                                            .loading(asking)
                                            .on_click(cx.listener(|this, _, window, cx| this.net_submit(true, window, cx))),
                                    )
                                })
                                .child(
                                    Button::new("net-start")
                                        .primary()
                                        .small()
                                        .icon(licon("send"))
                                        .label(crate::i18n::t().network.new_session)
                                        .on_click(cx.listener(|this, _, window, cx| this.net_submit(false, window, cx))),
                                ),
                        ),
                )
        });

        // 图例只两项:依赖(灰)、AI 之间正在说话(AI 色,深青)。你手动标记的依赖仍画成虚线,项目卡上写着依赖说明
        let legend = (!projects.is_empty()).then(|| {
            let theme = cx.theme();
            let swatch = |c: Hsla, label: &'static str| {
                h_flex().gap_1().items_center().child(div().w(px(14.)).h(px(2.)).rounded_full().bg(c)).child(label)
            };
            h_flex()
                .absolute()
                .top_4()
                .left(px(ORIGIN))
                .gap_3()
                .px_3()
                .py_1p5()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(theme.popover)
                .text_xs()
                .text_color(muted)
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(div().w(px(14.)).h(px(2.)).rounded_full().bg(muted.opacity(0.6)))
                        .child(crate::i18n::t().network.legend_dep),
                )
                .child(swatch(super::tokens::ai(), crate::i18n::t().network.legend_ai))
        });
        // 图例放进画布里,跟着卡片一起滚(挂在图区上的话,卡片滚动时会从它下面穿过去)
        let board = board.children(legend);

        // 缩放工具条:图区右下角(地图的惯例),不随内容滚
        let set_zoom = |id: &'static str, icon: &'static str, tip: &'static str, next: Option<f32>, cx: &mut Context<Self>| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(licon(icon))
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, _w, cx| {
                    this.net_zoom = next;
                    cx.notify();
                }))
        };
        let step = |f: f32| Some((z * f).clamp(ZOOM_MIN, ZOOM_MAX));
        let graph_open = self.net_graph_open;
        let zoom_bar = (!projects.is_empty() && graph_open).then(|| {
            h_flex()
                .absolute()
                .bottom_3()
                .right_3()
                .p_0p5()
                .gap_0p5()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(cx.theme().popover)
                .shadow_sm()
                .child(set_zoom("net-zoom-out", "minus", crate::i18n::t().network.zoom_out, step(1. / 1.2), cx))
                // 点百分比回到 100%
                .child(
                    div()
                        .id("net-zoom-pct")
                        .w(px(40.))
                        .text_center()
                        .text_xs()
                        .text_color(muted)
                        .cursor_pointer()
                        .hover(move |s| s.text_color(fg))
                        .child(format!("{}%", (z * 100.).round() as i32))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.net_zoom = Some(1.);
                            cx.notify();
                        })),
                )
                .child(set_zoom("net-zoom-in", "plus", crate::i18n::t().network.zoom_in, step(1.2), cx))
                .child(set_zoom("net-zoom-fit", "scan", crate::i18n::t().network.zoom_fit, None, cx))
        });
        // 关系图自己一块视口(和上面的事情列表分开滚):触控板双指 / 滚轮 = 平移,捏合 / ⌘+滚轮 = 以指针为中心缩放,
        // 拖空白处 = 平移,双击空白处 = 整张放进窗口。视口的位置大小记下来,下一帧算「放进窗口」和缩放锚点用
        let view = cx.entity();
        let vp = self.net_view_bounds.clone();
        let wheel_zoom = canvas(
            move |bounds, _, _| vp.set(Some(bounds)),
            move |bounds, _, window, _| {
                let view = view.clone();
                // 要在捕获阶段截下来:滚动容器在里层,冒泡阶段它先把这一下当成滚动吃掉了
                window.on_mouse_event(move |e: &ScrollWheelEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !e.modifiers.platform || !bounds.contains(&e.position) {
                        return;
                    }
                    let dy = f32::from(e.delta.pixel_delta(px(16.)).y);
                    view.update(cx, |this, cx| {
                        let next = this.net_zoom_now * (1. + dy * 0.004);
                        this.net_zoom_at(next, e.position, cx);
                    });
                    window.refresh();
                    cx.stop_propagation();
                });
            },
        )
        .absolute()
        .inset_0();

        let graph = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(sidebar_bg)
            .child(wheel_zoom)
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                let Some((start, from)) = this.net_pan else { return };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.net_pan = None;
                    cx.notify();
                    return;
                }
                let max = this.net_board_scroll.max_offset();
                let next = from + (e.position - start);
                this.net_board_scroll.set_offset(point(next.x.clamp(-max.x, px(0.)), next.y.clamp(-max.y, px(0.))));
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _w, cx| {
                if this.net_pan.take().is_some() {
                    cx.notify();
                }
            }))
            // 触控板双指捏合:以捏合中心为锚
            .on_pinch(cx.listener(move |this, e: &PinchEvent, _w, cx| {
                let next = this.net_zoom_now * (1. + e.delta);
                this.net_zoom_at(next, e.position, cx);
            }))
            .child(
                div()
                    .id("net-board")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.net_board_scroll)
                    // 空白处按住拖动平移(卡片挡住了这层,从卡片上按下不算);双击空白处 = 整张放进窗口
                    .when(self.net_pan.is_some(), |d| d.cursor(CursorStyle::ClosedHand))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                            if e.click_count >= 2 {
                                this.net_zoom = None;
                                this.net_board_scroll.set_offset(point(px(0.), px(0.)));
                            } else {
                                this.net_pan = Some((e.position, this.net_board_scroll.offset()));
                            }
                            cx.notify();
                        }),
                    )
                    .child(board),
            )
            .children(zoom_bar);


        // 上面是事情列表(自己滚),下面是关系图(展开时占满剩下的高度,自己平移缩放)——
        // 以前两样放在同一个可缩放、可拖动的滚动层里:一滚「在等你」就跟着走,缩放条压在列表上
        let empty = projects.is_empty().then(|| {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .text_sm()
                .text_color(muted)
                .child(licon("network").size_6())
                .child(if loading {
                    crate::i18n::t().network.loading_projects.to_string()
                } else {
                    error.clone().unwrap_or_else(|| crate::i18n::t().network.no_projects.into())
                })
        });
        let inbox = (!projects.is_empty()).then(|| {
            div()
                .id("net-inbox-scroll")
                .w_full()
                .overflow_y_scroll()
                // 图展开时列表最多占一半高度,其余给图;收起时列表占满
                .when(graph_open, |d| d.flex_none().max_h(relative(0.5)))
                .when(!graph_open, |d| d.flex_1().min_h_0())
                .child(self.render_net_inbox(avail_w, window, cx))
        });

        v_flex()
            .relative()
            .size_full()
            .children(inbox)
            .children(empty)
            .when(graph_open && !projects.is_empty(), |d| {
                d.child(
                    h_flex()
                        .flex_1()
                        .min_h(px(320.))
                        .items_stretch()
                        .border_t_1()
                        .border_color(border)
                        .child(graph),
                )
            })
            .children(composer)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // 别 `use super::*`:那会把 gpui 的 `test` 宏也带进来,盖掉标准的 #[test]
    use super::{layout, shell_quote, visible_rows, ProjectNode, CARD_W, GRID_GAP, MAX_ROWS, ORIGIN, TOP};
    use gtree_net::ledger::{DepEdge, DepKind, Project};
    use std::path::PathBuf;

    fn node(name: &str, wts: usize) -> ProjectNode {
        let root = PathBuf::from(format!("/w/{name}"));
        ProjectNode {
            project: Project { id: 0, root: root.clone(), name: name.into(), added_at: 0 },
            worktrees: (0..wts)
                .map(|i| gtree_net::look::WorktreeEntry {
                    project: name.into(),
                    project_root: root.clone(),
                    name: format!("{name}-{i}"),
                    path: if i == 0 { root.clone() } else { root.join(format!("wt{i}")) },
                    branch: "main".into(),
                    change_count: 0,
                    ahead: 0,
                    behind: 0,
                    dirty: vec![],
                    agent: None,
                })
                .collect(),
        }
    }

    #[test]
    fn shell_quote_survives_quotes() {
        assert_eq!(shell_quote("hi"), "'hi'");
        assert_eq!(shell_quote("it's $HOME `x`"), "'it'\\''s $HOME `x`'");
    }

    #[test]
    fn dependency_goes_right_isolated_goes_below() {
        let ps = vec![node("web", 1), node("api", 1), node("lone", 1)];
        let deps = vec![DepEdge { from: "/w/web".into(), to: "/w/api".into(), kind: DepKind::Manual, via: "x".into() }];
        let rows = vec![1, 1, 1];
        let l = layout(&ps, &rows, &deps, 2000., &Default::default());
        assert!(l.cards[1].x > l.cards[0].x, "被依赖的在右边");
        assert_eq!(l.cards[0].y, l.cards[1].y);
        assert!(l.cards[2].y > l.cards[0].y + l.cards[0].h, "不相连的排在下面");
    }

    #[test]
    fn 互相依赖不留空列() {
        // web 依赖 api、api 也依赖 web(npm 依赖实测会这样):以前两边的列号被一直抬高,排到第 3、4 列,
        // 前面空出几列,图凭空变宽、被右栏那边裁掉
        let ps = vec![node("web", 1), node("api", 1), node("x", 1), node("y", 1)];
        let dep = |a: &str, b: &str| DepEdge { from: format!("/w/{a}").into(), to: format!("/w/{b}").into(), kind: DepKind::Manual, via: "x".into() };
        let l = layout(&ps, &vec![1; 4], &[dep("web", "api"), dep("api", "web")], 2000., &Default::default());
        let xs = [l.cards[0].x, l.cards[1].x];
        assert_eq!(xs.iter().copied().fold(f32::MAX, f32::min), ORIGIN, "最左一列从头开始,不空列");
        assert!(l.w <= ORIGIN * 2. + 2. * CARD_W + 200., "最多两列宽: {}", l.w);
    }

    #[test]
    fn grid_columns_follow_width() {
        let ps: Vec<_> = (0..4).map(|i| node(&format!("p{i}"), 1)).collect();
        let rows = vec![1; 4];
        let narrow = layout(&ps, &rows, &[], CARD_W + ORIGIN * 2., &Default::default());
        assert!(narrow.cards.iter().all(|c| c.x == ORIGIN), "只放得下一列");
        let wide = layout(&ps, &rows, &[], 4. * (CARD_W + GRID_GAP) + ORIGIN * 2., &Default::default());
        assert!(wide.cards.iter().all(|c| c.y == TOP), "一行排完");
    }

    #[test]
    fn long_cards_collapse_with_main_first() {
        let p = node("big", 9);
        let (vis, hidden) = visible_rows(&p, false, &Default::default());
        assert_eq!((vis.len(), hidden), (MAX_ROWS, 3));
        assert_eq!(vis[0], 0, "主工作树永远第一个");
        assert_eq!(visible_rows(&p, true, &Default::default()).0.len(), 9);
    }
}

/// 提问的第一行有内容的话。Claude Code 会把后台任务通知、系统提醒等以 `<task-notification>` /
/// `<system-reminder>` 这类标签的形式当作「用户消息」塞进会话 —— 那不是人说的话,原样显示
/// 只会在卡片上露出一串标签。以 `<标签名` 开头的一律当作没有提问,调用方退回显示当前动作。
/// 另外去掉 Claude Code 往提问里塞的占位(`[Image #3]`、`[Pasted text #1 +20 lines]`):那是给它自己看的,
/// 露在界面上只是一串看不懂的东西。
fn human_line(prompt: &str) -> String {
    let line = prompt.lines().map(strip_placeholders).find(|l| !l.is_empty()).unwrap_or_default();
    let is_tag = line.starts_with('<') && line[1..].chars().next().is_some_and(|c| c.is_ascii_alphabetic());
    if is_tag { String::new() } else { line }
}

fn strip_placeholders(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find('[') {
        let tail = &rest[i..];
        let placeholder = ["[Image #", "[Image:", "[Pasted text"].iter().any(|p| tail.starts_with(p));
        match tail.find(']') {
            Some(j) if placeholder => {
                out.push_str(&rest[..i]);
                rest = &tail[j + 1..];
            }
            _ => {
                out.push_str(&rest[..=i]);
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod human_line_tests {
    use super::human_line;

    #[test]
    fn skips_injected_tags() {
        assert_eq!(human_line("<task-notification>\n<task-id>x</task-id>"), "");
        assert_eq!(human_line("  \n<system-reminder>hi"), "");
        assert_eq!(human_line("\n修一下登录页\n第二行"), "修一下登录页");
        // 真的以 < 开头的提问(比如比较符号)不能被误杀
        assert_eq!(human_line("<= 号两边要空格吗"), "<= 号两边要空格吗");
        // Claude Code 的占位不上界面;只有占位的那一行跳过
        assert_eq!(human_line("[Image #10] 这个滚动的时候能不能 sticky?"), "这个滚动的时候能不能 sticky?");
        assert_eq!(human_line("[Pasted text #1 +20 lines]\n帮我看下"), "帮我看下");
        assert_eq!(human_line("数组 a[0] 越界"), "数组 a[0] 越界");
    }
}
