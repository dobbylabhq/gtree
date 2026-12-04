//! 「看」:把所有项目、所有 worktree 上的 agent 汇总起来,回答「别人在干什么」。
//!
//! 数据全来自已有的地方:agent 状态文件(hook 写的 `<common_dir>/gtree/agent-*.json`)、
//! git(worktree 列表、未提交文件)、账本(依赖边、事件流水)。不调模型。
//!
//! 有两档开销:
//! - [`agents`] 只读状态文件,几毫秒 —— SessionStart 注入用,不能拖慢会话启动;
//! - [`worktrees`] 还要跑 git(分支、未提交文件),几十到几百毫秒 —— MCP 工具用。

use crate::ledger::{DepEdge, Project};
use gtree_core::agent::{AgentPhase, AgentState};
use std::path::{Path, PathBuf};

/// 一个正在(或刚刚)有 agent 的 worktree。
#[derive(Debug, Clone)]
pub struct AgentEntry {
    pub project: String,
    pub project_root: PathBuf,
    /// worktree 目录名
    pub worktree: String,
    pub state: AgentState,
    /// 失联降级后的阶段
    pub phase: AgentPhase,
}

/// 一个 worktree 的现状(含 git 信息)。
#[derive(Debug, Clone)]
pub struct WorktreeEntry {
    pub project: String,
    pub project_root: PathBuf,
    pub name: String,
    pub path: PathBuf,
    pub branch: String,
    pub change_count: u32,
    pub ahead: u32,
    pub behind: u32,
    /// 未提交的文件(相对 worktree 根)
    pub dirty: Vec<String>,
    pub agent: Option<AgentEntry>,
}

pub fn common_dir(root: &Path) -> Option<PathBuf> {
    let repo = gix::open(root).or_else(|_| gix::discover(root)).ok()?;
    Some(repo.common_dir().to_path_buf())
}

/// 路径所在 worktree 的工作目录(子目录归一到 worktree 根)。
pub fn workdir_of(path: &Path) -> Option<PathBuf> {
    gix::discover(path).ok()?.workdir().map(|p| p.to_path_buf())
}

/// 某个路径属于哪个项目(最长前缀匹配)。
pub fn project_of<'a>(projects: &'a [Project], path: &Path) -> Option<&'a Project> {
    let p = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    projects
        .iter()
        .filter(|pr| {
            let r = std::fs::canonicalize(&pr.root).unwrap_or_else(|_| pr.root.clone());
            p.starts_with(&r) || worktree_of_project(&pr.root, &p)
        })
        .max_by_key(|pr| pr.root.as_os_str().len())
}

/// linked worktree 可能不在项目目录下(比如 `../gtree-feat`),按 common dir 判断归属。
fn worktree_of_project(root: &Path, p: &Path) -> bool {
    // p 可能是文件(或还不存在的路径):gix 只从目录往上找仓库,拿文件去找会失败 ——
    // 主仓库目录之外的 worktree 里的文件就被当成「不在任何项目里」(who_touches 给文件路径时踩过)。
    let dir = p.ancestors().find(|a| a.is_dir()).unwrap_or(p);
    match (common_dir(root), common_dir(dir)) {
        (Some(a), Some(b)) => {
            std::fs::canonicalize(&a).unwrap_or(a) == std::fs::canonicalize(&b).unwrap_or(b)
        }
        _ => false,
    }
}

/// 所有项目上的 agent 状态(只读状态文件,快)。按「需要注意 → 忙 → 最近更新」排序。
pub fn agents(projects: &[Project], now: i64) -> Vec<AgentEntry> {
    let mut out = Vec::new();
    for p in projects {
        let Some(common) = common_dir(&p.root) else { continue };
        for (workdir, state) in gtree_core::agent::load_all(&common) {
            let worktree = workdir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let phase = state.effective_phase(now);
            out.push(AgentEntry { project: p.name.clone(), project_root: p.root.clone(), worktree, state, phase });
        }
    }
    out.sort_by_key(|a| (rank(a.phase), -a.state.updated_at));
    out
}

