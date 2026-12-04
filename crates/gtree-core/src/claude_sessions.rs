//! Claude Code 历史会话索引:读 `~/.claude/projects/*/<sessionId>.jsonl`,回答
//! 「这个仓库以前有过哪些 session」。
//!
//! 为什么不能按文件夹名找:Claude Code 按**启动目录**给 session 分文件夹,而
//! - 从上级目录启动、中途 `cd` 进仓库的 session 记在上级目录名下;
//! - 每个 worktree 路径不同,各有一个文件夹;
//! - 文件夹名不能反推路径(`/` 和 `.` 都编码成 `-`)。
//!
//! 所以这里扫**全部**文件夹,按每条记录自带的 `cwd` 聚合;查询时再按仓库的
//! worktree 路径过滤。解析与仓库无关,一份索引服务所有仓库,新增 worktree 也不用重扫。
//!
//! 只读:不写、不改、不删 `~/.claude/` 下任何文件。
//!
//! **Codex 的会话也在这里**(B3 第 3 期):`~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`,格式完全不同
//! (`{timestamp, type, payload}`:session_meta 给 id / cwd / 分支,turn_context 换 cwd,event_msg 的
//! user_message / agent_message 是提问和回复)。同一套「增量解析、按 cwd 聚合、查询时按 worktree 过滤」,
//! 每个文件记着自己是哪家的([`Agent`]),摘要和搜索命中都带上它。只读,不碰 `~/.codex/`。

use crate::transcript::{self, ChatEntry, ToolStatus};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// 摘要里首条提问保留的最大字符数。
const PROMPT_PREVIEW_CHARS: usize = 200;
/// 搜索结果片段:命中词之前 / 之后保留的字符数。之前只留 12 个:AI tab 左栏一行
/// 只放得下十几个汉字,前面留多了命中词会被挤出可见区
const SNIPPET_BEFORE: usize = 12;
const SNIPPET_AFTER: usize = 80;

/// 会话是哪个 agent 的。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum Agent {
    #[default]
    Claude,
    Codex,
    Antigravity,
}

/// 一个 session 中落在查询范围内的部分。
#[derive(Debug, Clone)]
pub struct SessionSummary {
    pub session_id: String,
    pub agent: Agent,
    /// jsonl 文件。全文按需再读,摘要不持有。
    pub file: PathBuf,
    /// Claude Code 生成的会话标题(取最新的一条)。
    pub title: Option<String>,
    /// 范围内的第一条真人提问(截断到 [`PROMPT_PREVIEW_CHARS`])。
    pub first_prompt: Option<String>,
    /// 范围内最早 / 最晚一条记录的时间(RFC 3339,UTC,可直接按字符串比较)。
    pub started: String,
    pub ended: String,
    /// 范围内出现过的分支(detached 时 Claude Code 记成 `HEAD`)。
    pub branches: BTreeSet<String>,
    /// 范围内出现过的工作目录。
    pub cwds: BTreeSet<PathBuf>,
    /// 范围内最后一条记录所在的工作目录(会话归到哪个 worktree 看它)。
    pub last_cwd: Option<PathBuf>,
    /// 会话是在哪个目录**开的**(不限于查询范围)。Claude Code 按开的目录存会话记录,
    /// `claude --resume <id>` 要在这个目录里跑才找得到 —— 不一定是 `last_cwd`:会话里 `cd` 到
    /// 别的 worktree 去之后,记录里的 cwd 跟着变。认不出时为 None。
    pub start_cwd: Option<PathBuf>,
    /// 无头模式(`claude -p`、SDK)跑的会话:每条记录的 `entrypoint` 都是 `sdk-*`。
    /// Claude Code 不给它们起标题,列表上标「后台」。
    pub headless: bool,
    /// 范围内的真人提问数 / 整个 session 的真人提问数。
    /// 两者不等说明这个 session 只有一部分发生在本仓库(比如从上级目录启动)。
    pub prompts: u32,
    pub total_prompts: u32,
}

/// 对话里一条消息是谁说的。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    User,
    Assistant,
}

/// 一条搜索命中:哪个 session 的哪一行、说了什么。
#[derive(Debug, Clone)]
pub struct SessionHit {
    pub session_id: String,
    pub agent: Agent,
    pub file: PathBuf,
    pub title: Option<String>,
    pub role: Role,
    pub ts: String,
    /// jsonl 里的行号(0 起)
    pub line: u32,
    /// 命中处前后的一段原文,换行压成空格;两端截断时带「…」
    pub snippet: String,
    /// 第一个搜索词在 `snippet` 里的字节范围,用于高亮
    pub highlight: std::ops::Range<usize>,
}

/// 一次 [`SessionIndex::refresh`] 做了多少事,便于观测增量是否生效。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RefreshStats {
    /// 本次读了新内容的文件数
    pub files_read: usize,
    /// 本次新解析的字节数
    pub bytes_read: u64,
    /// 文件变短(被重写)而从头重解析的文件数
    pub files_reset: usize,
    /// 已从磁盘消失而移出索引的文件数
    pub files_removed: usize,
}

/// 全部 session 的增量索引。`refresh` 做 IO,调用方应放到后台线程。
#[derive(Debug, Default)]
pub struct SessionIndex {
    projects_dir: PathBuf,
    /// `~/.codex/sessions`;None = 不收 Codex 的会话
    codex_dir: Option<PathBuf>,
    /// Antigravity 数据目录(`~/.gemini/{antigravity-cli,antigravity,antigravity-ide}`)
    antigravity_dirs: Vec<PathBuf>,
    /// Codex 的会话名(`~/.codex/session_index.jsonl` 的 thread_name),按会话 id
    codex_titles: HashMap<String, String>,
    files: HashMap<PathBuf, FileState>,
    /// 磁盘缓存(`with_cache`)。第一次 `refresh` 前先读它,之后只解析新增内容 ——
    /// 否则每次启动都要把几 GB 的记录从头解析一遍(实测 6.6GB / 2600 个文件:release 7 秒、调试版半分钟)
    cache: Option<PathBuf>,
    cache_loaded: bool,
    /// 上次写缓存之后又读到了新内容(要写回)
    cache_dirty: bool,
    cache_saved_at: Option<std::time::Instant>,
}

/// 磁盘缓存的格式版本。**改了 `ingest*` 的解析结果(字段、归类、标题规则…)就加一**,旧缓存自动作废、从头重建。
const CACHE_VERSION: u32 = 1;
/// 增量刷新后写缓存的最短间隔:每次刷新都写的话,几十 MB 反复落盘。没写的那点下次启动增量补读就是
const CACHE_SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Serialize)]
struct CacheOut<'a> {
    version: u32,
    files: Vec<(&'a PathBuf, &'a FileState)>,
}

#[derive(Deserialize)]
struct CacheIn {
    version: u32,
    files: Vec<(PathBuf, FileState)>,
}

/// 单个 jsonl 的解析进度与聚合结果。
///
/// Claude Code 只往 jsonl 末尾追加,所以「长度没变 = 没有新内容」,不必看 mtime;
/// 长度变短说明被重写过,从头再来。(同长度重写检测不到,实际不会发生。)
#[derive(Debug, Default, Serialize, Deserialize)]
struct FileState {
    /// 已解析到的字节偏移,总落在换行符之后。末尾没写完的半行留到下次。
    offset: u64,
    acc: SessionAcc,
}

/// 与仓库无关的聚合:按 cwd 分组,查询时再过滤。
#[derive(Debug, Default, Serialize, Deserialize)]
struct SessionAcc {
    agent: Agent,
    /// Codex 的会话 id(session_meta 里的);Claude 的就是文件名
    id: Option<String>,
    /// 不进列表 / 搜索的:Codex 的子 agent 会话(thread_source 不是 user)
    hidden: bool,
    /// Codex 记录里当前的工作目录 / 分支(session_meta 起头、turn_context 会换)。Claude 每行自带,不用
    cur_cwd: Option<PathBuf>,
    cur_branch: Option<String>,
    /// Codex 会话开在哪(session_meta 的 cwd)
    start_cwd: Option<PathBuf>,
    /// 见过 `entrypoint` = `sdk-*`(无头) / 别的(交互式:`cli`、IDE 插件)的记录
    saw_sdk: bool,
    saw_interactive: bool,
    title: Option<String>,
    total_prompts: u32,
    by_cwd: BTreeMap<PathBuf, CwdAcc>,
    /// 已解析的完整行数 = 下一行的行号。增量解析跨多次 refresh 累加
    lines: u32,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CwdAcc {
    started: String,
    ended: String,
    prompts: u32,
    branches: BTreeSet<String>,
    /// (提问时间, 内容)。跨目录挑「最早的提问」要用提问自己的时间。
    first_prompt: Option<(String, String)>,
    /// 对话文字(提问 + 回复),供搜索。全部 session 加起来也只有几 MB:实测原始
    /// jsonl 634MB 里对话文字 4.5MB,其余是工具输出、图片和元数据
    messages: Vec<Message>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Message {
    line: u32,
    ts: String,
    role: Role,
    /// 原文。不再另存 ASCII 小写副本:3.5 万条消息、83MB 原文,副本又是一份 83MB 常驻,
    /// 每个界面进程一份。搜索时直接在原文上做 ASCII 不区分大小写的查找(见 [`CiTerm`])
    text: String,
}

/// 一行记录里用得到的字段。`message` 留成 RawValue —— 工具输出、base64 图片
/// 都在里面,只有真人提问才值得展开。
#[derive(Deserialize)]
struct Record<'a> {
    #[serde(rename = "type", borrow, default)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    cwd: Option<Cow<'a, str>>,
    #[serde(rename = "gitBranch", borrow, default)]
    git_branch: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    timestamp: Option<Cow<'a, str>>,
    #[serde(rename = "aiTitle", default)]
    ai_title: Option<String>,
    /// 旧版本的标题记录:`{"type":"summary","summary":...}`
    #[serde(default)]
    summary: Option<String>,
    #[serde(rename = "isMeta", default)]
    is_meta: bool,
    #[serde(rename = "isSidechain", default)]
    is_sidechain: bool,
    /// 上下文压缩后 Claude Code 自己写的摘要。形式上是一条 type=user 的纯文本,
    /// 不标出来就会被当成用户提问
    #[serde(rename = "isCompactSummary", default)]
    is_compact_summary: bool,
    #[serde(borrow, default)]
    message: Option<&'a RawValue>,
    #[serde(borrow, default)]
    attachment: Option<&'a RawValue>,
    /// 怎么起的:`cli`(交互式)、`sdk-cli`(`claude -p`)、`sdk-ts` / `sdk-py`(SDK)……
    #[serde(borrow, default)]
    entrypoint: Option<Cow<'a, str>>,
}

impl SessionIndex {
    pub fn new(projects_dir: impl Into<PathBuf>) -> Self {
        Self { projects_dir: projects_dir.into(), ..Default::default() }
    }

    /// 用磁盘缓存(见 `cache` 字段)。读不出 / 版本不对 / 坏文件都当没有,从头建。
    pub fn with_cache(mut self, path: impl Into<PathBuf>) -> Self {
        self.cache = Some(path.into());
        self
    }

    fn load_cache(&mut self) {
        self.cache_loaded = true;
        let Some(path) = &self.cache else { return };
        let Ok(bytes) = std::fs::read(path) else { return };
        let Ok(c) = serde_json::from_slice::<CacheIn>(&bytes) else {
            tracing::warn!("session 索引缓存读不出,从头建: {}", path.display());
            return;
        };
        if c.version != CACHE_VERSION {
            return;
        }
        self.files.extend(c.files);
    }

    /// 写缓存:先写临时文件再改名(几个 gtree 同时写也不会写坏),0600(里面是对话原文)。
    /// 没有新内容不写;这个进程还没写过就马上写(刚从头建完),之后至少隔 `CACHE_SAVE_EVERY`,`force` 不管间隔。
    pub fn save_cache(&mut self, force: bool) {
        let Some(path) = self.cache.clone() else { return };
        let soon = self.cache_saved_at.is_some_and(|t| t.elapsed() < CACHE_SAVE_EVERY);
        if !self.cache_dirty || (!force && soon) {
            return;
        }
        let out = CacheOut { version: CACHE_VERSION, files: self.files.iter().collect() };
        let res = (|| -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = path.with_extension(format!("tmp{}", std::process::id()));
            {
                let mut opts = std::fs::OpenOptions::new();
                opts.write(true).create(true).truncate(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                let f = opts.open(&tmp)?;
                let mut w = std::io::BufWriter::new(f);
                serde_json::to_writer(&mut w, &out).map_err(std::io::Error::other)?;
                std::io::Write::flush(&mut w)?;
            }
            std::fs::rename(&tmp, &path)
        })();
        match res {
            Ok(()) => {
                self.cache_dirty = false;
                self.cache_saved_at = Some(std::time::Instant::now());
            }
            Err(e) => tracing::warn!("写 session 索引缓存失败 {}: {e}", path.display()),
        }
    }

