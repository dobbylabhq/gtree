//! 左下角「端口」:各项目开着哪些端口、还有没有人在用,没人在用的可以停掉(方案见 docs/ui.md「端口」)。
//!
//! - 后台每 30 秒扫一次(面板开着时 10 秒),一次 `lsof` + 一次 `ps`(`gtree_core::ports`),只在结果变了时通知界面;
//! - 归到哪个项目 / worktree 按进程目录对;AI 会话临时目录里的按会话 id 对回项目;
//! - 「还有没有人在用」只看事实:gtree 的某个终端标签是它的祖先、祖先里有活着的 AI、开它的终端还在 ——
//!   都不是才算「没人在用」,而且只有目录在项目 / AI 临时目录里的才能一键停(brew services、docker 之类的父进程也是 launchd)。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme, WindowExt as _};
use gtree_core::ports::{PortProc, StopResult};
use gtree_net::look::same_path;

use super::common::licon;
use super::root::RootView;

/// 一个端口(进程)现在的处境。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PortState {
    /// AI 在用:祖先里有活着的 AI,或开它的 AI 会话还在。知道是 gtree 哪个标签里的 agent 开的就带上(能「去终端」)
    Ai(Option<TabRef>),
    /// 在 gtree 的某个终端标签里
    Tab(TabRef),
    /// 开它的终端还在,但不在 gtree 里
    OtherTerminal,
    /// 没人在用:开它的终端 / 会话都没了。`removed`:它所在的那条线已经删了
    Unused { removed: bool },
}

/// gtree 的一个终端标签
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TabRef {
    /// 标签标记(`GTREE_TAB`)
    pub id: String,
    pub label: String,
    pub wt: PathBuf,
    pub ix: usize,
}

/// 分类时用的终端标签信息
#[derive(Clone, Debug)]
pub(crate) struct TabInfo {
    pub shell_pid: Option<u32>,
    pub at: TabRef,
    /// 里面的 agent 还在(没退回 shell)
    pub agent: bool,
    /// 这个标签里跑过的会话 id(gtree 重启后标签标记换了,按会话 id 还能对回来)
    pub sessions: Vec<String>,
}

/// 面板里的分组,按这个顺序排。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum PortGroup {
    /// (侧栏里的顺序, 项目名)
    Project(usize, String),
    Outside,
    Apps,
}

#[derive(Clone, Debug)]
pub(crate) struct PortRow {
    pub p: PortProc,
    pub group: PortGroup,
    /// worktree 名 / 「AI 临时工作区」;主工作树和不在项目里的为 None
    pub place: Option<String>,
    /// 归到的那条 worktree(AI 临时目录里的归到会话所在的线)
    pub wt: Option<PathBuf>,
    pub state: PortState,
    /// 它所在的那条线现在有 AI 在跑
    pub ai_here: bool,
}

impl PortRow {
    pub(crate) fn port(&self) -> u16 {
        self.p.listens.first().map(|l| l.port).unwrap_or(0)
    }
    fn public(&self) -> bool {
        self.p.listens.iter().any(|l| !l.local_only)
    }
    /// 不用确认就能停:没人在用、而且目录在项目 / AI 临时目录里
    fn one_click(&self) -> bool {
        matches!(self.state, PortState::Unused { .. }) && matches!(self.group, PortGroup::Project(..))
    }
    fn stoppable(&self) -> bool {
        self.group != PortGroup::Apps
    }
}

/// 面板的状态(挂在 RootView 上)。
#[derive(Default)]
pub(crate) struct PortsState {
    pub rows: Vec<PortRow>,
    pub loaded: bool,
    pub open: bool,
    pub apps_open: bool,
    /// 正在停的(按进程号)
    pub busy: HashSet<u32>,
    /// 右面板「端口」页:从哪个终端标签的小标签点进来的(它那组排最前、高亮)
    pub from_tab: Option<String>,
    /// 下一拍立刻扫(刚打开面板、刚停完)
    pub want_scan: bool,
    /// 上次的结果签名:没变就不通知界面
    sig: u64,
}

/// 分类要用的界面侧信息(在界面线程上收集,交给后台线程)。
#[derive(Clone, Default)]
pub(crate) struct ClassifyCtx {
    /// (项目名, [(worktree 路径, worktree 名, 是不是主工作树)]),按侧栏顺序
    pub projects: Vec<(String, Vec<(PathBuf, String, bool)>)>,
    /// gtree 开着的终端标签
    pub tabs: Vec<TabInfo>,
    /// 还活着的 AI 会话 id
    pub live_sessions: HashSet<String>,
    /// 有 AI 在干活 / 在等你的 worktree
    pub ai_wts: Vec<PathBuf>,
}