/// 所有项目上的**每一个**会话(同一 worktree 开着几个就有几条),排序同 [`agents`]。
pub fn sessions(projects: &[Project], now: i64) -> Vec<AgentEntry> {
    let mut out = Vec::new();
    for p in projects {
        let Some(common) = common_dir(&p.root) else { continue };
        for state in gtree_core::agent::load_sessions(&common) {
            let worktree = state.workdir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let phase = state.effective_phase(now);
            out.push(AgentEntry { project: p.name.clone(), project_root: p.root.clone(), worktree, state, phase });
        }
    }
    out.sort_by_key(|a| (rank(a.phase), -a.state.updated_at));
    out
}

fn rank(p: AgentPhase) -> u8 {
    match p {
        AgentPhase::Waiting | AgentPhase::Error => 0,
        AgentPhase::Tool | AgentPhase::Working => 1,
        AgentPhase::Idle => 2,
    }
}

/// 所有项目的全部 worktree(跑 git,慢一些)。`with_files` 时带上未提交文件列表。
pub fn worktrees(projects: &[Project], now: i64, with_files: bool) -> Vec<WorktreeEntry> {
    let agents = agents(projects, now);
    let mut out = Vec::new();
    for p in projects {
        let Ok(list) = gtree_core::worktree::list_worktrees(&p.root) else { continue };
        push_entries(p, list, &agents, with_files, &mut out);
    }
    out
}

/// [`worktrees_cached`] 的缓存:项目根 → (.git 签名, 上次跑 git 的时刻, worktree 列表)。
#[derive(Default)]
pub struct WorktreeCache(std::collections::HashMap<PathBuf, (u64, std::time::Instant, Vec<gtree_core::worktree::WorktreeInfo>)>);

/// 要不要重跑 git 拿 worktree 列表:没缓存过、.git 签名变了(提交 / 切分支 / 暂存 / 拉取 / 加删 worktree)、
/// 或者上次跑已经超过 `max_age`(工作区里改文件不动 .git,未提交数只能靠定时兜底)。
pub fn needs_relist(cached: Option<(u64, std::time::Instant)>, sig: u64, now: std::time::Instant, max_age: std::time::Duration) -> bool {
    cached.is_none_or(|(s, at)| s != sig || now.duration_since(at) >= max_age)
}

/// 仓库 `.git` 里和 worktree 列表、分支、暂存、远程跟踪相关的文件的签名(只 stat,不起进程):
/// HEAD / index / packed-refs / FETCH_HEAD、`refs/` 下的各文件、各 linked worktree 的 HEAD / index。
pub fn git_signature(root: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let common = root.join(".git");
    let stamp = |p: &Path, h: &mut std::collections::hash_map::DefaultHasher| {
        if let Ok(m) = std::fs::metadata(p) {
            (p, m.modified().ok(), m.len()).hash(h);
        }
    };
    for f in ["HEAD", "index", "packed-refs", "FETCH_HEAD", "ORIG_HEAD", "MERGE_HEAD", "worktrees"] {
        stamp(&common.join(f), &mut h);
    }
    // refs 下逐个文件(分支多的仓库也就几百个 stat);设个上限兜底
    let mut stack = vec![common.join("refs")];
    let mut seen = 0usize;
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            seen += 1;
            if seen > 20_000 {
                break;
            }
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(p);
            } else {
                stamp(&p, &mut h);
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(common.join("worktrees")) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for d in dirs {
            stamp(&d.join("HEAD"), &mut h);
            stamp(&d.join("index"), &mut h);
        }
    }
    h.finish()
}

/// 同 [`worktrees`](不带文件列表),但每个项目的 worktree 列表按 [`needs_relist`] 复用:.git 没动过、
/// `max_age` 内跑过的项目不再起 git(一个 worktree 约 4 个子进程)。agent 状态每次照读(便宜)。
pub fn worktrees_cached(projects: &[Project], now: i64, cache: &mut WorktreeCache, max_age: std::time::Duration) -> Vec<WorktreeEntry> {
    let agents = agents(projects, now);
    let mut out = Vec::new();
    let t = std::time::Instant::now();
    for p in projects {
        let sig = git_signature(&p.root);
        let cached = cache.0.get(&p.root).map(|(s, at, _)| (*s, *at));
        if needs_relist(cached, sig, t, max_age) {
            let Ok(list) = gtree_core::worktree::list_worktrees(&p.root) else {
                cache.0.remove(&p.root);
                continue;
            };
            cache.0.insert(p.root.clone(), (sig, t, list));
        }
        let list = cache.0[&p.root].2.clone();
        push_entries(p, list, &agents, false, &mut out);
    }
    cache.0.retain(|root, _| projects.iter().any(|p| &p.root == root));
    out
}

