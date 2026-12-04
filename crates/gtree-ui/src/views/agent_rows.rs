//! 侧栏里一条线开着几个 agent 时怎么显示(方案 B + 收起项目的速览行用方案 A)。
//!
//! - 一条线里 ≥2 个终端标签跑着 agent(Claude Code / Codex):线下面每个 agent 一行(状态图标 + 标签名),
//!   按标签顺序排、状态变了位置不动;点子行直接跳到那个终端标签。线本身行尾不再放状态图标(状态在子行里),
//!   回到「+24 −3」/ 同改提醒。只有 1 个时和以前一样,不出子行。
//! - 最多列 4 行;超过时列前 3 个 + 一行「还有 n 个 · k 个在等你」,点它展开全部(末尾一行「收起」)。
//! - 收起的项目下露出的淡色速览行不展开子行:行尾最要紧那个的图标 + 其余几个的小圆点(超过 3 个写「+n」)。
//!
//! 子行出现 / 消失、「还有 n 个」展开都用 `Reveal`,按 worktree 记,共用一个阻尼循环(`animate_agent_rows`)。
//! 子行摊开时某个 agent 退出(剩下的仍 ≥2):那一行原地收起、淡出(`row_out`)—— 它的数据已经没了,
//! 收起途中接着画 `last` 里留着的那份,收完才从 `last` 里去掉。
//! 数据就是终端标签的状态(`RootView::tab_agents`,和标签栏上的小图标同一份),不另起轮询。
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::*;
use gpui_component::{h_flex, ActiveTheme};
use gtree_core::AgentPhase;

use super::ai_terminal::TabAgent;
use super::root::RootView;
use super::slide::Reveal;

/// 子行最多列几行(超过时最后一行换成「还有 n 个」)
pub(crate) const SUB_CAP: usize = 4;
/// 子行高度
const SUB_H: f32 = 24.;

/// 一条线有没有子行:≥2 个 agent。有子行时线本身行尾不放状态图标。
pub(crate) fn has_sub_rows(agents: usize) -> bool {
    agents >= 2
}

/// 最要紧的排前:等你 / 出错 > 在干活 > 空闲。
fn rank(p: AgentPhase) -> u8 {
    if p.needs_attention() {
        0
    } else if p.is_busy() {
        1
    } else {
        2
    }
}

/// 最要紧的那个是第几个(同级取标签顺序靠前的)。空的返回 None。
pub(crate) fn urgent_ix(phases: &[AgentPhase]) -> Option<usize> {
    phases.iter().enumerate().min_by_key(|(i, p)| (rank(**p), *i)).map(|(i, _)| i)
}

/// 子行怎么排:前 `head` 个总是列出来;`more` 是收着的那几个(没有就是全列得下)。
#[derive(Debug, PartialEq)]
pub(crate) struct SubPlan {
    pub head: usize,
    pub more: Option<More>,
}

/// 「还有 n 个 · k 个在等你」那一行:收着几个、其中几个要你处理、行首放哪个状态的图标(最要紧的;空闲不放)。
#[derive(Debug, PartialEq)]
pub(crate) struct More {
    pub hidden: usize,
    pub waiting: usize,
    pub urgent: AgentPhase,
}

/// 按标签顺序的状态 → 子行怎么排。不到 2 个返回 None(不出子行)。
pub(crate) fn plan(phases: &[AgentPhase]) -> Option<SubPlan> {
    let n = phases.len();
    if !has_sub_rows(n) {
        return None;
    }
    if n <= SUB_CAP {
        return Some(SubPlan { head: n, more: None });
    }
    let head = SUB_CAP - 1;
    let rest = &phases[head..];
    let urgent = rest[urgent_ix(rest).unwrap_or(0)];
    Some(SubPlan { head, more: Some(More { hidden: rest.len(), waiting: rest.iter().filter(|p| p.needs_attention()).count(), urgent }) })
}

