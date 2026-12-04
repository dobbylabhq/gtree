//! 跨项目账本:本地 SQLite(`~/.gtree/gtree.db`),所有项目共用一份。
//!
//! 记的是「把 git 和 Claude 会话记录串起来的东西」:用户加进来的项目、项目之间的依赖、
//! agent 的事件流水、agent 之间「问 / 托」的往来。代码内容在各仓库的 git 里,会话内容在
//! Claude 的 jsonl 里 —— 这里大部分是索引,删了能重建;只有手动依赖边、问答记录是一手数据。
//!
//! 写入方不止一个:GUI、hook 子进程(`gtree agent-event`)、MCP 服务(`gtree mcp`)。
//! 所以开 WAL + busy_timeout,每次操作都是短事务。hook 那边单条插入在毫秒级,
//! 不违反「hook 不能卡住对话」的规矩。
//!
//! 设计见 docs/agent-network.md。

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

/// 当前 schema 版本。改表结构:加一段迁移、把它 +1。
const SCHEMA_VERSION: i64 = 5;

/// 默认位置 `~/.gtree/gtree.db`;`GTREE_DB` 环境变量可改(测试、多实例)。
pub fn default_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GTREE_DB") {
        return Some(PathBuf::from(p));
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".gtree").join("gtree.db"))
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub id: i64,
    /// 主工作树根目录(workspace 根)
    pub root: PathBuf,
    pub name: String,
    pub added_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepKind {
    /// 从清单文件自动识别(Cargo / npm / go.mod)
    Auto,
    /// 用户手动声明(比如「网站调用后端 API」这种清单里看不出来的)
    Manual,
}

impl DepKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DepKind::Auto => "auto",
            DepKind::Manual => "manual",
        }
    }
    pub fn parse(s: &str) -> Self {
        if s == "manual" {
            DepKind::Manual
        } else {
            DepKind::Auto
        }
    }
}

/// 一条项目依赖边:`from` 依赖 `to`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepEdge {
    pub from: PathBuf,
    pub to: PathBuf,
    pub kind: DepKind,
    /// 依据,给人和 agent 看:「Cargo path 依赖 gtree-core」「手动:网站调用登录接口」
    pub via: String,
}

/// agent 的一条事件流水(hook 上报)。
#[derive(Debug, Clone)]
pub struct EventRow {
    pub ts: i64,
    pub session: String,
    pub workdir: PathBuf,
    /// hook 事件名:SessionStart / UserPromptSubmit / PreToolUse / Notification / Stop / SessionEnd
    pub kind: String,
    /// 在做什么:「编辑 src/foo.rs」「执行 cargo test」
    pub detail: String,
    /// 这一轮用户的提问(UserPromptSubmit 时有)
    pub prompt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkAction {
    /// 查账本 / 状态,不调模型
    Look,
    /// 对方会话分身回答,不打扰对方
    Ask,
    /// 托对方(或新开会话)干活,要用户批准
    Delegate,
    /// 给同一工作区(或别处)的另一个会话**本人**留话:它下次跑工具 / 用户下次跟它说话时由 hook 送到。
    /// 未送达 = Pending,送到 = Done。
    Tell,
}

impl LinkAction {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkAction::Look => "look",
            LinkAction::Ask => "ask",
            LinkAction::Delegate => "delegate",
            LinkAction::Tell => "tell",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "ask" => LinkAction::Ask,
            "delegate" => LinkAction::Delegate,
            "tell" => LinkAction::Tell,
            _ => LinkAction::Look,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            LinkAction::Look => "看",
            LinkAction::Ask => "问",
            LinkAction::Delegate => "委派",
            LinkAction::Tell => "说",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStatus {
    Running,
    Done,
    Failed,
    /// 托付等用户批准
    Pending,
    Rejected,
}

impl LinkStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkStatus::Running => "running",
            LinkStatus::Done => "done",
            LinkStatus::Failed => "failed",
            LinkStatus::Pending => "pending",
            LinkStatus::Rejected => "rejected",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "done" => LinkStatus::Done,
            "failed" => LinkStatus::Failed,
            "pending" => LinkStatus::Pending,
            "rejected" => LinkStatus::Rejected,
            _ => LinkStatus::Running,
        }
    }
}

/// agent 之间的一次往来(调用链上的一条边)。
#[derive(Debug, Clone)]
pub struct Link {
    pub id: i64,
    pub ts: i64,
    /// 发起方会话 id(在 gtree 内嵌终端 / hook 里拿到的 Claude 会话 id;拿不到时为空)
    pub from_session: String,
    /// 发起方所在目录
    pub from_workdir: PathBuf,
    pub action: LinkAction,
    /// 目标会话 id(问的是谁);看 / 新开会话时可能为空
    pub to_session: String,
    /// 目标 worktree 目录
    pub to_workdir: PathBuf,
    /// 问题 / 要看什么 / 托付的任务
    pub question: String,
    pub answer: String,
    pub status: LinkStatus,
    pub duration_ms: i64,
    pub cost_usd: f64,
    /// 「问」时分叉出来的会话 id —— 历史对话列表据此藏起分身
    pub fork_session: String,
}

/// 新建一条往来时要填的字段。
#[derive(Debug, Clone, Default)]
pub struct NewLink {
    pub from_session: String,
    pub from_workdir: PathBuf,
    pub to_session: String,
    pub to_workdir: PathBuf,
    pub question: String,
}

pub struct Ledger {
    conn: Connection,
}

/// 事件流水(每个 hook 事件一行,库里最大的表)保留几天。读它的只有「这条线的近况」(没有轮次记录时的退路)
/// 和记一轮时找这一轮的提问(最近 200 条),都只看最近的;和轮次的保留期(`memory::prune` 的 30 天)一致。
pub const KEEP_EVENTS_DAYS: i64 = 30;
/// 改文件记录保留几天。读它的都只看最近半小时到两小时(撞车提示、认领改动),留一周足够。
pub const KEEP_EDITS_DAYS: i64 = 7;
/// 往来(看 / 问 / 留话 / 委派)保留几天。界面只显示最近 80 条、留话只投给还活着的会话,
/// 90 天前的不会再出现在任何地方;带分身 id 的「问」例外,一直留着(见 [`Ledger::prune_old`])。
pub const KEEP_LINKS_DAYS: i64 = 90;
/// 任务(连同时间线)多少天没动静就清掉。已结束的任务没人再写,90 天后整条删。
pub const KEEP_TASKS_DAYS: i64 = 90;

/// 一次 [`Ledger::prune_old`] 删了多少。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PruneStats {
    pub events: usize,
    pub edits: usize,
    pub links: usize,
    /// 删掉的任务数(时间线跟着删)
    pub tasks: usize,
    pub vacuumed: bool,
}