    /// 同时收 Codex 的会话(`codex_dir` = `~/.codex/sessions`)。
    pub fn with_codex(mut self, codex_dir: impl Into<PathBuf>) -> Self {
        self.codex_dir = Some(codex_dir.into());
        self
    }

    /// 同时收 Antigravity 的会话(`dirs` = `~/.gemini/{antigravity-cli,antigravity,antigravity-ide}`)。
    pub fn with_antigravity(mut self, dirs: Vec<PathBuf>) -> Self {
        self.antigravity_dirs = dirs;
        self
    }

    /// Antigravity 存会话的默认数据目录列表。
    pub fn default_antigravity_dirs() -> Vec<PathBuf> {
        let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()).map(PathBuf::from) else {
            return Vec::new();
        };
        ["antigravity-cli", "antigravity", "antigravity-ide"]
            .into_iter()
            .map(|d| home.join(".gemini").join(d))
            .collect()
    }

    /// Codex 存会话的目录:`$CODEX_HOME/sessions`,未设置时为 `~/.codex/sessions`。
    pub fn default_codex_dir() -> Option<PathBuf> {
        let home = std::env::var_os("CODEX_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".codex")))?;
        Some(home.join("sessions"))
    }

    /// Claude Code 存放 session 的目录:`$CLAUDE_CONFIG_DIR/projects`,
    /// 未设置时为 `~/.claude/projects`。
    pub fn default_projects_dir() -> Option<PathBuf> {
        let base = match std::env::var_os("CLAUDE_CONFIG_DIR") {
            Some(d) if !d.is_empty() => PathBuf::from(d),
            _ => PathBuf::from(std::env::var_os("HOME")?).join(".claude"),
        };
        Some(base.join("projects"))
    }

    /// 磁盘缓存的默认位置:`$HOME/.gtree/session-index.json`。界面(⌘Y、协作视图共用一份索引)和
    /// `gtree mcp` / `gtree call` 这些独立进程(「问」找对方会话)读同一个文件。没有 HOME 时为 None。
    pub fn default_cache_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
        Some(PathBuf::from(home).join(".gtree").join("session-index.json"))
    }

    /// 扫描目录,只解析新增内容。目录不存在视为没有任何 session,不报错。
    pub fn refresh(&mut self) -> RefreshStats {
        if !self.cache_loaded {
            self.load_cache();
        }
        let stats = self.refresh_files();
        if stats.files_read + stats.files_reset + stats.files_removed > 0 {
            self.cache_dirty = true;
        }
        // 这里不写缓存:几十 MB 的序列化(调试版要好几秒)别挡在「刷新完才显示列表」的路上。
        // 调用方拿到结果后另找时机调 `save_cache`
        stats
    }

    fn refresh_files(&mut self) -> RefreshStats {
        let mut stats = RefreshStats::default();
        let mut present = list_session_files(&self.projects_dir);
        if let Some(dir) = &self.codex_dir {
            present.extend(list_codex_files(dir));
            self.codex_titles = read_codex_titles(dir);
        }
        // Antigravity:扫描 brain/<conv-id>/.system_generated/logs/transcript.jsonl,
        // 并从各目录的 history.jsonl 读取 conversationId / 首条提问 → workspace 映射。
        let mut agy_meta: HashMap<PathBuf, (String, Option<PathBuf>)> = HashMap::new();
        let mut agy_prompt_cwds: HashMap<String, PathBuf> = HashMap::new();
        for dir in &self.antigravity_dirs {
            let (id_cwds, prompt_cwds) = read_antigravity_history(dir);
            agy_prompt_cwds.extend(prompt_cwds);
            for (conv_id, path) in list_antigravity_files(dir) {
                let cwd = id_cwds.get(&conv_id).cloned();
                present.insert(path.clone());
                agy_meta.insert(path, (conv_id, cwd));
            }
        }
        let codex_dir = self.codex_dir.clone();

        let before = self.files.len();
        self.files.retain(|p, _| present.contains(p));
        stats.files_removed = before - self.files.len();

        for path in present {
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            let agy_info = agy_meta.get(&path);
            let agent = if agy_info.is_some() {
                Agent::Antigravity
            } else if codex_dir.as_ref().is_some_and(|d| path.starts_with(d)) {
                Agent::Codex
            } else {
                Agent::Claude
            };
            let state = self.files.entry(path.clone()).or_default();
            state.acc.agent = agent;
            let mut need_reset = meta.len() < state.offset;
            if let Some((conv_id, known_cwd)) = agy_info {
                state.acc.id = Some(conv_id.clone());
                if let Some(cwd) = known_cwd {
                    // 之前第 1 轮还没写进 history.jsonl 的 conversationId,后续补上了:重读一遍把历史归到对应仓库
                    if state.acc.cur_cwd.is_none() && state.offset > 0 {
                        need_reset = true;
                    }
                    state.acc.cur_cwd = Some(cwd.clone());
                    if state.acc.start_cwd.is_none() {
                        state.acc.start_cwd = Some(cwd.clone());
                    }
                }
            }
            if need_reset {
                // 文件变短(或 Antigravity 新拿到 workspace 映射):从头聚合
                let (saved_id, saved_cwd) = (state.acc.id.clone(), state.acc.cur_cwd.clone());
                *state = FileState::default();
                state.acc.agent = agent;
                state.acc.id = saved_id;
                state.acc.cur_cwd = saved_cwd.clone();
                state.acc.start_cwd = saved_cwd;
                stats.files_reset += 1;
            } else if meta.len() == state.offset {
                continue;
            }
            match read_from(&path, state.offset) {
                Ok(bytes) => {
                    let consumed = ingest(&mut state.acc, &bytes, &agy_prompt_cwds);
                    if consumed > 0 {
                        stats.files_read += 1;
                        stats.bytes_read += consumed as u64;
                    }
                    state.offset += consumed as u64;
                }
                Err(e) => tracing::warn!("读取 session 记录失败 {}: {e}", path.display()),
            }
        }
        stats
    }

    /// 在 `roots`(通常是仓库全部 worktree 的路径)之下发生过的 session,
    /// 按最近活动倒序。每个 session 只统计落在 `roots` 内的那部分。
    /// 在 `roots` 之下的对话里搜索,最近的在前,最多 `limit` 条。
    ///
    /// 按空白拆词,**每个词都出现**才算命中(「diff 上下文」要两个都有);ASCII 不区分
    /// 大小写。每条消息最多一条命中,片段围绕第一个词截取。
    pub fn search(&self, roots: &[PathBuf], query: &str, limit: usize) -> Vec<SessionHit> {
        let terms: Vec<CiTerm> = query.split_whitespace().filter_map(CiTerm::new).collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let roots = expand_roots(roots);
        let mut hits = Vec::new();
        for (file, st) in &self.files {
            let acc = &st.acc;
            if acc.hidden {
                continue;
            }
            let title = self.title_of(file, acc);
            let in_scope = acc
                .by_cwd
                .iter()
                .filter(|(cwd, _)| roots.iter().any(|r| cwd.starts_with(r)));
            for (_, c) in in_scope {
                for m in &c.messages {
                    // 先找第一个词(片段围绕它截),有了再看其余的词在不在
                    let Some(at) = terms[0].find(&m.text) else { continue };
                    if !terms[1..].iter().all(|t| t.find(&m.text).is_some()) {
                        continue;
                    }
                    let (snippet, highlight) = snippet(&m.text, at, terms[0].len);
                    hits.push(SessionHit {
                        session_id: session_id_of(file, acc),
                        agent: acc.agent,
                        file: file.clone(),
                        title: title.clone(),
                        role: m.role,
                        ts: m.ts.clone(),
                        line: m.line,
                        snippet,
                        highlight,
                    });
                }
            }
        }
        hits.sort_by(|a, b| b.ts.cmp(&a.ts).then_with(|| a.line.cmp(&b.line)));
        hits.truncate(limit);
        hits
    }

    /// `roots` 之下有没有 `agent` 的会话(同 [`sessions_under`](Self::sessions_under) 的口径:不算空会话、
    /// 隐藏的子 agent 会话)。只回答有没有,不拼摘要,找到一个就停 —— 协作视图对每个 worktree 问一遍。
    pub fn has_sessions_under(&self, roots: &[PathBuf], agent: Agent) -> bool {
        let roots = expand_roots(roots);
        self.files.values().any(|st| {
            let acc = &st.acc;
            acc.agent == agent
                && !acc.hidden
                && acc.by_cwd.iter().any(|(cwd, c)| c.prompts > 0 && roots.iter().any(|r| cwd.starts_with(r)))
        })
    }

    pub fn sessions_under(&self, roots: &[PathBuf]) -> Vec<SessionSummary> {
        let roots = expand_roots(roots);
        // 空会话(范围内一句提问都没有:开了就关的、只跑了命令的)和 Codex 的子 agent 会话不列
        let mut out: Vec<SessionSummary> = self
            .files
            .iter()
            .filter(|(_, st)| !st.acc.hidden)
            .filter_map(|(file, st)| summarize(file, &st.acc, &roots, self.title_of(file, &st.acc)))
            .filter(|s| s.prompts > 0)
            .collect();
        out.sort_by(|a, b| b.ended.cmp(&a.ended).then_with(|| a.session_id.cmp(&b.session_id)));
        out
    }
}

impl SessionIndex {
    /// 按会话 id 取摘要,不按仓库过滤(整段会话,所有目录都算)。没有就是 None。
    pub fn session(&self, id: &str) -> Option<SessionSummary> {
        let (file, st) = self.files.iter().find(|(f, st)| session_id_of(f, &st.acc) == id)?;
        let all: Vec<PathBuf> = st.acc.by_cwd.keys().cloned().collect();
        summarize(file, &st.acc, &all, self.title_of(file, &st.acc))
    }

    /// 会话标题:Codex 用它自己记的会话名,Claude 用 jsonl 里的 AI 标题。
    fn title_of(&self, file: &Path, acc: &SessionAcc) -> Option<String> {
        match acc.agent {
            Agent::Codex => self.codex_titles.get(&session_id_of(file, acc)).cloned().or_else(|| acc.title.clone()),
            Agent::Claude | Agent::Antigravity => acc.title.clone(),
        }
    }
}

/// 一个搜索词:ASCII 不区分大小写、其余字符原样比较 —— 和以前「原文、词都 `to_ascii_lowercase` 再 `contains`」
/// 完全同一个意思(只折 ASCII 不改字节长度,命中位置就是原文里的字节位置)。用 regex 的字面量查找
/// (关掉 Unicode:只折 ASCII,中文按字节原样比),3.5 万条消息里找一个词 release 几毫秒。
struct CiTerm {
    re: regex::bytes::Regex,
    /// 词的字节长度(只折 ASCII,命中的那段在原文里也是这么长)
    len: usize,
}

impl CiTerm {
    fn new(term: &str) -> Option<Self> {
        let re = regex::bytes::RegexBuilder::new(&regex::escape(term))
            .case_insensitive(true)
            .unicode(false)
            .build()
            .ok()?;
        Some(Self { re, len: term.len() })
    }

    /// 最左边一处命中的字节偏移。
    fn find(&self, text: &str) -> Option<usize> {
        self.re.find(text.as_bytes()).map(|m| m.start())
    }
}

/// `<projects>/<目录>/<sessionId>.jsonl`。只取这一层:更深的
/// `<sessionId>/subagents/*.jsonl` 是子 agent 的过程记录,归属于父 session。
fn list_session_files(projects_dir: &Path) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    let Ok(dirs) = std::fs::read_dir(projects_dir) else { return out };
    for dir in dirs.flatten() {
        let Ok(entries) = std::fs::read_dir(dir.path()) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "jsonl") && p.is_file() {
                out.insert(p);
            }
        }
    }
    out
}

/// `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`(逐层往下找,层数以后变了也不怕)。
fn list_codex_files(dir: &Path) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "jsonl")
                && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("rollout-"))
            {
                out.insert(p);
            }
        }
    }
    out
}

/// Codex 的会话名:`<CODEX_HOME>/session_index.jsonl`,每行 `{id, thread_name, updated_at}`,同一 id 以后出现的为准。
fn read_codex_titles(sessions_dir: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(home) = sessions_dir.parent() else { return out };
    let Ok(text) = std::fs::read_to_string(home.join("session_index.jsonl")) else { return out };
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if let (Some(id), Some(name)) = (v.get("id").and_then(|x| x.as_str()), v.get("thread_name").and_then(|x| x.as_str())) {
            if !name.trim().is_empty() {
                out.insert(id.to_string(), name.trim().to_string());
            }
        }
    }
    out
}

