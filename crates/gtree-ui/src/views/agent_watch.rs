//! 盯着**所有项目**里 AI 会话的状态:有会话新进入「在等你」就发系统通知;侧栏「待处理」的数字也用这份。
//!
//! 以前通知由 `gtree agent-event`(hook 子进程)用 osascript 发,归在「脚本编辑器」名下,也没法知道你是不是
//! 正看着它;侧栏的数字只数已经打开的项目,没打开的项目里有 AI 在等你就看不到。现在由常驻的界面统一做:
//! - 每 2 秒在后台扫一遍账本里登记过的项目 + 已打开的项目(每个项目一次 `read_dir` + 几个小 JSON);
//! - 新进入「在等你」才发,启动时已经在等的不补发(打开就看得到角标);
//! - 你正看着它(gtree 在前台、停在 AI 页、当前就是那个 worktree)不发;同一个 worktree 10 秒内不连响;
//! - 点通知:跳到那个 worktree 的会话(项目没打开就先打开)。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::*;
use gtree_core::AgentPhase;
use gtree_net::look::same_path;

use super::root::*;

/// 一个 worktree 上(按会话汇总后)的 AI 状态。
#[derive(Clone, Debug)]
pub(crate) struct Watched {
    /// 所在项目的根(点通知时先打开它)
    pub root: PathBuf,
    /// 「项目 / worktree」,主工作树只写项目名
    pub place: String,
    pub phase: AgentPhase,
    pub detail: String,
    pub session: String,
    pub updated_at: i64,
    /// 被迫停下的原因(额度用完 · 几点恢复、断网……),见 `views/stopped.rs`
    pub stop: Option<gtree_core::Interruption>,
}

const TICK_MS: u64 = 500;
/// 每几拍扫一次状态(2 秒)
const SCAN_EVERY: u32 = 4;
/// 每几拍重读一次项目列表(30 秒)
const PROJECTS_EVERY: u32 = 60;
/// 同一个 worktree 多久内不再响
const QUIET_SECS: i64 = 10;

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 一轮扫描的结果。
pub(crate) struct Scan {
    /// worktree → 状态(按会话汇总)
    found: HashMap<PathBuf, Watched>,
    /// 内嵌终端的标签标记 → 那个会话的状态(会话恢复的记录、接回后等它起好都查这份,不再自己去读文件)
    by_tab: HashMap<String, gtree_core::AgentState>,
    /// `found` 的键规范化之后 → 原来的键。协作视图拿写法不同的路径来查时用(渲染时不碰文件系统)
    canon: HashMap<PathBuf, PathBuf>,
    /// 打开着的项目(按界面上的根路径)→ 它下面的全部会话,分发给各个 workspace
    opened: HashMap<PathBuf, Vec<gtree_core::AgentState>>,
}

/// 签名没变时多久内不再解析状态文件。终端被直接关掉时没有事件、文件不变,签名看不出来,
/// 隔一阵子也重读一次,让 `load_sessions` 查进程还在不在、清掉没主的文件。
const REPARSE_AFTER: Duration = Duration::from_secs(10);

/// 这次能不能直接用上次解析的结果:签名没变、而且上次解析在 [`REPARSE_AFTER`] 之内。
fn can_reuse(prev: Option<(u128, Instant)>, sig: u128, now: Instant) -> bool {
    prev.is_some_and(|(s, at)| s == sig && now.duration_since(at) < REPARSE_AFTER)
}

/// 各项目(按 common dir)上次解析的会话:(签名, 解析时刻, 会话)。
type SessCache = HashMap<PathBuf, (u128, Instant, Vec<gtree_core::AgentState>)>;

/// 一个项目的全部会话:状态文件签名(一次 `read_dir` + stat)没变就用上次解析的。
fn sessions_cached(common: &Path, cache: &mut SessCache) -> Vec<gtree_core::AgentState> {
    let sig = gtree_core::agent::signature(common);
    let now = Instant::now();
    if let Some((_, _, v)) = cache.get(common).filter(|(s, at, _)| can_reuse(Some((*s, *at)), sig, now)) {
        return v.clone();
    }
    let v = gtree_core::agent::load_sessions(common);
    // load_sessions 可能顺手删掉没主的文件,签名要按删完的算
    cache.insert(common.to_path_buf(), (gtree_core::agent::signature(common), now, v.clone()));
    v
}