impl Ledger {
    /// 打开默认位置的账本(不存在就建)。
    pub fn open_default() -> Result<Self> {
        let path = default_path().context("找不到 HOME,无法确定账本位置")?;
        Self::open(&path)
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("创建 {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("打开账本 {}", path.display()))?;
        // 多进程并发写:WAL 让读写互不阻塞;撞上写锁时等一会儿而不是立刻报错
        conn.busy_timeout(std::time::Duration::from_millis(2000))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let ledger = Self { conn };
        ledger.migrate()?;
        Ok(ledger)
    }

    fn migrate(&self) -> Result<()> {
        let v: i64 = self.conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if v < 1 {
            self.conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS projects (
                    id INTEGER PRIMARY KEY,
                    root TEXT NOT NULL UNIQUE,
                    name TEXT NOT NULL,
                    added_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS deps (
                    from_root TEXT NOT NULL,
                    to_root TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    via TEXT NOT NULL,
                    PRIMARY KEY (from_root, to_root, kind, via)
                );
                CREATE TABLE IF NOT EXISTS events (
                    id INTEGER PRIMARY KEY,
                    ts INTEGER NOT NULL,
                    session TEXT NOT NULL,
                    workdir TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    detail TEXT NOT NULL,
                    prompt TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS events_workdir ON events(workdir, ts);
                CREATE INDEX IF NOT EXISTS events_session ON events(session, ts);
                CREATE TABLE IF NOT EXISTS links (
                    id INTEGER PRIMARY KEY,
                    ts INTEGER NOT NULL,
                    from_session TEXT NOT NULL,
                    from_workdir TEXT NOT NULL,
                    action TEXT NOT NULL,
                    to_session TEXT NOT NULL,
                    to_workdir TEXT NOT NULL,
                    question TEXT NOT NULL,
                    answer TEXT NOT NULL DEFAULT '',
                    status TEXT NOT NULL,
                    duration_ms INTEGER NOT NULL DEFAULT 0,
                    cost_usd REAL NOT NULL DEFAULT 0,
                    fork_session TEXT NOT NULL DEFAULT ''
                );
                CREATE INDEX IF NOT EXISTS links_ts ON links(ts);
                CREATE INDEX IF NOT EXISTS links_fork ON links(fork_session);
                ",
            )?;
        }
        if v < 2 {
            // 记忆(P2):每一轮的提问、交接摘要、检查点
            self.conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS turns (
                    id INTEGER PRIMARY KEY,
                    ts INTEGER NOT NULL,
                    session TEXT NOT NULL,
                    workdir TEXT NOT NULL,
                    branch TEXT NOT NULL,
                    head TEXT NOT NULL,
                    prompt TEXT NOT NULL,
                    summary TEXT NOT NULL,
                    checkpoint TEXT NOT NULL,
                    files TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS turns_workdir ON turns(workdir, ts);
                CREATE INDEX IF NOT EXISTS turns_session ON turns(session, ts);
                ",
            )?;
        }
        if v < 3 {
            // 谁改了哪个文件(PreToolUse 的 Edit / Write 类):同一个 worktree 里两个会话没有 git 隔离,
            // 改同一个文件会当场互相覆盖 —— 改之前要能查到「另一个会话刚改过它」
            self.conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS edits (
                    ts INTEGER NOT NULL,
                    session TEXT NOT NULL,
                    workdir TEXT NOT NULL,
                    path TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS edits_file ON edits(workdir, path, ts);
                ",
            )?;
        }
        if v < 4 {
            // 往来表的修订号:界面每 2 秒问一次「往来变了没」,以前是对整张 links 表 `SUM(length(answer))`,
            // 表越大越慢。现在由触发器在每次增 / 改 / 删时 +1,签名只读这一行。触发器存在库里,
            // 老版本的 gtree(hook、MCP 进程可能还是旧的)写 links 也照样会加
            self.conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS meta (
                    key TEXT PRIMARY KEY,
                    val INTEGER NOT NULL
                );
                INSERT OR IGNORE INTO meta (key, val) VALUES ('links_rev', 0);
                CREATE TRIGGER IF NOT EXISTS links_rev_ins AFTER INSERT ON links
                    BEGIN UPDATE meta SET val = val + 1 WHERE key = 'links_rev'; END;
                CREATE TRIGGER IF NOT EXISTS links_rev_upd AFTER UPDATE ON links
                    BEGIN UPDATE meta SET val = val + 1 WHERE key = 'links_rev'; END;
                CREATE TRIGGER IF NOT EXISTS links_rev_del AFTER DELETE ON links
                    BEGIN UPDATE meta SET val = val + 1 WHERE key = 'links_rev'; END;
                ",
            )?;
        }
        if v < 5 {
            // 交接(handoff.md 第二节):任务不绑在某一个会话上。会话属于哪个任务看 task_events(按会话最近一条),
            // 不另建映射表。turns 加 task 列(老数据为 0 = 不属于任何任务)。tasks_rev 同 links_rev:界面问「任务变了没」只读一行
            self.conn.execute_batch(
                "
                CREATE TABLE IF NOT EXISTS tasks (
                    id INTEGER PRIMARY KEY,
                    workdir TEXT NOT NULL,
                    goal TEXT NOT NULL,
                    status TEXT NOT NULL,
                    owner_agent TEXT NOT NULL,
                    owner_session TEXT NOT NULL,
                    created INTEGER NOT NULL,
                    updated INTEGER NOT NULL,
                    interrupt_kind TEXT NOT NULL DEFAULT '',
                    resume_at INTEGER NOT NULL DEFAULT 0,
                    transcript TEXT NOT NULL DEFAULT ''
                );
                CREATE INDEX IF NOT EXISTS tasks_workdir ON tasks(workdir, updated);
                CREATE TABLE IF NOT EXISTS task_events (
                    id INTEGER PRIMARY KEY,
                    task_id INTEGER NOT NULL,
                    ts INTEGER NOT NULL,
                    kind TEXT NOT NULL,
                    agent TEXT NOT NULL,
                    session TEXT NOT NULL,
                    detail TEXT NOT NULL,
                    checkpoint TEXT NOT NULL DEFAULT ''
                );
                CREATE INDEX IF NOT EXISTS task_events_task ON task_events(task_id, id);
                CREATE INDEX IF NOT EXISTS task_events_session ON task_events(session, id);
                INSERT OR IGNORE INTO meta (key, val) VALUES ('tasks_rev', 0);
                CREATE TRIGGER IF NOT EXISTS tasks_rev_ins AFTER INSERT ON tasks
                    BEGIN UPDATE meta SET val = val + 1 WHERE key = 'tasks_rev'; END;
                CREATE TRIGGER IF NOT EXISTS tasks_rev_upd AFTER UPDATE ON tasks
                    BEGIN UPDATE meta SET val = val + 1 WHERE key = 'tasks_rev'; END;
                CREATE TRIGGER IF NOT EXISTS tasks_rev_del AFTER DELETE ON tasks
                    BEGIN UPDATE meta SET val = val + 1 WHERE key = 'tasks_rev'; END;
                CREATE TRIGGER IF NOT EXISTS task_events_rev_ins AFTER INSERT ON task_events
                    BEGIN UPDATE meta SET val = val + 1 WHERE key = 'tasks_rev'; END;
                ",
            )?;
            // 加列不能 IF NOT EXISTS:看一眼再加(两个进程同时升级时后到的会报 duplicate column,忽略)
            let has_task: bool = self
                .conn
                .prepare("SELECT 1 FROM pragma_table_info('turns') WHERE name = 'task'")?
                .exists([])?;
            if !has_task {
                if let Err(e) = self.conn.execute_batch("ALTER TABLE turns ADD COLUMN task INTEGER NOT NULL DEFAULT 0") {
                    if !e.to_string().contains("duplicate column") {
                        return Err(e.into());
                    }
                }
            }
            self.conn.execute_batch("CREATE INDEX IF NOT EXISTS turns_task ON turns(task, id);")?;
        }
        if v < SCHEMA_VERSION {
            self.conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        Ok(())
    }

    // ── 项目 ─────────────────────────────────────────────────────────

    /// 登记一个项目(已有就返回已有的 id)。`root` 应是 workspace 根。
    pub fn upsert_project(&self, root: &Path) -> Result<i64> {
        // 一律存绝对路径:`--repo .` 这类相对路径登记进来,协作视图里会多出一个叫「.」的项目,
        // 换个工作目录启动还会指向别处
        let abs = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        // 从 linked worktree 里打开的(`gtree --repo .`、在 worktree 里跑的 hook),登记成它的主仓库:
        // 否则同一个仓库成了两个项目,协作视图里每个在等你的 agent 都出现两次
        let abs = main_root_of_linked(&abs).unwrap_or(abs);
        anyhow::ensure!(abs.is_absolute(), "项目路径不是绝对路径:{}", root.display());
        anyhow::ensure!(is_project_root(&abs), "不能把根目录当项目:{}", abs.display());
        let root = abs.as_path();
        let root_s = root.to_string_lossy().to_string();
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| root_s.clone());
        self.conn.execute(
            "INSERT INTO projects (root, name, added_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(root) DO NOTHING",
            params![root_s, name, now_secs()],
        )?;
        Ok(self
            .conn
            .query_row("SELECT id FROM projects WHERE root = ?1", params![root_s], |r| r.get(0))?)
    }

    /// 全部项目,按登记顺序。磁盘上已经不存在的也会列出(调用方自己决定怎么显示)。
    pub fn projects(&self) -> Result<Vec<Project>> {
        let mut st = self.conn.prepare("SELECT id, root, name, added_at FROM projects ORDER BY id")?;
        let rows = st.query_map([], |r| {
            Ok(Project {
                id: r.get(0)?,
                root: PathBuf::from(r.get::<_, String>(1)?),
                name: r.get(2)?,
                added_at: r.get(3)?,
            })
        })?;
        let all: Vec<Project> = rows.collect::<std::result::Result<_, _>>()?;
        // 以前漏进来的不是仓库的条目(实测有个根目录是「/」的,协作图上出现一张「读不到 worktree」的卡,
        // 还和别的项目连着依赖线):读的时候也挡掉。目录暂时不在(移动硬盘没插)的照旧列出
        // 以前把 linked worktree 也登记成了项目(和主仓库重复),同样挡掉
        Ok(all.into_iter().filter(|p| p.root.parent().is_some() && main_root_of_linked(&p.root).is_none()).collect())
    }

    /// 改项目的显示名(侧栏、待处理、通知、告诉 agent 的「你在项目 …」都用它)。
    /// `name` 为空 = 恢复成文件夹名。项目还没登记的先登记。
    pub fn rename_project(&self, root: &Path, name: &str) -> Result<()> {
        self.upsert_project(root)?;
        let abs = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let abs = main_root_of_linked(&abs).unwrap_or(abs);
        let name = name.trim();
        let name = if name.is_empty() {
            abs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| abs.to_string_lossy().to_string())
        } else {
            name.to_string()
        };
        self.conn.execute("UPDATE projects SET name = ?1 WHERE root = ?2", params![name, abs.to_string_lossy()])?;
        Ok(())
    }

