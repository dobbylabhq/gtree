//! AI tab 左侧的「历史会话」:本仓库的 Claude Code session 列表 + 选中项的只读回放
//! (回放内容排成终端文本,显示在只显示的终端里,见 views/ai_terminal.rs)。
//!
//! 解析与归属全在 `gtree_core::claude_sessions`;这里只管什么时候刷新、结果放哪、
//! 以及异步结果回来时还作不作数。

use gpui::*;
use gtree_core::transcript::ChatEntry;
use gtree_core::{SessionHit, SessionIndex, SessionSummary};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// 正在回放的那个 session。
pub struct Transcript {
    pub summary: SessionSummary,
    /// 加载完成前为空。Arc:排版时要拿出来,长会话深拷贝不值得
    pub entries: Arc<Vec<ChatEntry>>,
    pub loading: bool,
    pub error: Option<String>,
    /// 从搜索结果点进来时的搜索词:回放终端里搜它、定位到第一处。
    /// 空 = 从会话列表点进来,没有查找栏
    pub query: String,
}

/// 一个会话里的全部命中。左栏一个会话一行 —— 平铺每条命中的话,同一会话的几处
/// 会被看成好几个会话。
#[derive(Clone)]
pub struct HitGroup {
    pub session_id: String,
    /// 按时间先后
    pub hits: Vec<SessionHit>,
}

impl HitGroup {
    /// 最近的一处,左栏用它的片段
    pub fn latest(&self) -> &SessionHit {
        self.hits.last().expect("组内至少一条命中")
    }
}

pub struct HistoryState {
    /// 当前仓库的 session,最近的在前(开了「只看当前 worktree」时是筛过的)
    pub sessions: Vec<SessionSummary>,
    /// 筛之前的全部
    all_sessions: Vec<SessionSummary>,
    all_groups: Vec<HitGroup>,
    /// 只看这个 worktree 里聊过的(⌘Y 浮层的「当前 worktree」开关);None = 整个仓库
    pub only: Option<PathBuf>,
    /// 按 Agent 筛选(None = 全部)
    pub agent_filter: Option<gtree_core::claude_sessions::Agent>,
    /// 当前 worktree 范围内(未按 agent 筛之前)的总数与各 Agent 数量,供筛选条展示
    pub total_before_agent: usize,
    pub agent_counts: Vec<(gtree_core::claude_sessions::Agent, usize)>,
    /// 第一次刷新完成前为 true(之后的增量刷新很快,不再显示加载态)
    pub loading: bool,
    /// 选中的历史 session;None = 看当前的实时会话
    pub transcript: Option<Transcript>,
    /// 全部 session 的增量索引。刷新要 IO,在后台线程里持锁进行;
    /// 与仓库无关,切仓库只重新过滤、不重新解析
    index: Option<Arc<Mutex<SessionIndex>>>,
    refreshing: bool,
    /// 刷新进行中又来了新请求(比如切了 workspace):记下最新的 roots,
    /// 这轮结束后再跑一次,并且**丢弃这轮的结果** —— 那是上一个仓库的列表
    queued: Option<Vec<PathBuf>>,
    /// 上一次刷新用的 roots,搜索沿用同一个范围(与列表一致)
    roots: Vec<PathBuf>,

    /// 搜索框里的内容;空 = 不在搜索,左栏显示会话列表
    pub query: String,
    /// 按会话分组,最近有命中的会话在前(同样按 `only` 筛过)
    pub groups: Vec<HitGroup>,
    /// 每发起一次搜索加一。输入很快时旧查询可能后返回,只认最新的那次
    search_gen: u64,
    /// 正在按 id 找、找到就打开的会话(见 `open_by_id`)
    pending_open: Option<String>,
}

/// 整个进程共用的一份会话索引(⌘Y 历史、协作视图「哪些 worktree 有会话可问」都用它)。
///
/// 以前协作视图自己建一份、而且不带磁盘缓存:第一次打开协作视图又把几 GB 记录从头解析一遍(release 6–10 秒),
/// 内存里还常驻第二份。现在只有这一份,带磁盘缓存(`SessionIndex::default_cache_path`)。
/// 锁只在 `refresh` / 查询 / 写缓存时短暂持有,都在后台线程;第一次从头建(没有缓存时)才会长,那时另一边本来也得等数据。
/// Codex 与 Antigravity 的会话一并收进来:同一个列表、同一个搜索、支持按 Agent 筛选;只要 Claude 的地方按 `agent` 过滤。
pub fn shared_index() -> Option<Arc<Mutex<SessionIndex>>> {
    static INDEX: std::sync::OnceLock<Option<Arc<Mutex<SessionIndex>>>> = std::sync::OnceLock::new();
    INDEX
        .get_or_init(|| {
            SessionIndex::default_projects_dir().map(|d| {
                let idx = SessionIndex::new(d);
                let idx = match SessionIndex::default_codex_dir() {
                    Some(c) => idx.with_codex(c),
                    None => idx,
                };
                let idx = idx.with_antigravity(SessionIndex::default_antigravity_dirs());
                // 索引存盘:每次启动只补读新增内容,不再把几 GB 的记录从头解析(⌘Y 第一次打开一直「读取中…」)
                let idx = match SessionIndex::default_cache_path() {
                    Some(c) => idx.with_cache(c),
                    None => idx,
                };
                Arc::new(Mutex::new(idx))
            })
        })
        .clone()
}

