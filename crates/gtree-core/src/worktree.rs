use anyhow::Result;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct WorktreeInfo {
    /// 展示名（工作目录的最后一级目录名）
    pub name: String,
    /// 该 worktree 的工作目录
    pub path: PathBuf,
    /// 当前签出的分支（detached 时是 `(短oid)` 这样的**显示用**字符串）
    pub branch: String,
    /// HEAD 是否游离。`branch` 在这种情况下不是分支名 —— 调用方要判断这件事,
    /// 读这个字段,别去解析 `branch` 的括号格式。
    pub is_detached: bool,
    /// 短 HEAD oid
    pub head: String,
    /// 是否为主工作树（main repo）
    pub is_main: bool,
    /// 是否被 git 锁定
    pub is_locked: bool,
    /// 工作区是否有未提交改动
    pub is_dirty: bool,
    /// 未提交改动的文件数(working tree 相对 HEAD,含暂存/未暂存/未跟踪)
    pub change_count: u32,
    /// 未提交改动的行数(相对 HEAD,暂存未暂存一起算;未跟踪的文本文件按整个文件算新增)
    pub lines_added: u32,
    pub lines_removed: u32,
    /// 其中未跟踪的新文件数
    pub new_files: u32,
    /// 改到的文件数,未跟踪目录按里面的文件逐个算(`change_count` 是 `git status` 的条数,一个新目录只算 1)
    pub changed_files: u32,
    /// 相对上游的未推送 / 未拉取提交数(无上游时为 0)
    pub ahead: u32,
    pub behind: u32,
}

impl WorktreeInfo {
    /// AI 工具自己临时建的 worktree(见 [`is_ai_temp_path`])。
    pub fn is_ai_temp(&self) -> bool {
        is_ai_temp_path(&self.path)
    }
}

/// AI 工具为子任务临时建的 worktree:Claude Code 的 `isolation: worktree` 子 agent 放在
/// `<仓库>/.claude/worktrees/agent-*`,用完即删。名字是一串随机串,用户没建过它 ——
/// 界面上归组折叠,也不参与重叠预警(它的改动会被父会话收回去,报了只是噪音)。
pub fn is_ai_temp_path(path: &Path) -> bool {
    let parts: Vec<_> = path.components().map(|c| c.as_os_str()).collect();
    parts.windows(2).any(|w| w[0] == ".claude" && w[1] == "worktrees")
}

/// 可以拿来接着干别的事的 worktree:分支已合并进主分支、没有未提交改动、没有会话在用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reusable {
    pub path: PathBuf,
    /// 原来的分支(detached 时是 `(短oid)`)
    pub branch: String,
}

/// 这个仓库里可复用的 worktree(不含 `except` 自己)。主工作树、加了锁的、AI 工具临时建的不算。
///
/// SessionStart hook 里调,会阻塞会话启动(超时 5 秒),所以:
/// - **先做不调 git 的筛选**(主工作树 / 锁 / 有会话在用);
/// - 「合没合」先查 gtree 界面算好存下的结果([`write_merged_cache`])—— 认 squash 合并要试合并一次,
///   一个分支就要零点几秒到一秒,10 个 worktree 的仓库实测整个 hook 跑了 9 秒;没查到的只做一次
///   `merge-base --is-ancestor`(几十毫秒),认不出 squash 合并就算了,宁可少说;
/// - 最后才跑 `git status`。
pub fn reusable(start: &Path, except: &Path) -> Vec<Reusable> {
    reusable_with(start, except, None)
}