/// 一条线子行的开合状态。
pub(crate) struct SubRows {
    /// 整块子行(≥2 个 agent 时开)
    shown: Reveal,
    /// 展开全部后多出来的那几行 + 「收起」
    extra: Reveal,
    /// 「还有 n 个」那一行(和 `extra` 反着开合,一收一放总高度平滑过渡)
    fold: Reveal,
    expanded: bool,
    /// 最近一次 ≥2 个时的 agent:收起动画途中(已经只剩 1 个了)接着画它
    last: Vec<TabAgent>,
    /// 子行已经摊开时又多出来的 agent(新开了一个标签):那一行自己从 0 高长出来,不是整块一下子变高
    row_in: HashMap<String, Reveal>,
    /// 子行摊开时退出了的 agent(剩下的仍 ≥2):那一行原地收起、淡出,收完再从 `last` 里去掉
    row_out: HashMap<String, Reveal>,
}

impl SubRows {
    fn new() -> Self {
        Self { shown: Reveal::new(false), extra: Reveal::new(false), fold: Reveal::new(true), expanded: false, last: Vec::new(), row_in: HashMap::new(), row_out: HashMap::new() }
    }

    fn reveals(&mut self) -> [&mut Reveal; 3] {
        [&mut self.shown, &mut self.extra, &mut self.fold]
    }

    /// 还在的(不在收起途中的)agent
    fn live(&self) -> impl Iterator<Item = &TabAgent> {
        self.last.iter().filter(|a| !self.row_out.contains_key(&a.id))
    }
}

/// 新的一组 agent + 上一次画的那组 → 这一次要画的:新的按新顺序,退出了的插回它原来的位置(紧跟在它前面那个还在的后面),
/// 好让它原地收起。返回 (要画的, 退出了的 id)。
pub(crate) fn merge_departed(prev: &[TabAgent], now: &[TabAgent]) -> (Vec<TabAgent>, Vec<String>) {
    let mut merged: Vec<TabAgent> = now.to_vec();
    let mut gone = Vec::new();
    for (i, old) in prev.iter().enumerate() {
        if now.iter().any(|a| a.id == old.id) {
            continue;
        }
        let pos = prev[..i].iter().rev().find_map(|p| merged.iter().position(|m| m.id == p.id)).map_or(0, |x| x + 1);
        merged.insert(pos, old.clone());
        gone.push(old.id.clone());
    }
    (merged, gone)
}

pub(crate) type AgentRows = HashMap<PathBuf, SubRows>;

impl RootView {
    /// 每帧画侧栏前对一遍:当前项目每条线的 agent 个数够不够出子行,目标变了就开动画。
    pub(crate) fn sync_agent_rows(&mut self, cx: &mut Context<Self>) {
        // 所有打开着的项目都算:收起的项目下露出来的线也照常列出会话子行(用户报过:收起时看不到 traffic-gate 在跑的 agent)
        let lines: Vec<(PathBuf, Vec<TabAgent>)> = self
            .workspaces
            .iter()
            .flat_map(|w| {
                let ws = w.read(cx);
                ws.worktrees.iter().map(|wt| (wt.path.clone(), self.tab_agents(&wt.path, &ws.agent_sessions, cx))).collect::<Vec<_>>()
            })
            .collect();
        let mut kick = false;
        let present: std::collections::HashSet<PathBuf> = lines.iter().map(|(p, _)| p.clone()).collect();
        self.agent_rows.retain(|p, _| present.contains(p));
        for (path, agents) in lines {
            let want = has_sub_rows(agents.len());
            if !want && !self.agent_rows.contains_key(&path) {
                continue;
            }
            let e = self.agent_rows.entry(path).or_insert_with(SubRows::new);
            if want {
                if e.shown.slide.open {
                    for a in agents.iter().filter(|a| !e.last.iter().any(|b| b.id == a.id)) {
                        let mut r = Reveal::new(false);
                        r.slide.aim(true);
                        e.row_in.insert(a.id.clone(), r);
                        kick = true;
                    }
                    // 收起途中又回来了(同一个标签):从当前高度原地长回去
                    for a in &agents {
                        if let Some(mut r) = e.row_out.remove(&a.id) {
                            r.slide.aim(true);
                            e.row_in.insert(a.id.clone(), r);
                            kick = true;
                        }
                    }
                    // 退出了的:留在原位收起、淡出
                    let (merged, gone) = merge_departed(&e.last, &agents);
                    for id in gone {
                        if !e.row_out.contains_key(&id) {
                            e.row_in.remove(&id);
                            e.row_out.insert(id, Reveal::closing(SUB_H));
                            kick = true;
                        }
                    }
                    e.last = merged;
                } else {
                    e.row_out.clear();
                    e.last = agents;
                }
            }
            // 少到不用「还有 n 个」了:展开状态归位,下次超出时又是收着的
            if e.expanded && e.live().count() <= SUB_CAP {
                e.expanded = false;
                e.extra = Reveal::new(false);
                e.fold = Reveal::new(true);
            }
            if e.shown.slide.open != want {
                e.shown.slide.aim(want);
                kick = true;
            }
        }
        if kick {
            self.animate_agent_rows(cx);
        }
    }