/// 参与分组的命中上限。要按会话分组就得先拿全,不能先截断再分(会丢会话);
/// 全部对话也就几千条消息,这个上限只防极端情况
const MAX_HITS: usize = 5000;

impl HistoryState {
    pub fn new() -> Self {
        Self {
            sessions: Vec::new(),
            all_sessions: Vec::new(),
            all_groups: Vec::new(),
            only: None,
            agent_filter: None,
            total_before_agent: 0,
            agent_counts: Vec::new(),
            loading: true,
            transcript: None,
            // Codex 与 Antigravity 的会话一并收进来:同一个列表、同一个搜索、支持按 Agent 筛选
            index: shared_index(),
            refreshing: false,
            queued: None,
            roots: Vec::new(),
            query: String::new(),
            groups: Vec::new(),
            search_gen: 0,
            pending_open: None,
        }
    }

    /// 增量刷新,并按 `roots`(仓库全部 worktree 的路径)重新过滤。
    pub fn refresh(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(index) = self.index.clone() else {
            // 连 HOME 都没有:不会有任何 session,别一直挂着加载态
            self.loading = false;
            cx.notify();
            return;
        };
        if self.refreshing {
            self.queued = Some(roots);
            return;
        }
        self.refreshing = true;
        self.roots = roots.clone();
        let saver = index.clone();
        cx.spawn(async move |this, cx| {
            let sessions = cx
                .background_executor()
                .spawn(async move {
                    let mut idx = index.lock().unwrap_or_else(|e| e.into_inner());
                    idx.refresh();
                    // 别的 agent「问」时分叉出来的分身不是用户的对话,不进列表
                    let forks = fork_sessions();
                    let mut list = idx.sessions_under(&roots);
                    list.retain(|s| !forks.contains(&s.session_id));
                    list
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.refreshing = false;
                if let Some(next) = this.queued.take() {
                    this.refresh(next, cx);
                    return;
                }
                this.all_sessions = sessions;
                this.apply_filter();
                this.loading = false;
                // 索引更新了(新消息、换了仓库):正在搜的话按新数据再搜一次
                if !this.query.trim().is_empty() {
                    let q = this.query.clone();
                    this.search(q, cx);
                }
                cx.notify();
            });
            // 列表先出来,再把读到的新内容写进磁盘缓存(下次启动就不用从头解析);没有新内容 / 刚写过就什么都不做
            cx.background_executor()
                .spawn(async move { saver.lock().unwrap_or_else(|e| e.into_inner()).save_cache(false) })
                .await;
        })
        .detach();
    }