/// Codex rollout 的一行。只认用得到的几种,其余跳过(协议漂移不报错,同 Claude 那边)。
fn ingest_codex_line(acc: &mut SessionAcc, line: &[u8], line_no: u32) {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { return };
    let ts = v.get("timestamp").and_then(|t| t.as_str()).unwrap_or_default().to_string();
    let p = v.get("payload").cloned().unwrap_or_default();
    let ps = |k: &str| p.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let mut said: Option<(Role, String)> = None;
    match v.get("type").and_then(|t| t.as_str()) {
        Some("session_meta") => {
            acc.id = ps("id").or(acc.id.take());
            acc.cur_cwd = ps("cwd").map(PathBuf::from);
            if acc.start_cwd.is_none() {
                acc.start_cwd = acc.cur_cwd.clone();
            }
            acc.cur_branch = p.pointer("/git/branch").and_then(|b| b.as_str()).map(str::to_string);
            // 子 agent / 自动化起的会话不进列表(没有这个字段的是早期版本,当作用户自己开的)
            acc.hidden = ps("thread_source").is_some_and(|t| t != "user");
        }
        Some("turn_context") => {
            if let Some(c) = ps("cwd") {
                acc.cur_cwd = Some(PathBuf::from(c));
            }
        }
        Some("event_msg") => match ps("type").as_deref() {
            Some("user_message") => {
                let text = ps("message").unwrap_or_default().trim().to_string();
                if !text.is_empty() {
                    acc.total_prompts += 1;
                    said = Some((Role::User, text));
                }
            }
            Some("agent_message") => {
                let text = ps("message").unwrap_or_default().trim().to_string();
                if !text.is_empty() {
                    said = Some((Role::Assistant, text));
                }
            }
            _ => {}
        },
        _ => {}
    }
    let (Some(cwd), false) = (acc.cur_cwd.clone(), ts.is_empty()) else { return };
    let branch = acc.cur_branch.clone();
    let c = acc.by_cwd.entry(cwd).or_default();
    if c.started.is_empty() || ts < c.started {
        c.started = ts.clone();
    }
    if ts > c.ended {
        c.ended = ts.clone();
    }
    if let Some(b) = branch.filter(|b| !b.is_empty()) {
        c.branches.insert(b);
    }
    if let Some((role, text)) = said {
        if role == Role::User {
            c.prompts += 1;
            if c.first_prompt.as_ref().map_or(true, |(at, _)| ts < *at) {
                c.first_prompt = Some((ts.clone(), text.chars().take(PROMPT_PREVIEW_CHARS).collect()));
            }
        }
        c.messages.push(Message { line: line_no, ts, role, text });
    }
}

fn read_from(path: &Path, offset: u64) -> std::io::Result<Vec<u8>> {
    let mut f = std::fs::File::open(path)?;
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(buf)
}

/// Antigravity 某数据目录下的所有会话 transcript:`<dir>/brain/<conv-id>/.system_generated/logs/transcript.jsonl`。
fn list_antigravity_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir.join("brain")) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_dir() {
            continue;
        }
        let Some(conv_id) = e.file_name().to_str().map(str::to_string) else { continue };
        let logs = p.join(".system_generated").join("logs");
        for name in ["transcript.jsonl", "transcript_full.jsonl"] {
            let f = logs.join(name);
            if f.is_file() {
                out.push((conv_id, f));
                break;
            }
        }
    }
    out
}

/// Antigravity 在 `workspace` 这个目录里的提问记录:(提问时间 unix 毫秒, conversationId),按时间先后。
/// 读 `~/.gemini/{antigravity-cli,antigravity,antigravity-ide}/history.jsonl`;没带 conversationId 的行(会话第一句常常没有)跳过。
/// 会话恢复拿它和终端里按回车的时间对,认出每个标签聊的是哪段对话。做 IO,别在界面线程的渲染里调。
pub fn antigravity_prompt_log(home: &Path, workspace: &Path) -> Vec<(i64, String)> {
    let want = workspace.canonicalize().unwrap_or_else(|_| workspace.to_path_buf());
    let mut same: HashMap<String, bool> = HashMap::new();
    let mut out = Vec::new();
    for dir in ["antigravity-cli", "antigravity", "antigravity-ide"] {
        let Ok(text) = std::fs::read_to_string(home.join(".gemini").join(dir).join("history.jsonl")) else { continue };
        for line in text.lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            let Some(id) = v.get("conversationId").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) else { continue };
            let Some(ws) = v.get("workspace").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) else { continue };
            let Some(ts) = v.get("timestamp").and_then(|x| x.as_i64()) else { continue };
            let hit = *same.entry(ws.to_string()).or_insert_with(|| {
                let p = Path::new(ws);
                p == workspace || p.canonicalize().is_ok_and(|c| c == want)
            });
            if hit {
                out.push((ts, id.to_string()));
            }
        }
    }
    out.sort_by_key(|(t, _)| *t);
    out
}

/// 读 Antigravity 的 `<dir>/history.jsonl`,建立:
/// - `conversationId → workspace`
/// - `首条提问原文 → workspace`(兼容仅 1 轮尚未写 `conversationId` 的记录)
fn read_antigravity_history(dir: &Path) -> (HashMap<String, PathBuf>, HashMap<String, PathBuf>) {
    let mut id_cwds = HashMap::new();
    let mut prompt_cwds = HashMap::new();
    let Ok(text) = std::fs::read_to_string(dir.join("history.jsonl")) else {
        return (id_cwds, prompt_cwds);
    };
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let Some(ws) = v.get("workspace").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let ws = PathBuf::from(ws);
        if let Some(id) = v.get("conversationId").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
            id_cwds.insert(id.to_string(), ws.clone());
        }
        if let Some(disp) = v.get("display").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
            prompt_cwds.insert(disp.to_string(), ws);
        }
    }
    (id_cwds, prompt_cwds)
}

/// 解析 `bytes` 中所有完整的行,返回消耗的字节数(到最后一个换行符为止)。
/// 最后那半行可能是正在写的,留给下一次。
fn ingest(acc: &mut SessionAcc, bytes: &[u8], agy_prompt_cwds: &HashMap<String, PathBuf>) -> usize {
    let Some(last_nl) = bytes.iter().rposition(|&b| b == b'\n') else { return 0 };
    for line in bytes[..last_nl].split(|&b| b == b'\n') {
        let no = acc.lines;
        acc.lines += 1;
        match acc.agent {
            Agent::Claude => ingest_line(acc, line, no),
            Agent::Codex => ingest_codex_line(acc, line, no),
            Agent::Antigravity => ingest_antigravity_line(acc, line, no, agy_prompt_cwds),
        }
    }
    last_nl + 1
}

/// Antigravity `transcript.jsonl` 的一行:提取 `USER_INPUT` / `PLANNER_RESPONSE`,按已知 workspace 归组以支持列表与全文搜索。
fn ingest_antigravity_line(acc: &mut SessionAcc, line: &[u8], line_no: u32, prompt_cwds: &HashMap<String, PathBuf>) {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { return };
    let ty = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    let ts = v.get("created_at").and_then(|x| x.as_str()).unwrap_or_default().to_string();
    let content = v.get("content").and_then(|x| x.as_str()).unwrap_or("");
    let mut said: Option<(Role, String)> = None;
    match ty {
        "USER_INPUT" => {
            let text = extract_antigravity_user_request(content);
            if !text.is_empty() {
                if acc.cur_cwd.is_none() {
                    if let Some(ws) = prompt_cwds.get(&text) {
                        acc.cur_cwd = Some(ws.clone());
                        if acc.start_cwd.is_none() {
                            acc.start_cwd = Some(ws.clone());
                        }
                    }
                }
                acc.total_prompts += 1;
                said = Some((Role::User, text));
            }
        }
        "PLANNER_RESPONSE" => {
            let text = content.trim();
            if !text.is_empty() {
                said = Some((Role::Assistant, text.to_string()));
            }
        }
        _ => {}
    }
    let (Some(cwd), false) = (acc.cur_cwd.clone(), ts.is_empty()) else { return };
    let c = acc.by_cwd.entry(cwd).or_default();
    if c.started.is_empty() || ts < c.started {
        c.started = ts.clone();
    }
    if ts > c.ended {
        c.ended = ts.clone();
    }
    if let Some((role, text)) = said {
        if role == Role::User {
            c.prompts += 1;
            if c.first_prompt.as_ref().map_or(true, |(at, _)| ts < *at) {
                c.first_prompt = Some((ts.clone(), text.chars().take(PROMPT_PREVIEW_CHARS).collect()));
            }
        }
        c.messages.push(Message { line: line_no, ts, role, text });
    }
}

fn ingest_line(acc: &mut SessionAcc, line: &[u8], line_no: u32) {
    // 协议随版本漂移:坏行、不认识的类型一律跳过,不报错
    let Ok(r) = serde_json::from_slice::<Record>(line) else { return };
    match r.entrypoint.as_deref() {
        Some(e) if e.starts_with("sdk") => acc.saw_sdk = true,
        Some(e) if !e.is_empty() => acc.saw_interactive = true,
        _ => {}
    }
    let prompt = human_text(&r);
    let reply = if prompt.is_none() && !r.is_sidechain && r.kind.as_deref() == Some("assistant") {
        r.message.and_then(assistant_text)
    } else {
        None
    };
    let is_summary = r.kind.as_deref() == Some("summary");
    if let Some(t) = r.ai_title.or(if is_summary { r.summary } else { None }) {
        acc.title = Some(t);
    }

    if prompt.is_some() {
        acc.total_prompts += 1;
    }

    let (Some(cwd), Some(ts)) = (r.cwd.as_deref(), r.timestamp.as_deref()) else { return };
    let c = acc.by_cwd.entry(PathBuf::from(cwd)).or_default();
    if c.started.is_empty() || ts < c.started.as_str() {
        c.started = ts.to_string();
    }
    if ts > c.ended.as_str() {
        c.ended = ts.to_string();
    }
    if let Some(b) = r.git_branch.as_deref().filter(|b| !b.is_empty()) {
        if !c.branches.contains(b) {
            c.branches.insert(b.to_string());
        }
    }
    if let Some(p) = &prompt {
        c.prompts += 1;
        if c.first_prompt.as_ref().map_or(true, |(at, _)| ts < at.as_str()) {
            c.first_prompt = Some((ts.to_string(), p.chars().take(PROMPT_PREVIEW_CHARS).collect()));
        }
    }
    let said = prompt.map(|t| (Role::User, t)).or(reply.map(|t| (Role::Assistant, t)));
    if let Some((role, text)) = said {
        c.messages.push(Message {
            line: line_no,
            ts: ts.to_string(),
            role,
            text,
        });
    }
}

/// assistant 记录里的文字(不含 thinking、工具调用)。
fn assistant_text(message: &RawValue) -> Option<String> {
    #[derive(Deserialize)]
    struct Msg<'a> {
        #[serde(borrow)]
        content: Option<&'a RawValue>,
    }
    #[derive(Deserialize)]
    struct Block {
        #[serde(rename = "type", default)]
        kind: String,
        #[serde(default)]
        text: String,
    }
    let content = serde_json::from_str::<Msg>(message.get()).ok()?.content?;
    let blocks: Vec<Block> = serde_json::from_str(content.get()).ok()?;
    let text: Vec<String> = blocks
        .into_iter()
        .filter(|b| b.kind == "text" && !b.text.trim().is_empty())
        .map(|b| b.text)
        .collect();
    (!text.is_empty()).then(|| text.join("\n"))
}

/// 这一行是不是人打的字;是则返回全文。统计提问数与回放对话共用这一个判定。
fn human_text(r: &Record) -> Option<String> {
    if r.is_meta || r.is_sidechain || r.is_compact_summary {
        return None;
    }
    match r.kind.as_deref()? {
        "user" => r.message.and_then(user_prompt),
        "attachment" => r.attachment.and_then(queued_prompt),
        _ => None,
    }
}

/// user 记录里真人输入的文字;不是真人提问时返回 None。
///
/// type=user 的记录大部分不是人打的字(实测本仓库 ~1000 条里只有 ~90 条是),
/// 工具结果(`tool_result`)由 `prompt_text` 排除,系统包装和中断提示由 `clean` 排除。
fn user_prompt(message: &RawValue) -> Option<String> {
    #[derive(Deserialize)]
    struct Msg<'a> {
        #[serde(borrow)]
        content: Option<&'a RawValue>,
    }
    prompt_text(serde_json::from_str::<Msg>(message.get()).ok()?.content?)
}

/// 助手干活时用户插进来的消息:不是 type=user,而是 `queued_command` 附件。
/// 同一条消息还会出现在两条 `queue-operation`(入队/出队)里,那两条不能重复计。
/// 附件里还混着后台任务通知(`origin.kind = task-notification`),只认 human。
fn queued_prompt(attachment: &RawValue) -> Option<String> {
    #[derive(Deserialize)]
    struct Origin {
        #[serde(default)]
        kind: String,
    }
    #[derive(Deserialize)]
    struct Queued<'a> {
        #[serde(rename = "type", default)]
        kind: String,
        #[serde(default)]
        origin: Option<Origin>,
        #[serde(rename = "commandMode", default)]
        command_mode: String,
        #[serde(borrow)]
        prompt: Option<&'a RawValue>,
    }
    let q = serde_json::from_str::<Queued>(attachment.get()).ok()?;
    // 没有 origin 的旧版本记录退回看 commandMode
    let human = match &q.origin {
        Some(o) => o.kind == "human",
        None => q.command_mode == "prompt",
    };
    if q.kind != "queued_command" || !human {
        return None;
    }
    prompt_text(q.prompt?)
}