    /// 某个项目在账本里的显示名;没登记返回 None。
    pub fn project_name(&self, root: &Path) -> Option<String> {
        let abs = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let abs = main_root_of_linked(&abs).unwrap_or(abs);
        self.conn
            .query_row("SELECT name FROM projects WHERE root = ?1", params![abs.to_string_lossy()], |r| r.get(0))
            .ok()
    }

    /// 移出项目(不动磁盘),顺带删掉和它相关的依赖边。
    pub fn remove_project(&self, root: &Path) -> Result<()> {
        let r = root.to_string_lossy();
        self.conn.execute("DELETE FROM projects WHERE root = ?1", params![r])?;
        self.conn
            .execute("DELETE FROM deps WHERE from_root = ?1 OR to_root = ?1", params![r])?;
        Ok(())
    }

    // ── 依赖 ─────────────────────────────────────────────────────────

    /// 用新识别出的自动依赖边整体替换旧的(手动边不动)。
    pub fn replace_auto_deps(&mut self, edges: &[DepEdge]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM deps WHERE kind = 'auto'", [])?;
        for e in edges.iter().filter(|e| e.kind == DepKind::Auto) {
            tx.execute(
                "INSERT OR IGNORE INTO deps (from_root, to_root, kind, via) VALUES (?1, ?2, 'auto', ?3)",
                params![e.from.to_string_lossy(), e.to.to_string_lossy(), e.via],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn add_manual_dep(&self, from: &Path, to: &Path, note: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO deps (from_root, to_root, kind, via) VALUES (?1, ?2, 'manual', ?3)",
            params![from.to_string_lossy(), to.to_string_lossy(), note],
        )?;
        Ok(())
    }

    pub fn remove_manual_dep(&self, from: &Path, to: &Path) -> Result<()> {
        self.conn.execute(
            "DELETE FROM deps WHERE from_root = ?1 AND to_root = ?2 AND kind = 'manual'",
            params![from.to_string_lossy(), to.to_string_lossy()],
        )?;
        Ok(())
    }

    pub fn deps(&self) -> Result<Vec<DepEdge>> {
        let mut st = self
            .conn
            .prepare("SELECT from_root, to_root, kind, via FROM deps ORDER BY from_root, to_root, kind")?;
        let rows = st.query_map([], |r| {
            Ok(DepEdge {
                from: PathBuf::from(r.get::<_, String>(0)?),
                to: PathBuf::from(r.get::<_, String>(1)?),
                kind: DepKind::parse(&r.get::<_, String>(2)?),
                via: r.get(3)?,
            })
        })?;
        let all: Vec<DepEdge> = rows.collect::<std::result::Result<_, _>>()?;
        // 一端是「/」这种不是项目的(见 `projects`):不算
        Ok(all.into_iter().filter(|e| e.from.parent().is_some() && e.to.parent().is_some()).collect())
    }

    // ── 事件 ─────────────────────────────────────────────────────────

    pub fn record_event(&self, ev: &EventRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO events (ts, session, workdir, kind, detail, prompt) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![ev.ts, ev.session, ev.workdir.to_string_lossy(), ev.kind, ev.detail, ev.prompt],
        )?;
        Ok(())
    }

    /// 某个目录(或全部)最近的事件,新的在前。
    pub fn recent_events(&self, workdir: Option<&Path>, limit: usize) -> Result<Vec<EventRow>> {
        let map = |r: &rusqlite::Row| {
            Ok(EventRow {
                ts: r.get(0)?,
                session: r.get(1)?,
                workdir: PathBuf::from(r.get::<_, String>(2)?),
                kind: r.get(3)?,
                detail: r.get(4)?,
                prompt: r.get(5)?,
            })
        };
        let sql_all = "SELECT ts, session, workdir, kind, detail, prompt FROM events ORDER BY ts DESC, id DESC LIMIT ?1";
        let sql_wd = "SELECT ts, session, workdir, kind, detail, prompt FROM events WHERE workdir = ?2 ORDER BY ts DESC, id DESC LIMIT ?1";
        let out = match workdir {
            None => {
                let mut st = self.conn.prepare(sql_all)?;
                let rows = st.query_map(params![limit as i64], map)?;
                rows.collect::<std::result::Result<Vec<_>, _>>()?
            }
            Some(w) => {
                let mut st = self.conn.prepare(sql_wd)?;
                let rows = st.query_map(params![limit as i64, w.to_string_lossy()], map)?;
                rows.collect::<std::result::Result<Vec<_>, _>>()?
            }
        };
        Ok(out)
    }

    /// 清掉不会再有人读的旧记录(保留期见 [`KEEP_EVENTS_DAYS`] 等)。以前没有任何地方清,
    /// 每个 hook 事件一行,库只增不减。删得多时顺手 `VACUUM` 把文件缩回去。
    /// 由 [`crate::memory::prune`] 调(一天最多一次:hook 每轮结束、界面启动后和之后每隔几小时都会去问)。
    pub fn prune_old(&self, now: i64) -> Result<PruneStats> {
        let day = 86_400;
        let mut st = PruneStats {
            events: self.conn.execute("DELETE FROM events WHERE ts < ?1", params![now - KEEP_EVENTS_DAYS * day])?,
            edits: self.conn.execute("DELETE FROM edits WHERE ts < ?1", params![now - KEEP_EDITS_DAYS * day])?,
            // 带分身 id 的「问」不删:⌘Y 历史靠它把分身会话藏起来、分身靠它被拦住不能再问别人
            links: self.conn.execute(
                "DELETE FROM links WHERE ts < ?1 AND fork_session = ''",
                params![now - KEEP_LINKS_DAYS * day],
            )?,
            tasks: 0,
            vacuumed: false,
        };
        // 任务:90 天没动静的(做完的、没人再管的)连同时间线一起删。活着的任务每轮都会更新 updated
        let cutoff = now - KEEP_TASKS_DAYS * day;
        self.conn.execute("DELETE FROM task_events WHERE task_id IN (SELECT id FROM tasks WHERE updated < ?1)", params![cutoff])?;
        st.tasks = self.conn.execute("DELETE FROM tasks WHERE updated < ?1", params![cutoff])?;
        // 任务已经不在的孤儿事件(老版本 / 手工删)
        self.conn.execute("DELETE FROM task_events WHERE ts < ?1 AND task_id NOT IN (SELECT id FROM tasks)", params![cutoff])?;
        // 空页超过两成才缩:VACUUM 要整库重写、拿写锁(hook 的写入会等它,busy_timeout 2 秒;
        // 40MB 的库实测 0.3 秒),不值得每天都做。平时每天只删掉一天的量,空页会被新写入复用,
        // 实际只有第一次清(攒了几个月的)和停用很久之后才会缩
        let pages: i64 = self.conn.pragma_query_value(None, "page_count", |r| r.get(0))?;
        let free: i64 = self.conn.pragma_query_value(None, "freelist_count", |r| r.get(0))?;
        if free > 256 && free * 5 > pages {
            self.conn.execute_batch("VACUUM")?;
            st.vacuumed = true;
        }
        Ok(st)
    }

    /// 记一次改文件。`path` 是相对 `workdir` 的路径。
    pub fn record_edit(&self, ts: i64, session: &str, workdir: &Path, path: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO edits (ts, session, workdir, path) VALUES (?1, ?2, ?3, ?4)",
            params![ts, session, workdir.to_string_lossy(), path],
        )?;
        Ok(())
    }