    /// 回放某个 session。完整对话可能有十几 MB,在后台读。
    /// `from_search`:从搜索结果点进来的,带上当前搜索词。
    pub fn open(&mut self, summary: SessionSummary, from_search: bool, cx: &mut Context<Self>) {
        let file = summary.file.clone();
        let id = summary.session_id.clone();
        let query = if from_search { self.query.trim().to_string() } else { String::new() };
        self.pending_open = None;
        self.transcript = Some(Transcript { summary, entries: Arc::default(), loading: true, error: None, query });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { gtree_core::claude_sessions::load_transcript(&file) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // 读的过程中用户可能已经点了别的:只认还选着的那个
                let Some(t) = this.transcript.as_mut().filter(|t| t.summary.session_id == id) else {
                    return;
                };
                t.loading = false;
                match result {
                    Ok(entries) => t.entries = Arc::new(entries),
                    Err(e) => t.error = Some((crate::i18n::t().ai.read_failed)(&e.to_string())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 暴露索引句柄给需要跨 agent 查会话的调用方(如终端里的 `conversation://` 链接)。
    pub fn index_handle(&self) -> Option<Arc<Mutex<SessionIndex>>> {
        self.index.clone()
    }

    /// 按会话 id 回放,不管它在不在当前列表里(协作视图「去看看」:那个项目的列表可能
    /// 还没加载,会话也可能是上次刷新之后才开的)。先增量刷一下索引再按 id 找,
    /// 找不到再查本机的 Antigravity conversation transcript。
    /// 找的过程中 `opening()` 为 true,AI 视图据此先不显示(也就不会自动起)实时终端。
    pub fn open_by_id(&mut self, id: String, cx: &mut Context<Self>) {
        let index = self.index.clone();
        self.pending_open = Some(id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn({
                    let id = id.clone();
                    async move {
                        if let Some(index) = index {
                            let mut idx = index.lock().unwrap_or_else(|e| e.into_inner());
                            idx.refresh();
                            if let Some(s) = idx.session(&id) {
                                return Some(s);
                            }
                        }
                        let home = std::env::var_os("HOME").map(PathBuf::from)?;
                        gtree_core::claude_sessions::antigravity_session_summary(&id, &home, None)
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // 等的过程中用户点了别的(open / close 会清掉):不再打开
                if this.pending_open.as_deref() != Some(id.as_str()) {
                    return;
                }
                this.pending_open = None;
                match found {
                    Some(s) => this.open(s, false, cx),
                    None => cx.notify(),
                }
            });
        })
        .detach();
    }

    /// 正在按 id 找要打开的会话。
    pub fn opening(&self) -> bool {
        self.pending_open.is_some()
    }

    /// 在当前仓库的全部会话里搜索对话内容。实测几十个 session 内毫秒级,
    /// 但首次刷新期间索引被锁着,所以仍放后台,结果回来时只认最新一次。
    pub fn search(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.search_gen += 1;
        let gen = self.search_gen;
        let (Some(index), false) = (self.index.clone(), self.query.trim().is_empty()) else {
            self.groups.clear();
            self.all_groups.clear();
            cx.notify();
            return;
        };
        let (roots, q) = (self.roots.clone(), self.query.clone());
        cx.spawn(async move |this, cx| {
            let groups = cx
                .background_executor()
                .spawn(async move {
                    let idx = index.lock().unwrap_or_else(|e| e.into_inner());
                    let forks = fork_sessions();
                    let mut hits = idx.search(&roots, &q, MAX_HITS);
                    hits.retain(|h| !forks.contains(&h.session_id));
                    group_by_session(hits)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.search_gen == gen {
                    this.all_groups = groups;
                    this.apply_filter();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 只看某个 worktree 里聊过的(None = 整个仓库)。不重新读索引,只重新筛。
    pub fn set_only(&mut self, wt: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.only != wt {
            self.only = wt;
            self.apply_filter();
            cx.notify();
        }
    }

    /// 按 Agent 筛选(None = 全部)。不重新读索引,只重新筛。
    pub fn set_agent_filter(&mut self, agent: Option<gtree_core::claude_sessions::Agent>, cx: &mut Context<Self>) {
        if self.agent_filter != agent {
            self.agent_filter = agent;
            self.apply_filter();
            cx.notify();
        }
    }

    fn apply_filter(&mut self) {
        use gtree_core::claude_sessions::Agent;
        let scoped: Vec<SessionSummary> = match &self.only {
            Some(wt) => {
                let roots = &self.roots;
                self.all_sessions.iter().filter(|s| in_worktree(s, wt, roots)).cloned().collect()
            }
            None => self.all_sessions.clone(),
        };
        self.total_before_agent = scoped.len();
        self.agent_counts = [Agent::Claude, Agent::Codex, Agent::Antigravity]
            .into_iter()
            .map(|a| (a, scoped.iter().filter(|s| s.agent == a).count()))
            .collect();
        self.sessions = match self.agent_filter {
            Some(a) => scoped.into_iter().filter(|s| s.agent == a).collect(),
            None => scoped,
        };
        // 命中按会话 id 筛:不在(筛过的)会话列表里的就不算
        let keep: std::collections::HashSet<&str> = self.sessions.iter().map(|s| s.session_id.as_str()).collect();
        self.groups = self.all_groups.iter().filter(|g| keep.contains(g.session_id.as_str())).cloned().collect();
    }

    /// 回到实时终端。
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.pending_open = None;
        if self.transcript.take().is_some() {
            cx.notify();
        }
    }
}

/// 这个会话有没有在 `wt` 里聊过。工作目录归到**最长前缀**的那个 worktree:主 worktree 下面
/// 常套着别的 worktree(`.claude/worktrees/agent-*`),只看前缀的话它们的对话会被算到主 worktree 头上。
fn in_worktree(s: &SessionSummary, wt: &std::path::Path, roots: &[PathBuf]) -> bool {
    s.cwds.iter().any(|c| {
        roots
            .iter()
            .filter(|r| c.starts_with(r))
            .max_by_key(|r| r.as_os_str().len())
            .is_some_and(|r| r == wt)
    })
}

/// 命中按会话分组。`hits` 是最近在前的,所以首次见到某会话的顺序就是「最近有命中
/// 的会话在前」;组内再按时间先后排(同一时刻按行号)。
fn group_by_session(hits: Vec<SessionHit>) -> Vec<HitGroup> {
    let mut groups: Vec<HitGroup> = Vec::new();
    let mut at: std::collections::HashMap<String, usize> = Default::default();
    for h in hits {
        match at.get(&h.session_id) {
            Some(&i) => groups[i].hits.push(h),
            None => {
                at.insert(h.session_id.clone(), groups.len());
                groups.push(HitGroup { session_id: h.session_id.clone(), hits: vec![h] });
            }
        }
    }
    for g in &mut groups {
        g.hits.sort_by(|a, b| a.ts.cmp(&b.ts).then(a.line.cmp(&b.line)));
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::group_by_session;
    use gtree_core::{Role, SessionHit};

    #[test]
    fn 历史和协作视图共用同一份索引() {
        // 只建对象、不刷新,不读 ~/.claude
        let (a, b) = (super::shared_index(), super::shared_index());
        match (a, b) {
            (Some(a), Some(b)) => assert!(std::sync::Arc::ptr_eq(&a, &b)),
            (None, None) => {} // 没有 HOME
            _ => panic!("两次拿到的不一样"),
        }
        if let (Some(h), Some(s)) = (super::HistoryState::new().index_handle(), super::shared_index()) {
            assert!(std::sync::Arc::ptr_eq(&h, &s), "HistoryState 拿的就是共用的那份");
        }
    }

    #[test]
    fn 对话归到最长前缀的_worktree() {
        use std::path::PathBuf;
        let main = PathBuf::from("/r/app");
        let nested = PathBuf::from("/r/app/.claude/worktrees/agent-1");
        let other = PathBuf::from("/r/app-feat");
        let roots = vec![main.clone(), nested.clone(), other.clone()];
        let s = |cwd: &str| gtree_core::SessionSummary {
            session_id: "s".into(),
            agent: gtree_core::claude_sessions::Agent::Claude,
            file: PathBuf::new(),
            title: None,
            first_prompt: None,
            started: String::new(),
            ended: String::new(),
            branches: Default::default(),
            cwds: [PathBuf::from(cwd)].into_iter().collect(),
            last_cwd: None,
            start_cwd: None,
            headless: false,
            prompts: 0,
            total_prompts: 0,
        };
        assert!(super::in_worktree(&s("/r/app/src"), &main, &roots));
        assert!(!super::in_worktree(&s("/r/app/.claude/worktrees/agent-1/x"), &main, &roots), "套在里面的 worktree 不算主的");
        assert!(super::in_worktree(&s("/r/app/.claude/worktrees/agent-1"), &nested, &roots));
        assert!(!super::in_worktree(&s("/r/app-feat"), &main, &roots), "只是名字前缀相同不算");
    }

    fn hit(session: &str, ts: &str, line: u32) -> SessionHit {
        SessionHit {
            session_id: session.into(),
            agent: Default::default(),
            file: Default::default(),
            title: None,
            role: Role::User,
            ts: ts.into(),
            line,
            snippet: String::new(),
            highlight: 0..0,
        }
    }

    #[test]
    fn groups_by_session_latest_first_hits_in_order() {
        // core 给的是最近在前
        let hits = vec![
            hit("b", "2026-01-03", 9),
            hit("a", "2026-01-02", 5),
            hit("b", "2026-01-01", 7),
            hit("b", "2026-01-01", 3), // 同一时刻:按行号
        ];
        let g = group_by_session(hits);
        let shape: Vec<(String, Vec<u32>)> =
            g.iter().map(|g| (g.session_id.clone(), g.hits.iter().map(|h| h.line).collect())).collect();
        assert_eq!(shape, [("b".into(), vec![3, 7, 9]), ("a".into(), vec![5])]);
        assert_eq!(g[0].latest().line, 9);
    }
}

/// 账本里记下的分身会话 id(「问」时分叉出来的)。账本打不开就当没有。
fn fork_sessions() -> std::collections::HashSet<String> {
    gtree_net::ledger::Ledger::open_default()
        .and_then(|l| l.fork_sessions())
        .unwrap_or_default()
}