/// 同 [`reusable`],但给了时限时,缓存和祖先判断都认不出的分支再试合并一次(认得出 squash 合并),
/// 总共最多花这么久。Agent 正要 `git worktree add` 时用:那一刻值得多等一两秒,
/// 漏掉一个 squash 合并过的空闲 worktree 就又新建一个(用户报过)。
pub fn reusable_with(start: &Path, except: &Path, thorough: Option<std::time::Duration>) -> Vec<Reusable> {
    let deadline = thorough.map(|d| std::time::Instant::now() + d);
    let Ok(repo) = gix::discover(start) else { return Vec::new() };
    let main = repo.main_repo().unwrap_or(repo);
    let merged = read_merged_cache(main.common_dir());
    let Ok(linked) = main.worktrees() else { return Vec::new() };
    let mut out = Vec::new();
    for proxy in linked {
        if proxy.is_locked() {
            continue;
        }
        let Ok(wt) = proxy.into_repo() else { continue };
        let Some(path) = wt.workdir().map(|p| p.to_path_buf()) else { continue };
        if same_dir(&path, except) || is_ai_temp_path(&path) || in_temp_dir(&path) || !path.exists() {
            continue;
        }
        if !crate::agent::sessions_for(&path).is_empty() {
            continue;
        }
        // 刚切过分支 / 提交过的:多半有人正在用 —— 会话开在别的仓库、cd 过来干活的 Agent,按 worktree 找不到它的会话
        // (用户报过:A 仓库的会话刚在 B 仓库的一个 worktree 上切了新分支,这里还把它当空闲的推荐出去)
        if recently_moved(wt.git_dir(), std::time::Duration::from_secs(2 * 3600)) {
            continue;
        }
        let head = wt.head_id().ok().map(|id| id.to_string()).unwrap_or_default();
        let name = wt.head_name().ok().flatten().map(|n| n.shorten().to_string());
        // detached 的按 HEAD 那个提交问
        let rev = name.clone().unwrap_or_else(|| head.clone());
        if rev.is_empty() {
            continue;
        }
        let quick = name.as_ref().is_some_and(|n| merged.contains(n)) || crate::git_ops::is_merged_fast(&path, &rev);
        if !quick && deadline.is_none() {
            continue;
        }
        if !crate::git_ops::status_paths(&path).is_empty() {
            continue;
        }
        // 试合并放在最后、只对干净的做,并且守着时限
        if !quick
            && !(deadline.is_some_and(|d| std::time::Instant::now() < d)
                && name.as_ref().is_some_and(|n| crate::git_ops::is_merged(&path, n)))
        {
            continue;
        }
        let branch = name.unwrap_or_else(|| format!("({})", &head[..head.len().min(7)]));
        out.push(Reusable { path, branch });
    }
    out
}

/// worktree 的 HEAD 最近动过没有(切分支、提交、reset 都会往 `logs/HEAD` 追加一行)。
/// 不看 index:`git status` 也会刷新它,连我们自己查一次都会碰到。
fn recently_moved(git_dir: &Path, within: std::time::Duration) -> bool {
    std::fs::metadata(git_dir.join("logs").join("HEAD"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < within)
}

fn merged_cache_path(common_dir: &Path) -> PathBuf {
    common_dir.join("gtree").join("merged-branches")
}

/// 记下已合并进主分支的分支名(gtree 界面算完 `merged_refs` 后调),给 hook 里的 [`reusable`] 用。
pub fn write_merged_cache(start: &Path, merged: &[String]) {
    let Ok(repo) = gix::discover(start) else { return };
    let path = merged_cache_path(repo.common_dir());
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    let _ = std::fs::write(path, merged.join("\n"));
}

/// 记下平台上 MR 已合并的分支名(gtree 界面查完 MR 后调)。和 [`write_merged_cache`] 分两个文件,
/// 两边各自后台写、互不覆盖;读的时候合起来。
pub fn write_mr_merged_cache(start: &Path, merged: &[String]) {
    let Ok(repo) = gix::discover(start) else { return };
    let path = repo.common_dir().join("gtree").join("mr-merged-branches");
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    let _ = std::fs::write(path, merged.join("\n"));
}

fn read_merged_cache(common_dir: &Path) -> std::collections::HashSet<String> {
    [merged_cache_path(common_dir), common_dir.join("gtree").join("mr-merged-branches")]
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .flat_map(|s| s.lines().map(str::to_string).collect::<Vec<_>>())
        .collect()
}

/// 在系统临时目录里(别的工具 / 会话临时建的,随时会被清掉):不推荐复用。
fn in_temp_dir(path: &Path) -> bool {
    let p = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let tmp = std::env::temp_dir().canonicalize().unwrap_or_else(|_| std::env::temp_dir());
    p.starts_with(&tmp) || ["/tmp", "/private/tmp", "/var/folders", "/private/var/folders"].iter().any(|t| p.starts_with(t))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || a.canonicalize().ok().is_some_and(|x| b.canonicalize().ok().is_some_and(|y| x == y))
}

/// 解析「同一个 workspace」的标识：所有共享同一 git common dir 的工作树同属一个
/// workspace。返回该 workspace 的主工作树根目录（用于打开/重载）。
///
/// 入参可以是 workspace 内任意子目录、主仓库目录，或某个 linked worktree 目录，
/// 都会被归一到同一个主仓库根。
pub fn discover_workspace_root(start: &Path) -> Result<PathBuf> {
    let repo = gix::discover(start)?;
    // main_repo() 取得共享 common dir 对应的主仓库；其 workdir 即 workspace 根。
    let main = repo.main_repo().unwrap_or(repo);
    let root = main
        .workdir()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| main.git_dir().to_path_buf());
    // 归一成真实路径:同一个仓库从不同写法进来(`/tmp` 与 `/private/tmp`、`/var/folders` 与 `/private/var/folders`、
    // 带 `//`、经符号链接)时,gix 原样给回各自的写法 —— 从 linked worktree 进来的则是 git 记下的真实路径。
    // 不归一的话同一个仓库会开成两个项目(侧栏出现两个同名项目,监听、刷新各跑一份)。
    Ok(canonical(&root))
}

