//! 协作视图的数据:所有项目、它们的 worktree 与 agent、项目依赖、agent 之间的往来。
//!
//! 数据全在 gtree-net 里(账本 + git + agent 状态文件),这里只负责在后台拉取、
//! 在视图可见时定时刷新(看不见就不刷),以及从图上发起「问」。设计见 docs/agent-network.md。
//!
//! 刷新分两档,因为两类数据变化频率和代价差很多:
//! - **往来**(账本):每 2 秒看一眼账本签名,变了才重读 —— agent 问完一个问题要尽快出现在图上;
//! - **git 状态**(所有项目的 worktree、未提交数):每 10 秒一次,一次要跑全部 worktree 的 git。
//!
//! 渲染要用的派生数据(项目的依赖描述、往来两端的地名)在刷新时算好存着,渲染时只读;
//! 数据没变就不 notify,免得整个窗口白白重画。

use gpui::*;
use gtree_core::SessionIndex;
use gtree_net::ledger::{DepEdge, Ledger, Link, LinkAction, LinkStatus, NewLink, Project};
use gtree_net::look::{same_path, WorktreeEntry};
use gtree_net::memory::Turn;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 轮询节拍:每拍看一次账本有没有新往来。
const TICK: Duration = Duration::from_secs(2);
/// 每几拍刷一次 git 状态(= 10 秒)。
const FULL_EVERY: u32 = 5;
/// 依赖识别要扫清单文件,隔这么多次 git 刷新才重扫一次。
const DEPS_EVERY: u32 = 10;
/// 一个项目的 .git 没动过时,worktree 列表(要跑 git)最多复用多久。工作区里改文件不动 .git,
/// 「未提交 N」只能靠它兜底 —— 以前每 10 秒对所有项目的所有 worktree 都跑一遍 git(每个 worktree 约 4 个子进程)。
const WT_MAX_AGE: Duration = Duration::from_secs(60);
/// 往来列表保留多少条。
const MAX_LINKS: usize = 80;
/// 「进行中」的往来超过这么久还没结束,就当它失联了(分身进程被杀等),不再转圈。
pub const LINK_STALE_SECS: i64 = 6 * 60;

/// 往来在界面上的状态(比账本里多一个「失联」)。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Running,
    Done,
    Failed,
    Pending,
    Rejected,
    /// 进行中超过 [`LINK_STALE_SECS`] 还没结束
    Lost,
}

/// 路径的规范形式(`canonicalize` 过的)查找表。
///
/// 同一个目录会以不同写法出现(`/var/…` 和 `/private/var/…`、带不带尾斜杠),比较要先规范化;
/// 但 `look::same_path` 每比一次就 `canonicalize` 两次,协作视图在「worktree × 往来 × 两端」的循环里调它,
/// 每画一帧就是几千次系统调用。现在后台刷新时把要比的路径各规范化一次存进这张表,
/// 渲染时只查表。不在表里的路径按原样比(不碰文件系统)。
/// 克隆只是加一次引用计数(渲染时要拿一份出来,不能一直借着 `NetworkState`)。
#[derive(Default, Clone)]
pub struct PathCanon(Arc<HashMap<PathBuf, PathBuf>>);

impl PathCanon {
    /// 把这些路径规范化进表里(已经有的跳过)。要碰文件系统,在后台线程调。
    pub fn extend<'a>(&mut self, paths: impl IntoIterator<Item = &'a Path>) {
        for p in paths {
            if p.as_os_str().is_empty() || self.0.contains_key(p) {
                continue;
            }
            let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            Arc::make_mut(&mut self.0).insert(p.to_path_buf(), c);
        }
    }

    pub fn merge(&mut self, other: PathCanon) {
        if other.0.keys().any(|k| !self.0.contains_key(k)) {
            let other = Arc::try_unwrap(other.0).unwrap_or_else(|a| (*a).clone());
            Arc::make_mut(&mut self.0).extend(other);
        }
    }

    /// 规范形式;表里没有就是它自己。
    pub fn canon<'a>(&'a self, p: &'a Path) -> &'a Path {
        self.0.get(p).map(PathBuf::as_path).unwrap_or(p)
    }

    /// 同 `look::same_path`,但只查表。
    pub fn same(&self, a: &Path, b: &Path) -> bool {
        a == b || self.canon(a) == self.canon(b)
    }
}