fn push_entries(p: &Project, list: Vec<gtree_core::worktree::WorktreeInfo>, agents: &[AgentEntry], with_files: bool, out: &mut Vec<WorktreeEntry>) {
    {
        for w in list {
            let agent = agents.iter().find(|a| same_path(&a.state.workdir, &w.path)).cloned();
            let dirty = if with_files && w.change_count > 0 {
                gtree_core::git_ops::status_entries(&w.path).into_iter().map(|e| e.path).collect()
            } else {
                vec![]
            };
            out.push(WorktreeEntry {
                project: p.name.clone(),
                project_root: p.root.clone(),
                name: w.name,
                path: w.path,
                branch: w.branch,
                change_count: w.change_count,
                ahead: w.ahead,
                behind: w.behind,
                dirty,
                agent,
            });
        }
    }
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(x, y)| x == y)
}

/// 一行描述 agent 现状:「执行中 · 编辑 src/auth.rs(「把登录改成 OAuth」)」
pub fn describe(a: &AgentEntry) -> String {
    let mut s = phase_label(a.phase).to_string();
    if !a.state.detail.is_empty() && a.phase != AgentPhase::Idle {
        s.push_str(" · ");
        s.push_str(&detail_text(&a.state.detail));
    }
    if !a.state.prompt.is_empty() {
        let p = truncate(&a.state.prompt, 60);
        s.push_str(&if crate::en() { format!(" (working on \"{p}\")") } else { format!("(在做「{p}」)") });
    }
    s
}

/// 阶段名(给 agent 读的)。中文沿用 gtree-core 的 `label()`。
pub fn phase_label(p: AgentPhase) -> &'static str {
    if !crate::en() {
        return p.label();
    }
    match p {
        AgentPhase::Idle => "idle",
        AgentPhase::Working => "thinking",
        AgentPhase::Tool => "running a tool",
        AgentPhase::Waiting => "waiting for the user",
        AgentPhase::Error => "error",
    }
}

/// agent 正在做什么的那句话(`gtree_core::agent::tool_summary` / `phase_of` 写进状态文件的,固定中文)
/// 按当前语言给 agent 读。认不出的(用户的提问、命令行、Claude Code 的英文通知原话)原样返回。
pub fn detail_text(d: &str) -> String {
    if !crate::en() {
        return d.to_string();
    }
    let exact = [
        ("编辑文件", "Edit file"),
        ("读文件", "Read file"),
        ("执行命令", "Run command"),
        ("搜索", "Search"),
        ("子任务", "Subtask"),
        ("执行工具", "Run tool"),
        ("等待授权", "Waiting for permission"),
        ("在问你", "Asking the user a question"),
    ];
    if let Some((_, e)) = exact.iter().find(|(z, _)| *z == d) {
        return e.to_string();
    }
    if let Some(x) = d.strip_prefix("编辑 ") {
        // 「编辑 a.rs 等 3 个文件」
        if let Some((first, n)) = x.rsplit_once(" 等 ").and_then(|(f, r)| Some((f, r.strip_suffix(" 个文件")?))) {
            return format!("Edit {first} and {} more files", n.parse::<usize>().map(|n| n.saturating_sub(1)).unwrap_or(0));
        }
        return format!("Edit {x}");
    }
    if let Some(x) = d.strip_prefix("读 ") {
        return format!("Read {x}");
    }
    if let Some(x) = d.strip_prefix("搜索 ") {
        return format!("Search {x}");
    }
    if let Some(x) = d.strip_prefix("子任务:") {
        return format!("Subtask: {x}");
    }
    d.to_string()
}