    /// 这个会话 `before` 之前最后一次改这个文件的时间。
    pub fn last_edit_by(&self, session: &str, workdir: &Path, path: &str, before: i64) -> Result<Option<i64>> {
        Ok(self.conn.query_row(
            "SELECT MAX(ts) FROM edits WHERE session = ?1 AND workdir = ?2 AND path = ?3 AND ts < ?4",
            params![session, workdir.to_string_lossy(), path, before],
            |r| r.get(0),
        )?)
    }

    /// `since` 之后,同一个 worktree 里**别的会话**改过这个文件的:每个会话最近一次,新的在前。
    pub fn recent_edits_by_others(&self, workdir: &Path, path: &str, own_session: &str, since: i64) -> Result<Vec<(String, i64)>> {
        let mut st = self.conn.prepare(
            "SELECT session, MAX(ts) FROM edits
             WHERE workdir = ?1 AND path = ?2 AND session != ?3 AND ts >= ?4
             GROUP BY session ORDER BY MAX(ts) DESC",
        )?;
        let rows = st.query_map(params![workdir.to_string_lossy(), path, own_session, since], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 这个会话 `since` 之后改过的文件(去重,新的在前)。
    pub fn files_edited_by(&self, session: &str, workdir: &Path, since: i64) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT path FROM edits WHERE session = ?1 AND workdir = ?2 AND ts >= ?3
             GROUP BY path ORDER BY MAX(ts) DESC",
        )?;
        let rows = st.query_map(params![session, workdir.to_string_lossy(), since], |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 这个 worktree 里 `since` 之后谁改过什么:(会话, 文件, 最近一次),新的在前。
    pub fn recent_edits(&self, workdir: &Path, since: i64) -> Result<Vec<(String, String, i64)>> {
        let mut st = self.conn.prepare(
            "SELECT session, path, MAX(ts) FROM edits WHERE workdir = ?1 AND ts >= ?2
             GROUP BY session, path ORDER BY MAX(ts) DESC",
        )?;
        let rows = st.query_map(params![workdir.to_string_lossy(), since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    // ── 往来(调用链)─────────────────────────────────────────────

    /// 给 `to` 的、还没送到的话(旧的在前)。
    pub fn pending_tells(&self, to_session: &str) -> Result<Vec<Link>> {
        let mut st = self.conn.prepare(&format!(
            "{LINK_COLS} WHERE action = 'tell' AND status = 'pending' AND to_session = ?1 ORDER BY ts, id"
        ))?;
        let rows = st.query_map(params![to_session], map_link)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 删掉 `from` 给 `to`、还没送到的「这一轮做完了」通知 —— 新的一条会替掉它们。对方空闲时一条都收不到,
    /// 不删的话 `from` 每做完一轮就叠一条,对方下次说话时一口气收到好几条一样的。
    pub fn drop_pending_turn_done(&self, from: &str, to: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM links WHERE action = 'tell' AND status = 'pending' AND from_session = ?1 AND to_session = ?2
             AND (question LIKE ?3 OR question LIKE ?4)",
            params![
                from,
                to,
                format!("{} 我这一轮做完了%", crate::guard::AUTO_PREFIX),
                format!("{} I've finished this turn%", crate::guard::AUTO_PREFIX_EN)
            ],
        )?;
        Ok(())
    }

    /// `since` 之后和这个会话互相留过话的会话(不含 gtree 代发的自动通知)。
    pub fn tell_peers(&self, session: &str, since: i64) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT CASE WHEN from_session = ?1 THEN to_session ELSE from_session END
             FROM links WHERE action = 'tell' AND ts >= ?2 AND (from_session = ?1 OR to_session = ?1)
             AND question NOT LIKE ?3 AND question NOT LIKE ?4",
        )?;
        // 自动通知按发出时的语言写,中英两种开头都要排除
        let auto = format!("{}%", crate::guard::AUTO_PREFIX);
        let auto_en = format!("{}%", crate::guard::AUTO_PREFIX_EN);
        let rows = st.query_map(params![session, since, auto, auto_en], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).filter(|s| !s.is_empty() && s != session).collect())
    }

    /// 记一条往来的开始,返回 id;结果出来后用 [`Ledger::finish_link`] 补上。
    pub fn start_link(&self, action: LinkAction, status: LinkStatus, l: &NewLink) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO links (ts, from_session, from_workdir, action, to_session, to_workdir, question, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                now_secs(),
                l.from_session,
                l.from_workdir.to_string_lossy(),
                action.as_str(),
                l.to_session,
                l.to_workdir.to_string_lossy(),
                l.question,
                status.as_str()
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn finish_link(
        &self,
        id: i64,
        status: LinkStatus,
        answer: &str,
        duration_ms: i64,
        cost_usd: f64,
        fork_session: &str,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE links SET status = ?2, answer = ?3, duration_ms = ?4, cost_usd = ?5, fork_session = ?6 WHERE id = ?1",
            params![id, status.as_str(), answer, duration_ms, cost_usd, fork_session],
        )?;
        Ok(())
    }

    /// 只在这条还是「进行中」时收尾,返回是不是这次收的。两个进程都可能去收同一条委派(发起方在等、
    /// 被委派方做完时的自动通知),谁改成功谁去通知,不会重复。
    pub fn finish_running_link(&self, id: i64, status: LinkStatus, answer: &str, duration_ms: i64) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE links SET status = ?2, answer = ?3, duration_ms = ?4 WHERE id = ?1 AND status = 'running'",
            params![id, status.as_str(), answer, duration_ms],
        )?;
        Ok(n > 0)
    }

    pub fn set_link_status(&self, id: i64, status: LinkStatus) -> Result<()> {
        self.conn
            .execute("UPDATE links SET status = ?2 WHERE id = ?1", params![id, status.as_str()])?;
        Ok(())
    }

    pub fn link(&self, id: i64) -> Result<Option<Link>> {
        Ok(self
            .conn
            .query_row(&format!("{LINK_COLS} WHERE id = ?1"), params![id], map_link)
            .optional()?)
    }