/// Claude Code 存会话记录的目录名:路径里非字母数字的字符换成 `-`。临时目录用的是同一个名字。
fn claude_slug(p: &Path) -> String {
    p.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// 扫描结果 → 面板里的行。纯函数,方便测。
pub(crate) fn classify(procs: Vec<PortProc>, ctx: &ClassifyCtx) -> Vec<PortRow> {
    let mut rows: Vec<PortRow> = procs.into_iter().map(|p| classify_one(p, ctx)).collect();
    rows.sort_by(|a, b| {
        let rank = |r: &PortRow| if matches!(r.state, PortState::Unused { .. }) { 0 } else { 1 };
        (&a.group, rank(a), std::cmp::Reverse(a.p.age_secs)).cmp(&(&b.group, rank(b), std::cmp::Reverse(b.p.age_secs)))
    });
    rows
}

fn classify_one(p: PortProc, ctx: &ClassifyCtx) -> PortRow {
    // 归到哪个项目 / worktree:目录在哪条线里(取最长的匹配,主工作树包着 linked worktree 时不抢)
    let mut hit: Option<(usize, &str, &PathBuf, &str, bool)> = None;
    if let Some(cwd) = &p.cwd {
        for (pi, (pname, wts)) in ctx.projects.iter().enumerate() {
            for (wp, wn, main) in wts {
                if cwd.starts_with(wp) && hit.is_none_or(|h| wp.as_os_str().len() > h.2.as_os_str().len()) {
                    hit = Some((pi, pname, wp, wn, *main));
                }
            }
        }
    }
    let mut scratch = false;
    if hit.is_none() {
        if let (Some(cwd), Some(_)) = (&p.cwd, &p.scratch_session) {
            let s = cwd.to_string_lossy();
            'outer: for (pi, (pname, wts)) in ctx.projects.iter().enumerate() {
                for (wp, wn, main) in wts {
                    if s.contains(&format!("/{}/", claude_slug(wp))) {
                        hit = Some((pi, pname, wp, wn, *main));
                        scratch = true;
                        break 'outer;
                    }
                }
            }
        }
    }
    let group = match hit {
        Some((pi, pname, ..)) => PortGroup::Project(pi, pname.to_string()),
        None if p.app_bundle || p.cwd.is_none() => PortGroup::Apps,
        None => PortGroup::Outside,
    };
    let place = match hit {
        _ if scratch => Some(crate::i18n::t().ports.scratch.to_string()),
        Some((.., wn, false)) => Some(wn.to_string()),
        _ => None,
    };
    let wt = hit.map(|h| h.2.clone());
    let ai_here = wt.as_ref().is_some_and(|w| ctx.ai_wts.iter().any(|a| same_path(a, w)));
    // 哪个标签开的:先按环境变量里的标签标记(agent 用 `nohup … &` 起的服务父进程链断了,环境变量还在),
    // 再按祖先链里有没有标签的 shell
    let by_env = p.env_tab.as_ref().and_then(|id| ctx.tabs.iter().find(|t| &t.at.id == id));
    let by_tree = ctx.tabs.iter().find(|t| t.shell_pid.is_some_and(|pid| pid == p.pid || p.ancestors.contains(&pid)));
    let by_session = p.env_session.as_ref().and_then(|sid| ctx.tabs.iter().find(|t| t.sessions.contains(sid)));
    let tab = by_env.or(by_session).or(by_tree);
    let session_alive = [&p.scratch_session, &p.env_session].iter().any(|s| s.as_ref().is_some_and(|s| ctx.live_sessions.contains(s)));
    let state = if p.agent_pid.is_some() || session_alive || tab.is_some_and(|t| t.agent) {
        PortState::Ai(tab.map(|t| t.at.clone()))
    } else if let Some(t) = tab {
        PortState::Tab(t.at.clone())
    } else if !p.unattended {
        PortState::OtherTerminal
    } else {
        // 「那条线已经删了」只对项目里的线说得通;项目外的目录没了也只说「终端关了」
        PortState::Unused { removed: hit.is_some() && p.cwd.as_ref().is_some_and(|c| !c.exists()) }
    };
    PortRow { p, group, place, wt, state, ai_here }
}

fn sig_of(rows: &[PortRow]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for r in rows {
        (r.p.pid, r.port(), r.p.listens.len(), &r.group, format!("{:?}", r.state), r.ai_here, r.p.age_secs / 3600).hash(&mut h);
    }
    h.finish()
}

const SCAN_SECS: u64 = 30;
const SCAN_OPEN_SECS: u64 = 10;