/// 往来 / 依赖里出现的路径(协作视图要拿它们和 worktree 比)。
fn link_paths<'a>(links: &'a [Link], deps: &'a [DepEdge]) -> impl Iterator<Item = &'a Path> {
    links
        .iter()
        .flat_map(|l| [l.from_workdir.as_path(), l.to_workdir.as_path()])
        .chain(deps.iter().flat_map(|e| [e.from.as_path(), e.to.as_path()]))
}

/// 一个项目节点。
#[derive(Clone)]
pub struct ProjectNode {
    pub project: Project,
    pub worktrees: Vec<WorktreeEntry>,
}

pub struct NetworkState {
    pub projects: Vec<ProjectNode>,
    pub deps: Vec<DepEdge>,
    pub links: Vec<Link>,
    /// 每个 worktree 最近一轮(一天内的),agent 卡片显示「上一轮做到哪」
    pub last_turns: HashMap<PathBuf, Turn>,
    /// 首次加载完成前
    pub loading: bool,
    pub error: Option<String>,
    /// 正在从 gtree 发起、还没回来的「问」(按目标 worktree)
    pub asking: HashSet<PathBuf>,
    /// 有 claude 会话可问的 worktree(后台算好;判断要扫会话记录,不能在渲染时做)
    pub askable: HashSet<PathBuf>,
    /// 还开着的会话 id(有状态文件的)。留给已经结束的会话的话永远送不到,待处理里别再提
    pub live_sessions: HashSet<String>,
    /// 从图上发起的「问」失败的原因(显示在输入框下)
    pub ask_error: Option<String>,
    /// 派生数据(刷新时算好):项目根 → 依赖描述
    pub dep_desc: HashMap<PathBuf, String>,
    /// 派生数据:往来 id → (发起方, 目标) 的地名
    pub places: HashMap<i64, (String, String)>,
    /// 派生数据:上面各处出现的路径的规范形式(后台算好,渲染时比较路径只查表,见 [`PathCanon`])
    pub canon: PathCanon,
    /// 视图可见:只有这时才定时刷新
    active: bool,
    polling: bool,
    refreshing: bool,
    ticks: u32,
    full_loads: u32,
    /// 「最近打开」补登记进账本只在第一次做
    registered: bool,
    /// 上次重扫依赖的时间:切进视图时 2 分钟内扫过就不再扫(一次要好几秒)
    last_deps_scan: Option<std::time::Instant>,
    /// 上次 git 数据的签名:没变就不重画
    data_sig: u64,
    /// 上次账本的签名:没变就不重读往来
    ledger_sig: (i64, i64, i64),
    /// 各项目 worktree 列表的缓存(.git 签名没变、[`WT_MAX_AGE`] 内跑过的不再跑 git)
    wt_cache: Arc<Mutex<gtree_net::look::WorktreeCache>>,
    /// 刷新进行中又来了一次刷新请求(比如刚加了项目):这轮完了再刷一次,别丢
    again: bool,
    /// 会话索引:进程里共用的那一份(`history::shared_index`),刷新只读增量
    index: Option<Arc<Mutex<SessionIndex>>>,
}

impl NetworkState {
    pub fn new() -> Self {
        Self {
            projects: vec![],
            deps: vec![],
            links: vec![],
            last_turns: HashMap::new(),
            loading: true,
            error: None,
            asking: HashSet::new(),
            askable: HashSet::new(),
            live_sessions: HashSet::new(),
            ask_error: None,
            dep_desc: HashMap::new(),
            places: HashMap::new(),
            canon: PathCanon::default(),
            active: false,
            polling: false,
            refreshing: false,
            ticks: 0,
            full_loads: 0,
            registered: false,
            last_deps_scan: None,
            data_sig: 0,
            ledger_sig: (-1, -1, -1),
            again: false,
            wt_cache: Default::default(),
            // 和 ⌘Y 历史共用同一份(带磁盘缓存);以前自己从头建一份,第一次打开协作视图要等好几秒
            index: crate::state::history::shared_index(),
        }
    }

    /// 视图出现 / 消失。出现时立刻刷一次并开始定时刷新。
    pub fn set_active(&mut self, on: bool, cx: &mut Context<Self>) {
        self.active = on;
        if !on {
            return;
        }
        self.refresh(true, cx);
        if self.polling {
            return;
        }
        self.polling = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            let keep = this
                .update(cx, |this, cx| {
                    if !this.active {
                        this.polling = false;
                        return false;
                    }
                    this.ticks = this.ticks.wrapping_add(1);
                    if this.ticks % FULL_EVERY == 0 {
                        this.refresh(false, cx);
                    } else {
                        this.refresh_links(cx);
                    }
                    true
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        })
        .detach();
    }