    /// 最近的往来,新的在前。
    pub fn recent_links(&self, limit: usize) -> Result<Vec<Link>> {
        let mut st = self.conn.prepare(&format!("{LINK_COLS} ORDER BY ts DESC, id DESC LIMIT ?1"))?;
        let rows = st.query_map(params![limit as i64], map_link)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 这个会话是不是「问」分叉出来的分身 —— 分身不能再去问别人(防套娃),
    /// 历史对话列表里也藏起来。
    pub fn is_fork(&self, session: &str) -> Result<bool> {
        if session.is_empty() {
            return Ok(false);
        }
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM links WHERE fork_session = ?1",
            params![session],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// 全部分身会话 id。
    pub fn fork_sessions(&self) -> Result<std::collections::HashSet<String>> {
        let mut st = self.conn.prepare("SELECT fork_session FROM links WHERE fork_session != ''")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    // ── 记忆:每一轮 ─────────────────────────────────────────────

    pub fn record_turn(&self, t: &crate::memory::Turn) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO turns (ts, session, workdir, branch, head, prompt, summary, checkpoint, files, task)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
                     COALESCE((SELECT task_id FROM task_events WHERE session = ?2 AND session != '' ORDER BY id DESC LIMIT 1), 0))",
            params![
                t.ts,
                t.session,
                t.workdir.to_string_lossy(),
                t.branch,
                t.head,
                t.prompt,
                t.summary,
                t.checkpoint,
                serde_json::to_string(&t.files).unwrap_or_else(|_| "[]".into())
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        // 这一轮属于某个任务:时间线上记一条 turn,任务的更新时间跟着动
        if let Some(task) = self.task_of_session(&t.session)? {
            let gist = gtree_core::task::clip_bytes(&t.summary.split_whitespace().collect::<Vec<_>>().join(" "), 300);
            let agent: String = self
                .conn
                .query_row(
                    "SELECT agent FROM task_events WHERE session = ?1 AND kind IN ('start', 'resume', 'interrupt', 'assist') ORDER BY id DESC LIMIT 1",
                    params![t.session],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or_default();
            self.add_task_event(task, t.ts, gtree_core::task::EventKind::Turn, &agent, &t.session, &gist, &t.checkpoint)?;
        }
        Ok(id)
    }

    /// 某个 worktree 最近的轮次,新的在前。
    pub fn turns_for_workdir(&self, workdir: &Path, limit: usize) -> Result<Vec<crate::memory::Turn>> {
        let mut st = self.conn.prepare(&format!("{TURN_COLS} WHERE workdir = ?1 ORDER BY ts DESC, id DESC LIMIT ?2"))?;
        let rows = st.query_map(params![workdir.to_string_lossy(), limit as i64], map_turn)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 某个 worktree 的轮次签名(最大 id + 条数):界面轮询用,没变就不重读。
    pub fn turns_signature(&self, workdir: &Path) -> Result<(i64, i64)> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(id),0), COUNT(*) FROM turns WHERE workdir = ?1",
            params![workdir.to_string_lossy()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// 某个会话的全部轮次,时间正序。
    pub fn turns_for_session(&self, session: &str) -> Result<Vec<crate::memory::Turn>> {
        let mut st = self.conn.prepare(&format!("{TURN_COLS} WHERE session = ?1 ORDER BY ts, id"))?;
        let rows = st.query_map(params![session], map_turn)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 提问或回复里包含全部关键词(已转小写)的轮次,新的在前。数据量是「人一天能问的问题数」级别,
    /// LIKE 足够快;而且 FTS5 的默认分词不切中文,搜「刷新」找不到「token刷新逻辑」。
    pub fn search_turns(&self, words: &[String], limit: usize) -> Result<Vec<crate::memory::Turn>> {
        let mut sql = format!("{TURN_COLS} WHERE 1=1");
        let mut args: Vec<String> = Vec::new();
        for w in words {
            args.push(format!("%{}%", w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")));
            let n = args.len();
            sql.push_str(&format!(" AND (lower(prompt) LIKE ?{n} ESCAPE '\\' OR lower(summary) LIKE ?{n} ESCAPE '\\')"));
        }
        sql.push_str(&format!(" ORDER BY ts DESC, id DESC LIMIT {}", limit.max(1)));
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(args.iter()), map_turn)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 超过 `keep_days` 天的轮次删掉,返回它们涉及的 (worktree, 会话) —— 调用方据此删检查点 ref。
    pub fn prune_turns(&self, keep_days: i64) -> Result<Vec<(PathBuf, String)>> {
        let cutoff = now_secs() - keep_days * 86_400;
        // 只删「整个会话都过期」的:还在继续的会话,早期轮次留着才接得上
        let mut st = self.conn.prepare(
            "SELECT workdir, session FROM turns GROUP BY workdir, session HAVING MAX(ts) < ?1",
        )?;
        let old: Vec<(PathBuf, String)> = st
            .query_map(params![cutoff], |r| Ok((PathBuf::from(r.get::<_, String>(0)?), r.get::<_, String>(1)?)))?
            .collect::<std::result::Result<_, _>>()?;
        for (_, session) in &old {
            self.conn.execute("DELETE FROM turns WHERE session = ?1", params![session])?;
        }
        Ok(old)
    }

    /// 账本内容的粗签名(往来, 依赖, 轮次):GUI 轮询用它判断要不要重读。
    /// 每一项都不随表大小变慢:往来看触发器维护的修订号(见 `migrate` 第 4 版),轮次看 `MAX(id)`(rowid),依赖表很小。
    pub fn signature(&self) -> Result<(i64, i64, i64)> {
        let links: i64 = self.conn.query_row("SELECT val FROM meta WHERE key = 'links_rev'", [], |r| r.get(0))?;
        let deps: i64 = self.conn.query_row("SELECT COUNT(*) FROM deps", [], |r| r.get(0))?;
        let turns: i64 = self.conn.query_row("SELECT COALESCE(MAX(id),0) FROM turns", [], |r| r.get(0))?;
        Ok((links, deps, turns))
    }

    /// 测试里直接跑 SQL(批量造数据时包事务)。
    #[cfg(test)]
    pub(crate) fn conn_for_test(&self) -> &Connection {
        &self.conn
    }

    // ── 任务(交接)─────────────────────────────────────────────────

    /// 任务表的修订号(触发器维护,同 `links_rev`):界面问「任务变了没」只读这一行,不随表大小变慢。
    pub fn tasks_rev(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT val FROM meta WHERE key = 'tasks_rev'", [], |r| r.get(0))?)
    }

    /// 新建任务,`session` 非空时同时记一条 start(会话从此属于它)。返回 id。
    pub fn create_task(&self, workdir: &Path, goal: &str, agent: &str, session: &str, transcript: &str, now: i64) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO tasks (workdir, goal, status, owner_agent, owner_session, created, updated, transcript)
             VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?5, ?6)",
            params![workdir.to_string_lossy(), goal, agent, session, now, transcript],
        )?;
        let id = self.conn.last_insert_rowid();
        if !session.is_empty() {
            self.add_task_event(id, now, gtree_core::task::EventKind::Start, agent, session, "", "")?;
        }
        Ok(id)
    }

    pub fn task(&self, id: i64) -> Result<Option<gtree_core::task::Task>> {
        Ok(self.conn.query_row(&format!("{TASK_COLS} WHERE id = ?1"), params![id], map_task).optional()?)
    }

    /// 会话属于哪个任务:它在时间线上最近出现的那个(走 `task_events_session` 索引,O(log n))。
    pub fn task_of_session(&self, session: &str) -> Result<Option<i64>> {
        if session.is_empty() {
            return Ok(None);
        }
        Ok(self
            .conn
            .query_row("SELECT task_id FROM task_events WHERE session = ?1 ORDER BY id DESC LIMIT 1", params![session], |r| r.get(0))
            .optional()?)
    }

    /// 这条线上最近动过的任务(`gtree handoff` 在没有会话可认时按目录推断)。
    pub fn latest_task_for_workdir(&self, workdir: &Path) -> Result<Option<gtree_core::task::Task>> {
        Ok(self
            .conn
            .query_row(
                &format!("{TASK_COLS} WHERE workdir = ?1 AND status != 'done' ORDER BY updated DESC, id DESC LIMIT 1"),
                params![workdir.to_string_lossy()],
                map_task,
            )
            .optional()?)
    }

    /// 最近动过的任务(不论哪条线),新的在前。
    pub fn recent_tasks(&self, limit: usize) -> Result<Vec<gtree_core::task::Task>> {
        let mut st = self.conn.prepare(&format!("{TASK_COLS} ORDER BY updated DESC, id DESC LIMIT ?1"))?;
        let rows = st.query_map(params![limit as i64], map_task)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 记一条时间线,顺手把任务的更新时间往前推。
    #[allow(clippy::too_many_arguments)]
    pub fn add_task_event(
        &self,
        task: i64,
        ts: i64,
        kind: gtree_core::task::EventKind,
        agent: &str,
        session: &str,
        detail: &str,
        checkpoint: &str,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO task_events (task_id, ts, kind, agent, session, detail, checkpoint) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![task, ts, kind.as_str(), agent, session, detail, checkpoint],
        )?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute("UPDATE tasks SET updated = MAX(updated, ?2) WHERE id = ?1", params![task, ts])?;
        Ok(id)
    }

    /// 会话挂到任务上(交接开出来的、`GTREE_TASK` 指定的),它成为现在做这件事的人。
    pub fn attach_session(&self, task: i64, agent: &str, session: &str, transcript: &str, now: i64) -> Result<()> {
        self.add_task_event(task, now, gtree_core::task::EventKind::Start, agent, session, "", "")?;
        self.set_task_owner(task, agent, session, transcript)
    }

    /// 委派的帮手挂到任务上(带 `GTREE_TASK_ROLE=assist` 起的会话):记一条 assist(detail = 它所在的 worktree),
    /// **不**改「现在谁在做」—— 原 agent 还在做,帮手只是帮忙。
    pub fn attach_helper(&self, task: i64, agent: &str, session: &str, workdir: &Path, now: i64) -> Result<()> {
        self.add_task_event(task, now, gtree_core::task::EventKind::Assist, agent, session, &workdir.to_string_lossy(), "")?;
        Ok(())
    }

    /// 这个会话在这个任务里是不是帮手(走 `task_events_session` 索引)。
    pub fn is_helper(&self, task: i64, session: &str) -> Result<bool> {
        if session.is_empty() {
            return Ok(false);
        }
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM task_events WHERE session = ?1 AND task_id = ?2 AND kind = 'assist' LIMIT 1",
                params![session, task],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// 任务的帮手 (agent, 会话, worktree),按挂上来的先后。
    pub fn task_helpers(&self, task: i64) -> Result<Vec<(String, String, PathBuf)>> {
        let mut st = self.conn.prepare(
            "SELECT agent, session, detail, MIN(id) AS first FROM task_events WHERE task_id = ?1 AND kind = 'assist' AND session != ''
             GROUP BY session ORDER BY first",
        )?;
        let rows = st.query_map(params![task], |r| Ok((r.get(0)?, r.get(1)?, PathBuf::from(r.get::<_, String>(2)?))))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 发起方委派了一个帮手(用户批准、标签开出来之后):时间线记一条 delegate。
    /// `from_session` 是发起的会话,`to_agent` / `to_workdir` 是帮手,`what` 是交给它的事(截到 300 字节)。
    pub fn task_delegated(&self, task: i64, from_session: &str, to_agent: &str, to_workdir: &Path, what: &str, now: i64) -> Result<()> {
        let what = gtree_core::task::clip_bytes(&what.split_whitespace().collect::<Vec<_>>().join(" "), 300);
        let detail = format!("{}: {what}", to_workdir.display());
        self.add_task_event(task, now, gtree_core::task::EventKind::Delegate, to_agent, from_session, &detail, "")?;
        Ok(())
    }

    /// 现在谁在做(谁最近在这个任务里说过话 / 刚接手)。`transcript` 为空时不改原来的。
    pub fn set_task_owner(&self, task: i64, agent: &str, session: &str, transcript: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET owner_agent = ?2, owner_session = ?3,
                    transcript = CASE WHEN ?4 = '' THEN transcript ELSE ?4 END
             WHERE id = ?1 AND (owner_agent != ?2 OR owner_session != ?3 OR (?4 != '' AND transcript != ?4))",
            params![task, agent, session, transcript],
        )?;
        Ok(())
    }

    /// 被迫停下:任务标成 interrupted(带原因、几点恢复),时间线记一条。
    pub fn task_interrupted(&self, task: i64, agent: &str, session: &str, i: &gtree_core::Interruption) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET status = 'interrupted', interrupt_kind = ?2, resume_at = ?3 WHERE id = ?1",
            params![task, gtree_core::task::interrupt_kind_str(i.kind), i.resets_at.unwrap_or(0)],
        )?;
        self.add_task_event(task, i.at, gtree_core::task::EventKind::Interrupt, agent, session, &i.message, "")?;
        Ok(())
    }

    /// 停下之后又接着做了(用户又说话):清掉中断,时间线记一条 resume。没停着的什么都不做。
    pub fn task_resumed(&self, task: i64, agent: &str, session: &str, now: i64) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE tasks SET status = 'active', interrupt_kind = '', resume_at = 0 WHERE id = ?1 AND status = 'interrupted'",
            params![task],
        )?;
        if n > 0 {
            self.add_task_event(task, now, gtree_core::task::EventKind::Resume, agent, session, "", "")?;
        }
        Ok(n > 0)
    }

    /// 交给了 `to_agent`:时间线记一条 handoff(`from_session` 是交出去的那个会话),任务的人换成接手方 ——
    /// 新会话还没起来,会话 id 先空着,等它的 SessionStart 带着 `GTREE_TASK` 来补。中断标记清掉(换了人就不是「停着」了)。
    pub fn task_handed_off(&self, task: i64, to_agent: &str, from_session: &str, note: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET owner_agent = ?2, owner_session = '', status = 'active', interrupt_kind = '', resume_at = 0 WHERE id = ?1",
            params![task, to_agent],
        )?;
        self.add_task_event(task, now, gtree_core::task::EventKind::Handoff, to_agent, from_session, note, "")?;
        Ok(())
    }