impl RootView {
    /// 启动常驻的端口扫描(RootView 建好时调一次)。
    pub(crate) fn start_port_watch(window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut since: u64 = SCAN_SECS; // 启动后第一拍就扫
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                since += 1;
                let Ok(due) = this.update(cx, |this, _| {
                    let watching = this.ports.open || (this.right_tab == super::root::RightTab::Ports && this.files_panel.open);
                    let every = if watching { SCAN_OPEN_SECS } else { SCAN_SECS };
                    std::mem::take(&mut this.ports.want_scan) || since >= every
                }) else {
                    break;
                };
                if !due {
                    continue;
                }
                since = 0;
                let Ok(ctx) = this.update(cx, |this, cx| this.port_ctx(cx)) else { break };
                let rows = cx.background_executor().spawn(async move { classify(gtree_core::ports::scan(), &ctx) }).await;
                if this
                    .update(cx, |this, cx| {
                        let sig = sig_of(&rows);
                        let changed = sig != this.ports.sig || !this.ports.loaded;
                        this.ports.rows = rows;
                        this.ports.sig = sig;
                        this.ports.loaded = true;
                        if changed {
                            for r in this.ports.rows.iter().filter(|r| matches!(r.group, PortGroup::Project(..))) {
                                tracing::info!(port = r.port(), state = ?r.state, tab = ?r.p.env_tab, "ports-scan");
                            }
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn port_ctx(&self, cx: &App) -> ClassifyCtx {
        let t = &crate::i18n::t().ports;
        let projects = self
            .workspaces
            .iter()
            .map(|w| {
                let ws = w.read(cx);
                (ws.root_name(), ws.worktrees.iter().map(|wt| (wt.path.clone(), wt.name.clone(), wt.is_main)).collect())
            })
            .collect();
        let sessions: std::collections::HashMap<PathBuf, Vec<gtree_core::AgentState>> = self
            .workspaces
            .iter()
            .flat_map(|w| {
                let ws = w.read(cx);
                ws.worktrees.iter().map(|wt| (wt.path.clone(), ws.agent_sessions.clone())).collect::<Vec<_>>()
            })
            .collect();
        let mut tabs = Vec::new();
        let mut live_sessions: HashSet<String> = HashSet::new();
        let mut ai_wts: Vec<PathBuf> = Vec::new();
        for (wt, terms) in &self.ai_terminals {
            let ss = sessions.get(wt).map(|v| v.as_slice()).unwrap_or(&[]);
            // 里面还跑着 agent 的标签(标签名和侧栏子行同一份)
            let agents = self.tab_agents(wt, ss, cx);
            if !agents.is_empty() {
                ai_wts.push(wt.clone());
            }
            for (ix, tab) in terms.tabs.iter().enumerate() {
                let super::ai_terminal::AiTerminal::Running(v, _) = tab else { continue };
                let agent = agents.iter().find(|a| a.id == tab.id());
                let label = match agent {
                    Some(a) => a.label.clone(),
                    None => {
                        let topic = tab.outer().map(|o| o.topic).unwrap_or_default();
                        if topic.trim().is_empty() { (t.terminal_n)(ix + 1) } else { topic.trim().to_string() }
                    }
                };
                let tab_sessions: Vec<String> =
                    ss.iter().filter(|s| s.tab == tab.id() && !s.session.is_empty()).map(|s| s.session.clone()).collect();
                if agent.is_some() {
                    live_sessions.extend(tab_sessions.iter().cloned());
                }
                tabs.push(TabInfo {
                    sessions: tab_sessions,
                    shell_pid: v.read(cx).terminal().read(cx).shell_pid(),
                    at: TabRef { id: tab.id().to_string(), label, wt: wt.clone(), ix },
                    agent: agent.is_some(),
                });
            }
        }
        live_sessions.extend(self.agent_watch.values().map(|w| w.session.clone()).filter(|s| !s.is_empty()));
        ai_wts.extend(
            self.agent_watch
                .iter()
                .filter(|(_, w)| matches!(w.phase, gtree_core::AgentPhase::Working | gtree_core::AgentPhase::Waiting))
                .map(|(p, _)| p.clone()),
        );
        ClassifyCtx { projects, tabs, live_sessions, ai_wts }
    }

    fn project_rows(&self) -> impl Iterator<Item = &PortRow> {
        self.ports.rows.iter().filter(|r| matches!(r.group, PortGroup::Project(..)))
    }

    fn toggle_ports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ports.open = !self.ports.open;
        if self.ports.open {
            self.ports.want_scan = true;
            window.focus(&self.ports_focus, cx);
        } else {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    fn close_ports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ports.open = false;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// 左下角入口:放在设置入口同一行的最右边。项目里没有开着的端口时不出现。
    pub(crate) fn render_ports_entry(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.project_rows().count();
        if n == 0 && !self.ports.open {
            return None;
        }
        let unused = self.project_rows().filter(|r| matches!(r.state, PortState::Unused { .. })).count();
        let risky = self.project_rows().any(|r| matches!(r.state, PortState::Unused { .. }) && r.public());
        let theme = cx.theme();
        let (muted, fg, accent) = (theme.muted_foreground, theme.foreground, theme.accent);
        let dot = (unused > 0).then(|| {
            div().flex_none().size(px(5.)).rounded_full().bg(if risky { super::tokens::warn() } else { muted })
        });
        Some(
            h_flex()
                .id("sidebar-ports")
                .occlude()
                .h(px(26.))
                .px_2()
                .gap_1()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .text_xs()
                .text_color(muted)
                .when(self.ports.open, |d| d.bg(accent).text_color(fg))
                .hover(move |s| s.bg(accent).text_color(fg))
                .child(licon("plug").size_3p5().flex_none())
                .child(div().flex_none().child(n.to_string()))
                .children(dot)
                .when(!self.ports.open, |d| d.tooltip(move |window, cx| {
                    let t = &crate::i18n::t().ports;
                    let tip = if unused > 0 { (t.entry_tip_unused)(unused) } else { t.entry_tip.to_string() };
                    Tooltip::new(tip).build(window, cx)
                }))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_ports(window, cx)))
                .into_any_element(),
        )
    }

    /// 点开后的浮层:从左下角往上弹,按项目分组。
    pub(crate) fn render_ports_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ports.open {
            return None;
        }
        let t = &crate::i18n::t().ports;
        let theme = cx.theme();
        let (fg, muted, border, bg, accent) = (theme.foreground, theme.muted_foreground, theme.border, theme.popover, theme.accent);
        let unused_ids: Vec<u32> = self.project_rows().filter(|r| r.one_click()).map(|r| r.p.pid).collect();

        // 分组:项目们 → 不在项目里 → 其他应用(默认收起)
        let mut groups: Vec<(PortGroup, Vec<&PortRow>)> = Vec::new();
        for r in &self.ports.rows {
            match groups.last_mut() {
                Some((g, v)) if *g == r.group => v.push(r),
                _ => groups.push((r.group.clone(), vec![r])),
            }
        }
        let mut body: Vec<AnyElement> = Vec::new();
        for (g, rows) in groups {
            let (title, is_apps) = match &g {
                PortGroup::Project(_, name) => (name.clone(), false),
                PortGroup::Outside => (t.outside.to_string(), false),
                PortGroup::Apps => ((t.other_apps)(rows.len()), true),
            };
            let open = !is_apps || self.ports.apps_open;
            body.push(
                h_flex()
                    .id(SharedString::from(format!("ports-group-{title}")))
                    .flex_none()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .when(is_apps, |d| {
                        d.cursor_pointer()
                            .child(licon(if open { "chevron-down" } else { "chevron-right" }).size_3().flex_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ports.apps_open = !this.ports.apps_open;
                                cx.notify();
                            }))
                    })
                    .child(div().truncate().child(title))
                    .into_any_element(),
            );
            if open {
                for r in rows {
                    body.push(self.render_port_row(r, false, cx));
                }
            }
        }
        if !self.ports.loaded {
            body.push(div().px_3().py_4().text_sm().text_color(muted).child(t.scanning).into_any_element());
        } else if self.project_rows().count() == 0 && self.ports.rows.iter().all(|r| r.group == PortGroup::Apps) {
            body.insert(0, div().px_3().py_4().text_sm().text_color(muted).child(t.empty).into_any_element());
        }

        let header = h_flex()
            .flex_none()
            .h(px(36.))
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(div().flex_1().text_sm().text_color(fg).child(t.title))
            .when(!unused_ids.is_empty(), |d| {
                let n = unused_ids.len();
                d.child(
                    text_button("ports-stop-unused", (t.stop_unused)(n), muted, accent, fg)
                        .on_click(cx.listener(move |this, _, window, cx| this.stop_all_unused(window, cx))),
                )
            });

        let panel = v_flex()
            .occlude()
            .absolute()
            .left(px(8.))
            .bottom(px(40.))
            .w(px(400.))
            .max_h(relative(0.6))
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(bg)
            .shadow_lg()
            .overflow_hidden()
            .child(header)
            .child(
                div()
                    .id("ports-list")
                    .flex_shrink(1.)
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_1()
                    .children(body),
            );
        Some(
            deferred(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .track_focus(&self.ports_focus)
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if ev.keystroke.key == "escape" {
                            this.close_ports(window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    // 点空白处关掉
                    .child(
                        div()
                            .id("ports-backdrop")
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .on_click(cx.listener(|this, _, window, cx| this.close_ports(window, cx))),
                    )
                    .child(panel),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// 某个终端标签开的端口(终端块右上角的小标签用)。
    pub(crate) fn ports_of_tab(&self, tab_id: &str) -> Vec<&PortRow> {
        self.ports
            .rows
            .iter()
            .filter(|r| matches!(&r.state, PortState::Tab(t) | PortState::Ai(Some(t)) if t.id == tab_id))
            .collect()
    }

    /// 终端块右上角的端口小标签:这个标签里开了端口才出现。点开右面板的「端口」页。
    pub(crate) fn render_tab_ports_chip(&self, tab_id: &str, narrow: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows = self.ports_of_tab(tab_id);
        if rows.is_empty() {
            return None;
        }
        let n = rows.len();
        let mut ports: Vec<String> = rows.iter().take(if narrow { 1 } else { 2 }).map(|r| format!(":{}", r.port())).collect();
        if n > ports.len() {
            ports.push(format!("+{}", n - ports.len()));
        }
        let theme = cx.theme();
        let (fg, muted, border, secondary) = (theme.foreground, theme.muted_foreground, theme.border, theme.secondary);
        let on = self.right_tab == super::root::RightTab::Ports && self.files_panel.open && self.ports.from_tab.as_deref() == Some(tab_id);
        let tid = tab_id.to_string();
        Some(
            h_flex()
                .id(SharedString::from(format!("tab-ports-{tab_id}")))
                // 在顶栏里:别让点它冒泡成拖窗口 / 双击放大
                .occlude()
                .flex_none()
                .h(px(24.))
                .px_2()
                .gap_1()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(border)
                .text_xs()
                .text_color(fg)
                .cursor_pointer()
                .when(on, |d| d.bg(secondary))
                .hover(move |s| s.bg(secondary))
                .child(licon("plug").size_3().flex_none().text_color(muted))
                .child(div().flex_none().child(ports.join(" ")))
                .tooltip(move |window, cx| Tooltip::new((crate::i18n::t().ports.chip_tip)(n)).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.ports.from_tab = Some(tid.clone());
                    this.ports.want_scan = true;
                    this.show_right_tab(super::root::RightTab::Ports, cx);
                }))
                .into_any_element(),
        )
    }

    /// 右面板要不要出「端口」标签:这条线有开着的端口,或者正停在这一页。
    pub(crate) fn ports_tab_applies(&self, cx: &App) -> bool {
        self.right_tab == super::root::RightTab::Ports || self.active_wt_path(cx).is_some_and(|w| self.ports.rows.iter().any(|r| r.wt.as_ref() == Some(&w)))
    }

    /// 这条线开着几个端口(右面板标签上的数字)。
    pub(crate) fn ports_of_active_wt(&self, cx: &App) -> usize {
        let wt = self.active_wt_path(cx);
        self.ports.rows.iter().filter(|r| wt.is_some() && r.wt == wt).count()
    }

    fn active_wt_path(&self, cx: &App) -> Option<PathBuf> {
        self.workspace.read(cx).active_worktree_info().map(|w| w.path.clone())
    }

    /// 右面板「端口」页:这条线开着的端口,按开它的终端标签分组(组名就是那个标签在做的事),
    /// 点小标签进来的那组排最前;最后是不是这里的终端开的。
    pub(crate) fn render_ports_right_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = &crate::i18n::t().ports;
        let theme = cx.theme();
        let (fg, muted, accent) = (theme.foreground, theme.muted_foreground, theme.accent);
        let wt = self.active_wt_path(cx);
        let rows: Vec<&PortRow> = self.ports.rows.iter().filter(|r| wt.is_some() && r.wt == wt).collect();
        let mut body: Vec<AnyElement> = Vec::new();
        if !self.ports.loaded {
            body.push(div().px_3().py_4().text_sm().text_color(muted).child(t.scanning).into_any_element());
        } else if rows.is_empty() {
            body.push(div().px_3().py_4().text_sm().text_color(muted).child(t.panel_empty).into_any_element());
        }
        // (标签, 这组的行):按终端标签的顺序,点进来的那个排最前
        let tab_of = |r: &PortRow| match &r.state {
            PortState::Tab(tab) | PortState::Ai(Some(tab)) => Some(tab.clone()),
            _ => None,
        };
        let mut groups: Vec<(Option<TabRef>, Vec<&PortRow>)> = Vec::new();
        for r in &rows {
            let key = tab_of(r);
            match groups.iter_mut().find(|(k, _)| k.as_ref().map(|k| &k.id) == key.as_ref().map(|k| &k.id)) {
                Some((_, v)) => v.push(r),
                None => groups.push((key, vec![r])),
            }
        }
        let from = self.ports.from_tab.clone();
        groups.sort_by_key(|(k, _)| match k {
            Some(k) if Some(&k.id) == from.as_ref() => (0, 0),
            Some(k) => (1, k.ix),
            None => (2, 0),
        });
        for (key, rs) in groups {
            let head = match &key {
                Some(tab) => {
                    let (w, ix) = (tab.wt.clone(), tab.ix);
                    let ai = rs.iter().any(|r| matches!(r.state, PortState::Ai(_)));
                    h_flex()
                        .id(SharedString::from(format!("ports-rp-group-{}", tab.id)))
                        .flex_none()
                        .mx_1()
                        .mt_2()
                        .px_2()
                        .h(px(26.))
                        .gap_1p5()
                        .items_center()
                        .rounded_md()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(fg)
                        .hover(move |s| s.bg(accent))
                        .child(licon("square-terminal").size_3p5().flex_none().text_color(if ai { super::tokens::ai() } else { muted }))
                        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(super::common::one_line(&tab.label)))
                        .child(div().flex_none().text_color(muted).child(t.show_terminal))
                        .on_click(cx.listener(move |this, _, window, cx| this.goto_port_tab(w.clone(), ix, window, cx)))
                        .into_any_element()
                }
                None => div().flex_none().px_3().pt_3().pb_1().text_xs().text_color(muted).child(t.panel_other).into_any_element(),
            };
            body.push(head);
            for r in rs {
                body.push(self.render_port_row(r, true, cx));
            }
        }
        div().id("ports-right-panel").size_full().overflow_y_scroll().pb_2().children(body).into_any_element()
    }

    /// `in_panel`:画在右面板「端口」页里(已经按终端分组):不写在哪条线、哪个标签,按钮一律是「停止」。
    fn render_port_row(&self, r: &PortRow, in_panel: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = &crate::i18n::t().ports;
        let theme = cx.theme();
        let (fg, muted, accent) = (theme.foreground, theme.muted_foreground, theme.accent);
        let port = r.port();
        let extra = r.p.listens.len().saturating_sub(1);
        let unused = matches!(r.state, PortState::Unused { .. });
        let (status, status_color) = match &r.state {
            PortState::Ai(None) => (t.ai_using.to_string(), super::tokens::ai()),
            PortState::Ai(Some(_)) if in_panel => (t.ai_using.to_string(), super::tokens::ai()),
            PortState::Ai(Some(tab)) => (format!("{} · {}", t.ai_using, (t.in_tab)(&tab.label)), super::tokens::ai()),
            PortState::Tab(tab) => ((t.in_tab)(&tab.label), muted),
            PortState::OtherTerminal => (t.other_terminal.to_string(), muted),
            PortState::Unused { removed: true } => (t.worktree_removed.to_string(), muted),
            PortState::Unused { removed: false } => (t.terminal_closed.to_string(), muted),
        };
        // 第二行:判断依据 + 开了多久(两件事分开说,别让「3 天前开的」读成「3 天没用」)
        let mut why = vec![status.clone()];
        if unused && !r.ai_here && matches!(r.group, PortGroup::Project(..)) {
            why.push(t.no_ai_here.to_string());
        }
        why.push((t.started)(r.p.age_secs));
        let first = h_flex()
            .gap_1p5()
            .items_center()
            .min_w_0()
            .child(
                div()
                    .id(SharedString::from(format!("port-open-{}-{port}", r.p.pid)))
                    .flex_none()
                    .text_sm()
                    .text_color(fg)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(format!(":{port}"))
                    .tooltip(|window, cx| Tooltip::new(crate::i18n::t().ports.open_browser).build(window, cx))
                    .on_click(move |_, _, _| {
                        let _ = std::process::Command::new("open").arg(format!("http://localhost:{port}")).spawn();
                    }),
            )
            .when(extra > 0, |d| d.child(div().flex_none().text_xs().text_color(muted).child(format!("+{extra}"))))
            .child(div().flex_none().text_sm().text_color(muted).child(r.p.name.clone()))
            .children(r.place.clone().filter(|_| !in_panel).map(|p| div().min_w_0().truncate().text_sm().text_color(muted).child(format!("· {p}"))))
            .when(r.public(), |d| {
                d.child(
                    div().flex_none().px_1().rounded_sm().border_1().border_color(muted.opacity(0.4)).text_xs().text_color(muted).child(t.lan),
                )
            });
        let detail = format!("{}\n{}", r.p.command, r.p.cwd.as_ref().map(|c| c.display().to_string()).unwrap_or_default());
        let busy = self.ports.busy.contains(&r.p.pid);
        let action: Option<AnyElement> = if !r.stoppable() {
            None
        } else if busy {
            // 只在停的那几秒里转(一次性的短动画,用 with_animation 可以;面板是最上层的浮层,侧栏那套转圈覆盖层会被它盖住)
            Some(
                div()
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(licon("loader-circle").size_3p5().text_color(muted).with_animation(
                        SharedString::from(format!("port-busy-{}", r.p.pid)),
                        Animation::new(Duration::from_millis(900)).repeat(),
                        |svg, t| svg.transform(Transformation::rotate(percentage(t))),
                    ))
                    .into_any_element(),
            )
        } else if let (false, PortState::Tab(tab) | PortState::Ai(Some(tab))) = (in_panel, &r.state) {
            let (wt, ix) = (tab.wt.clone(), tab.ix);
            Some(
                text_button(SharedString::from(format!("port-goto-{}", r.p.pid)), t.show_terminal.to_string(), muted, accent, fg)
                    .on_click(cx.listener(move |this, _, window, cx| this.goto_port_tab(wt.clone(), ix, window, cx)))
                    .into_any_element(),
            )
        } else {
            let row = r.clone();
            Some(
                text_button(SharedString::from(format!("port-stop-{}", r.p.pid)), t.stop.to_string(), muted, accent, fg)
                    .on_click(cx.listener(move |this, _, window, cx| this.request_stop(row.clone(), window, cx)))
                    .into_any_element(),
            )
        };
        let row_for_menu = r.clone();
        h_flex()
            .id(SharedString::from(format!("port-row-{}-{}", r.p.pid, in_panel as u8)))
            .flex_none()
            .mx_1()
            .px_2()
            .py_1()
            .gap_2()
            .items_center()
            .rounded_md()
            .hover(move |s| s.bg(accent.opacity(0.5)))
            .when(unused, |d| d.opacity(0.85))
            .tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
            // 「在你的终端里」的主按钮是「去终端」,停止放在右键里(也要确认)
            .when(!in_panel && matches!(r.state, PortState::Tab(_) | PortState::Ai(Some(_))), |d| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, window, cx| this.request_stop(row_for_menu.clone(), window, cx)),
                )
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(first)
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(if matches!(r.state, PortState::Ai(_)) { status_color } else { muted })
                            .child(why.join(" · ")),
                    ),
            )
            .children(action.map(|a| div().flex_none().child(a)))
            .into_any_element()
    }

    fn goto_port_tab(&mut self, wt: PathBuf, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_ports(window, cx);
        self.pending_worktree = Some(wt.clone());
        self.apply_pending_worktree(cx);
        self.set_tab(super::root::ActiveTab::Chat, cx);
        self.reveal_term(&wt, ix);
        cx.notify();
    }

    /// 点「停止」:没人在用的直接停;其余先确认(措辞按处境)。
    fn request_stop(&mut self, row: PortRow, window: &mut Window, cx: &mut Context<Self>) {
        if !row.stoppable() || self.ports.busy.contains(&row.p.pid) {
            return;
        }
        if row.one_click() {
            self.do_stop(vec![row], window, cx);
            return;
        }
        let t = &crate::i18n::t().ports;
        let port = row.port();
        let (level, title, detail) = match row.state {
            PortState::Ai(_) => (PromptLevel::Warning, (t.confirm_ai_title)(port), t.confirm_ai_detail),
            PortState::OtherTerminal => (PromptLevel::Warning, (t.confirm_other_title)(port), t.confirm_other_detail),
            _ => (PromptLevel::Info, (t.confirm_plain_title)(port), t.confirm_plain_detail),
        };
        let answer = window.prompt(level, &title, Some(detail), &[t.stop_anyway, crate::i18n::t().common.cancel], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| this.do_stop(vec![row], window, cx));
            }
        })
        .detach();
    }

    /// 「停止没人在用的」:只停项目里没人在用的,确认框里列出来。
    fn stop_all_unused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<PortRow> = self.project_rows().filter(|r| r.one_click() && !self.ports.busy.contains(&r.p.pid)).cloned().collect();
        if rows.is_empty() {
            return;
        }
        let t = &crate::i18n::t().ports;
        let list = rows
            .iter()
            .map(|r| {
                let place = match (&r.group, &r.place) {
                    (PortGroup::Project(_, n), Some(p)) => format!("{n} / {p}"),
                    (PortGroup::Project(_, n), None) => n.clone(),
                    _ => String::new(),
                };
                format!(":{}  {}  {place}", r.port(), r.p.name)
            })
            .collect::<Vec<_>>()
            .join("\n");
        let answer = window.prompt(PromptLevel::Info, &(t.confirm_all_title)(rows.len()), Some(&list), &[t.stop, crate::i18n::t().common.cancel], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| this.do_stop(rows, window, cx));
            }
        })
        .detach();
    }

    fn do_stop(&mut self, rows: Vec<PortRow>, window: &mut Window, cx: &mut Context<Self>) {
        for r in &rows {
            self.ports.busy.insert(r.p.pid);
        }
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { rows.into_iter().map(|r| (r.port(), r.p.pid, gtree_core::ports::stop_checked(&r.p))).collect::<Vec<_>>() })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let t = &crate::i18n::t().ports;
                let mut stopped: Vec<u16> = Vec::new();
                for (port, pid, res) in results {
                    this.ports.busy.remove(&pid);
                    let msg = match res {
                        StopResult::Stopped => {
                            stopped.push(port);
                            this.ports.rows.retain(|r| r.p.pid != pid);
                            continue;
                        }
                        StopResult::Restarted => (t.restarted)(port),
                        StopResult::Failed => (t.stop_failed)(port),
                        StopResult::Changed => (t.changed)(port),
                    };
                    window.push_notification(gpui_component::notification::Notification::new().message(msg), cx);
                }
                if !stopped.is_empty() {
                    let msg = stopped.iter().map(|p| (t.stopped)(*p)).collect::<Vec<_>>().join("\n");
                    window.push_notification(gpui_component::notification::Notification::new().message(msg), cx);
                }
                this.ports.want_scan = true;
                cx.notify();
            });
        })
        .detach();
    }
}