    /// 项目列表变了(新加了项目):在看协作视图的话立刻全量刷新,别等下一轮定时。
    pub fn projects_changed(&mut self, cx: &mut Context<Self>) {
        if self.active {
            self.refresh(false, cx);
        }
    }

    /// 只看账本:签名变了才重读往来(便宜,每拍一次)。
    pub fn refresh_links(&mut self, cx: &mut Context<Self>) {
        let known = self.ledger_sig;
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_executor()
                .spawn(async move {
                    let l = Ledger::open_default().ok()?;
                    let sig = l.signature().ok()?;
                    if sig == known {
                        return None;
                    }
                    let (links, deps) = (l.recent_links(MAX_LINKS).ok()?, l.deps().ok()?);
                    let mut canon = PathCanon::default();
                    canon.extend(link_paths(&links, &deps));
                    Some((sig, links, deps, last_turns(&l), canon))
                })
                .await;
            if let Some((sig, links, deps, turns, canon)) = got {
                let _ = this.update(cx, |this, cx| {
                    this.canon.merge(canon);
                    this.ledger_sig = sig;
                    this.links = links;
                    this.deps = deps;
                    this.last_turns = turns;
                    this.recompute();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// 后台拉一遍 git 状态。`rescan_deps`:顺带重新识别项目依赖(慢)。
    pub fn refresh(&mut self, rescan_deps: bool, cx: &mut Context<Self>) {
        if self.refreshing {
            self.again = true;
            return;
        }
        self.refreshing = true;
        self.full_loads = self.full_loads.wrapping_add(1);
        let due = self.last_deps_scan.is_none_or(|t| t.elapsed() > Duration::from_secs(120));
        let rescan = due && (rescan_deps || self.full_loads % DEPS_EVERY == 0);
        if rescan {
            self.last_deps_scan = Some(std::time::Instant::now());
        }
        let register = !self.registered;
        self.registered = true;
        let index = self.index.clone();
        let wt_cache = self.wt_cache.clone();
        cx.spawn(async move |this, cx| {
            // 两步走:先把项目和 worktree 显示出来(快),依赖识别和会话索引(首次要扫
            // 几百 MB 会话记录、几个大仓库的清单)随后补上 —— 别让人对着「读取中」干等
            let result = cx.background_executor().spawn(async move { load(register, &wt_cache) }).await;
            let paths: Vec<PathBuf> = match &result {
                Ok(l) => l.projects.iter().flat_map(|n| n.worktrees.iter().map(|w| w.path.clone())).collect(),
                Err(_) => vec![],
            };
            let _ = this.update(cx, |this, cx| {
                let first = this.loading;
                this.loading = false;
                match result {
                    Ok(l) => {
                        this.error = None;
                        this.askable.extend(l.askable);
                        let changed = first || l.sig != this.data_sig || l.ledger_sig != this.ledger_sig;
                        if changed {
                            this.data_sig = l.sig;
                            this.ledger_sig = l.ledger_sig;
                            this.projects = l.projects;
                            this.deps = l.deps;
                            this.links = l.links;
                            this.last_turns = l.last_turns;
                            this.live_sessions = l.live_sessions;
                            this.canon = l.canon;
                            this.recompute();
                            cx.notify();
                        }
                    }
                    Err(e) => {
                        this.error = Some(format!("{e:#}"));
                        cx.notify();
                    }
                }
            });
            let enriched = cx
                .background_executor()
                .spawn(async move { enrich(rescan, index, &paths) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.refreshing = false;
                if let Some((deps, askable)) = enriched {
                    let mut changed = askable != this.askable;
                    this.askable = askable;
                    if let Some((d, canon)) = deps {
                        changed |= d != this.deps;
                        this.deps = d;
                        this.canon.merge(canon);
                    }
                    if changed {
                        this.recompute();
                        cx.notify();
                    }
                }
                if std::mem::take(&mut this.again) && this.active {
                    this.refresh(false, cx);
                }
            });
        })
        .detach();
    }

    /// 刷新后重算渲染要用的派生数据。
    fn recompute(&mut self) {
        let projects: Vec<Project> = self.projects.iter().map(|n| n.project.clone()).collect();
        self.dep_desc = projects
            .iter()
            .filter_map(|p| {
                let lines = describe_deps(&self.deps, &projects, &p.root, &self.canon);
                (!lines.is_empty()).then(|| (p.root.clone(), lines.join(" · ")))
            })
            .collect();
        let places: HashMap<i64, (String, String)> = self
            .links
            .iter()
            .map(|l| (l.id, (self.place(&l.from_workdir), self.place(&l.to_workdir))))
            .collect();
        self.places = places;
    }

    /// 某条往来现在算不算「进行中」:超时没结束的当它失联了。
    pub fn is_running(l: &Link, now: i64) -> bool {
        l.status == LinkStatus::Running && now - l.ts < LINK_STALE_SECS
    }

    /// 界面上显示的状态。列表和详情都用它,两处说法才一致。
    pub fn shown(l: &Link, now: i64) -> Shown {
        match l.status {
            LinkStatus::Running if Self::is_running(l, now) => Shown::Running,
            // 超时还没结束:多半是分身进程被关掉了,不是「失败」,别用红色吓人
            LinkStatus::Running => Shown::Lost,
            LinkStatus::Done => Shown::Done,
            LinkStatus::Failed => Shown::Failed,
            LinkStatus::Pending => Shown::Pending,
            LinkStatus::Rejected => Shown::Rejected,
        }
    }

    /// 从 gtree 里问某个 worktree 上的 agent(用户在图上发起)。结果写进账本,
    /// 刷新后出现在往来列表里;发起方记作「你」。
    pub fn ask(&mut self, workdir: PathBuf, question: String, cx: &mut Context<Self>) {
        self.ask_error = None;
        self.asking.insert(workdir.clone());
        cx.notify();
        let wd = workdir.clone();
        cx.spawn(async move |this, cx| {
            // 找对方的会话可能要扫会话记录,和提问本身一起放后台
            let started = cx
                .background_executor()
                .spawn(async move {
                    let target = gtree_net::ask::target_of(&wd).ok_or_else(|| {
                        anyhow::anyhow!(crate::i18n::t().network.no_session_to_ask)
                    })?;
                    let ledger = Ledger::open_default()?;
                    let id = ledger.start_link(
                        LinkAction::Ask,
                        LinkStatus::Running,
                        &NewLink {
                            from_session: String::new(),
                            from_workdir: PathBuf::new(),
                            to_session: target.session.clone(),
                            to_workdir: wd.clone(),
                            question: question.clone(),
                        },
                    )?;
                    anyhow::Ok((target, id, question))
                })
                .await;
            let (target, id, question) = match started {
                Ok(v) => v,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.asking.remove(&workdir);
                        this.ask_error = Some(format!("{e:#}"));
                        cx.notify();
                    });
                    return;
                }
            };
            // 往来已经记下了:读一下账本,让「进行中」的线先画出来
            let _ = this.update(cx, |this, cx| this.refresh_links(cx));
            cx.background_executor()
                .spawn(async move {
                    let prompt = gtree_net::ask::fork_prompt(gtree_net::tr("用户本人(通过 gtree 协作视图)", "the user (via gtree's collaboration view)"), &question);
                    let r = gtree_net::ask::ask_fork(&target, &prompt, None, Duration::from_secs(300));
                    if let Ok(l) = Ledger::open_default() {
                        let _ = match r {
                            Ok(a) => l.finish_link(id, LinkStatus::Done, &a.text, a.duration_ms, a.cost_usd, &a.fork_session),
                            Err(e) => l.finish_link(id, LinkStatus::Failed, &format!("{e:#}"), 0, 0.0, ""),
                        };
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.asking.remove(&workdir);
                this.refresh_links(cx);
            });
        })
        .detach();
    }

    /// 某个 worktree 属于哪个项目(项目根)。
    pub fn project_root_of(&self, workdir: &Path) -> Option<PathBuf> {
        self.projects
            .iter()
            .find(|p| p.worktrees.iter().any(|w| self.canon.same(&w.path, workdir)))
            .map(|p| p.project.root.clone())
    }

    /// 往来里的地名:「项目 / worktree」(主工作树只写项目名);发起方为空 = 「你」。
    pub fn place(&self, workdir: &Path) -> String {
        if workdir.as_os_str().is_empty() {
            return crate::i18n::t().network.you.into();
        }
        for p in &self.projects {
            if let Some(w) = p.worktrees.iter().find(|w| self.canon.same(&w.path, workdir)) {
                return if self.canon.same(&w.path, &p.project.root) { p.project.name.clone() } else { format!("{} / {}", p.project.name, w.name) };
            }
        }
        // 子目录:找最长的包含它的 worktree
        for p in &self.projects {
            if let Some(w) = p.worktrees.iter().filter(|w| workdir.starts_with(&w.path)).max_by_key(|w| w.path.as_os_str().len()) {
                return format!("{} / {}", p.project.name, w.name);
            }
        }
        workdir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| workdir.display().to_string())
    }
}

struct Loaded {
    projects: Vec<ProjectNode>,
    deps: Vec<DepEdge>,
    links: Vec<Link>,
    askable: HashSet<PathBuf>,
    live_sessions: HashSet<String>,
    /// git 数据的签名(没变就不重画)
    sig: u64,
    ledger_sig: (i64, i64, i64),
    last_turns: HashMap<PathBuf, Turn>,
    canon: PathCanon,
}

/// 第一步(快):项目、各 worktree 的 git 状态与 agent、账本里已有的依赖和往来。
fn load(register_recent: bool, wt_cache: &Mutex<gtree_net::look::WorktreeCache>) -> anyhow::Result<Loaded> {
    let t0 = std::time::Instant::now();
    let ledger = Ledger::open_default()?;
    // 老用户第一次打开:把「最近打开」里的项目补登记进来(之后打开仓库时会自己登记)
    if register_recent {
        for p in crate::recent::load() {
            let _ = ledger.upsert_project(&p);
        }
    }
    let projects: Vec<Project> = ledger.projects()?.into_iter().filter(|p| p.root.exists()).collect();
    let now = gtree_net::ledger::now_secs();
    let all = {
        let mut c = wt_cache.lock().unwrap_or_else(|e| e.into_inner());
        gtree_net::look::worktrees_cached(&projects, now, &mut c, WT_MAX_AGE)
    };
    // hook 状态里有会话 id 的,肯定能问
    let askable: HashSet<PathBuf> = all
        .iter()
        .filter(|w| w.agent.as_ref().is_some_and(|a| !a.state.session.is_empty()))
        .map(|w| w.path.clone())
        .collect();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for w in &all {
        (&w.path, &w.branch, w.change_count, w.ahead, w.behind).hash(&mut h);
        if let Some(a) = &w.agent {
            (a.phase as u8, &a.state.detail, &a.state.prompt, a.state.updated_at).hash(&mut h);
        }
    }
    projects.iter().for_each(|p| p.root.hash(&mut h));
    let mut live_sessions: Vec<String> =
        gtree_net::look::sessions(&projects, now).into_iter().map(|a| a.state.session).filter(|s| !s.is_empty()).collect();
    live_sessions.sort_unstable();
    live_sessions.hash(&mut h);
    let nodes: Vec<ProjectNode> = projects
        .into_iter()
        .map(|p| {
            let worktrees = all.iter().filter(|w| same_path(&w.project_root, &p.root)).cloned().collect();
            ProjectNode { project: p, worktrees }
        })
        .collect();
    let (deps, links) = (ledger.deps()?, ledger.recent_links(MAX_LINKS)?);
    let mut canon = PathCanon::default();
    canon.extend(nodes.iter().flat_map(|n: &ProjectNode| {
        std::iter::once(n.project.root.as_path()).chain(n.worktrees.iter().flat_map(|w| [w.path.as_path(), w.project_root.as_path()]))
    }));
    canon.extend(link_paths(&links, &deps));
    tracing::debug!(elapsed = ?t0.elapsed(), "network load");
    Ok(Loaded {
        projects: nodes,
        deps,
        links,
        canon,
        askable,
        live_sessions: live_sessions.into_iter().collect(),
        sig: h.finish(),
        ledger_sig: ledger.signature()?,
        last_turns: last_turns(&ledger),
    })
}

/// agent 卡片显示「上一轮」的时间窗:更早的不算「最近在干活」
pub const AGENT_RECENT_SECS: i64 = 24 * 3600;

/// 每个 worktree 最近一轮(一天内的)。
fn last_turns(l: &Ledger) -> HashMap<PathBuf, Turn> {
    let since = gtree_net::ledger::now_secs() - AGENT_RECENT_SECS;
    l.latest_turns(since).unwrap_or_default().into_iter().map(|t| (t.workdir.clone(), t)).collect()
}

/// 第二步(慢):重新识别项目依赖(`rescan` 时),刷新会话索引算出哪些 worktree 有会话可问。
fn enrich(
    rescan: bool,
    index: Option<Arc<Mutex<SessionIndex>>>,
    paths: &[PathBuf],
) -> Option<(Option<(Vec<DepEdge>, PathCanon)>, HashSet<PathBuf>)> {
    let t0 = std::time::Instant::now();
    let mut ledger = Ledger::open_default().ok()?;
    let deps = rescan.then(|| {
        let projects: Vec<Project> = ledger.projects().unwrap_or_default().into_iter().filter(|p| p.root.exists()).collect();
        gtree_net::refresh_deps(&mut ledger, &projects);
        let deps = ledger.deps().unwrap_or_default();
        let mut canon = PathCanon::default();
        canon.extend(link_paths(&[], &deps));
        (deps, canon)
    });
    let mut askable = HashSet::new();
    if let Some(index) = index {
        let mut idx = index.lock().unwrap_or_else(|e| e.into_inner());
        idx.refresh();
        // 「问」只会续 Claude 的会话(`claude --resume --fork-session`);共用的索引里还有 Codex / Antigravity 的
        for p in paths {
            if idx.has_sessions_under(std::slice::from_ref(p), gtree_core::claude_sessions::Agent::Claude) {
                askable.insert(p.clone());
            }
        }
        // 读到的新内容顺手写回磁盘缓存(和 ⌘Y 同一套节流:60 秒最多一次、没新内容不写)
        idx.save_cache(false);
    }
    for p in paths {
        if gtree_core::agent::load_for(p).is_some_and(|s| !s.session.is_empty()) {
            askable.insert(p.clone());
        }
    }
    tracing::debug!(elapsed = ?t0.elapsed(), rescan, "network enrich");
    Some((deps, askable))
}

/// 项目卡片上的依赖说明。和 `gtree_net::look::describe_deps` 同一个意思,但那个是写给
/// agent 读的(中英二选一);界面上按当前语言说。
fn describe_deps(deps: &[gtree_net::ledger::DepEdge], projects: &[Project], root: &std::path::Path, canon: &PathCanon) -> Vec<String> {
    let n = &crate::i18n::t().network;
    let name = |p: &std::path::Path| {
        projects
            .iter()
            .find(|pr| canon.same(&pr.root, p))
            .map(|pr| pr.name.clone())
            .unwrap_or_else(|| p.display().to_string())
    };
    let (dependents, dependencies) = gtree_net::deps::neighbors(deps, root);
    let mut out = Vec::new();
    for e in dependencies {
        out.push((n.depends_on)(&name(&e.to), &n.via(&e.via)));
    }
    for e in dependents {
        out.push((n.depended_by)(&name(&e.from), &n.via(&e.via)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::PathCanon;
    use std::path::Path;

    #[test]
    fn path_canon_matches_symlinked_spellings_without_touching_fs_later() {
        let dir = std::env::temp_dir().join(format!("gtree-canon-{}", std::process::id()));
        let real = dir.join("real");
        let link = dir.join("link");
        std::fs::create_dir_all(&real).unwrap();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let mut c = PathCanon::default();
        c.extend([real.as_path(), link.as_path()]);
        assert!(c.same(&real, &link));
        // 删掉之后照样认得出:只查表,不再碰文件系统
        std::fs::remove_file(&link).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(c.same(&link, &real));
        // 表里没有的按原样比
        assert!(!c.same(Path::new("/a/x"), Path::new("/a/y")));
        assert!(c.same(Path::new("/a/x"), Path::new("/a/x")));
        assert_eq!(c.canon(Path::new("/nope")), Path::new("/nope"));
    }

    #[test]
    fn path_canon_merge_adds_new_without_touching_clones() {
        let mut a = PathCanon::default();
        a.extend([Path::new("/does/not/exist/a")]);
        let mut b = PathCanon::default();
        b.extend([Path::new("/does/not/exist/b")]);
        let before = a.clone();
        a.merge(b);
        assert!(a.0.contains_key(Path::new("/does/not/exist/a")) && a.0.contains_key(Path::new("/does/not/exist/b")));
        assert!(!before.0.contains_key(Path::new("/does/not/exist/b")));
    }
}