    /// 时间线一页,新的在前:`before` 是上一页最后一条的 id(0 = 从最新开始),最多 `limit` 条。
    pub fn task_events(&self, task: i64, before: i64, limit: usize) -> Result<Vec<gtree_core::task::TaskEvent>> {
        let before = if before <= 0 { i64::MAX } else { before };
        let mut st = self.conn.prepare(&format!("{TASK_EVENT_COLS} WHERE task_id = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3"))?;
        let rows = st.query_map(params![task, before, limit as i64], map_task_event)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 任务的时间线一共几条。
    pub fn task_event_count(&self, task: i64) -> Result<i64> {
        Ok(self.conn.query_row("SELECT COUNT(*) FROM task_events WHERE task_id = ?1", params![task], |r| r.get(0))?)
    }

    /// 参与过这个任务的会话 (agent, 会话),按第一次出现的顺序。
    pub fn task_sessions(&self, task: i64) -> Result<Vec<(String, String)>> {
        let mut st = self.conn.prepare(
            "SELECT agent, session, MIN(id) AS first FROM task_events WHERE task_id = ?1 AND session != '' AND kind IN ('start', 'resume')
             GROUP BY session ORDER BY first",
        )?;
        let rows = st.query_map(params![task], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 任务的轮次,新的在前,最多 `limit` 条;外加一共几轮。
    pub fn task_turns(&self, task: i64, limit: usize) -> Result<(Vec<crate::memory::Turn>, i64)> {
        let mut st = self.conn.prepare(&format!("{TURN_COLS} WHERE task = ?1 ORDER BY id DESC LIMIT ?2"))?;
        let rows = st.query_map(params![task, limit as i64], map_turn)?;
        let v: Vec<_> = rows.collect::<std::result::Result<_, _>>()?;
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM turns WHERE task = ?1", params![task], |r| r.get(0))?;
        Ok((v, n))
    }

    /// 任务最近一个检查点。
    pub fn task_checkpoint(&self, task: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT checkpoint FROM turns WHERE task = ?1 AND checkpoint != '' ORDER BY id DESC LIMIT 1",
                params![task],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// 这几个会话的真人提问(UserPromptSubmit 时存的原文),时间正序,最多 `limit` 条(取最新的)。
    pub fn prompts_of_sessions(&self, sessions: &[String], limit: usize) -> Result<Vec<String>> {
        if sessions.is_empty() {
            return Ok(vec![]);
        }
        let marks = (1..=sessions.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT prompt FROM events WHERE session IN ({marks}) AND kind = 'UserPromptSubmit' AND prompt != ''
             ORDER BY ts DESC, id DESC LIMIT {}",
            limit.max(1)
        );
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(sessions.iter()), |r| r.get::<_, String>(0))?;
        let mut v: Vec<String> = rows.collect::<std::result::Result<_, _>>()?;
        v.reverse();
        Ok(v)
    }

    /// 每个 worktree 最近的一轮(`since` 之后的)。协作视图的 agent 卡片用它显示「上一轮做到哪」。
    pub fn latest_turns(&self, since: i64) -> Result<Vec<crate::memory::Turn>> {
        let mut st = self.conn.prepare(&format!(
            "{TURN_COLS} WHERE id IN (SELECT MAX(id) FROM turns WHERE ts >= ?1 GROUP BY workdir) ORDER BY ts DESC"
        ))?;
        let rows = st.query_map(params![since], map_turn)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

const TASK_COLS: &str = "SELECT id, workdir, goal, status, owner_agent, owner_session, created, updated, interrupt_kind, resume_at, transcript FROM tasks";

fn map_task(r: &rusqlite::Row) -> rusqlite::Result<gtree_core::task::Task> {
    Ok(gtree_core::task::Task {
        id: r.get(0)?,
        workdir: PathBuf::from(r.get::<_, String>(1)?),
        goal: r.get(2)?,
        status: gtree_core::task::TaskStatus::parse(&r.get::<_, String>(3)?),
        owner_agent: r.get(4)?,
        owner_session: r.get(5)?,
        created: r.get(6)?,
        updated: r.get(7)?,
        interrupt_kind: gtree_core::task::parse_interrupt_kind(&r.get::<_, String>(8)?),
        resume_at: r.get(9)?,
        transcript: r.get(10)?,
    })
}

const TASK_EVENT_COLS: &str = "SELECT id, task_id, ts, kind, agent, session, detail, checkpoint FROM task_events";

fn map_task_event(r: &rusqlite::Row) -> rusqlite::Result<gtree_core::task::TaskEvent> {
    Ok(gtree_core::task::TaskEvent {
        id: r.get(0)?,
        task_id: r.get(1)?,
        ts: r.get(2)?,
        kind: gtree_core::task::EventKind::parse(&r.get::<_, String>(3)?),
        agent: r.get(4)?,
        session: r.get(5)?,
        detail: r.get(6)?,
        checkpoint: r.get(7)?,
    })
}

const TURN_COLS: &str = "SELECT id, ts, session, workdir, branch, head, prompt, summary, checkpoint, files FROM turns";

fn map_turn(r: &rusqlite::Row) -> rusqlite::Result<crate::memory::Turn> {
    Ok(crate::memory::Turn {
        id: r.get(0)?,
        ts: r.get(1)?,
        session: r.get(2)?,
        workdir: PathBuf::from(r.get::<_, String>(3)?),
        branch: r.get(4)?,
        head: r.get(5)?,
        prompt: r.get(6)?,
        summary: r.get(7)?,
        checkpoint: r.get(8)?,
        files: serde_json::from_str(&r.get::<_, String>(9)?).unwrap_or_default(),
    })
}

const LINK_COLS: &str = "SELECT id, ts, from_session, from_workdir, action, to_session, to_workdir, question, answer, status, duration_ms, cost_usd, fork_session FROM links";

fn map_link(r: &rusqlite::Row) -> rusqlite::Result<Link> {
    Ok(Link {
        id: r.get(0)?,
        ts: r.get(1)?,
        from_session: r.get(2)?,
        from_workdir: PathBuf::from(r.get::<_, String>(3)?),
        action: LinkAction::parse(&r.get::<_, String>(4)?),
        to_session: r.get(5)?,
        to_workdir: PathBuf::from(r.get::<_, String>(6)?),
        question: r.get(7)?,
        answer: r.get(8)?,
        status: LinkStatus::parse(&r.get::<_, String>(9)?),
        duration_ms: r.get(10)?,
        cost_usd: r.get(11)?,
        fork_session: r.get(12)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(tag: &str) -> (Ledger, PathBuf) {
        let dir = std::env::temp_dir().join(format!("gtree-ledger-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("gtree.db");
        (Ledger::open(&path).unwrap(), dir)
    }

    #[test]
    fn edits_by_other_sessions_in_same_worktree() {
        let (l, dir) = temp_db("edits");
        let wt = Path::new("/w/app");
        l.record_edit(100, "a", wt, "src/x.rs").unwrap();
        l.record_edit(200, "a", wt, "src/x.rs").unwrap();
        l.record_edit(150, "b", wt, "src/x.rs").unwrap();
        l.record_edit(300, "me", wt, "src/x.rs").unwrap();
        l.record_edit(300, "c", wt, "src/y.rs").unwrap();
        l.record_edit(300, "d", Path::new("/w/app-2"), "src/x.rs").unwrap();
        // 别的会话、同一个文件、同一个 worktree;每个会话只取最近一次;太早的不算
        assert_eq!(l.recent_edits_by_others(wt, "src/x.rs", "me", 120).unwrap(), vec![("a".to_string(), 200), ("b".to_string(), 150)]);
        assert_eq!(l.recent_edits_by_others(wt, "src/x.rs", "me", 160).unwrap(), vec![("a".to_string(), 200)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn projects_upsert_is_idempotent() {
        let (l, dir) = temp_db("proj");
        let a = l.upsert_project(Path::new("/w/backend")).unwrap();
        let b = l.upsert_project(Path::new("/w/backend")).unwrap();
        assert_eq!(a, b);
        l.upsert_project(Path::new("/w/website")).unwrap();
        let ps = l.projects().unwrap();
        assert_eq!(ps.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["backend", "website"]);
        l.remove_project(Path::new("/w/backend")).unwrap();
        assert_eq!(l.projects().unwrap().len(), 1);
        assert!(l.upsert_project(Path::new("/")).is_err(), "根目录不能当项目");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rename_project_and_reset() {
        let (l, dir) = temp_db("rename");
        l.upsert_project(Path::new("/w/backend")).unwrap();
        l.rename_project(Path::new("/w/backend"), "  后端 API ").unwrap();
        assert_eq!(l.project_name(Path::new("/w/backend")).as_deref(), Some("后端 API"));
        // 再登记一次不会把名字盖回去
        l.upsert_project(Path::new("/w/backend")).unwrap();
        assert_eq!(l.projects().unwrap()[0].name, "后端 API");
        // 清空 = 恢复文件夹名
        l.rename_project(Path::new("/w/backend"), "").unwrap();
        assert_eq!(l.project_name(Path::new("/w/backend")).as_deref(), Some("backend"));
        assert!(l.project_name(Path::new("/w/none")).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn linked_worktree_registers_as_main_repo() {
        let (l, dir) = temp_db("linked");
        let main = dir.join("repo");
        let wt = dir.join("repo-feat");
        std::fs::create_dir_all(&main).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(args)
                .current_dir(&main)
                .env("GIT_AUTHOR_DATE", "@1000 +0000")
                .env("GIT_COMMITTER_DATE", "@1000 +0000")
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
        git(&["worktree", "add", "-q", wt.to_str().unwrap()]);
        // 从 worktree 登记 = 登记主仓库
        let a = l.upsert_project(&wt).unwrap();
        let b = l.upsert_project(&main).unwrap();
        assert_eq!(a, b);
        // 以前直接存进去的 worktree 条目,读的时候挡掉
        l.conn.execute("INSERT INTO projects (root, name, added_at) VALUES (?1, 'repo-feat', 0)", params![wt.to_string_lossy()]).unwrap();
        assert_eq!(l.projects().unwrap().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["repo"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_deps_replace_keeps_manual() {
        let (mut l, dir) = temp_db("deps");
        let e = |f: &str, t: &str, k, v: &str| DepEdge { from: f.into(), to: t.into(), kind: k, via: v.into() };
        l.add_manual_dep(Path::new("/w/web"), Path::new("/w/api"), "调用登录接口").unwrap();
        l.replace_auto_deps(&[e("/w/app", "/w/core", DepKind::Auto, "Cargo path 依赖 core")]).unwrap();
        l.replace_auto_deps(&[e("/w/app", "/w/lib", DepKind::Auto, "npm 依赖 lib")]).unwrap();
        let deps = l.deps().unwrap();
        assert_eq!(deps.len(), 2);
        assert!(deps.iter().any(|d| d.kind == DepKind::Manual && d.via == "调用登录接口"));
        assert!(deps.iter().any(|d| d.to == Path::new("/w/lib")));
        assert!(!deps.iter().any(|d| d.to == Path::new("/w/core")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn links_roundtrip_and_forks() {
        let (l, dir) = temp_db("links");
        let id = l
            .start_link(
                LinkAction::Ask,
                LinkStatus::Running,
                &NewLink { from_session: "a".into(), to_session: "b".into(), question: "怎么刷新 token".into(), ..Default::default() },
            )
            .unwrap();
        assert!(!l.is_fork("f1").unwrap());
        l.finish_link(id, LinkStatus::Done, "放在 refresh()", 1200, 0.01, "f1").unwrap();
        let got = l.link(id).unwrap().unwrap();
        assert_eq!(got.status, LinkStatus::Done);
        assert_eq!(got.answer, "放在 refresh()");
        assert!(l.is_fork("f1").unwrap());
        assert!(l.fork_sessions().unwrap().contains("f1"));
        assert_eq!(l.recent_links(10).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn turns_record_search_and_prune() {
        let (l, dir) = temp_db("turns");
        let t = |ts: i64, session: &str, prompt: &str, summary: &str| crate::memory::Turn {
            id: 0,
            ts,
            session: session.into(),
            workdir: "/w/a".into(),
            branch: "main".into(),
            head: "h".into(),
            prompt: prompt.into(),
            summary: summary.into(),
            checkpoint: String::new(),
            files: vec!["src/auth.rs".into()],
        };
        let now = now_secs();
        l.record_turn(&t(now - 100, "s1", "把登录改成 OAuth", "改好了,token刷新逻辑在 auth.rs")).unwrap();
        l.record_turn(&t(now - 50, "s1", "补测试", "加了 3 个测试")).unwrap();
        l.record_turn(&t(now - 40 * 86_400, "old", "很久以前的 OAuth 尝试", "放弃了")).unwrap();
        // 多词 AND、中文子串、不分大小写
        let hits = l.search_turns(&["oauth".into()], 10).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(l.search_turns(&["刷新".into(), "auth.rs".into()], 10).unwrap().len(), 1);
        assert_eq!(l.search_turns(&["100%".into()], 10).unwrap().len(), 0, "通配符要转义");
        let wt = l.turns_for_workdir(Path::new("/w/a"), 10).unwrap();
        assert_eq!(wt[0].prompt, "补测试");
        assert_eq!(wt[0].files, ["src/auth.rs"]);
        // 过期的整个会话被清掉,还在用的会话不动
        let pruned = l.prune_turns(30).unwrap();
        assert_eq!(pruned, [(PathBuf::from("/w/a"), "old".to_string())]);
        assert_eq!(l.turns_for_session("s1").unwrap().len(), 2);
        assert!(l.turns_for_session("old").unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn prune_old_按保留期清理_分身记录不删() {
        let (l, dir) = temp_db("prune");
        let now = 1_000_000_000;
        let day = 86_400;
        let ev = |ts: i64, d: &str| EventRow {
            ts,
            session: "s".into(),
            workdir: "/w/a".into(),
            kind: "PreToolUse".into(),
            detail: d.into(),
            prompt: String::new(),
        };
        l.record_event(&ev(now - (KEEP_EVENTS_DAYS + 1) * day, "old")).unwrap();
        l.record_event(&ev(now - (KEEP_EVENTS_DAYS - 1) * day, "new")).unwrap();
        l.record_edit(now - (KEEP_EDITS_DAYS + 1) * day, "s", Path::new("/w/a"), "old.rs").unwrap();
        l.record_edit(now - day, "s", Path::new("/w/a"), "new.rs").unwrap();
        let link = |q: &str| NewLink {
            from_session: "a".into(),
            from_workdir: "/w/a".into(),
            to_session: "b".into(),
            to_workdir: "/w/b".into(),
            question: q.into(),
        };
        let old_tell = l.start_link(LinkAction::Tell, LinkStatus::Pending, &link("old tell")).unwrap();
        let old_ask = l.start_link(LinkAction::Ask, LinkStatus::Running, &link("old ask")).unwrap();
        l.finish_link(old_ask, LinkStatus::Done, "ans", 1, 0.0, "fork-1").unwrap();
        let fresh = l.start_link(LinkAction::Look, LinkStatus::Done, &link("fresh")).unwrap();
        let old_ts = now - (KEEP_LINKS_DAYS + 1) * day;
        l.conn.execute("UPDATE links SET ts = ?1 WHERE id IN (?2, ?3)", params![old_ts, old_tell, old_ask]).unwrap();
        l.conn.execute("UPDATE links SET ts = ?1 WHERE id = ?2", params![now - day, fresh]).unwrap();

        let st = l.prune_old(now).unwrap();
        assert_eq!((st.events, st.edits, st.links), (1, 1, 1));
        assert_eq!(l.recent_events(None, 10).unwrap().iter().map(|e| e.detail.as_str()).collect::<Vec<_>>(), ["new"]);
        assert_eq!(l.recent_edits(Path::new("/w/a"), 0).unwrap().len(), 1);
        let left: Vec<i64> = l.recent_links(10).unwrap().iter().map(|l| l.id).collect();
        assert!(left.contains(&fresh) && left.contains(&old_ask) && !left.contains(&old_tell), "{left:?}");
        assert!(l.is_fork("fork-1").unwrap(), "分身记录一直留着");
        // 再清一次:没东西可删
        assert_eq!(l.prune_old(now).unwrap(), PruneStats::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn signature_跟着往来的增改删变_不扫整表() {
        let (l, dir) = temp_db("sig");
        let s0 = l.signature().unwrap();
        let link = NewLink {
            from_session: "a".into(),
            from_workdir: "/w/a".into(),
            to_session: "b".into(),
            to_workdir: "/w/b".into(),
            question: "q".into(),
        };
        let id = l.start_link(LinkAction::Ask, LinkStatus::Running, &link).unwrap();
        let s1 = l.signature().unwrap();
        assert_ne!(s0, s1, "新增");
        l.finish_link(id, LinkStatus::Done, "answer", 1, 0.0, "").unwrap();
        let s2 = l.signature().unwrap();
        assert_ne!(s1, s2, "回答写回");
        assert_eq!(s2, l.signature().unwrap(), "没变就不变");
        l.conn.execute("DELETE FROM links WHERE id = ?1", params![id]).unwrap();
        assert_ne!(s2, l.signature().unwrap(), "删除");
        // 老库升级上来:触发器和修订号都有
        drop(l);
        let l = Ledger::open(&dir.join("gtree.db")).unwrap();
        let s3 = l.signature().unwrap();
        l.start_link(LinkAction::Tell, LinkStatus::Pending, &link).unwrap();
        assert_ne!(s3, l.signature().unwrap());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn events_by_workdir() {
        let (l, dir) = temp_db("events");
        for (i, w) in ["/w/a", "/w/b", "/w/a"].iter().enumerate() {
            l.record_event(&EventRow {
                ts: 100 + i as i64,
                session: "s".into(),
                workdir: w.into(),
                kind: "PreToolUse".into(),
                detail: format!("d{i}"),
                prompt: String::new(),
            })
            .unwrap();
        }
        let a = l.recent_events(Some(Path::new("/w/a")), 10).unwrap();
        assert_eq!(a.iter().map(|e| e.detail.as_str()).collect::<Vec<_>>(), ["d2", "d0"]);
        assert_eq!(l.recent_events(None, 2).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// 能当项目登记的目录:不能是文件系统根 `/`(实测漏进来过一条,协作图上多出一张「读不到 worktree」的卡)。
fn is_project_root(root: &Path) -> bool {
    root.parent().is_some()
}

/// `root` 是某个仓库的 linked worktree 时返回主仓库的根;主仓库、非仓库、读不到的都是 None。
/// 只有 `.git` 是文件时才去问 git,普通项目只多一次 stat(SessionStart hook 也读项目列表,要快)。
fn main_root_of_linked(root: &Path) -> Option<PathBuf> {
    if !root.join(".git").is_file() {
        return None;
    }
    let main = gtree_core::worktree::discover_workspace_root(root).ok()?;
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let main = canon(&main);
    (main != canon(root) && main.join(".git").is_dir()).then_some(main)
}