    /// 所有线的子行共用一个阻尼循环:都到位了就停(静止时零开销)。
    fn animate_agent_rows(&mut self, cx: &mut Context<Self>) {
        if self.agent_rows_animating {
            return;
        }
        self.agent_rows_animating = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
            let done = this
                .update(cx, |this, cx| {
                    let mut all = true;
                    for e in this.agent_rows.values_mut() {
                        for r in e.reveals() {
                            all &= r.slide.step();
                        }
                        for r in e.row_in.values_mut() {
                            all &= r.slide.step();
                        }
                        e.row_in.retain(|_, r| r.slide.progress() < 0.999);
                        for r in e.row_out.values_mut() {
                            all &= r.slide.step();
                        }
                        // 收完了的才真的去掉
                        let done: Vec<String> = e.row_out.iter().filter(|(_, r)| r.hidden()).map(|(id, _)| id.clone()).collect();
                        for id in done {
                            e.row_out.remove(&id);
                            e.last.retain(|a| a.id != id);
                        }
                    }
                    // 收完了的不再记(下次够 2 个时重新建)
                    this.agent_rows.retain(|_, e| e.shown.slide.open || !e.shown.hidden());
                    if all {
                        this.agent_rows_animating = false;
                    }
                    cx.notify();
                    all
                })
                .unwrap_or(true);
            if done {
                break;
            }
        })
        .detach();
    }

    /// 「还有 n 个」/「收起」
    fn toggle_agent_more(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(e) = self.agent_rows.get_mut(path) else { return };
        e.expanded = !e.expanded;
        let open = e.expanded;
        e.extra.slide.aim(open);
        e.fold.slide.aim(!open);
        self.animate_agent_rows(cx);
        cx.notify();
    }

    /// 点子行:跳到那个终端标签(分屏下焦点也过去),同侧栏 / 通知跳会话那一套。
    /// 子行也可能露在别的(收着的)项目下:先找出这条线属于哪个项目、切过去(没展开过的项目保持收起,同 `open_peer_worktree`)。
    /// 以前项目根传空,只在当前项目里找这条线,点别的项目的子行没反应(用户报过)。
    fn open_tab_agent(&mut self, path: PathBuf, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.term_index(&path, id) else { return };
        let root = self
            .workspaces
            .iter()
            .enumerate()
            .find(|(_, w)| w.read(cx).worktrees.iter().any(|wt| wt.path == path))
            .filter(|(i, _)| *i != self.active_ws)
            .map(|(_, w)| w.read(cx).root.clone());
        if let Some(root) = &root {
            if !self.project_folds.was_opened(root) {
                self.project_folds.collapse(root);
            }
        }
        self.jump_to(path.clone(), root, None, window, cx);
        self.reveal_term(&path, ix);
        cx.notify();
    }

    /// 一条线下面的子行(没有 / 收完了返回 None)。`key`:这条线的元素 id;`selected`:这条线选中着(当前标签那行加粗)。
    pub(crate) fn render_sub_rows(&self, path: &Path, key: usize, selected: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.agent_rows.get(path)?;
        if e.shown.hidden() {
            return None;
        }
        // 排法按还在的算;收起途中的那几行跟着前一个还在的走(和它同组)
        let phases: Vec<AgentPhase> = e.live().map(|a| a.phase).collect();
        let plan = plan(&phases)?;
        let split = {
            let mut live = 0;
            let mut at = e.last.len();
            for (i, a) in e.last.iter().enumerate() {
                if !e.row_out.contains_key(&a.id) {
                    if live == plan.head {
                        at = i;
                        break;
                    }
                    live += 1;
                }
            }
            at
        };
        let theme = cx.theme();
        let (fg, muted) = (theme.sidebar_foreground, theme.muted_foreground);
        let hover = fg.opacity(0.06);
        let danger = super::tokens::danger();
        let t = &crate::i18n::t().sidebar;
        // 一行的骨架:左边 14px 的图标位,右边名字(截断)
        let line = |id: ElementId| {
            h_flex()
                .id(id)
                .relative()
                .flex_none()
                .h(px(SUB_H))
                .pl(px(10.))
                .pr_1()
                .gap(px(7.))
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .text_xs()
                .text_color(muted)
                .hover(move |s| s.bg(hover))
        };
        let blank = || div().size(px(14.)).flex_none();
        let agent_row = |i: usize, a: &TabAgent, cx: &mut Context<Self>| {
            let cur = selected && a.current;
            let now = super::stopped::now();
            let color = if let Some(i) = &a.stop {
                super::stopped::color(i, now)
            } else if a.phase.needs_attention() {
                danger
            } else if cur {
                fg
            } else {
                muted
            };
            let (path, id) = (path.to_path_buf(), a.id.clone());
            let row = line(ElementId::NamedInteger("wt-sub".into(), (key * 64 + i) as u64))
                .children(match &a.stop {
                    // 被迫停下:图标按原因,琥珀或红
                    Some(st) => Some(super::stopped::status_icon(ElementId::NamedInteger("wt-sub-st".into(), (key * 64 + i) as u64), st, now, false)),
                    None => super::common::agent_status_icon_for(ElementId::NamedInteger("wt-sub-st".into(), (key * 64 + i) as u64), Some(a.phase), false, Some(a.agent), muted, false),
                })
                // 停下的原因接在名字后面「终端 · 额度用完 · 5:00 恢复」,和名字同一段截断 —— 分成两段时(名字 flex_1 + 原因 flex_none)
                // 选中那行的名字被画成「…」(CLAUDE.md「截断文字画的是最后一次测量」那条,实测)
                .child(div().flex_1().min_w_0().truncate().text_color(color).when(cur, |d| d.font_weight(FontWeight::SEMIBOLD)).child(match &a.stop {
                    Some(st) => format!("{} · {}", super::common::one_line(&a.label), super::stopped::subtitle(st, now)),
                    None => super::common::one_line(&a.label),
                }))
                // 当前终端:左边一条细竖线
                .when(cur, |d| d.child(div().absolute().left(px(3.)).top(px(6.)).bottom(px(6.)).w(px(2.)).rounded_sm().bg(fg.opacity(0.5))))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_tab_agent(path.clone(), &id, window, cx);
                }))
                .into_any_element();
            // 刚多出来的这一行:自己长出来;退出了的这一行:原地收起、淡出
            match e.row_in.get(&a.id).or_else(|| e.row_out.get(&a.id)) {
                Some(r) => r.wrap(row).unwrap_or_else(|| div().into_any_element()),
                None => row,
            }
        };
        let mut rows: Vec<AnyElement> = e.last.iter().take(split).enumerate().map(|(i, a)| agent_row(i, a, cx)).collect();
        if let Some(more) = &plan.more {
            if !e.extra.hidden() {
                let mut extra: Vec<AnyElement> = e.last.iter().enumerate().skip(split).map(|(i, a)| agent_row(i, a, cx)).collect();
                let p = path.to_path_buf();
                extra.push(
                    line(ElementId::NamedInteger("wt-sub-less".into(), key as u64))
                        .child(blank())
                        .child(div().flex_1().min_w_0().truncate().child(t.agents_collapse))
                        .on_click(cx.listener(move |this, _, _w, cx| {
                            cx.stop_propagation();
                            this.toggle_agent_more(&p, cx);
                        }))
                        .into_any_element(),
                );
                rows.extend(e.extra.wrap_rows(extra));
            }
            if !e.fold.hidden() {
                let p = path.to_path_buf();
                let icon = (!matches!(more.urgent, AgentPhase::Idle))
                    .then(|| super::common::agent_status_icon(ElementId::NamedInteger("wt-sub-more-st".into(), key as u64), Some(more.urgent), false, muted, false))
                    .flatten()
                    .unwrap_or_else(|| blank().into_any_element());
                let row = line(ElementId::NamedInteger("wt-sub-more".into(), key as u64))
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(more.waiting > 0, |d| d.text_color(danger))
                            .child((t.agents_more)(more.hidden, more.waiting)),
                    )
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        cx.stop_propagation();
                        this.toggle_agent_more(&p, cx);
                    }))
                    .into_any_element();
                rows.extend(e.fold.wrap(row));
            }
        }
        e.shown.wrap_rows(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::{has_sub_rows, merge_departed, plan, urgent_ix, More, SubPlan};
    use crate::views::ai_terminal::TabAgent;
    use gtree_core::AgentPhase as P;

    fn ag(id: &str) -> TabAgent {
        TabAgent { id: id.into(), agent: "claude", phase: P::Idle, label: id.into(), current: false, stop: None }
    }

    fn ids(v: &[TabAgent]) -> Vec<&str> {
        v.iter().map(|a| a.id.as_str()).collect()
    }

    #[test]
    fn 退出的那行留在原位收起() {
        let prev = [ag("a"), ag("b"), ag("c")];
        // 中间那个退出:插回 a 后面
        let (m, gone) = merge_departed(&prev, &[ag("a"), ag("c")]);
        assert_eq!((ids(&m), gone), (vec!["a", "b", "c"], vec!["b".to_string()]));
        // 第一个退出:插在最前
        let (m, gone) = merge_departed(&prev, &[ag("b"), ag("c")]);
        assert_eq!((ids(&m), gone.len()), (vec!["a", "b", "c"], 1));
        // 退出一个的同时新开一个
        let (m, _) = merge_departed(&prev, &[ag("a"), ag("c"), ag("d")]);
        assert_eq!(ids(&m), vec!["a", "b", "c", "d"]);
        // 没人退出:原样
        let (m, gone) = merge_departed(&prev, &prev);
        assert_eq!((ids(&m), gone.len()), (vec!["a", "b", "c"], 0));
    }

    #[test]
    fn 一个不出子行_两个起出() {
        assert!(!has_sub_rows(0));
        assert!(!has_sub_rows(1));
        assert!(has_sub_rows(2));
        assert_eq!(plan(&[P::Waiting]), None);
        assert_eq!(plan(&[P::Working, P::Waiting]), Some(SubPlan { head: 2, more: None }));
    }

    #[test]
    fn 四个以内全列_超过列前三加还有几个() {
        assert_eq!(plan(&[P::Working, P::Idle, P::Waiting, P::Working]), Some(SubPlan { head: 4, more: None }));
        let six = [P::Working, P::Idle, P::Working, P::Idle, P::Waiting, P::Working];
        assert_eq!(plan(&six), Some(SubPlan { head: 3, more: Some(More { hidden: 3, waiting: 1, urgent: P::Waiting }) }));
        // 收着的里面没有在等你的:只写「还有 n 个」,图标是在干活的
        let five = [P::Waiting, P::Idle, P::Idle, P::Idle, P::Working];
        assert_eq!(plan(&five), Some(SubPlan { head: 3, more: Some(More { hidden: 2, waiting: 0, urgent: P::Working }) }));
        // 出错也算要你处理
        let err = [P::Idle, P::Idle, P::Idle, P::Error, P::Idle];
        assert_eq!(plan(&err).unwrap().more.unwrap().waiting, 1);
    }

    #[test]
    fn 最要紧的_等你优先_同级按标签顺序() {
        assert_eq!(urgent_ix(&[]), None);
        assert_eq!(urgent_ix(&[P::Idle, P::Working, P::Waiting, P::Working]), Some(2));
        assert_eq!(urgent_ix(&[P::Idle, P::Tool, P::Working]), Some(1));
        assert_eq!(urgent_ix(&[P::Idle, P::Idle]), Some(0));
    }

    #[test]
    fn 还有几个的文案三语() {
        for l in [&crate::i18n::sidebar::EN, &crate::i18n::sidebar::JA, &crate::i18n::sidebar::ZH] {
            let a = (l.agents_more)(3, 1);
            let b = (l.agents_more)(3, 0);
            assert!(a.contains('3') && a.contains('1'));
            assert!(b.contains('3') && !b.contains('1'));
        }
        assert_eq!((crate::i18n::sidebar::ZH.agents_more)(3, 1), "还有 3 个 · 1 个在等你");
        assert_eq!((crate::i18n::sidebar::ZH.agents_more)(2, 0), "还有 2 个");
    }
}