/// 内容可能是字符串,也可能是块数组(带图片时):有 tool_result 就是工具回传,
/// 否则取第一个 text 块。
fn prompt_text(content: &RawValue) -> Option<String> {
    #[derive(Deserialize)]
    struct Block {
        #[serde(rename = "type", default)]
        kind: String,
        #[serde(default)]
        text: String,
    }
    let text = if let Ok(s) = serde_json::from_str::<String>(content.get()) {
        s
    } else {
        let blocks: Vec<Block> = serde_json::from_str(content.get()).ok()?;
        if blocks.iter().any(|b| b.kind == "tool_result") {
            return None;
        }
        blocks.into_iter().find(|b| b.kind == "text")?.text
    };
    clean(&text)
}

/// 排除以 `<` 开头的系统包装(`<task-notification>`、`<command-name>`、
/// `<local-command-stdout>` 等)和中断提示。
fn clean(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.starts_with('<') || text.starts_with("[Request interrupted") {
        return None;
    }
    Some(text.to_string())
}

/// 把一个 session 的 jsonl 还原成对话条目,供只读回放(再由 [`transcript::to_ansi`]
/// 排成终端文本)。assistant / user 记录里的内容块由 [`transcript`] 解析与归并;
/// 真人提问用本模块的判定单独处理 —— 那边不认字符串形式的 user 内容,也不认插话附件。
///
/// 回放的是**整个** session(包括发生在仓库外的部分):要看的是来龙去脉。
/// 结果没回来的工具调用(会话中途结束)标成 [`ToolStatus::Interrupted`]。
/// 根据 Antigravity 的 `conversation://<id>` 查找其本机 transcript.jsonl。
pub fn find_antigravity_transcript(conversation_id: &str, home: &Path) -> Option<PathBuf> {
    if conversation_id.is_empty()
        || conversation_id.contains(['/', '\\'])
        || conversation_id.contains("..")
    {
        return None;
    }
    for dir in ["antigravity-cli", "antigravity", "antigravity-ide"] {
        let logs = home.join(".gemini").join(dir).join("brain").join(conversation_id).join(".system_generated").join("logs");
        for name in ["transcript.jsonl", "transcript_full.jsonl"] {
            let p = logs.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn load_transcript(file: &Path) -> std::io::Result<Vec<ChatEntry>> {
    use std::io::BufRead;
    if file.file_name().is_some_and(|n| n.to_string_lossy().starts_with("rollout-")) {
        return load_codex_transcript(file);
    }
    if file
        .file_name()
        .is_some_and(|n| matches!(n.to_string_lossy().as_ref(), "transcript.jsonl" | "transcript_full.jsonl"))
    {
        return load_antigravity_transcript(file);
    }
    let mut entries = Vec::new();
    let mut reader = std::io::BufReader::new(std::fs::File::open(file)?);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 {
        transcript_line(&mut entries, &line);
        line.clear();
    }
    for e in &mut entries {
        if let ChatEntry::Tool(t) = e {
            if t.status == ToolStatus::Running {
                t.status = ToolStatus::Interrupted;
            }
        }
    }
    Ok(entries)
}

/// 根据 Antigravity 的 `conversation://<id>` 组装只读回放所需的摘要。
pub fn antigravity_session_summary(
    conversation_id: &str,
    home: &Path,
    fallback_cwd: Option<PathBuf>,
) -> Option<SessionSummary> {
    use std::io::BufRead;

    let file = find_antigravity_transcript(conversation_id, home)?;
    let mut first_prompt: Option<String> = None;
    let mut started = String::new();
    let mut ended = String::new();
    let mut prompts: u32 = 0;

    if let Ok(f) = std::fs::File::open(&file) {
        let reader = std::io::BufReader::new(f);
        for line in reader.lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
            if let Some(ts) = v.get("created_at").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                if started.is_empty() {
                    started = ts.to_string();
                }
                ended = ts.to_string();
            }
            if v.get("type").and_then(|x| x.as_str()) == Some("USER_INPUT") {
                if let Some(raw) = v.get("content").and_then(|x| x.as_str()) {
                    let clean = extract_antigravity_user_request(raw);
                    if !clean.is_empty() {
                        prompts += 1;
                        if first_prompt.is_none() {
                            first_prompt = Some(clean.chars().take(PROMPT_PREVIEW_CHARS).collect());
                        }
                    }
                }
            }
        }
    }

    let short = &conversation_id[..conversation_id.len().min(8)];
    let title = if first_prompt.is_none() {
        Some(format!("Antigravity · {short}"))
    } else {
        None
    };
    let cwds = fallback_cwd.iter().cloned().collect();
    Some(SessionSummary {
        session_id: conversation_id.to_string(),
        agent: Agent::Antigravity,
        file,
        title,
        first_prompt,
        started,
        ended,
        branches: BTreeSet::new(),
        cwds,
        last_cwd: fallback_cwd.clone(),
        start_cwd: fallback_cwd,
        headless: false,
        prompts,
        total_prompts: prompts,
    })
}

/// 从 Antigravity 的 `USER_INPUT` 内容中提取真正的用户输入(去掉 `<USER_REQUEST>` / `<ADDITIONAL_METADATA>` 等包装)。
fn extract_antigravity_user_request(raw: &str) -> String {
    if let Some(start) = raw.find("<USER_REQUEST>") {
        let after = &raw[start + "<USER_REQUEST>".len()..];
        let body = match after.find("</USER_REQUEST>") {
            Some(end) => &after[..end],
            None => after,
        };
        let trimmed = body.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    raw.trim().to_string()
}

/// Antigravity `transcript.jsonl` 中 `args` 的字符串值常再套一层 JSON 引号(`"\"/abs/path\""`),这里解开。
fn unquote_agy_arg(v: &serde_json::Value) -> Option<String> {
    let s = v.as_str()?;
    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
        if let Ok(inner) = serde_json::from_str::<String>(s) {
            return Some(inner);
        }
    }
    Some(s.to_string())
}

fn agy_tool_summary(name: &str, args: &serde_json::Value, cwd: &Path) -> String {
    let arg = |keys: &[&str]| -> Option<String> {
        let obj = args.as_object()?;
        for k in keys {
            if let Some(v) = obj.get(*k).and_then(unquote_agy_arg).filter(|s| !s.trim().is_empty()) {
                return Some(v);
            }
        }
        None
    };
    match name {
        "run_command" => {
            if let Some(cmd) = arg(&["CommandLine", "command"]) {
                return format!("$ {}", cmd.lines().next().unwrap_or(&cmd));
            }
            if let Some(sum) = arg(&["toolSummary"]) {
                return sum;
            }
        }
        "read_file" => {
            if let Some(p) = arg(&["Path", "path"]) {
                return format!("读 {p}");
            }
        }
        "edit_file" | "write_file" => {
            if let Some(p) = arg(&["Path", "path"]) {
                return format!("编辑 {p}");
            }
        }
        "invoke_subagent" => {
            if let Some(role) = arg(&["Role", "role"]) {
                return format!("子 Agent: {role}");
            }
        }
        "search_web" => {
            if let Some(q) = arg(&["query"]) {
                return format!("搜索 {q}");
            }
        }
        _ => {}
    }
    crate::agent::tool_summary(name, args, cwd)
}

/// Antigravity CLI 的 `transcript.jsonl` 还原成可回放对话(只读,绝不修改原文件):
/// - `USER_INPUT` → `ChatEntry::User`(剥掉 `<USER_REQUEST>` 等系统包装)
/// - `PLANNER_RESPONSE` → `ChatEntry::Assistant`(文本)+ `ChatEntry::Tool`(工具调用列表)
/// - 其他工具返回步骤(含 `status == "ERROR"` 或结果文本)回填到最近一条工具调用上。
fn load_antigravity_transcript(file: &Path) -> std::io::Result<Vec<ChatEntry>> {
    use crate::transcript::ToolCall;
    use std::io::BufRead;

    let mut entries: Vec<ChatEntry> = Vec::new();
    let cwd = PathBuf::new();
    let reader = std::io::BufReader::new(std::fs::File::open(file)?);
    for line in reader.lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let ty = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
        let content = v.get("content").and_then(|x| x.as_str()).unwrap_or("").trim();
        let status = v.get("status").and_then(|x| x.as_str()).unwrap_or("");
        match ty {
            "USER_INPUT" => {
                let text = extract_antigravity_user_request(content);
                if !text.is_empty() {
                    entries.push(ChatEntry::User(text));
                }
            }
            "PLANNER_RESPONSE" => {
                if !content.is_empty() {
                    entries.push(ChatEntry::Assistant(content.to_string()));
                }
                if let Some(calls) = v.get("tool_calls").and_then(|x| x.as_array()) {
                    for (ix, c) in calls.iter().enumerate() {
                        let name = c
                            .get("name")
                            .or_else(|| c.get("tool_name"))
                            .and_then(|x| x.as_str())
                            .unwrap_or("tool");
                        let args = c
                            .get("arguments")
                            .or_else(|| c.get("args"))
                            .cloned()
                            .unwrap_or(serde_json::Value::Null);
                        let summary = agy_tool_summary(name, &args, &cwd);
                        entries.push(ChatEntry::Tool(ToolCall {
                            id: format!("agy-{ix}"),
                            name: name.to_string(),
                            summary,
                            status: ToolStatus::Ok,
                            result: String::new(),
                            file: None,
                            hunks: Vec::new(),
                        }));
                    }
                }
            }
            _ => {
                // 工具输出 / 错误步骤:回填到最近一条工具调用(截断避免刷屏)
                if status == "ERROR" || (!content.is_empty() && ty.contains("TOOL")) {
                    if let Some(ChatEntry::Tool(t)) = entries.iter_mut().rev().find(|e| matches!(e, ChatEntry::Tool(_))) {
                        if status == "ERROR" {
                            t.status = ToolStatus::Failed;
                        }
                        if t.result.is_empty() && !content.is_empty() {
                            let clipped: String = content.chars().take(600).collect();
                            t.result = clipped;
                        }
                    }
                }
            }
        }
    }
    Ok(entries)
}

/// Codex 的 rollout 还原成对话:提问、回复、工具调用(命令 / 改文件 / 其他工具),输出按 call_id 回填。
fn load_codex_transcript(file: &Path) -> std::io::Result<Vec<ChatEntry>> {
    use crate::transcript::ToolCall;
    use std::io::BufRead;
    let mut entries: Vec<ChatEntry> = Vec::new();
    let mut cwd = PathBuf::new();
    let reader = std::io::BufReader::new(std::fs::File::open(file)?);
    for line in reader.lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let p = v.get("payload").cloned().unwrap_or_default();
        let ps = |k: &str| p.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
        match (v.get("type").and_then(|t| t.as_str()), ps("type").as_str()) {
            (Some("session_meta" | "turn_context"), _) => {
                if !ps("cwd").is_empty() {
                    cwd = PathBuf::from(ps("cwd"));
                }
            }
            (Some("event_msg"), "user_message") => {
                let t = ps("message").trim().to_string();
                if !t.is_empty() {
                    entries.push(ChatEntry::User(t));
                }
            }
            (Some("event_msg"), "agent_message") => {
                let t = ps("message").trim().to_string();
                if t.is_empty() {
                    continue;
                }
                if let Some(ChatEntry::Assistant(prev)) = entries.last_mut() {
                    prev.push('\n');
                    prev.push_str(&t);
                } else {
                    entries.push(ChatEntry::Assistant(t));
                }
            }
            (Some("response_item"), kind @ ("function_call" | "custom_tool_call")) => {
                let name = ps("name");
                // 命令 = exec_command 的 cmd;改文件 = apply_patch 的补丁全文;别的工具只报名字
                let (tool, input) = if kind == "custom_tool_call" {
                    (name.clone(), serde_json::json!({ "command": ps("input") }))
                } else {
                    let args: serde_json::Value = serde_json::from_str(&ps("arguments")).unwrap_or_default();
                    match name.as_str() {
                        "exec_command" | "shell" => {
                            let cmd = args.get("cmd").or_else(|| args.get("command")).map(|c| match c {
                                serde_json::Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" "),
                                other => other.as_str().unwrap_or_default().to_string(),
                            });
                            ("Bash".to_string(), serde_json::json!({ "command": cmd.unwrap_or_default() }))
                        }
                        _ => (name.clone(), args),
                    }
                };
                let file = (tool == "apply_patch")
                    .then(|| crate::agent::patch_files(input.get("command").and_then(|c| c.as_str()).unwrap_or_default()))
                    .and_then(|f| f.into_iter().next())
                    .map(|f| Path::new(&f).strip_prefix(&cwd).map(|r| r.to_string_lossy().to_string()).unwrap_or(f));
                entries.push(ChatEntry::Tool(ToolCall {
                    id: ps("call_id"),
                    summary: crate::agent::tool_summary(&tool, &input, &cwd),
                    name: tool,
                    status: ToolStatus::Running,
                    result: String::new(),
                    file,
                    hunks: Vec::new(),
                }));
            }
            (Some("response_item"), "function_call_output" | "custom_tool_call_output") => {
                let id = ps("call_id");
                let out = ps("output");
                if let Some(ChatEntry::Tool(t)) =
                    entries.iter_mut().rev().find(|e| matches!(e, ChatEntry::Tool(t) if t.id == id))
                {
                    // 「Process exited with code N」/「Exit code: N」非 0 算失败
                    let failed = out.lines().take(4).any(|l| {
                        let l = l.trim();
                        (l.starts_with("Process exited with code ") || l.starts_with("Exit code: "))
                            && !l.ends_with(" 0")
                    });
                    t.status = if failed { ToolStatus::Failed } else { ToolStatus::Ok };
                    let body = out.split_once("Output:\n").map_or(out.as_str(), |(_, b)| b);
                    t.result = body.chars().take(600).collect();
                }
            }
            _ => {}
        }
    }
    for e in &mut entries {
        if let ChatEntry::Tool(t) = e {
            if t.status == ToolStatus::Running {
                t.status = ToolStatus::Interrupted;
            }
        }
    }
    Ok(entries)
}