/// 真实路径(解开符号链接、去掉 `.` / `..` / 多余的 `/`);路径不存在等失败时原样返回。
pub fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// `start`(文件夹)所在的那棵工作树的根:主工作树或某个 linked worktree 的目录。
/// 和 [`discover_workspace_root`] 的区别:那个归一到主仓库,这个停在 `start` 自己所在的 worktree。
pub fn worktree_of(start: &Path) -> Result<PathBuf> {
    let repo = gix::discover(start)?;
    Ok(repo.workdir().map(|p| p.to_path_buf()).unwrap_or_else(|| repo.git_dir().to_path_buf()))
}

/// 这个目录在不在某个 git 仓库里。
pub fn is_git_repo(path: &Path) -> bool {
    gix::discover(path).is_ok()
}

/// 还不是 git 仓库的普通文件夹:当成只有一条线(就是它自己)的项目,
/// 侧栏、开 AI 会话、看文件照常用;没有分支、HEAD 和改动统计。
pub fn plain_folder(path: &Path) -> WorktreeInfo {
    WorktreeInfo {
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned()),
        path: path.to_path_buf(),
        branch: String::new(),
        is_detached: false,
        head: String::new(),
        is_main: true,
        is_locked: false,
        is_dirty: false,
        change_count: 0,
        lines_added: 0,
        lines_removed: 0,
        new_files: 0,
        changed_files: 0,
        ahead: 0,
        behind: 0,
    }
}

/// 列出某个 workspace（由 repo_path 所属的 common dir 决定）下的全部工作树。
///
/// 第一项始终是主工作树，其余为 linked worktree，顺序稳定。
pub fn list_worktrees(repo_path: &PathBuf) -> Result<Vec<WorktreeInfo>> {
    // discover 容忍传入子目录或 worktree 目录，统一拿到一个可用的 Repository。
    let repo = gix::discover(repo_path).or_else(|_| gix::open(repo_path))?;
    // 锚定到主仓库，保证从任意 worktree 进入都能枚举到完整集合。
    let main = repo.main_repo().unwrap_or_else(|_| repo.clone());

    let mut result = Vec::new();

    // 主工作树
    result.push(build_info(&main, true, false));

    // linked worktrees（共享同一 common dir）
    if let Ok(worktrees) = main.worktrees() {
        for proxy in worktrees {
            let is_locked = proxy.is_locked();
            match proxy.into_repo() {
                Ok(wt_repo) => result.push(build_info(&wt_repo, false, is_locked)),
                Err(e) => tracing::warn!("worktree into_repo failed: {e}"),
            }
        }
    }

    // 顺序要稳定:`worktrees()` 是读 `.git/worktrees` 目录的顺序,不保证每次一样 —— 顺序一变,界面上按下标记的
    // 「当前选中第几条」就指到了别的线上。主工作树在最前,其余按目录排
    result[1..].sort_by(|a, b| a.path.cmp(&b.path));
    Ok(result)
}

fn build_info(repo: &gix::Repository, is_main: bool, is_locked: bool) -> WorktreeInfo {
    let path = repo
        .workdir()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| repo.git_dir().to_path_buf());

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());

    let head = repo
        .head_id()
        .ok()
        .map(|id| {
            let hex = id.to_string();
            hex.chars().take(7).collect::<String>()
        })
        .unwrap_or_default();

    let head_name = repo.head_name().ok().flatten();
    let is_detached = head_name.is_none();
    let branch = head_name
        .map(|name| name.shorten().to_string())
        .unwrap_or_else(|| {
            if head.is_empty() {
                "HEAD".into()
            } else {
                format!("({head})")
            }
        });

    let (ahead, behind) = crate::git_ops::ahead_behind(&path).unwrap_or((0, 0));
    let mut info = WorktreeInfo {
        name,
        path,
        branch,
        is_detached,
        head,
        is_main,
        is_locked,
        is_dirty: false,
        change_count: 0,
        lines_added: 0,
        lines_removed: 0,
        new_files: 0,
        changed_files: 0,
        ahead,
        behind,
    };
    refresh_changes(&mut info);
    info
}