/// 最近一轮扫到的每个项目的全部会话(按规范化的项目根),给手机服务这类后台线程直接读,别再各自扫一遍。
static SNAPSHOT: std::sync::Mutex<Option<(Instant, HashMap<PathBuf, Vec<gtree_core::AgentState>>)>> = std::sync::Mutex::new(None);

/// 某个项目的全部会话(取最近一轮扫描的;扫描停了 / 这个项目没扫到就 None,调用方自己读)。会 canonicalize,在后台线程调。
pub(crate) fn sessions_snapshot(root: &Path) -> Option<Vec<gtree_core::AgentState>> {
    let key = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let g = SNAPSHOT.lock().ok()?;
    let (at, map) = g.as_ref()?;
    if at.elapsed() > Duration::from_millis(TICK_MS * SCAN_EVERY as u64 * 3) {
        return None;
    }
    map.get(&key).cloned()
}

/// 扫一遍:各项目里各 worktree 的 AI 状态。在后台线程跑。`roots`:(项目根, 显示名 —— 用户可能改过);
/// `opened`:界面上打开着的项目根(结果按这些路径原样分发)。
fn scan(roots: &[(PathBuf, String)], opened: &[PathBuf], cache: &mut SessCache) -> Scan {
    let now = now_secs();
    let mut out = HashMap::new();
    let mut by_tab: HashMap<String, gtree_core::AgentState> = HashMap::new();
    let mut canon = HashMap::new();
    let mut by_root: HashMap<PathBuf, Vec<gtree_core::AgentState>> = HashMap::new();
    for (root, project) in roots {
        let common = root.join(".git");
        if !common.is_dir() {
            continue;
        }
        let sessions = sessions_cached(&common, cache);
        by_root.insert(std::fs::canonicalize(root).unwrap_or_else(|_| root.clone()), sessions.clone());
        for s in &sessions {
            if !s.tab.is_empty() && by_tab.get(&s.tab).is_none_or(|o| o.updated_at < s.updated_at) {
                by_tab.insert(s.tab.clone(), s.clone());
            }
        }
        for (wd, st) in gtree_core::agent::by_worktree(sessions) {
            if gtree_core::worktree::is_ai_temp_path(&wd) {
                continue;
            }
            let place = if same_path(&wd, root) {
                project.clone()
            } else {
                format!("{project} / {}", wd.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
            };
            if let Ok(c) = std::fs::canonicalize(&wd) {
                canon.insert(c, wd.clone());
            }
            out.insert(
                wd,
                Watched {
                    root: root.clone(),
                    place,
                    phase: st.effective_phase(now),
                    detail: st.detail.clone(),
                    session: st.session.clone(),
                    updated_at: st.updated_at,
                    stop: st.interruption.clone(),
                },
            );
        }
    }
    // 项目已经删掉的缓存别一直留着
    cache.retain(|common, _| roots.iter().any(|(r, _)| r.join(".git") == *common));
    let opened = opened
        .iter()
        .filter_map(|r| {
            let key = std::fs::canonicalize(r).unwrap_or_else(|_| r.clone());
            by_root.get(&key).map(|v| (r.clone(), v.clone()))
        })
        .collect();
    if let Ok(mut g) = SNAPSHOT.lock() {
        *g = Some((Instant::now(), by_root));
    }
    Scan { found: out, by_tab, canon, opened }
}

impl RootView {
    /// 启动常驻的监听循环(RootView 建好时调一次)。
    pub(crate) fn start_agent_watch(window: &mut Window, cx: &mut Context<Self>) {
        // 先查一次通知权限(只查不问;问在引导和设置里)
        crate::notify::refresh_permission();
        cx.spawn_in(window, async move |this, cx| {
            let mut tick: u32 = 0;
            let mut roots: Vec<(PathBuf, String)> = Vec::new();
            let mut cache: SessCache = HashMap::new();
            loop {
                cx.background_executor().timer(Duration::from_millis(TICK_MS)).await;
                // 点了通知:跳过去
                if let Some(wd) = crate::notify::take_pending_jump() {
                    if this.update_in(cx, |this, window, cx| this.jump_from_notification(wd, window, cx)).is_err() {
                        break;
                    }
                }
                tick = tick.wrapping_add(1);
                if tick % SCAN_EVERY != 0 {
                    continue;
                }
                let Ok(opened) = this.update(cx, |this, cx| {
                    this.workspaces.iter().map(|w| (w.read(cx).root.clone(), w.read(cx).root_name())).collect::<Vec<_>>()
                })
                else {
                    break;
                };
                let reload_projects = roots.is_empty() || tick % PROJECTS_EVERY == 0;
                let known = std::mem::take(&mut roots);
                let mut c = std::mem::take(&mut cache);
                let (r, found, c) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut roots = if reload_projects {
                            gtree_net::ledger::Ledger::open_default()
                                .and_then(|l| l.projects())
                                .map(|ps| ps.into_iter().map(|p| (p.root, p.name)).filter(|(r, _)| r.exists()).collect())
                                .unwrap_or_default()
                        } else {
                            known
                        };
                        // 打开着的项目以界面上的名字为准(刚改完名,账本那份 30 秒后才重读)
                        let opened_roots: Vec<PathBuf> = opened.iter().map(|(r, _)| r.clone()).collect();
                        for (r, name) in opened {
                            match roots.iter_mut().find(|(x, _)| same_path(x, &r)) {
                                Some(e) => e.1 = name,
                                None => roots.push((r, name)),
                            }
                        }
                        let found = scan(&roots, &opened_roots, &mut c);
                        (roots, found, c)
                    })
                    .await;
                roots = r;
                cache = c;
                if this
                    .update(cx, |this, cx| {
                        let Scan { found, by_tab, canon, opened } = found;
                        this.on_agents_scanned(found, cx);
                        this.agent_watch_canon = canon;
                        this.tab_sessions = by_tab;
                        // 标题里拿不到话题的 agent(Antigravity / Codex)的标签名跟着 hook 状态算好(渲染时只读)
                        this.refresh_tab_names(cx);
                        // 各个打开的项目的会话状态从这里分发(workspace 不再自己读状态文件)
                        for ws in this.workspaces.clone() {
                            let root = ws.read(cx).root.clone();
                            if let Some(v) = opened.get(&root) {
                                ws.update(cx, |ws, cx| ws.set_agent_sessions(v.clone(), cx));
                            }
                        }
                        this.snapshot_sessions(cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// 扫完一轮:新进入「在等你」的发通知,然后换成新的一份。
    fn on_agents_scanned(&mut self, found: HashMap<PathBuf, Watched>, cx: &mut Context<Self>) {
        // 交回:原 agent 恢复了、接手方空闲 —— 每对只发一条电脑通知(views/handoff_card.rs)
        self.notify_hand_back(cx);
        let first = !self.agent_watch_ready;
        self.agent_watch_ready = true;
        let now = now_secs();
        for (wd, w) in &found {
            if w.phase != AgentPhase::Waiting || first {
                continue;
            }
            let fresh = match self.agent_watch.get(wd) {
                None => true,
                Some(p) => p.phase != AgentPhase::Waiting || p.updated_at != w.updated_at,
            };
            if !fresh || self.looking_at(wd, cx) {
                continue;
            }
            if self.notified_at.get(wd).is_some_and(|t| now - t < QUIET_SECS) {
                continue;
            }
            self.notified_at.insert(wd.clone(), now);
            let t = &crate::i18n::t().network;
            let detail = crate::i18n::agent_detail(&w.detail);
            let body = if detail.trim().is_empty() { t.notify_body.to_string() } else { detail };
            crate::notify::waiting(&(t.notify_title)(&w.place), &body, wd);
        }
        self.notify_stops(&found, first, now, cx);
        let changed = found.len() != self.agent_watch.len()
            || found.iter().any(|(wd, w)| self.agent_watch.get(wd).is_none_or(|p| p.phase != w.phase || p.updated_at != w.updated_at));
        self.agent_watch = found;
        self.arm_stop_timer(now, cx);
        // Dock 图标上的数字和侧栏「待处理」的一样(窗口关着也照样更新)
        crate::notify::set_dock_badge(self.inbox_count(cx));
        // 远程访问开着、而且有手机连着或有 agent 在干活:别让电脑空闲睡着(见 keep_awake.rs)
        let remote = cx.try_global::<crate::remote::RemoteState>().filter(|r| r.info.is_some());
        let working = self.agent_watch.values().any(|w| w.phase.is_busy());
        crate::keep_awake::set(remote.is_some_and(|r| r.phones > 0 || working));
        if changed {
            cx.notify();
        }
    }

    /// 被迫停下的会话发通知(规则见 `views/stopped.rs`):停下时一条(断网不发;额度用完的到点后再发一条「恢复了」)。
    /// 同一种额度 / 账号问题同时出现在几个会话上,只发一条「3 个 agent 额度用完 · 5:00 恢复」。启动时已经停着的不补发。
    fn notify_stops(&mut self, found: &HashMap<PathBuf, Watched>, first: bool, now: i64, cx: &App) {
        use super::stopped;
        // (worktree, 那一句) 按「种类 + 恢复时刻」分组;不是额度 / 账号类的各自一组
        // 每条:(worktree, 会话名, 合并时标题里那半句, 正文)
        type Note = (PathBuf, String, String, String);
        let mut groups: Vec<(Option<(gtree_core::InterruptKind, Option<i64>)>, Vec<Note>)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (wd, w) in found {
            let Some(i) = &w.stop else { continue };
            // 停下时那条
            let key = (wd.clone(), i.at);
            // 额度恢复那条:到点了才发(键用负的恢复时刻,和上面的分开)
            let back = stopped::waiting_for_reset(i, now) || i.kind != gtree_core::InterruptKind::UsageLimit || i.resets_at.is_none();
            let rkey = (wd.clone(), -i.resets_at.unwrap_or(0));
            seen.insert(key.clone());
            seen.insert(rkey.clone());
            let sub = stopped::subtitle(i, now);
            let (fresh, body) = if !self.stop_notified.contains(&key) {
                self.stop_notified.insert(key);
                // 停下时就已经过了恢复时间(启动前停的、很少见):不再另发「恢复了」
                if !back {
                    self.stop_notified.insert(rkey);
                }
                (stopped::notifies(i), format!("{sub}\n{}", stopped::advice(i)))
            } else if !back && !self.stop_notified.contains(&rkey) {
                self.stop_notified.insert(rkey);
                (true, crate::i18n::t().stop.recovered.to_string())
            } else {
                (false, String::new())
            };
            if !fresh || first || self.looking_at(wd, cx) {
                continue;
            }
            let group = stopped::account_like(i.kind).then_some((i.kind, i.resets_at.filter(|_| !back)));
            match groups.iter_mut().find(|(g, _)| g.is_some() && *g == group) {
                Some((_, v)) => v.push((wd.clone(), w.place.clone(), sub, body)),
                None => groups.push((group, vec![(wd.clone(), w.place.clone(), sub, body)])),
            }
        }
        // 会话恢复 / 结束了的不再记着
        self.stop_notified.retain(|k| seen.contains(k));
        for (_, items) in groups {
            let (wd, place, sub, body) = &items[0];
            let title = if items.len() > 1 { (crate::i18n::t().stop.merged)(items.len(), sub) } else { place.clone() };
            self.notified_at.insert(wd.clone(), now);
            crate::notify::waiting(&title, body, wd);
        }
    }

    /// 定一个(只一个)定时器到最早的「额度恢复」时刻:到点重画(琥珀转红、进待处理)、发「额度恢复了」。
    /// 没有等恢复的会话就不留定时器;最早时刻没变就不重定。
    fn arm_stop_timer(&mut self, now: i64, cx: &mut Context<Self>) {
        let next = self.agent_watch.values().filter_map(|w| w.stop.as_ref()).filter(|i| super::stopped::waiting_for_reset(i, now)).filter_map(|i| i.resets_at).min();
        match next {
            None => self.stop_timer = None,
            Some(at) if self.stop_timer.as_ref().is_some_and(|(t, _)| *t == at) => {}
            Some(at) => {
                let wait = Duration::from_secs((at - now).max(0) as u64 + 1);
                let task = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| {
                        this.stop_timer = None;
                        let now = now_secs();
                        let found = this.agent_watch.clone();
                        this.notify_stops(&found, false, now, cx);
                        crate::notify::set_dock_badge(this.inbox_count(cx));
                        this.arm_stop_timer(now, cx);
                        cx.notify();
                    });
                });
                self.stop_timer = Some((at, task));
            }
        }
    }

    /// 你正看着这个 worktree 的 AI:gtree 在前台、停在 AI 页、当前就是它。这时不发通知。
    fn looking_at(&self, wd: &std::path::Path, cx: &App) -> bool {
        self.active_tab == ActiveTab::Chat
            && crate::notify::app_is_frontmost()
            && self.workspace.read(cx).active_worktree_info().is_some_and(|w| same_path(&w.path, wd))
    }

    /// 点了通知:跳到那个 worktree 的会话(开在 gtree 内嵌终端里的切到那个标签,别处终端里的打开回放)。
    fn jump_from_notification(&mut self, wd: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.agent_watch.get(&wd).cloned() else {
            // 状态已经没了(会话结束 / 刚处理完):还是带用户去那个 worktree 的 AI 页
            self.pending_worktree = Some(wd);
            self.apply_pending_worktree(cx);
            self.set_tab(ActiveTab::Chat, cx);
            return;
        };
        // 切到发出提醒的那个会话所在的终端标签(按会话 id 对上);不在 gtree 里的打开回放
        self.jump_to_session(wd, Some(w.root), Some(w.session), window, cx);
    }

    /// 「待处理」的数字:所有项目里在等你 / 出错了的 worktree(点过「知道了」的出错不算)。
    pub(crate) fn inbox_count(&self, cx: &App) -> usize {
        let now = now_secs();
        self.agent_watch
            .iter()
            .filter(|(wd, w)| match w.phase {
                AgentPhase::Waiting => true,
                // 被迫停下的:断网、额度还没到点的不算(琥珀,不用你现在做什么)
                AgentPhase::Error => {
                    w.stop.as_ref().is_none_or(|i| super::stopped::urgent(i, now))
                        && !self.net_dismissed.contains(&format!("err|{}|{}", wd.display(), w.updated_at))
                }
                _ => false,
            })
            .count()
            // 同一种额度 / 账号问题在几个会话上:「待处理」里合成一行,数字也只算一个
            - merged_extra(self.agent_watch.iter().filter_map(|(wd, w)| {
                let i = w.stop.as_ref().filter(|i| w.phase == AgentPhase::Error && super::stopped::urgent(i, now))?;
                (!self.net_dismissed.contains(&format!("err|{}|{}", wd.display(), w.updated_at))).then_some(i)
            }))
            // 和队友改到了同一处(没点「知道了」的)
            + self
                .workspaces
                .iter()
                .flat_map(|w| w.read(cx).team.collisions.iter().filter(|c| c.same_place).map(|c| format!("team|{}|{}|{}|true", c.teammate.who, c.teammate.branch, c.path)).collect::<Vec<_>>())
                .filter(|k| !self.net_dismissed.contains(k))
                .count()
            // 队友的留言
            + self.workspaces.iter().map(|w| w.read(cx).team.inbox.len()).sum::<usize>()
    }
}

/// 一组(进了「待处理」的)中断里,因为同一种额度 / 账号问题合成一行而少算的条数。
fn merged_extra<'a>(stops: impl Iterator<Item = &'a gtree_core::Interruption>) -> usize {
    let mut groups: HashMap<(gtree_core::InterruptKind, Option<i64>), usize> = HashMap::new();
    for i in stops.filter(|i| super::stopped::account_like(i.kind)) {
        *groups.entry((i.kind, i.resets_at)).or_default() += 1;
    }
    groups.values().map(|n| n - 1).sum()
}

#[cfg(test)]
mod tests {
    use super::{can_reuse, merged_extra, REPARSE_AFTER};

    #[test]
    fn 同一种账号问题合成一行_数字只算一个() {
        use gtree_core::{InterruptKind as K, Interruption};
        let i = |kind| Interruption { kind, message: String::new(), resets_at: None, at: 0 };
        let v = [i(K::AccountUnavailable), i(K::AccountUnavailable), i(K::AuthExpired), i(K::Other), i(K::Other)];
        assert_eq!(merged_extra(v.iter()), 1, "两个账号用不了合成一行;别的错误不合");
    }
    use std::time::{Duration, Instant};

    #[test]
    fn reuse_only_when_signature_same_and_recent() {
        let t0 = Instant::now();
        assert!(!can_reuse(None, 1, t0), "没读过就得读");
        assert!(can_reuse(Some((1, t0)), 1, t0 + Duration::from_secs(1)));
        assert!(!can_reuse(Some((1, t0)), 2, t0 + Duration::from_secs(1)), "签名变了");
        assert!(!can_reuse(Some((1, t0)), 1, t0 + REPARSE_AFTER), "隔久了要重读(查进程在不在)");
    }
}