fn transcript_line(entries: &mut Vec<ChatEntry>, line: &[u8]) {
    let Ok(r) = serde_json::from_slice::<Record>(line) else { return };
    if r.is_sidechain {
        return;
    }
    if r.is_compact_summary {
        entries.push(ChatEntry::Notice("上下文已压缩,以下接着之前的对话".into()));
        return;
    }
    if let Some(text) = human_text(&r) {
        entries.push(ChatEntry::User(text));
        return;
    }
    if r.is_meta {
        return;
    }
    let cwd = PathBuf::from(r.cwd.as_deref().unwrap_or(""));
    if let Some(block) = transcript::parse_line(&String::from_utf8_lossy(line)) {
        transcript::apply(entries, &block, &cwd);
    }
}

/// 截取 `text[at..at+len]` 前后一段作为片段,返回片段与命中词在片段里的字节范围。
/// `at` 是原文里的字节位置(ASCII 不区分大小写查到的),仍按字符边界取整以防万一。
fn snippet(text: &str, at: usize, len: usize) -> (String, std::ops::Range<usize>) {
    let floor = |mut i: usize| {
        i = i.min(text.len());
        while !text.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let (at, end) = (floor(at), floor(at + len));
    let mut start = text[..at].char_indices().rev().nth(SNIPPET_BEFORE - 1).map_or(0, |(i, _)| i);
    // 起点别切在英文长词中间:路径、分支名没有空格,切出来是「…or/discover-」这种
    // 碎片,换行时整串挪到下一行,第一行只剩「…or」。跳过这半截词 —— 只对 ASCII 词,
    // 中文没有空格,照这个规则会把前文全丢掉
    let wordy = |c: char| c.is_ascii_alphanumeric() || "-_/.`".contains(c);
    if start > 0 && text[..start].chars().next_back().is_some_and(wordy) {
        start += text[start..at].find(|c: char| !wordy(c)).unwrap_or(at - start);
    }
    let stop = text[end..].char_indices().nth(SNIPPET_AFTER).map_or(text.len(), |(i, _)| end + i);
    let prefix = if start > 0 { "…" } else { "" };
    // 换行、制表压成空格:片段是一行展示的。都是单字节替换单字节,偏移不变
    let body: String = text[start..stop]
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .collect();
    let suffix = if stop < text.len() { "…" } else { "" };
    let hl = prefix.len() + (at - start)..prefix.len() + (end - start);
    (format!("{prefix}{body}{suffix}"), hl)
}

/// RFC 3339 的 UTC 时间(Claude Code 记录里的 `timestamp`,如
/// `2026-10-06T02:07:29.990Z`)转 unix 秒。只认 `Z` 结尾的 UTC —— 记录里一直如此,
/// 带时区偏移的不猜,返回 None。
pub fn unix_secs(ts: &str) -> Option<i64> {
    let b = ts.as_bytes();
    if b.len() < 20 || !ts.ends_with('Z') || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hh, mm, ss) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // 公历日期 → 自 1970-01-01 的天数(Howard Hinnant 的 days_from_civil)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// 记录里的 cwd 是进程看到的原样路径;roots 可能经过符号链接(macOS 的
/// `/tmp` → `/private/tmp`),原样与规范化两种都比。
fn expand_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for r in roots {
        for p in [Some(r.clone()), std::fs::canonicalize(r).ok()].into_iter().flatten() {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

fn session_id_of(file: &Path, acc: &SessionAcc) -> String {
    acc.id.clone().unwrap_or_else(|| file.file_stem().unwrap_or_default().to_string_lossy().into_owned())
}

/// 会话开在哪个目录(见 [`SessionSummary::start_cwd`])。Claude Code 的记录放在
/// `~/.claude/projects/<开的目录,非字母数字换成 -> /` 下:哪个 cwd 换算出来和文件夹名一样就是它;
/// 对不上(路径太长被截断加了哈希)取最早出现的那个 cwd。
fn start_cwd(file: &Path, acc: &SessionAcc) -> Option<PathBuf> {
    if matches!(acc.agent, Agent::Codex | Agent::Antigravity) {
        return acc.start_cwd.clone();
    }
    let folder = file.parent()?.file_name()?.to_str()?;
    let munge = |p: &Path| p.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>();
    acc.by_cwd
        .keys()
        .find(|c| munge(c) == folder)
        .or_else(|| acc.by_cwd.iter().min_by(|a, b| a.1.started.cmp(&b.1.started)).map(|(c, _)| c))
        .cloned()
}

/// 没有标题的会话(无头模式的 `claude -p` Claude Code 不起标题)拿首条提问当标题时,挑最有信息量的一句。
/// 派活的提问常以交代背景的开场白起头 ——「你在 /Users/…/gtree-x(分支 …)工作,由 … 派来。」——
/// 一屏下来全一样。规则:
/// - 开头是【…】的,用括号里的;
/// - 逐句看,「你在 …」「你由 …」「You are working in …」这类开场白:带「派来」的取它后面那半句,否则整句跳过;
/// - 去掉句首的短标签(「任务:」「Task:」)和 Markdown 的 `**`。
/// 开头不是开场白的(普通提问)、一句都剩不下的,原样返回。
pub fn headline(prompt: &str) -> String {
    let text = prompt.trim();
    if let Some(rest) = text.strip_prefix('【') {
        if let Some(t) = rest.split_once('】').map(|(t, _)| t.trim()).filter(|t| !t.is_empty()) {
            return t.to_string();
        }
    }
    let sentences = text.split(|c| matches!(c, '。' | '\n' | '!' | '?' | '\u{ff01}' | '\u{ff1f}')).flat_map(|s| s.split(". "));
    for (i, sentence) in sentences.filter(|s| !s.trim().is_empty()).enumerate() {
        let opener = strip_opener(sentence.trim());
        // 开头不是开场白:普通提问,原样(压行由界面做)
        if i == 0 && opener.len() == sentence.trim().len() {
            return text.to_string();
        }
        let s = strip_label(opener.trim()).replace("**", "");
        let s = s.trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | '\u{ff0c}' | ':' | '\u{ff1a}' | ';' | '\u{ff1b}' | '\u{3001}'));
        if !s.is_empty() {
            return s.to_string();
        }
    }
    text.to_string()
}

/// 开场白去掉之后剩下的(整句都是开场白时为空)。
fn strip_opener(s: &str) -> &str {
    const ZH: [&str; 2] = ["你在", "你由"];
    const EN: [&str; 4] = ["You are working in", "You're working in", "You are in ", "Working in "];
    if ZH.iter().any(|p| s.starts_with(p)) {
        if let Some((_, rest)) = s.split_once("派来") {
            return rest;
        }
        if s.starts_with("你在") {
            // 「你在 X 工作,……」:工作之后的半句
            return s.split_once("工作").map_or("", |(_, rest)| rest);
        }
        return s;
    }
    if EN.iter().any(|p| s.starts_with(p)) {
        return "";
    }
    s
}

/// 句首交代「这是任务」的标签(「任务:」「Task:」)。只认这几个:「Note:」之类本身就是内容。
fn strip_label(s: &str) -> &str {
    const LABELS: [&str; 7] = ["任务", "用户要求", "要求", "目标", "Task", "Goal", "TODO"];
    let Some(i) = s.find([':', '\u{ff1a}']) else { return s };
    if !LABELS.contains(&s[..i].trim()) {
        return s;
    }
    let rest = &s[i..];
    &rest[rest.chars().next().map_or(0, char::len_utf8)..]
}

fn summarize(file: &Path, acc: &SessionAcc, roots: &[PathBuf], title: Option<String>) -> Option<SessionSummary> {
    // Path::starts_with 按路径分量比较:`/a/gtree-x` 不会被算进 `/a/gtree`
    let in_scope = acc
        .by_cwd
        .iter()
        .filter(|(cwd, _)| roots.iter().any(|r| cwd.starts_with(r)));

    let mut s: Option<SessionSummary> = None;
    let mut first_prompt_at: Option<&str> = None;
    for (cwd, c) in in_scope {
        let s = s.get_or_insert_with(|| SessionSummary {
            session_id: session_id_of(file, acc),
            agent: acc.agent,
            file: file.to_path_buf(),
            title: title.clone(),
            first_prompt: None,
            started: c.started.clone(),
            ended: c.ended.clone(),
            branches: BTreeSet::new(),
            cwds: BTreeSet::new(),
            last_cwd: Some(cwd.clone()),
            start_cwd: start_cwd(file, acc),
            headless: acc.saw_sdk && !acc.saw_interactive,
            prompts: 0,
            total_prompts: acc.total_prompts,
        });
        if c.started < s.started {
            s.started = c.started.clone();
        }
        if c.ended > s.ended {
            s.ended = c.ended.clone();
            s.last_cwd = Some(cwd.clone());
        }
        s.branches.extend(c.branches.iter().cloned());
        s.cwds.insert(cwd.clone());
        s.prompts += c.prompts;
        if let Some((at, text)) = &c.first_prompt {
            if first_prompt_at.map_or(true, |t| at.as_str() < t) {
                first_prompt_at = Some(at);
                s.first_prompt = Some(text.clone());
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn codex_会话和_claude_会话进同一个索引() {
        let root = std::env::temp_dir().join(format!("gtree-codex-idx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let claude = root.join("claude-projects");
        let codex_home = root.join("codex");
        let day = codex_home.join("sessions/2026/10/10");
        std::fs::create_dir_all(claude.join("-r")).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        let repo = root.join("repo");
        let r = repo.to_string_lossy().to_string();
        // Claude 一条
        let cl = json!({"type":"user","cwd":r,"timestamp":"2026-10-10T01:00:00.000Z","gitBranch":"main",
                        "message":{"role":"user","content":"claude 的提问"}});
        std::fs::write(claude.join("-r/c1.jsonl"), format!("{cl}\n")).unwrap();
        // Codex 一条:session_meta → turn_context → 提问 → 回复 → 改文件 → 输出
        let lines = [
            json!({"timestamp":"2026-10-10T02:00:00.000Z","type":"session_meta","payload":{"id":"cx-1","cwd":r,"thread_source":"user","git":{"branch":"feat/x"}}}),
            json!({"timestamp":"2026-10-10T02:00:01.000Z","type":"turn_context","payload":{"cwd":r}}),
            json!({"timestamp":"2026-10-10T02:00:02.000Z","type":"event_msg","payload":{"type":"user_message","message":"把 a 改名为 first\n"}}),
            json!({"timestamp":"2026-10-10T02:00:03.000Z","type":"event_msg","payload":{"type":"agent_message","message":"好的,用 apply_patch 改"}}),
            json!({"timestamp":"2026-10-10T02:00:04.000Z","type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","call_id":"k1",
                   "input":format!("*** Begin Patch\n*** Update File: {r}/x.rs\n*** End Patch")}}),
            json!({"timestamp":"2026-10-10T02:00:05.000Z","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"k1","output":"Exit code: 0\nOutput:\nSuccess."}}),
            json!({"timestamp":"2026-10-10T02:00:06.000Z","type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"k2","arguments":"{\"cmd\":\"cargo test\"}"}}),
            json!({"timestamp":"2026-10-10T02:00:07.000Z","type":"response_item","payload":{"type":"function_call_output","call_id":"k2","output":"Process exited with code 1\nOutput:\nboom"}}),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(day.join("rollout-2026-10-10T02-00-00-cx-1.jsonl"), text).unwrap();
        // Codex 子 agent 会话:不进列表也搜不到
        let sub = [
            json!({"timestamp":"2026-10-10T03:00:00.000Z","type":"session_meta","payload":{"id":"cx-sub","cwd":r,"thread_source":"subagent"}}),
            json!({"timestamp":"2026-10-10T03:00:01.000Z","type":"event_msg","payload":{"type":"user_message","message":"子 agent 改名"}}),
        ];
        std::fs::write(day.join("rollout-sub.jsonl"), sub.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        // Codex 自己记的会话名
        std::fs::write(codex_home.join("session_index.jsonl"), "{\"id\":\"cx-1\",\"thread_name\":\"改名 a\"}\n").unwrap();

        let mut idx = SessionIndex::new(&claude).with_codex(codex_home.join("sessions"));
        idx.refresh();
        let list = idx.sessions_under(std::slice::from_ref(&repo));
        assert_eq!(list.len(), 2, "Claude 1 + Codex 1,子 agent 不算");
        let cx = list.iter().find(|s| s.agent == Agent::Codex).unwrap();
        assert_eq!(cx.session_id, "cx-1");
        assert_eq!(cx.title.as_deref(), Some("改名 a"));
        assert_eq!(cx.first_prompt.as_deref(), Some("把 a 改名为 first"));
        assert!(cx.branches.contains("feat/x"));
        assert_eq!(list[0].agent, Agent::Codex, "按最近活动倒序");

        let hits = idx.search(std::slice::from_ref(&repo), "改名", 10);
        assert_eq!(hits.len(), 1, "子 agent 的搜不到:{hits:?}");
        assert_eq!(hits[0].agent, Agent::Codex);
        assert!(idx.session("cx-1").is_some());

        let entries = load_transcript(&cx.file).unwrap();
        assert!(matches!(&entries[0], ChatEntry::User(t) if t == "把 a 改名为 first"));
        assert!(matches!(&entries[1], ChatEntry::Assistant(_)));
        let tools: Vec<&crate::transcript::ToolCall> =
            entries.iter().filter_map(|e| if let ChatEntry::Tool(t) = e { Some(t) } else { None }).collect();
        assert_eq!(tools[0].summary, "编辑 x.rs");
        assert_eq!(tools[0].file.as_deref(), Some("x.rs"));
        assert_eq!(tools[0].status, ToolStatus::Ok);
        assert_eq!(tools[1].summary, "$ cargo test");
        assert_eq!(tools[1].status, ToolStatus::Failed);
        assert_eq!(tools[1].result, "boom");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 每个测试一个独立的假 `projects` 目录
    fn projects(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gtree-sessions-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn rec(kind: &str, cwd: &str, ts: &str, extra: serde_json::Value) -> String {
        let mut v = json!({ "type": kind, "cwd": cwd, "timestamp": ts, "gitBranch": "main" });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v.to_string()
    }
    fn prompt(cwd: &str, ts: &str, text: &str) -> String {
        rec("user", cwd, ts, json!({ "message": { "role": "user", "content": text } }))
    }
    fn reply(cwd: &str, ts: &str) -> String {
        rec("assistant", cwd, ts, json!({ "message": { "role": "assistant", "content": [{ "type": "text", "text": "ok" }] } }))
    }

    /// 写一个 session 文件:`<projects>/<folder>/<id>.jsonl`,每行补换行
    fn write(projects: &Path, folder: &str, id: &str, lines: &[String]) -> PathBuf {
        let dir = projects.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{id}.jsonl"));
        std::fs::write(&p, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        p
    }

    fn ids(v: &[SessionSummary]) -> Vec<&str> {
        v.iter().map(|s| s.session_id.as_str()).collect()
    }

    const REPO: &str = "/w/gtree";
    const WT: &str = "/w/gtree-feat"; // 另一个 worktree,路径与主仓库只差后缀

    #[test]
    fn 磁盘缓存_重开只补读新增内容_结果一致() {
        let p = projects("cache");
        let cache = std::env::temp_dir().join(format!("gtree-sessions-cache-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&cache);
        let f = write(&p, "-w-gtree", "s1", &[prompt(REPO, "2026-01-01T00:00:00Z", "Hello 缓存"), reply(REPO, "2026-01-01T00:00:01Z")]);
        let mut a = SessionIndex::new(&p).with_cache(&cache);
        assert!(a.refresh().bytes_read > 0);
        assert!(!cache.exists(), "refresh 自己不写(别挡着出列表)");
        a.save_cache(false);
        assert!(cache.exists(), "这个进程第一次写:不等间隔");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&cache).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let before = a.sessions_under(&[PathBuf::from(REPO)]);

        // 新的进程:从缓存接上,一个字节都不用重读,列表和搜索(大小写不敏感)都和原来一样
        let mut b = SessionIndex::new(&p).with_cache(&cache);
        assert_eq!(b.refresh().bytes_read, 0);
        let after = b.sessions_under(&[PathBuf::from(REPO)]);
        assert_eq!(ids(&before), ids(&after));
        assert_eq!(before[0].title, after[0].title);
        assert_eq!(b.search(&[PathBuf::from(REPO)], "hello", 10).len(), 1);

        // 之后追加的内容照常增量读
        let mut text = std::fs::read_to_string(&f).unwrap();
        text.push_str(&format!("{}\n", prompt(REPO, "2026-01-01T00:02:00Z", "second")));
        std::fs::write(&f, text).unwrap();
        b.save_cache(false); // 没有新内容:不写
        let mut c = SessionIndex::new(&p).with_cache(&cache);
        let st = c.refresh();
        assert!(st.bytes_read > 0 && st.files_read == 1 && st.files_reset == 0);
        assert_eq!(c.search(&[PathBuf::from(REPO)], "second", 10).len(), 1);

        // 坏缓存 / 旧版本:当没有,从头建
        std::fs::write(&cache, b"{not json").unwrap();
        let mut d = SessionIndex::new(&p).with_cache(&cache);
        assert!(d.refresh().bytes_read > 0);
        assert_eq!(d.search(&[PathBuf::from(REPO)], "second", 10).len(), 1);
    }

    #[test]
    fn 续接目录是会话开的目录_不是最后_cd_到的() {
        let p = projects("start-cwd");
        // 在主仓库开的,中途 cd 到了另一个 worktree:续接要回主仓库(记录按开的目录存)
        write(&p, "-w-gtree", "moved", &[
            prompt(REPO, "2026-01-01T00:00:00Z", "a"),
            prompt(WT, "2026-01-01T00:05:00Z", "b"),
        ]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let s = idx.session("moved").unwrap();
        assert_eq!(s.last_cwd.as_deref(), Some(Path::new(WT)));
        assert_eq!(s.start_cwd.as_deref(), Some(Path::new(REPO)));
        // 只按查询范围看(只给 WT)时也一样:开的目录不在范围里照样认得出
        let s = idx.sessions_under(&[PathBuf::from(WT)]).pop().unwrap();
        assert_eq!(s.start_cwd.as_deref(), Some(Path::new(REPO)));
    }

    #[test]
    fn 无头会话看_entrypoint_认出() {
        let p = projects("headless");
        let ep = |line: String, e: &str| {
            let mut v: serde_json::Value = serde_json::from_str(&line).unwrap();
            v["entrypoint"] = json!(e);
            v.to_string()
        };
        write(&p, "-w-gtree", "bg", &[ep(prompt(REPO, "2026-01-01T00:00:00Z", "a"), "sdk-cli"), ep(reply(REPO, "2026-01-01T00:00:01Z"), "sdk-cli")]);
        write(&p, "-w-gtree", "tty", &[ep(prompt(REPO, "2026-01-01T00:00:00Z", "a"), "cli")]);
        // 交互式开的、后来用 -p 续过:不算后台
        write(&p, "-w-gtree", "mixed", &[ep(prompt(REPO, "2026-01-01T00:00:00Z", "a"), "cli"), ep(prompt(REPO, "2026-01-01T00:01:00Z", "b"), "sdk-cli")]);
        write(&p, "-w-gtree", "old", &[prompt(REPO, "2026-01-01T00:00:00Z", "a")]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let headless = |id: &str| idx.session(id).unwrap().headless;
        assert!(headless("bg"));
        assert!(!headless("tty"));
        assert!(!headless("mixed"));
        assert!(!headless("old"), "没有 entrypoint 字段的老记录判断不了,别标");
    }

    #[test]
    fn 无标题会话的标题跳过开场白() {
        let h = super::headline;
        assert_eq!(h("【审查并修:历史对话】你在 /Users/a/gtree-history(分支 fix/x)工作,由 PMO 派来。"), "审查并修:历史对话");
        assert_eq!(h("你在 /Users/a/gtree-mobile(分支 feat/m,= main 1538e7e)工作,由 PMO 会话 663c09ca 派来。\n\n任务:B13 第 8 步「推送」"), "B13 第 8 步「推送」");
        assert_eq!(h("你在 /Users/a/gtree-perf(新分支 perf/memory)工作,由 PMO 会话 663c09ca 派来查 **gtree 内存占用高**(B14)"), "查 gtree 内存占用高(B14)");
        assert_eq!(h("你由 PMO 会话 663c09ca 派来修安全审查 H1(详见 docs/x.md)。背景:…"), "修安全审查 H1(详见 docs/x.md)");
        assert_eq!(h("你在 /r/app 工作。用户要求:把按钮改成蓝色"), "把按钮改成蓝色");
        assert_eq!(h("You are working in /r/app (branch main). Fix the login bug"), "Fix the login bug");
        // 普通提问原样
        assert_eq!(h("帮我看下这个报错"), "帮我看下这个报错");
        assert_eq!(h("你在干嘛"), "你在干嘛");
        assert_eq!(h("Note: the build is red"), "Note: the build is red");
        assert_eq!(h("人在 Slack 里说:\n\n帮我看下"), "人在 Slack 里说:\n\n帮我看下", "没有开场白:整段原样");
    }

    #[test]
    fn attributes_sessions_by_cwd_not_folder_name() {
        let p = projects("attr");
        write(&p, "-w-gtree", "in-repo", &[prompt(REPO, "2026-01-01T00:00:00Z", "a")]);
        // 从上级目录启动,中途进了仓库:文件夹名是上级目录
        write(&p, "-w", "from-parent", &[
            prompt("/w", "2026-01-02T00:00:00Z", "先看看 /w"),
            prompt("/w/gtree/crates", "2026-01-02T00:01:00Z", "改 gtree"),
            prompt("/w/other", "2026-01-02T00:02:00Z", "别的项目"),
        ]);
        write(&p, "-w-gtree-feat", "other-wt", &[prompt(WT, "2026-01-03T00:00:00Z", "b")]);
        write(&p, "-w-unrelated", "unrelated", &[prompt("/w/unrelated", "2026-01-04T00:00:00Z", "c")]);

        let mut idx = SessionIndex::new(&p);
        idx.refresh();

        // 只给主仓库:`/w/gtree-feat` 不能因为前缀相同被算进 `/w/gtree`
        let only_main = idx.sessions_under(&[PathBuf::from(REPO)]);
        assert_eq!(ids(&only_main), ["from-parent", "in-repo"]);

        let all = idx.sessions_under(&[PathBuf::from(REPO), PathBuf::from(WT)]);
        assert_eq!(ids(&all), ["other-wt", "from-parent", "in-repo"], "按最近活动倒序");

        // 部分属于本仓库的 session 只统计相关部分
        let fp = &all[1];
        assert_eq!((fp.prompts, fp.total_prompts), (1, 3));
        assert_eq!(fp.first_prompt.as_deref(), Some("改 gtree"));
        assert_eq!((fp.started.as_str(), fp.ended.as_str()), ("2026-01-02T00:01:00Z", "2026-01-02T00:01:00Z"));
        assert_eq!(fp.cwds, BTreeSet::from([PathBuf::from("/w/gtree/crates")]));
        // 续接回到范围内最后待过的目录;之后去了 /w/other 不算(不在本仓库)
        assert_eq!(fp.last_cwd.as_deref(), Some(Path::new("/w/gtree/crates")));
    }

    #[test]
    fn session_by_id_ignores_repo_scope() {
        let p = projects("byid");
        write(&p, "-w", "s", &[
            prompt("/w", "2026-01-01T00:00:00Z", "先看看"),
            prompt("/w/other", "2026-01-01T00:01:00Z", "别的项目"),
        ]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        // 协作视图按 id 打开:整段会话都算,不按某个仓库过滤
        let s = idx.session("s").expect("按 id 找得到");
        assert_eq!((s.prompts, s.total_prompts), (2, 2));
        assert_eq!(s.last_cwd.as_deref(), Some(Path::new("/w/other")));
        assert!(idx.session("nope").is_none());
    }

    #[test]
    fn first_prompt_skips_tool_results_meta_and_wrappers() {
        let p = projects("prompt");
        write(&p, "-w-gtree", "s", &[
            rec("user", REPO, "2026-01-01T00:00:01Z", json!({ "isMeta": true, "message": { "content": "skill 说明" } })),
            prompt(REPO, "2026-01-01T00:00:02Z", "<task-notification>后台任务完成</task-notification>"),
            prompt(REPO, "2026-01-01T00:00:03Z", "[Request interrupted by user]"),
            rec("user", REPO, "2026-01-01T00:00:04Z", json!({ "message": { "content": [
                { "type": "tool_result", "tool_use_id": "t1", "content": "文件内容" } ] } })),
            rec("user", REPO, "2026-01-01T00:00:05Z", json!({ "isSidechain": true, "message": { "content": "子 agent 的任务" } })),
            // 图片 + 文字:取文字块
            rec("user", REPO, "2026-01-01T00:00:06Z", json!({ "message": { "content": [
                { "type": "image", "source": { "type": "base64", "data": "AAAA" } },
                { "type": "text", "text": "  这个 diff 应该看到完整代码  " } ] } })),
            reply(REPO, "2026-01-01T00:00:07Z"),
            prompt(REPO, "2026-01-01T00:00:08Z", "第二个问题"),
        ]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let s = &idx.sessions_under(&[PathBuf::from(REPO)])[0];
        assert_eq!(s.first_prompt.as_deref(), Some("这个 diff 应该看到完整代码"));
        assert_eq!(s.prompts, 2);
    }

    #[test]
    fn counts_messages_sent_mid_turn_but_not_task_notifications() {
        let queued = |ts: &str, text: &str, origin: &str| {
            rec("attachment", REPO, ts, json!({ "attachment": {
                "type": "queued_command", "prompt": text, "commandMode": "prompt",
                "origin": { "kind": origin }, "humanTurn": origin == "human" } }))
        };
        let queue_op = |op: &str| {
            json!({ "type": "queue-operation", "operation": op, "timestamp": "2026-01-01T00:00:02Z",
                    "content": "注意代码质量" }).to_string()
        };
        let p = projects("queued");
        write(&p, "-w-gtree", "s", &[
            prompt(REPO, "2026-01-01T00:00:01Z", "第一个问题"),
            queue_op("enqueue"),
            queue_op("remove"),
            queued("2026-01-01T00:00:02Z", "注意代码质量", "human"),
            queued("2026-01-01T00:00:03Z", "后台任务完成", "task-notification"),
            // 旧版本没有 origin:看 commandMode
            rec("attachment", REPO, "2026-01-01T00:00:04Z", json!({ "attachment": {
                "type": "queued_command", "prompt": "旧版插话", "commandMode": "prompt" } })),
        ]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let s = &idx.sessions_under(&[PathBuf::from(REPO)])[0];
        assert_eq!((s.prompts, s.total_prompts), (3, 3));
    }

    #[test]
    fn first_prompt_is_earliest_across_cwds() {
        // 子目录先出现,但它的第一条提问比仓库根目录的晚
        let p = projects("earliest");
        write(&p, "-w", "s", &[
            reply("/w/gtree/docs", "2026-01-01T00:00:00Z"),
            prompt(REPO, "2026-01-01T00:00:01Z", "早的提问"),
            prompt("/w/gtree/docs", "2026-01-01T00:00:02Z", "晚的提问"),
        ]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let s = &idx.sessions_under(&[PathBuf::from(REPO)])[0];
        assert_eq!(s.first_prompt.as_deref(), Some("早的提问"));
        assert_eq!(s.last_cwd.as_deref(), Some(Path::new("/w/gtree/docs")), "最后一条记录在 docs");
    }

    #[test]
    fn title_takes_latest_and_supports_legacy_summary() {
        let p = projects("title");
        write(&p, "-w-gtree", "new", &[
            prompt(REPO, "2026-01-01T00:00:00Z", "q"),
            json!({ "type": "ai-title", "aiTitle": "旧标题" }).to_string(),
            json!({ "type": "ai-title", "aiTitle": "新标题" }).to_string(),
        ]);
        write(&p, "-w-gtree", "legacy", &[
            json!({ "type": "summary", "summary": "旧版标题" }).to_string(),
            prompt(REPO, "2026-01-01T00:00:00Z", "q"),
        ]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let all = idx.sessions_under(&[PathBuf::from(REPO)]);
        let title = |id: &str| all.iter().find(|s| s.session_id == id).unwrap().title.clone();
        assert_eq!(title("new").as_deref(), Some("新标题"));
        assert_eq!(title("legacy").as_deref(), Some("旧版标题"));
    }

    #[test]
    fn tolerates_garbage_unknown_types_and_partial_last_line() {
        let p = projects("garbage");
        let f = write(&p, "-w-gtree", "s", &[
            "不是 json".into(),
            "{\"type\":\"some-future-type\",\"weird\":[1,2]}".into(),
            json!({ "type": "user", "cwd": 42 }).to_string(), // 字段类型不对
            prompt(REPO, "2026-01-01T00:00:00Z", "正常的提问"),
        ]);
        // 会话正在写:最后一行没写完
        std::fs::OpenOptions::new().append(true).open(&f).unwrap()
            .write_all(prompt(REPO, "2026-01-01T00:00:09Z", "写了一半").split_at(30).0.as_bytes()).unwrap();

        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let s = &idx.sessions_under(&[PathBuf::from(REPO)])[0];
        assert_eq!(s.prompts, 1, "半行不计入");
        assert_eq!(s.ended, "2026-01-01T00:00:00Z");
    }

    #[test]
    fn refresh_only_parses_appended_bytes() {
        let p = projects("incr");
        let f = write(&p, "-w-gtree", "s", &[prompt(REPO, "2026-01-01T00:00:00Z", "一")]);
        let other = write(&p, "-w-x", "x", &[prompt("/w/x", "2026-01-01T00:00:00Z", "x")]);
        let mut idx = SessionIndex::new(&p);
        let first = idx.refresh();
        assert_eq!(first.files_read, 2);

        // 没变化:什么都不读
        assert_eq!(idx.refresh(), RefreshStats::default());

        // 追加半行:只等它写完
        let line = format!("{}\n", prompt(REPO, "2026-01-01T00:01:00Z", "二"));
        let (head, tail) = line.split_at(20);
        std::fs::OpenOptions::new().append(true).open(&f).unwrap().write_all(head.as_bytes()).unwrap();
        let st = idx.refresh();
        assert_eq!((st.files_read, st.bytes_read), (0, 0));

        // 写完后:只解析这一行,另一个文件不碰
        std::fs::OpenOptions::new().append(true).open(&f).unwrap().write_all(tail.as_bytes()).unwrap();
        let st = idx.refresh();
        assert_eq!((st.files_read, st.bytes_read), (1, line.len() as u64));
        let s = &idx.sessions_under(&[PathBuf::from(REPO)])[0];
        assert_eq!((s.prompts, s.ended.as_str()), (2, "2026-01-01T00:01:00Z"));

        // 一次读到「整行 + 半行」:半行不能被吞掉,否则它写完后那一行就永远丢了
        let l3 = format!("{}\n", prompt(REPO, "2026-01-01T00:02:00Z", "三"));
        let l4 = format!("{}\n", prompt(REPO, "2026-01-01T00:03:00Z", "四"));
        let (h4, t4) = l4.split_at(20);
        std::fs::OpenOptions::new().append(true).open(&f).unwrap().write_all(format!("{l3}{h4}").as_bytes()).unwrap();
        assert_eq!(idx.refresh().bytes_read, l3.len() as u64);
        std::fs::OpenOptions::new().append(true).open(&f).unwrap().write_all(t4.as_bytes()).unwrap();
        idx.refresh();
        let s = &idx.sessions_under(&[PathBuf::from(REPO)])[0];
        assert_eq!((s.prompts, s.ended.as_str()), (4, "2026-01-01T00:03:00Z"));
        let _ = other;
    }

    #[test]
    fn rewritten_file_is_reparsed_and_deleted_file_dropped() {
        let p = projects("rewrite");
        let f = write(&p, "-w-gtree", "s", &[
            prompt(REPO, "2026-01-01T00:00:00Z", "一"),
            prompt(REPO, "2026-01-01T00:01:00Z", "二"),
        ]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();

        // 变短 = 被重写:旧聚合作废,从头算
        std::fs::write(&f, format!("{}\n", prompt(REPO, "2026-02-01T00:00:00Z", "重写后"))).unwrap();
        assert_eq!(idx.refresh().files_reset, 1);
        let s = &idx.sessions_under(&[PathBuf::from(REPO)])[0];
        assert_eq!((s.prompts, s.first_prompt.as_deref()), (1, Some("重写后")));

        std::fs::remove_file(&f).unwrap();
        assert_eq!(idx.refresh().files_removed, 1);
        assert!(idx.sessions_under(&[PathBuf::from(REPO)]).is_empty());
    }

    #[test]
    fn ignores_subagent_transcripts_and_never_writes() {
        let p = projects("readonly");
        let f = write(&p, "-w-gtree", "parent", &[prompt(REPO, "2026-01-01T00:00:00Z", "q")]);
        write(&p, "-w-gtree/parent/subagents", "agent-1", &[prompt(REPO, "2026-01-01T00:00:01Z", "子任务")]);
        let before = std::fs::read(&f).unwrap();
        let mtime = std::fs::metadata(&f).unwrap().modified().unwrap();

        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        assert_eq!(ids(&idx.sessions_under(&[PathBuf::from(REPO)])), ["parent"]);

        assert_eq!(std::fs::read(&f).unwrap(), before);
        assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), mtime);
    }

    #[test]
    fn compact_summary_is_not_a_prompt() {
        let p = projects("compact");
        write(&p, "-w-gtree", "s", &[
            prompt(REPO, "2026-01-01T00:00:00Z", "真问题"),
            rec("user", REPO, "2026-01-01T01:00:00Z", json!({ "isCompactSummary": true,
                "message": { "content": "This session is being continued from a previous conversation…" } })),
        ]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let s = &idx.sessions_under(&[PathBuf::from(REPO)])[0];
        assert_eq!((s.prompts, s.total_prompts), (1, 1));
    }

    #[test]
    fn transcript_replays_conversation() {
        use crate::transcript::{ChatEntry as E, ToolStatus as T};
        let tool_use = |ts: &str, id: &str| rec("assistant", REPO, ts, json!({ "message": { "content": [
            { "type": "tool_use", "id": id, "name": "Bash", "input": { "command": "ls" } } ] } }));
        let p = projects("transcript");
        let f = write(&p, "-w-gtree", "s", &[
            json!({ "type": "ai-title", "aiTitle": "标题行不进对话" }).to_string(),
            rec("user", REPO, "2026-01-01T00:00:00Z", json!({ "isMeta": true, "message": { "content": "skill 说明" } })),
            prompt(REPO, "2026-01-01T00:00:01Z", "第一个问题"),
            rec("assistant", REPO, "2026-01-01T00:00:02Z", json!({ "message": { "content": [{ "type": "thinking", "thinking": "…" }] } })),
            reply(REPO, "2026-01-01T00:00:03Z"),
            reply(REPO, "2026-01-01T00:00:04Z"), // 连续文字并进同一个气泡
            tool_use("2026-01-01T00:00:05Z", "t1"),
            rec("user", REPO, "2026-01-01T00:00:06Z", json!({ "message": { "content": [
                { "type": "tool_result", "tool_use_id": "t1", "content": "a.txt", "is_error": false } ] } })),
            rec("attachment", REPO, "2026-01-01T00:00:07Z", json!({ "attachment": {
                "type": "queued_command", "prompt": "插一句", "commandMode": "prompt", "origin": { "kind": "human" } } })),
            rec("user", REPO, "2026-01-01T00:00:08Z", json!({ "isSidechain": true, "message": { "content": "子 agent" } })),
            rec("user", REPO, "2026-01-01T01:00:00Z", json!({ "isCompactSummary": true, "message": { "content": "Summary…" } })),
            tool_use("2026-01-01T01:00:01Z", "t2"), // 结果没回来会话就结束了
        ]);
        let entries = load_transcript(&f).unwrap();
        let shape: Vec<String> = entries.iter().map(|e| match e {
            E::User(t) => format!("user:{t}"),
            E::Assistant(t) => format!("assistant:{}", t.replace('\n', "|")),
            E::Tool(t) => format!("tool:{}:{:?}", t.id, t.status),
            E::Notice(t) => format!("notice:{t}"),
        }).collect();
        assert_eq!(shape, [
            "user:第一个问题",
            "assistant:ok|ok",
            "tool:t1:Ok",
            "user:插一句",
            "notice:上下文已压缩,以下接着之前的对话",
            "tool:t2:Interrupted",
        ]);
        let _ = T::Ok;
    }

    #[test]
    fn transcript_keeps_full_prompt_text() {
        let p = projects("fulltext");
        let long = "长".repeat(PROMPT_PREVIEW_CHARS + 50);
        let f = write(&p, "-w-gtree", "s", &[prompt(REPO, "2026-01-01T00:00:00Z", &long)]);
        match &load_transcript(&f).unwrap()[0] {
            ChatEntry::User(t) => assert_eq!(t.chars().count(), PROMPT_PREVIEW_CHARS + 50, "回放要全文,截断只在摘要"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn unix_secs_parses_claude_timestamps() {
        assert_eq!(unix_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_secs("2026-10-06T02:07:29.990Z"), Some(1_791_252_449));
        assert_eq!(unix_secs("2000-02-29T12:00:00Z"), Some(951_825_600)); // 闰日
        assert_eq!(unix_secs("2026-10-06T02:07:29+08:00"), None); // 带偏移的不猜
        assert_eq!(unix_secs("not a time"), None);
        assert_eq!(unix_secs(""), None);
    }

    fn text_reply(cwd: &str, ts: &str, text: &str) -> String {
        rec("assistant", cwd, ts, json!({ "message": { "content": [{ "type": "text", "text": text }] } }))
    }

    #[test]
    fn search_requires_every_term_and_ignores_ascii_case() {
        let p = projects("search");
        write(&p, "-w-gtree", "s", &[
            prompt(REPO, "2026-01-01T00:00:00Z", "这个 Diff 应该看到完整上下文"),
            text_reply(REPO, "2026-01-01T00:00:01Z", "好的,diff 改成全文显示"),
            prompt(REPO, "2026-01-01T00:00:02Z", "上下文太长了"),
        ]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let roots = [PathBuf::from(REPO)];

        let hits = idx.search(&roots, "diff 上下文", 10);
        assert_eq!(hits.len(), 1, "两个词都要有");
        assert_eq!((hits[0].role, hits[0].line), (Role::User, 0));

        let hits = idx.search(&roots, "DIFF", 10);
        assert_eq!(hits.iter().map(|h| h.line).collect::<Vec<_>>(), [1, 0], "最近的在前;不分大小写");
        assert_eq!(hits[0].role, Role::Assistant);
        // 高亮的是原文里的那个词(保留原大小写)
        assert_eq!(&hits[1].snippet[hits[1].highlight.clone()], "Diff");

        assert!(idx.search(&roots, "   ", 10).is_empty());
        assert!(idx.search(&roots, "不存在的词", 10).is_empty());
        assert_eq!(idx.search(&roots, "上下文", 1).len(), 1, "limit 生效");
    }

    #[test]
    fn 不存小写副本_搜索词的命中位置和以前按小写副本找的一样() {
        // 以前的做法:原文、词都只折 ASCII 小写再找。现在直接在原文上找,结果要一模一样
        let old = |text: &str, term: &str| text.to_ascii_lowercase().find(&term.to_ascii_lowercase());
        let texts = [
            "这个 Diff 应该看到完整上下文",
            "前面有中文:GTREE 的 WorkTree 切换,worktree 又一次",
            "ÄÖÜ äöü 不是 ASCII,不折:Straße STRASSE",
            "Kelvin 符号 \u{212A} 和 k 不算同一个(以前也不算)",
            "正则元字符 a.b*c (x|y) [z] 也按字面找",
            "",
        ];
        let terms = ["diff", "DIFF", "上下文", "worktree", "WorkTree", "gtree", "äöü", "ÄÖÜ", "strasse", "straße", "k", "a.b*c", "(x|y)", "[z]", "不存在", "e 的 w"];
        for text in texts {
            for term in terms {
                let t = CiTerm::new(term).unwrap();
                assert_eq!(t.find(text), old(text, term), "{text:?} / {term:?}");
                assert_eq!(t.len, term.to_ascii_lowercase().len());
            }
        }
        // 片段与高亮:中文前文 + 大小写不同的英文词,高亮的是原文里那几个字(保留原大小写)
        let p = projects("search-nofold");
        write(&p, "-w-gtree", "s", &[prompt(REPO, "2026-01-01T00:00:00Z", "先说中文,然后是 GitHub PR 页面的 Diff 视图")]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let hits = idx.search(&[PathBuf::from(REPO)], "github diff", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(&hits[0].snippet[hits[0].highlight.clone()], "GitHub");
        assert_eq!(idx.search(&[PathBuf::from(REPO)], "中文 DIFF", 10).len(), 1);
        assert!(idx.search(&[PathBuf::from(REPO)], "github 没有", 10).is_empty(), "每个词都要有");
    }

    #[test]
    fn has_sessions_under_和列表同一口径() {
        let p = projects("has-sessions");
        write(&p, "-w-gtree", "s", &[prompt(REPO, "2026-01-01T00:00:00Z", "hi")]);
        // 只有回复、没有提问的空会话:不算
        write(&p, "-w-gtree-feat", "empty", &[reply(WT, "2026-01-01T00:00:00Z")]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        assert!(idx.has_sessions_under(&[PathBuf::from(REPO)], Agent::Claude));
        assert!(!idx.has_sessions_under(&[PathBuf::from(REPO)], Agent::Codex));
        assert!(!idx.has_sessions_under(&[PathBuf::from(WT)], Agent::Claude));
        assert!(idx.sessions_under(&[PathBuf::from(WT)]).is_empty());
        assert!(!idx.has_sessions_under(&[PathBuf::from("/elsewhere")], Agent::Claude));
    }

    #[test]
    fn 默认缓存路径在_home_的_gtree_下() {
        let home = std::env::var_os("HOME");
        if let Some(h) = home.filter(|h| !h.is_empty()) {
            assert_eq!(SessionIndex::default_cache_path(), Some(PathBuf::from(h).join(".gtree/session-index.json")));
        }
    }

    #[test]
    fn search_only_looks_inside_roots_and_skips_tool_noise() {
        let p = projects("search-scope");
        write(&p, "-w", "s", &[
            prompt("/w/other", "2026-01-01T00:00:00Z", "needle 在别的项目"),
            prompt(REPO, "2026-01-01T00:00:01Z", "needle 在本仓库"),
            // 工具输出、thinking 不进搜索
            rec("user", REPO, "2026-01-01T00:00:02Z", json!({ "message": { "content": [
                { "type": "tool_result", "tool_use_id": "t", "content": "needle in tool output" } ] } })),
            rec("assistant", REPO, "2026-01-01T00:00:03Z", json!({ "message": { "content": [
                { "type": "thinking", "thinking": "needle in thinking" } ] } })),
        ]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let hits = idx.search(&[PathBuf::from(REPO)], "needle", 10);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("本仓库"));
    }

    #[test]
    fn snippet_is_trimmed_on_char_boundaries_and_flattened() {
        let text = format!("{}关键词\n{}", "前".repeat(SNIPPET_BEFORE + 10), "后".repeat(SNIPPET_AFTER + 10));
        let at = text.find("关键词").unwrap();
        let (snip, hl) = snippet(&text, at, "关键词".len());
        assert_eq!(&snip[hl], "关键词");
        assert!(snip.starts_with('…') && snip.ends_with('…'));
        assert!(!snip.contains('\n'), "换行压成空格");
        assert_eq!(snip.chars().filter(|&c| c == '前').count(), SNIPPET_BEFORE);
        // 命中在开头:没有前缀省略号
        let (snip, hl) = snippet("abc def", 0, 3);
        assert_eq!((snip.as_str(), hl), ("abc def", 0..3));
        // 起点落在英文长词中间:跳过那半截,不留「…or/discover-」这种碎片
        let text = "分支是从最新 main 切的 refactor/discover-hono-vite-plugin-20261007";
        let at = text.find("hono").unwrap();
        let (snip, hl) = snippet(text, at, 4);
        assert!(snip.starts_with("…hono-vite"), "{snip}");
        assert_eq!(&snip[hl], "hono");
        // 前面是中文:照常保留前文
        let text = "之前的页面里没写 Hono Vite 的内容";
        let (snip, _) = snippet(text, text.find("Hono").unwrap(), 4);
        assert!(snip.starts_with("之前的页面里没写"), "{snip}");
    }

    #[test]
    fn search_sees_appended_messages_with_correct_line_numbers() {
        let p = projects("search-incr");
        let f = write(&p, "-w-gtree", "s", &[prompt(REPO, "2026-01-01T00:00:00Z", "旧的")]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        std::fs::OpenOptions::new().append(true).open(&f).unwrap()
            .write_all(format!("{}\n", prompt(REPO, "2026-01-01T00:01:00Z", "新的 needle")).as_bytes()).unwrap();
        idx.refresh();
        let hits = idx.search(&[PathBuf::from(REPO)], "needle", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 1, "行号跨增量累加");
    }

    #[test]
    fn missing_projects_dir_is_empty_not_error() {
        let mut idx = SessionIndex::new("/definitely/not/here");
        assert_eq!(idx.refresh(), RefreshStats::default());
        assert!(idx.sessions_under(&[PathBuf::from(REPO)]).is_empty());
    }

    #[test]
    fn prompt_preview_is_truncated_by_chars() {
        let p = projects("trunc");
        let long = "长".repeat(PROMPT_PREVIEW_CHARS + 50);
        write(&p, "-w-gtree", "s", &[prompt(REPO, "2026-01-01T00:00:00Z", &long)]);
        let mut idx = SessionIndex::new(&p);
        idx.refresh();
        let fp = idx.sessions_under(&[PathBuf::from(REPO)])[0].first_prompt.clone().unwrap();
        assert_eq!(fp.chars().count(), PROMPT_PREVIEW_CHARS);
    }

    #[test]
    fn antigravity_prompt_log_filters_workspace_and_skips_lines_without_id() {
        let home = std::env::temp_dir().join(format!("gtree-agy-log-{}", std::process::id()));
        let dir = home.join(".gemini/antigravity-cli");
        std::fs::create_dir_all(&dir).unwrap();
        let line = |ts: u64, ws: &str, id: Option<&str>| {
            let mut v = json!({ "display": "x", "timestamp": ts, "workspace": ws });
            if let Some(id) = id {
                v["conversationId"] = json!(id);
            }
            v.to_string()
        };
        let text = [
            line(30, "/w/a", Some("c2")),
            line(10, "/w/a", None),
            line(20, "/w/a", Some("c1")),
            line(25, "/w/b", Some("other")),
            "not json".into(),
        ]
        .join("\n");
        std::fs::write(dir.join("history.jsonl"), text).unwrap();
        let log = antigravity_prompt_log(&home, Path::new("/w/a"));
        assert_eq!(log, vec![(20, "c1".to_string()), (30, "c2".to_string())]);
        assert!(antigravity_prompt_log(&home, Path::new("/w/none")).is_empty());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn antigravity_transcript_find_summary_and_load() {
        let home = std::env::temp_dir().join(format!("gtree-agy-sess-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let conv = "39e6820b-2197-49f8-8882-8360296a71bd";
        let logs = home.join(".gemini/antigravity-cli/brain").join(conv).join(".system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        let file = logs.join("transcript.jsonl");
        let lines = [
            json!({
                "type": "USER_INPUT",
                "status": "DONE",
                "created_at": "2026-11-20T09:00:00Z",
                "content": "<USER_REQUEST>\n修一下按钮样式\n</USER_REQUEST>\n<ADDITIONAL_METADATA>x</ADDITIONAL_METADATA>"
            })
            .to_string(),
            json!({
                "type": "PLANNER_RESPONSE",
                "status": "DONE",
                "created_at": "2026-11-20T09:00:05Z",
                "content": "好的，先读一下文件。",
                "tool_calls": [
                    {"name": "read_file", "args": {"Path": "\"/repo/src/ui.rs\""}},
                    {"name": "run_command", "args": {"CommandLine": "\"cargo test\""}}
                ]
            })
            .to_string(),
            json!({
                "type": "GENERIC",
                "status": "ERROR",
                "created_at": "2026-11-20T09:00:10Z",
                "content": "test failed"
            })
            .to_string(),
        ];
        std::fs::write(&file, lines.join("\n") + "\n").unwrap();

        assert_eq!(find_antigravity_transcript(conv, &home).as_deref(), Some(file.as_path()));
        assert!(find_antigravity_transcript("../escape", &home).is_none());

        let summary = antigravity_session_summary(conv, &home, Some(PathBuf::from("/repo"))).unwrap();
        assert_eq!(summary.agent, Agent::Antigravity);
        assert_eq!(summary.first_prompt.as_deref(), Some("修一下按钮样式"));
        assert_eq!(summary.prompts, 1);
        assert_eq!(summary.started, "2026-11-20T09:00:00Z");
        assert_eq!(summary.ended, "2026-11-20T09:00:10Z");

        let entries = load_transcript(&file).unwrap();
        assert_eq!(entries.len(), 4);
        assert!(matches!(&entries[0], ChatEntry::User(s) if s == "修一下按钮样式"));
        assert!(matches!(&entries[1], ChatEntry::Assistant(s) if s == "好的，先读一下文件。"));
        assert!(matches!(&entries[2], ChatEntry::Tool(t) if t.name == "read_file" && t.summary == "读 /repo/src/ui.rs"));
        assert!(matches!(&entries[3], ChatEntry::Tool(t) if t.name == "run_command" && t.summary == "$ cargo test" && t.status == ToolStatus::Failed && t.result == "test failed"));

        // 写进 history.jsonl 后应出现在 SessionIndex 列表和全文搜索结果里
        let agy_dir = home.join(".gemini/antigravity-cli");
        std::fs::write(
            agy_dir.join("history.jsonl"),
            format!(
                "{}\n",
                json!({
                    "display": "修一下按钮样式",
                    "timestamp": 1795165485110_u64,
                    "workspace": REPO,
                    "conversationId": conv
                })
            ),
        )
        .unwrap();
        let mut idx = SessionIndex::new(home.join("no-claude")).with_antigravity(vec![agy_dir]);
        idx.refresh();
        let list = idx.sessions_under(&[PathBuf::from(REPO)]);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].agent, Agent::Antigravity);
        assert_eq!(list[0].session_id, conv);
        assert_eq!(list[0].first_prompt.as_deref(), Some("修一下按钮样式"));
        let hits = idx.search(&[PathBuf::from(REPO)], "按钮样式", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].agent, Agent::Antigravity);

        let _ = std::fs::remove_dir_all(&home);
    }
}