/// 依赖的依据(`deps::detect` 存进账本的,固定中文)按当前语言给 agent 读。用户手动写的原样返回。
pub fn via_text(via: &str) -> String {
    if !crate::en() {
        return via.to_string();
    }
    const MAP: [(&str, &str); 6] = [
        ("Cargo path 依赖 ", "Cargo path dependency "),
        ("Cargo git 依赖 ", "Cargo git dependency "),
        ("npm 本地依赖 ", "npm local dependency "),
        ("npm git 依赖 ", "npm git dependency "),
        ("npm 依赖 ", "npm dependency "),
        ("Go 依赖 ", "Go dependency "),
    ];
    for (zh, en) in MAP {
        if let Some(rest) = via.strip_prefix(zh) {
            return format!("{en}{rest}");
        }
    }
    via.to_string()
}

/// 列表的分隔符:中文「、」,英文「, 」。
pub fn sep() -> &'static str {
    crate::tr("、", ", ")
}

pub fn truncate(s: &str, n: usize) -> String {
    let s = s.trim().replace('\n', " ");
    if s.chars().count() <= n {
        s
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// 项目的依赖描述(依赖谁 / 被谁依赖),给人和 agent 读。
pub fn describe_deps(deps: &[DepEdge], projects: &[Project], root: &Path) -> Vec<String> {
    let name = |p: &Path| {
        projects
            .iter()
            .find(|pr| same_path(&pr.root, p))
            .map(|pr| pr.name.clone())
            .unwrap_or_else(|| p.display().to_string())
    };
    let (dependents, dependencies) = crate::deps::neighbors(deps, root);
    let mut out = Vec::new();
    let en = crate::en();
    for e in dependencies {
        let (n, via) = (name(&e.to), via_text(&e.via));
        out.push(if en { format!("depends on {n} ({via})") } else { format!("依赖 {n}({via})") });
    }
    for e in dependents {
        let (n, via) = (name(&e.from), via_text(&e.via));
        out.push(if en { format!("depended on by {n} ({via})") } else { format!("被 {n} 依赖({via})") });
    }
    out
}

/// 这个仓库里可以复用的 worktree,写成给 agent 看的一段话;没有就是 None。
/// 会话开头说一次(SessionStart),用户提到 worktree 时再说一次(UserPromptSubmit):
/// agent 要新开 worktree 时先想到复用,而不是又 `git worktree add` 一个。
pub fn reusable_note(cwd: &Path) -> Option<String> {
    let list = gtree_core::worktree::reusable(cwd, &workdir_of(cwd).unwrap_or_else(|| cwd.to_path_buf()));
    reusable_text(&list)
}

/// Agent 正要在 `repo` 里 `git worktree add`:那个仓库有空闲的 worktree 时,拦下这一次用的话。
/// 会话开头那段只说会话所在的仓库;Agent 跑去别的仓库新建(cd 过去、`git -C`)时只有这里能提醒到。
pub fn worktree_add_note(repo: &Path) -> Option<String> {
    let wd = workdir_of(repo).unwrap_or_else(|| repo.to_path_buf());
    let list = gtree_core::worktree::reusable_with(repo, &wd, Some(std::time::Duration::from_secs(3)));
    let mut s = reusable_text(&list)?;
    s.push_str(if crate::en() {
        "\nSo gtree held back this `git worktree add` once. If none of them fits, run the same command again — it won't be stopped a second time."
    } else {
        "\n所以这次 `git worktree add` 先拦下了。上面的都不合适的话,再执行一次原命令就行,不会再拦。"
    });
    Some(s)
}

/// 一条 shell 命令里有没有 `git worktree add`,有的话它是对哪个目录做的:`git -C <目录>` > 前面 `cd <目录>` > 会话目录。
/// 只认常见写法(`&&` / `;` / `||` / 换行连起来的几段),认不出就当没有 —— 宁可少拦。
pub fn worktree_add_target(command: &str, cwd: &Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let resolve = |base: &Path, raw: &str| -> PathBuf {
        let raw = raw.trim_matches(|c| c == '"' || c == '\'');
        let p = match (raw.strip_prefix("~"), &home) {
            (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with('/') => h.join(rest.trim_start_matches('/')),
            _ => PathBuf::from(raw),
        };
        if p.is_absolute() { p } else { base.join(p) }
    };
    let mut dir = cwd.to_path_buf();
    let flat = command.replace("&&", "\n").replace("||", "\n").replace(';', "\n");
    for seg in flat.lines() {
        let words: Vec<&str> = seg.split_whitespace().collect();
        match words.as_slice() {
            ["cd", to, ..] => dir = resolve(&dir, to),
            _ => {}
        }
        let Some(g) = words.iter().position(|w| *w == "git" || w.ends_with("/git")) else { continue };
        let rest = &words[g + 1..];
        let Some(wt) = rest.iter().position(|w| *w == "worktree") else { continue };
        if rest.get(wt + 1) != Some(&"add") {
            continue;
        }
        let at = rest[..wt].iter().position(|w| *w == "-C").and_then(|i| rest.get(i + 1));
        return Some(at.map(|d| resolve(&dir, d)).unwrap_or(dir));
    }
    None
}

fn reusable_text(list: &[gtree_core::worktree::Reusable]) -> Option<String> {
    let first = list.first()?;
    let base = gtree_core::git_ops::default_branch(&first.path);
    let en = crate::en();
    let mut s = if en {
        format!(
            "[gtree] This repo has {} reusable worktree(s) (branch already merged into {base}, no uncommitted changes, no session using it):\n",
            list.len()
        )
    } else {
        format!(
            "[gtree] 这个仓库里有 {} 个可以复用的 worktree(分支已合并进 {base}、没有未提交改动、没有会话在用):\n",
            list.len()
        )
    };
    for r in list.iter().take(5) {
        s.push_str(&if en {
            format!("- {} (was branch {})\n", r.path.display(), r.branch)
        } else {
            format!("- {}(原分支 {})\n", r.path.display(), r.branch)
        });
    }
    if list.len() > 5 {
        s.push_str(&if en { format!("- …and {} more\n", list.len() - 5) } else { format!("- …另外 {} 个\n", list.len() - 5) });
    }
    s.push_str(&if en {
        format!(
            "When you need a new worktree, reuse one of these instead of running `git worktree add`:\n\
             `cd <path above> && git fetch origin {base} && git switch -c <new-branch> origin/{base}`\n\
             Dependencies (node_modules etc.) are already installed there, which saves an install."
        )
    } else {
        format!(
            "需要新开 worktree 时优先复用其中一个,不要再 `git worktree add`:\n\
             `cd <上面的路径> && git fetch origin {base} && git switch -c <新分支> origin/{base}`\n\
             依赖(node_modules 等)已经装好,省一次安装。"
        )
    });
    Some(s)
}

/// 用户这句话在说 worktree(要开新的、换一个之类):这时再提一次可复用的。
pub fn mentions_worktree(prompt: &str) -> bool {
    let p = prompt.to_lowercase();
    p.contains("worktree") || p.contains("工作树") || p.contains("ワークツリー")
}

/// 会话开始时注入给 agent 的一段话:别处有谁在干活、本项目的依赖、可用的工具。
/// 只读状态文件和账本,必须快(SessionStart 会等它)。没什么可说时返回 None,不打扰。
pub fn session_context(
    projects: &[Project],
    deps: &[DepEdge],
    cwd: &Path,
    own_session: &str,
    now: i64,
    progress: Option<String>,
) -> Option<String> {
    let me = project_of(projects, cwd);
    let my_root = me.map(|p| p.root.clone());
    // 依赖图上的邻居项目(上下游),它们的动静和我最相关
    let neighbor = |root: &Path| -> bool {
        my_root.as_ref().is_some_and(|m| {
            deps.iter().any(|e| (same_path(&e.from, m) && same_path(&e.to, root)) || (same_path(&e.to, m) && same_path(&e.from, root)))
        })
    };
    let mut lines: Vec<(u8, String)> = Vec::new();
    for a in agents(projects, now) {
        if a.state.session == own_session || same_path(&a.state.workdir, cwd) {
            continue;
        }
        // 太久没动静的空闲会话不提(一小时)
        if a.phase == AgentPhase::Idle && now - a.state.updated_at > 3600 {
            continue;
        }
        let same_project = my_root.as_ref().is_some_and(|m| same_path(m, &a.project_root));
        let pri = if same_project { 0 } else if neighbor(&a.project_root) { 1 } else { 2 };
        let where_ = match (same_project, crate::en()) {
            (true, true) => format!("worktree {} (same project)", a.worktree),
            (true, false) => format!("同项目的 worktree {}", a.worktree),
            (false, _) => format!("{} / {}", a.project, a.worktree),
        };
        lines.push((pri, format!("- {where_}{}{}", crate::tr(":", ": "), describe(&a))));
    }
    lines.sort_by_key(|l| l.0);
    lines.truncate(8);
    // 同一个工作区里的其他会话:共用目录、没有 git 隔离,最容易撞车,单列出来并给出会话 id(tell 要用)
    let same_wt: Vec<String> = sessions(projects, now)
        .iter()
        .filter(|a| a.state.session != own_session && same_path(&a.state.workdir, cwd))
        .filter(|a| !(a.phase == AgentPhase::Idle && now - a.state.updated_at > 3600))
        .map(|a| {
            let id = crate::guard::short(&a.state.session);
            if crate::en() { format!("- session {id}: {}", describe(a)) } else { format!("- 会话 {id}:{}", describe(a)) }
        })
        .collect();

    let dep_lines = my_root.as_ref().map(|r| describe_deps(deps, projects, r)).unwrap_or_default();
    if lines.is_empty() && same_wt.is_empty() && dep_lines.is_empty() && progress.is_none() {
        return None;
    }
    let en = crate::en();
    let mut s = String::from(crate::tr("[gtree] 你不是一个人在干活。", "[gtree] You're not the only one working here."));
    if let Some(p) = me {
        s.push_str(&if en { format!(" You're in project \"{}\".", p.name) } else { format!("你在项目「{}」。", p.name) });
    }
    s.push('\n');
    // 先说这条线上次做到哪:接手的人最先要知道的
    if let Some(p) = &progress {
        s.push_str(p);
    }
    if !same_wt.is_empty() {
        s.push_str(crate::tr(
            "同一个工作区里还开着别的会话(你们共用这个目录、没有 git 隔离,改同一个文件会直接互相覆盖):\n",
            "Other sessions are open in this same worktree (you share the directory with no git isolation — editing the same file overwrites each other):\n",
        ));
        for l in &same_wt {
            s.push_str(l);
            s.push('\n');
        }
        s.push_str(crate::tr(
            "要动同一块代码,先用 tell 跟对方商量谁先改。\n",
            "Before touching the same code, use tell to agree with them on who goes first.\n",
        ));
    }
    if !lines.is_empty() {
        s.push_str(crate::tr("其他 agent 现在:\n", "Other agents right now:\n"));
        for (_, l) in &lines {
            s.push_str(l);
            s.push('\n');
        }
    }
    if !dep_lines.is_empty() {
        s.push_str(crate::tr("本项目的依赖关系:\n", "This project's dependencies:\n"));
        for l in dep_lines.iter().take(8) {
            s.push_str(&format!("- {l}\n"));
        }
    }
    s.push_str(crate::tr(
        "需要时可以用 gtree 的 MCP 工具:who_is_working(谁在干什么)、who_touches(谁在改某个文件)、\
         project_deps(项目依赖)、history(某条线之前做过什么)、recall(搜以前所有会话里问过 / 做过的事)、\
         ask(问另一个 agent,由它的分身回答,不打扰它)、tell(给另一个会话本人留话,商量谁先改)。\
         改共享的代码(尤其是别的项目依赖的部分)之前,先看看有没有人也在改。",
        "gtree MCP tools you can use when needed: who_is_working (who's doing what), who_touches (who's editing a file), \
         project_deps (project dependencies), history (what was done on a worktree before), recall (search what past sessions \
         asked / did), ask (ask another agent — its fork answers, the agent itself isn't interrupted), tell (leave a message for \
         another session itself, e.g. to agree on who edits first). Before changing shared code (especially parts other \
         projects depend on), check whether someone else is changing it too.",
    ));
    Some(s)
}

/// 「3 分钟前」这类相对时间。
pub fn ago(now: i64, ts: i64) -> String {
    let d = (now - ts).max(0);
    if crate::en() {
        return match d {
            0..=59 => "just now".into(),
            60..=3599 => format!("{} min ago", d / 60),
            3600..=86_399 => format!("{} h ago", d / 3600),
            _ => format!("{} days ago", d / 86_400),
        };
    }
    match d {
        0..=59 => "刚刚".into(),
        60..=3599 => format!("{} 分钟前", d / 60),
        3600..=86_399 => format!("{} 小时前", d / 3600),
        _ => format!("{} 天前", d / 86_400),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn relist_when_signature_changes_or_too_old() {
        use super::needs_relist;
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let max = Duration::from_secs(60);
        assert!(needs_relist(None, 1, t0, max));
        assert!(!needs_relist(Some((1, t0)), 1, t0 + Duration::from_secs(10), max));
        assert!(needs_relist(Some((1, t0)), 2, t0 + Duration::from_secs(10), max));
        assert!(needs_relist(Some((1, t0)), 1, t0 + max, max));
    }

    #[test]
    fn git_signature_sees_commit_and_branch_but_not_plain_edits() {
        use super::git_signature;
        let dir = std::env::temp_dir().join(format!("gtree-sig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(args)
                .current_dir(&dir)
                .env("GIT_AUTHOR_DATE", "@1000 +0000")
                .env("GIT_COMMITTER_DATE", "@1000 +0000")
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "--allow-empty", "-m", "a"]);
        let s0 = git_signature(&dir);
        assert_eq!(s0, git_signature(&dir), "没动就不变");
        // mtime 精度不够时也要看得出来:新建分支会多出一个 refs 文件
        git(&["branch", "feat"]);
        let s1 = git_signature(&dir);
        assert_ne!(s0, s1);
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        assert_eq!(s1, git_signature(&dir), "只改工作区不动 .git");
        git(&["add", "a.txt"]);
        assert_ne!(s1, git_signature(&dir), "暂存动了 index");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn worktree_add_target_follows_cd_and_dash_c() {
        use super::worktree_add_target as t;
        use std::path::{Path, PathBuf};
        let cwd = Path::new("/w/portal");
        let home = PathBuf::from(std::env::var("HOME").unwrap());
        // 截图里那条:先 cd 到别的仓库再新建
        assert_eq!(
            t("cd ~/x/websites && git fetch -q origin main && git worktree add -q -b fix/a ~/x/wt/a origin/main", cwd),
            Some(home.join("x/websites"))
        );
        assert_eq!(t("git -C ../other worktree add ../wt -b b", cwd), Some(PathBuf::from("/w/portal/../other")));
        assert_eq!(t("git worktree add /tmp/a", cwd), Some(cwd.to_path_buf()));
        assert_eq!(t("git worktree list", cwd), None);
        assert_eq!(t("git worktree remove /tmp/a; echo add", cwd), None);
        assert_eq!(t("ls", cwd), None);
    }

    use super::*;

    #[test]
    fn session_context_follows_language() {
        let progress = Some("The previous session on this worktree (ended just now, 1 turns):\n".to_string());
        crate::set_english(true);
        let s = session_context(&[], &[], Path::new("/nonexistent"), "me", 0, progress.clone()).unwrap();
        assert!(s.starts_with("[gtree] You're not the only one working here.") && s.contains("who_is_working (who's doing what)"), "{s}");
        assert!(!s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "{s}");
        assert_eq!(ago(0, -120), "2 min ago");
        assert_eq!(detail_text("编辑 src/a.rs"), "Edit src/a.rs");
        assert_eq!(detail_text("编辑 a.rs 等 3 个文件"), "Edit a.rs and 2 more files");
        assert_eq!(detail_text("$ cargo test"), "$ cargo test");
        assert_eq!(via_text("npm 依赖 @x/ui"), "npm dependency @x/ui");
        assert_eq!(phase_label(AgentPhase::Waiting), "waiting for the user");
        crate::set_english(false);
        let s = session_context(&[], &[], Path::new("/nonexistent"), "me", 0, progress).unwrap();
        assert!(s.starts_with("[gtree] 你不是一个人在干活。"));
        assert_eq!(ago(0, -120), "2 分钟前");
        assert_eq!(detail_text("编辑 src/a.rs"), "编辑 src/a.rs");
    }
}