/// 只重算未提交改动(侧栏「+N −M」、改动数):`git status` + 有改动时再数行。
/// 只改了工作区文件(`.git` 没动:HEAD、分支、上游都没变)时用它刷新这一条,不必重列全部 worktree。
pub fn refresh_changes(info: &mut WorktreeInfo) {
    // 用 git status(继承全局 exclude),避免 gix 误报(如 .DS_Store)
    let change_count = crate::git_ops::status_paths(&info.path).len() as u32;
    let stat = if change_count > 0 { crate::git_ops::uncommitted_lines(&info.path) } else { Default::default() };
    info.is_dirty = change_count > 0;
    info.change_count = change_count;
    info.lines_added = stat.added;
    info.lines_removed = stat.removed;
    info.new_files = stat.new_files;
    info.changed_files = stat.files;
}


#[cfg(test)]
mod tests {
    use super::is_ai_temp_path;
    use std::path::Path;

    /// 同一个仓库换几种写法(多余的 `/`、经符号链接、子目录、linked worktree)进来,归一到同一个项目根。
    #[test]
    fn 同一个仓库不同写法_根一样() {
        use super::discover_workspace_root;
        use std::process::Command;
        let base = std::env::temp_dir().join(format!("gtree-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let ok = Command::new("git").args(args).current_dir(dir).output().unwrap().status.success();
            assert!(ok, "git {args:?}");
        };
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("sub/a.txt"), "a").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        let wt = base.join("wt");
        git(&repo, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
        let link = base.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&repo, &link).unwrap();
        let want = std::fs::canonicalize(&repo).unwrap();
        let double = std::path::PathBuf::from(format!("{}//repo", base.display()));
        let mut ways = vec![repo.clone(), double, repo.join("sub"), wt.clone()];
        if cfg!(unix) {
            ways.push(link);
        }
        for p in ways {
            assert_eq!(discover_workspace_root(&p).unwrap(), want, "{}", p.display());
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ai_temp_worktrees_are_recognized() {
        assert!(is_ai_temp_path(Path::new("/w/gtree/.claude/worktrees/agent-a587912e39f49a6d0")));
        assert!(!is_ai_temp_path(Path::new("/w/gtree")));
        assert!(!is_ai_temp_path(Path::new("/w/.claude-worktrees/feat-feed")));
        assert!(!is_ai_temp_path(Path::new("/w/gtree/.claude/agents")));
    }

    /// 真实仓库:已合并 + 干净 = 可复用;有改动、没合并、在临时目录里的都不算。
    /// 放在 target/ 下而不是系统临时目录 —— 临时目录里的 worktree 本来就不推荐复用。
    #[test]
    fn 可复用的_worktree() {
        use super::reusable;
        use std::process::Command;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("reusable-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_AUTHOR_DATE", "@1000 +0000")
                .env("GIT_COMMITTER_DATE", "@1000 +0000")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
        // done:分支已合并(就在 main 上);dirty:已合并但有改动;open:有自己的提交、没合并
        git(&repo, &["worktree", "add", "-q", "-b", "done", "../done"]);
        git(&repo, &["worktree", "add", "-q", "-b", "dirty", "../dirty"]);
        std::fs::write(root.join("dirty/x.txt"), "x").unwrap();
        git(&repo, &["worktree", "add", "-q", "-b", "open", "../open"]);
        git(&root.join("open"), &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "wip"]);

        // 刚建的都算「最近动过」(可能有人正在用),不推荐
        assert!(reusable(&repo, &repo).is_empty());
        for n in ["done", "dirty", "open"] {
            let log = repo.join(".git/worktrees").join(n).join("logs/HEAD");
            assert!(Command::new("touch").args(["-t", "202001010000"]).arg(&log).status().unwrap().success());
        }
        let got: Vec<String> = reusable(&repo, &repo).into_iter().map(|r| r.branch).collect();
        assert_eq!(got, vec!["done".to_string()]);
        // 自己所在的那个不推荐给自己
        assert!(reusable(&repo, &root.join("done")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