/// 面板里的小文字按钮(和侧栏入口同一种悬停样式)。
fn text_button(id: impl Into<ElementId>, label: String, muted: Hsla, accent: Hsla, fg: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(24.))
        .px_2()
        .flex()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(muted.opacity(0.35))
        .cursor_pointer()
        .text_xs()
        .text_color(fg)
        .hover(move |s| s.bg(accent))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::{classify, ClassifyCtx, PortGroup, PortState, TabInfo, TabRef};
    use gtree_core::ports::{Listen, PortProc};
    use std::path::PathBuf;

    fn proc(pid: u32, cwd: &str) -> PortProc {
        PortProc {
            pid,
            name: "node".into(),
            command: "node vite".into(),
            cwd: Some(PathBuf::from(cwd)),
            age_secs: 3600,
            listens: vec![Listen { port: 5000 + pid as u16, local_only: true }],
            ancestors: vec![],
            agent_pid: None,
            unattended: true,
            scratch_session: None,
            env_tab: None,
            env_session: None,
            app_bundle: false,
            stop_root: pid,
        }
    }

    fn ctx() -> ClassifyCtx {
        ClassifyCtx {
            projects: vec![(
                "web".into(),
                vec![(PathBuf::from("/r/web"), "web".into(), true), (PathBuf::from("/r/web-feat"), "web-feat".into(), false)],
            )],
            tabs: vec![
                TabInfo { shell_pid: Some(900), at: TabRef { id: "77-1".into(), label: "build".into(), wt: PathBuf::from("/r/web"), ix: 1 }, agent: false, sessions: vec![] },
                TabInfo { shell_pid: Some(910), at: TabRef { id: "77-2".into(), label: "域名".into(), wt: PathBuf::from("/r/web-feat"), ix: 0 }, agent: true, sessions: vec!["s-old".into()] },
            ],
            live_sessions: ["3ecec8a7-8cc2-490a-8679-abfe6ddf7549".to_string()].into_iter().collect(),
            ai_wts: vec![],
        }
    }

    #[test]
    fn groups_and_states() {
        let mut in_tab = proc(2, "/r/web/apps/a");
        in_tab.ancestors = vec![901, 900];
        in_tab.unattended = false;
        let mut ai = proc(3, "/private/tmp/claude-501/-r-web-feat/3ecec8a7-8cc2-490a-8679-abfe6ddf7549/scratchpad/x");
        ai.scratch_session = Some("3ecec8a7-8cc2-490a-8679-abfe6ddf7549".into());
        let mut app = proc(4, "/Users/a/Library/Containers/x");
        app.app_bundle = true;
        let outside = proc(5, "/Users/a/tmp/demo");
        // agent 用 `nohup … &` 起的:父进程是 launchd,只剩环境变量认得出是哪个标签开的
        let mut nohup = proc(6, "/r/web/api");
        nohup.env_tab = Some("77-2".into());
        let mut closed = proc(7, "/r/web/api");
        closed.env_tab = Some("77-9".into());
        // gtree 重启过:标签标记对不上了,按会话 id 对回
        let mut restarted = proc(8, "/r/web/api");
        restarted.env_tab = Some("11-3".into());
        restarted.env_session = Some("s-old".into());
        let rows = classify(vec![proc(1, "/r/web-feat/site"), in_tab, ai, app, outside, nohup, closed, restarted], &ctx());
        let by = |pid: u32| rows.iter().find(|r| r.p.pid == pid).unwrap();
        assert_eq!(by(1).state, PortState::Unused { removed: true }, "目录不存在 = 那条线已经删了");
        assert_eq!(by(1).place.as_deref(), Some("web-feat"));
        assert!(by(1).one_click());
        assert!(matches!(&by(2).state, PortState::Tab(t) if t.label == "build" && t.ix == 1));
        assert!(matches!(&by(6).state, PortState::Ai(Some(t)) if t.label == "域名"), "环境变量对上还在跑 agent 的标签");
        assert!(matches!(&by(8).state, PortState::Ai(Some(t)) if t.id == "77-2"), "重启后按会话 id 对回标签");
        assert!(matches!(by(7).state, PortState::Unused { .. }), "开它的标签已经关了");
        assert_eq!(by(2).place, None, "主工作树不写位置");
        assert_eq!(by(3).state, PortState::Ai(None), "开它的 AI 会话还在");
        assert!(matches!(by(3).group, PortGroup::Project(0, _)), "临时目录按会话归回项目");
        assert_eq!(by(4).group, PortGroup::Apps);
        assert!(!by(4).stoppable());
        assert_eq!(by(5).group, PortGroup::Outside);
        assert!(!by(5).one_click(), "不在项目里的一律要确认");
        // 项目组在前、没人在用的排最前
        assert_eq!(rows[0].p.pid, 1);
        assert_eq!(rows.last().unwrap().group, PortGroup::Apps);
    }
}
