//! 常用 Git 写操作。
//!
//! 写操作(push/pull/fetch/rebase/commit/branch)统一 shell 调系统 `git` ——
//! 继承用户的认证(ssh/https 凭证)、hooks、config,最可靠;读操作仍走 gix。

use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct OpResult {
    pub ok: bool,
    /// 合并后的 stdout+stderr(已 trim),用于提示
    pub output: String,
}

impl OpResult {
    /// 取末行作为简短提示(git 常把关键信息放最后)。
    pub fn summary(&self) -> String {
        self.output
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .to_string()
    }
}

fn run(dir: &Path, args: &[&str]) -> OpResult {
    run_env(dir, args, &[])
}

/// 执行 git 并把 `input` 写进它的标准输入(`git apply -` 读补丁)。
pub(crate) fn run_input(dir: &Path, args: &[&str], input: &[u8]) -> OpResult {
    use std::io::Write;
    use std::process::Stdio;
    let child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return OpResult { ok: false, output: format!("无法执行 git: {e}") },
    };
    if let Some(mut stdin) = child.stdin.take() {
        // 写失败(git 提前退出)时下面的 wait 会带回它的报错
        let _ = stdin.write_all(input);
    }
    match child.wait_with_output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
            let err = String::from_utf8_lossy(&o.stderr);
            if !err.trim().is_empty() {
                if !s.is_empty() {
                    s.push('\n');
                }
                s.push_str(&err);
            }
            OpResult { ok: o.status.success(), output: s.trim().to_string() }
        }
        Err(e) => OpResult { ok: false, output: format!("无法执行 git: {e}") },
    }
}

/// 带额外环境变量执行 git(如 `GIT_EDITOR=true` 防止 continue 类操作卡在编辑器)。
fn run_env(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> OpResult {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    match cmd.output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
            let err = String::from_utf8_lossy(&o.stderr);
            if !err.trim().is_empty() {
                if !s.is_empty() {
                    s.push('\n');
                }
                s.push_str(&err);
            }
            OpResult {
                ok: o.status.success(),
                output: s.trim().to_string(),
            }
        }
        Err(e) => OpResult {
            ok: false,
            output: format!("无法执行 git: {e}"),
        },
    }
}

/// push;当前分支无 upstream 时自动 `push -u origin HEAD`(新分支首推不再失败)。
pub fn push(dir: &Path) -> OpResult {
    let has_upstream = run(
        dir,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .ok;
    if has_upstream {
        run(dir, &["push"])
    } else {
        run(dir, &["push", "-u", "origin", "HEAD"])
    }
}

/// 推送指定分支到 origin(无需 checkout;`-u` 顺带建立跟踪,幂等)。
pub fn push_branch(dir: &Path, name: &str) -> OpResult {
    run(dir, &["push", "-u", "origin", name])
}

/// 推送 tag 到 origin。
pub fn push_tag(dir: &Path, name: &str) -> OpResult {
    let refspec = format!("refs/tags/{name}");
    run(dir, &["push", "origin", &refspec])
}

/// 和远端分叉了(领先、落后都有),而且远端独有的提交**改动内容本地都已经有了** —— 典型的「变基 / 改写过提交」:
/// 这时拉取会把旧提交合并回来、推送会被拒,该做的是覆盖远端(`push_force`)。
/// 远端有本地没有的改动(别人推了新东西)时返回 false:不能覆盖。没有上游也是 false。
pub fn rewritten_vs_upstream(dir: &Path) -> bool {
    let count = |args: &[&str]| {
        let r = run(dir, args);
        if r.ok { r.output.trim().parse::<u32>().ok() } else { None }
    };
    let Some(behind) = count(&["rev-list", "--count", "HEAD..@{u}"]) else { return false };
    let Some(ahead) = count(&["rev-list", "--count", "@{u}..HEAD"]) else { return false };
    if behind == 0 || ahead == 0 {
        return false;
    }
    // 远端独有、且本地没有同样改动的提交数
    count(&["rev-list", "--count", "--cherry-pick", "--right-only", "--no-merges", "HEAD...@{u}"]) == Some(0)
}

/// 强制推送(用 --force-with-lease,比 --force 安全:仅当远程未被他人更新时才覆盖)。
pub fn push_force(dir: &Path) -> OpResult {
    run(dir, &["push", "--force-with-lease"])
}

/// reset 到某个目标。`mode` 为 "soft" / "mixed" / "hard"。
pub fn reset(dir: &Path, mode: &str, target: &str) -> OpResult {
    let flag = format!("--{mode}");
    run(dir, &["reset", &flag, target])
}

/// revert 某个提交(生成一个撤销该提交的新提交,不打开编辑器)。
pub fn revert(dir: &Path, oid: &str) -> OpResult {
    run(dir, &["revert", "--no-edit", oid])
}

/// 在指定提交上创建分支(不切换)。
pub fn branch_create_at(dir: &Path, name: &str, oid: &str) -> OpResult {
    run(dir, &["branch", name, oid])
}

/// 在指定提交上打 tag。
pub fn tag_create(dir: &Path, name: &str, oid: &str) -> OpResult {
    run(dir, &["tag", name, oid])
}

pub fn pull(dir: &Path) -> OpResult {
    run(dir, &["pull"])
}

/// pull --rebase(本地提交变基到远程之上,不产生 merge commit)。
pub fn pull_rebase(dir: &Path) -> OpResult {
    run(dir, &["pull", "--rebase"])
}

/// 把指定分支合并进当前分支(不开编辑器;冲突时保留 MERGING 状态由用户解决)。
pub fn merge(dir: &Path, branch: &str) -> OpResult {
    run(dir, &["merge", "--no-edit", branch])
}

/// cherry-pick 某提交到当前分支。
pub fn cherry_pick(dir: &Path, oid: &str) -> OpResult {
    run(dir, &["cherry-pick", oid])
}

pub fn fetch(dir: &Path) -> OpResult {
    run(dir, &["fetch", "--all", "--prune"])
}

/// 把一个普通文件夹变成 git 仓库(`git init`)。用系统的 git,默认分支名等跟着用户自己的配置走。
pub fn init(dir: &Path) -> OpResult {
    run(dir, &["init"])
}

/// 仓库「进行中」操作的类型(merge / rebase / cherry-pick 因冲突或中途停下)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingOpKind {
    Merging,
    Rebasing,
    CherryPicking,
}

impl PendingOpKind {
    pub fn label(&self) -> &'static str {
        match self {
            PendingOpKind::Merging => "merge",
            PendingOpKind::Rebasing => "rebase",
            PendingOpKind::CherryPicking => "cherry-pick",
        }
    }
}

/// 仓库进行中状态:类型 + 当前冲突(未解决)文件列表。
/// 冲突全部解决后 `conflicts` 为空,但状态仍在(等待 continue)。
#[derive(Debug, Clone)]
pub struct PendingState {
    pub kind: PendingOpKind,
    pub conflicts: Vec<String>,
}

/// 检测 worktree 是否处于 merge / rebase / cherry-pick 进行中状态。
/// 用 `git rev-parse --git-path` 解析状态文件路径 —— 它会正确处理 linked worktree
/// 的 gitdir 间接(`.git` 文件指向 `<common>/worktrees/<name>/`),直接拼 `.git/xxx` 不行。
pub fn pending_state(dir: &Path) -> Option<PendingState> {
    let r = run(
        dir,
        &[
            "rev-parse",
            "--git-path", "rebase-merge",
            "--git-path", "rebase-apply",
            "--git-path", "MERGE_HEAD",
            "--git-path", "CHERRY_PICK_HEAD",
        ],
    );
    if !r.ok {
        return None;
    }
    let mut lines = r.output.lines();
    // rev-parse 输出的路径相对于执行目录(-C dir),相对路径需拼回 dir
    let mut next_path = || -> Option<std::path::PathBuf> {
        let p = Path::new(lines.next()?.trim());
        Some(if p.is_absolute() { p.to_path_buf() } else { dir.join(p) })
    };
    let rebase_merge = next_path()?;
    let rebase_apply = next_path()?;
    let merge_head = next_path()?;
    let cherry_head = next_path()?;

    // rebase 优先(rebase 中 cherry-pick 内部状态也可能存在)
    let kind = if rebase_merge.exists() || rebase_apply.exists() {
        PendingOpKind::Rebasing
    } else if merge_head.exists() {
        PendingOpKind::Merging
    } else if cherry_head.exists() {
        PendingOpKind::CherryPicking
    } else {
        return None;
    };

    let conflicts = {
        let r = run(dir, &["diff", "--name-only", "--diff-filter=U"]);
        if r.ok {
            r.output
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        } else {
            vec![]
        }
    };
    Some(PendingState { kind, conflicts })
}

/// 中止进行中的 merge,回到 merge 前状态。
pub fn merge_abort(dir: &Path) -> OpResult {
    run(dir, &["merge", "--abort"])
}

/// 冲突解决后继续 merge(自动暂存全部;GIT_EDITOR=true 防卡编辑器)。
pub fn merge_continue(dir: &Path) -> OpResult {
    let add = run(dir, &["add", "-A"]);
    if !add.ok {
        return add;
    }
    run_env(dir, &["merge", "--continue"], &[("GIT_EDITOR", "true")])
}

/// 中止进行中的 rebase,回到 rebase 前状态。
pub fn rebase_abort(dir: &Path) -> OpResult {
    run(dir, &["rebase", "--abort"])
}

/// 冲突解决后继续 rebase(自动暂存全部;GIT_EDITOR=true 防卡编辑器)。
pub fn rebase_continue(dir: &Path) -> OpResult {
    let add = run(dir, &["add", "-A"]);
    if !add.ok {
        return add;
    }
    run_env(dir, &["rebase", "--continue"], &[("GIT_EDITOR", "true")])
}

/// 中止进行中的 cherry-pick。
pub fn cherry_pick_abort(dir: &Path) -> OpResult {
    run(dir, &["cherry-pick", "--abort"])
}

/// 冲突解决后继续 cherry-pick(自动暂存全部;GIT_EDITOR=true 防卡编辑器)。
pub fn cherry_pick_continue(dir: &Path) -> OpResult {
    let add = run(dir, &["add", "-A"]);
    if !add.ok {
        return add;
    }
    run_env(dir, &["cherry-pick", "--continue"], &[("GIT_EDITOR", "true")])
}

pub fn rebase(dir: &Path, onto: &str) -> OpResult {
    run(dir, &["rebase", onto])
}

/// 暂存全部 + 提交。
pub fn commit_all(dir: &Path, message: &str) -> OpResult {
    let add = run(dir, &["add", "-A"]);
    if !add.ok {
        return add;
    }
    run(dir, &["commit", "-m", message])
}

/// 暂存全部并并入上次提交(amend)。`message` 为空 = 保留原提交信息。
pub fn commit_amend(dir: &Path, message: &str) -> OpResult {
    let add = run(dir, &["add", "-A"]);
    if !add.ok {
        return add;
    }
    if message.trim().is_empty() {
        run(dir, &["commit", "--amend", "--no-edit"])
    } else {
        run(dir, &["commit", "--amend", "-m", message])
    }
}

/// 丢弃全部未提交改动:已跟踪文件恢复到 HEAD(含取消暂存),未跟踪的新文件删除。
/// `git clean -fd` 默认尊重 .gitignore(忽略的构建产物不会被删)。
pub fn discard_all(dir: &Path) -> OpResult {
    let restore = run(dir, &["restore", "--source=HEAD", "--staged", "--worktree", "--", "."]);
    let clean = run(dir, &["clean", "-fd"]);
    OpResult {
        ok: restore.ok && clean.ok,
        output: [restore.output, clean.output]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

/// 丢弃单个文件的未提交改动:已跟踪 → 恢复到 HEAD(含取消暂存);未跟踪 → 删除。
/// 两条命令都跑以覆盖任意类型(对不匹配的类型是无害 no-op / pathspec 报错);
/// 只要其一成功即视为成功。
pub fn discard_file(dir: &Path, path: &str) -> OpResult {
    let restore = run(dir, &["restore", "--source=HEAD", "--staged", "--worktree", "--", path]);
    let clean = run(dir, &["clean", "-fd", "--", path]);
    let ok = restore.ok || clean.ok;
    // 成功时优先展示生效的那条输出;失败则合并两条便于排查
    let output = if ok {
        if restore.ok { restore.output } else { clean.output }
    } else {
        [restore.output, clean.output]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    OpResult { ok, output }
}

pub fn branch_create(dir: &Path, name: &str) -> OpResult {
    run(dir, &["checkout", "-b", name])
}

pub fn branch_switch(dir: &Path, name: &str) -> OpResult {
    run(dir, &["checkout", name])
}

pub fn branch_delete(dir: &Path, name: &str) -> OpResult {
    run(dir, &["branch", "-D", name])
}

/// 删除远程分支(`git push origin --delete <name>`)。
pub fn branch_delete_remote(dir: &Path, name: &str) -> OpResult {
    run(dir, &["push", "origin", "--delete", name])
}

/// 删除本地 + 远程分支。
pub fn branch_delete_both(dir: &Path, name: &str) -> OpResult {
    let local = branch_delete(dir, name);
    let remote = branch_delete_remote(dir, name);
    OpResult {
        ok: local.ok && remote.ok,
        output: format!("[本地]\n{}\n\n[远程]\n{}", local.output, remote.output),
    }
}

pub fn tag_delete(dir: &Path, name: &str) -> OpResult {
    run(dir, &["tag", "-d", name])
}

/// 删除远程 tag(`git push origin --delete refs/tags/<name>`)。
pub fn tag_delete_remote(dir: &Path, name: &str) -> OpResult {
    let refspec = format!("refs/tags/{name}");
    run(dir, &["push", "origin", "--delete", &refspec])
}

/// 删除本地 + 远程 tag。
pub fn tag_delete_both(dir: &Path, name: &str) -> OpResult {
    let local = tag_delete(dir, name);
    let remote = tag_delete_remote(dir, name);
    OpResult {
        ok: local.ok && remote.ok,
        output: format!("[本地]\n{}\n\n[远程]\n{}", local.output, remote.output),
    }
}

/// 从 clone URL 推导仓库目录名(去掉尾部斜杠与 `.git` 后缀)。
/// 兼容 https / ssh(`git@host:org/repo.git`)两种形式。
pub fn clone_dir_name(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    let name = trimmed
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("repo");
    let name = name.strip_suffix(".git").unwrap_or(name);
    if name.is_empty() {
        "repo".into()
    } else {
        name.to_string()
    }
}

/// clone 仓库到 `parent_dir/<仓库名>`(shell 调系统 git,继承用户认证)。
/// 返回 (结果, 目标目录)。
pub fn clone(url: &str, parent_dir: &Path) -> (OpResult, std::path::PathBuf) {
    let target = parent_dir.join(clone_dir_name(url));
    if target.exists() {
        return (
            OpResult {
                ok: false,
                output: format!("目标目录已存在: {}", target.display()),
            },
            target,
        );
    }
    let target_str = target.to_string_lossy().to_string();
    let r = run(parent_dir, &["clone", url.trim(), &target_str]);
    (r, target)
}

/// 在 workspace 下新建一个 worktree(新分支)。
/// `main_dir` 为主工作树目录;新 worktree 建在其同级 `<repo>-<branch>` 目录。
pub fn worktree_add(main_dir: &Path, branch: &str) -> OpResult {
    let sanitized: String = branch
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let base = main_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "wt".into());
    let parent = main_dir.parent().unwrap_or(main_dir);
    let new_path = parent.join(format!("{base}-{sanitized}"));
    let new_path_str = new_path.to_string_lossy().to_string();
    run(
        main_dir,
        &["worktree", "add", &new_path_str, "-b", branch],
    )
}

/// 删除一个 worktree。`from_dir` 为执行命令的目录(用主工作树),`target` 为要删除的 worktree 路径。
/// 使用 --force 以便删除有未提交改动的 worktree(调用方需先二次确认)。
pub fn worktree_remove(from_dir: &Path, target: &str) -> OpResult {
    run(from_dir, &["worktree", "remove", "--force", target])
}

/// 一条 stash 记录。
#[derive(Debug, Clone)]
pub struct StashEntry {
    /// reflog 选择子,如 `stash@{0}`
    pub reflog: String,
    /// 栈索引(0 = 最新)
    pub index: usize,
    /// 描述(git 的 %gs,如 "WIP on main: abc1234 ...")
    pub message: String,
    /// 相对时间(%cr,如 "2 hours ago")
    pub date: String,
}

/// 列出当前 worktree 的 stash 栈(最新在前)。
pub fn stash_list(dir: &Path) -> Vec<StashEntry> {
    // 用 \x1f 分隔字段,避免描述里有空格/冒号干扰解析
    let r = run(
        dir,
        &["stash", "list", "--pretty=format:%gd%x1f%cr%x1f%gs"],
    );
    if !r.ok {
        return vec![];
    }
    r.output
        .lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .filter_map(|(i, line)| {
            let mut it = line.split('\u{1f}');
            let reflog = it.next()?.to_string();
            let date = it.next().unwrap_or("").to_string();
            let message = it.next().unwrap_or("").to_string();
            Some(StashEntry {
                reflog,
                index: i,
                message,
                date,
            })
        })
        .collect()
}

/// 暂存当前改动。`message` 可为空(git 自动生成 WIP 描述)。
pub fn stash_push(dir: &Path, message: &str, include_untracked: bool, keep_index: bool) -> OpResult {
    let mut args: Vec<&str> = vec!["stash", "push"];
    if include_untracked {
        args.push("-u");
    }
    if keep_index {
        args.push("--keep-index");
    }
    if !message.trim().is_empty() {
        args.push("-m");
        args.push(message);
    }
    run(dir, &args)
}

/// 应用某个 stash(保留栈)。`reflog` 形如 `stash@{0}`。
pub fn stash_apply(dir: &Path, reflog: &str) -> OpResult {
    run(dir, &["stash", "apply", reflog])
}

/// 弹出某个 stash(应用并从栈移除)。
pub fn stash_pop(dir: &Path, reflog: &str) -> OpResult {
    run(dir, &["stash", "pop", reflog])
}

/// 丢弃某个 stash。
pub fn stash_drop(dir: &Path, reflog: &str) -> OpResult {
    run(dir, &["stash", "drop", reflog])
}

/// 工作区改动的文件路径列表(`git status --porcelain`,完全继承 git 的
/// .gitignore / 全局 excludesfile / .git/info/exclude,与命令行 git 一致)。
/// 用它而非 gix status,避免 gix 因不加载全局 exclude 误报(如 .DS_Store)。
pub fn status_paths(dir: &Path) -> Vec<String> {
    status_paths_filtered(dir, false, false)
}

/// 未提交改动的行数统计(侧栏「+24 −3」)。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LineStat {
    pub added: u32,
    pub removed: u32,
    /// 未跟踪的新文件数
    pub new_files: u32,
    /// 改到的文件数(已跟踪的 + 新文件;未跟踪目录按里面的文件逐个算,和 `git status` 的条数不同)
    pub files: u32,
}

/// 工作区相对 HEAD 改了多少行:`git diff HEAD --numstat`(暂存、未暂存一起),再加上未跟踪文件 ——
/// 文本文件整个算新增;二进制、超过 1MB 的不数行(只算进 `new_files`)。还没有提交(HEAD 不存在)时只数未跟踪的。
pub fn uncommitted_lines(dir: &Path) -> LineStat {
    let mut st = LineStat::default();
    let r = run(dir, &["diff", "HEAD", "--numstat"]);
    if r.ok {
        for l in r.output.lines() {
            let mut it = l.split('\t');
            // 二进制文件是「-\t-」,parse 失败按 0
            let a = it.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
            let d = it.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
            st.added = st.added.saturating_add(a);
            st.removed = st.removed.saturating_add(d);
            st.files += 1;
        }
    }
    let r = run(dir, &["ls-files", "--others", "--exclude-standard", "-z"]);
    if r.ok {
        for f in r.output.split('\0').filter(|f| !f.is_empty()) {
            st.new_files += 1;
            st.files += 1;
            st.added = st.added.saturating_add(text_lines(&dir.join(f)));
        }
    }
    st
}

/// 文本文件的行数;二进制(前 8KB 里有 NUL)或超过 1MB 的算 0。
fn text_lines(path: &Path) -> u32 {
    let Ok(meta) = std::fs::metadata(path) else { return 0 };
    if !meta.is_file() || meta.len() > 1 << 20 {
        return 0;
    }
    let Ok(bytes) = std::fs::read(path) else { return 0 };
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return 0;
    }
    let n = bytes.iter().filter(|&&b| b == b'\n').count();
    // 最后一行没有换行符也算一行
    (n + usize::from(bytes.last().is_some_and(|&b| b != b'\n'))) as u32
}

/// 同 status_paths,但未跟踪目录展开为具体文件(`-uall`):Diff 视图需要逐文件,
/// 否则未跟踪目录会以末尾带 `/` 的单条出现,树/列表里渲染成空文件名。
pub fn status_paths_all(dir: &Path) -> Vec<String> {
    status_paths_filtered(dir, false, true)
}

/// 仅「未暂存」改动的路径:工作区侧有变化(porcelain XY 的 Y 非空格)或未跟踪(??)。
/// 已全部暂存(等待提交)的文件不算 —— 重叠预警用此口径:暂存 = 用户已确认的改动,
/// 不再视为「正在修改中」。未跟踪目录展开为具体文件(文件级重叠才有意义)。
pub fn unstaged_paths(dir: &Path) -> Vec<String> {
    status_paths_filtered(dir, true, true)
}

fn status_paths_filtered(dir: &Path, unstaged_only: bool, untracked_all: bool) -> Vec<String> {
    // 不走 run():它会 trim() 整体输出,porcelain 首行的前导空格(XY 的 X 位)
    // 会被吃掉,按字节位解析 Y 状态就会错位。这里直接取原始 stdout。
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(["status", "--porcelain"]);
    if untracked_all {
        // 未跟踪目录展开为逐个文件,避免末尾 `/` 的目录条目
        cmd.arg("-uall");
    }
    let raw = match cmd
        .output()
    {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => return vec![],
    };
    raw.lines()
        .filter(|l| l.len() > 3)
        .filter(|l| {
            if !unstaged_only {
                return true;
            }
            // XY:X=暂存区状态,Y=工作区状态;Y 非空格(含 ?? 未跟踪)= 未暂存改动
            l.as_bytes().get(1).map(|&y| y != b' ').unwrap_or(false)
        })
        .map(|l| {
            // 行格式:前 2 字符是状态码(XY),其后是空白 + 路径。
            // 跳过 2 位状态码再 trim_start,稳健处理 ` M `/`A  `/`?? ` 等不同间距。
            let rest = l.get(2..).unwrap_or("").trim_start();
            // 重命名为 `old -> new`,取新路径
            let path = match rest.find(" -> ") {
                Some(i) => &rest[i + 4..],
                None => rest,
            };
            path.trim().trim_matches('"').to_string()
        })
        .filter(|p| !p.is_empty())
        .collect()
}

/// 一条工作区状态记录(`git status --porcelain=v2`,区分暂存区与工作区)。
#[derive(Debug, Clone)]
pub struct StatusEntry {
    pub path: String,
    /// 暂存区(index)状态码('M'/'A'/'D'/'R'…);'.' = 无已暂存改动
    pub index: char,
    /// 工作区状态码;'.' = 无未暂存改动
    pub worktree: char,
    /// 未跟踪的新文件
    pub untracked: bool,
    /// 冲突(unmerged)
    pub conflicted: bool,
}

impl StatusEntry {
    /// 暂存区中有该文件的改动(可能仍有未暂存部分)。
    pub fn staged(&self) -> bool {
        !self.untracked && !self.conflicted && self.index != '.'
    }
    /// 有未暂存内容(工作区改动 / 未跟踪 / 冲突)。
    pub fn unstaged(&self) -> bool {
        self.untracked || self.conflicted || self.worktree != '.'
    }
}

/// 解析 porcelain v2 的一行。
/// 格式(path 可能含空格,故按字段数 splitn):
/// - `1 XY sub mH mI mW hH hI path`
/// - `2 XY sub mH mI mW hH hI Xscore path\torigPath`(取新 path)
/// - `u XY sub m1 m2 m3 mW h1 h2 h3 path`
/// - `? path` / `! path`
fn parse_status_v2_line(line: &str) -> Option<StatusEntry> {
    let (tag, rest) = line.split_once(' ')?;
    let xy_chars = |s: &str| {
        let mut c = s.chars();
        Some((c.next()?, c.next()?))
    };
    match tag {
        "1" => {
            let (index, worktree) = xy_chars(rest.split(' ').next()?)?;
            let path = rest.splitn(8, ' ').nth(7)?.to_string();
            Some(StatusEntry { path, index, worktree, untracked: false, conflicted: false })
        }
        "2" => {
            let (index, worktree) = xy_chars(rest.split(' ').next()?)?;
            let tail = rest.splitn(9, ' ').nth(8)?;
            let path = tail.split('\t').next()?.to_string();
            Some(StatusEntry { path, index, worktree, untracked: false, conflicted: false })
        }
        "u" => {
            let path = rest.splitn(10, ' ').nth(9)?.to_string();
            Some(StatusEntry { path, index: '.', worktree: '.', untracked: false, conflicted: true })
        }
        "?" => Some(StatusEntry {
            path: rest.to_string(),
            index: '.',
            worktree: '.',
            untracked: true,
            conflicted: false,
        }),
        _ => None,
    }
}

/// 工作区状态列表(staged / unstaged / untracked / conflicted 区分)。
pub fn status_entries(dir: &Path) -> Vec<StatusEntry> {
    // 用 git 默认口径(未跟踪目录折叠成单条 `? dir/`),与 worktree 卡片的
    // change_count(status_paths)保持一致,避免「卡片 5 / 面板 35」对不上。
    // 整目录未跟踪时路径形如 `pdftool/`,渲染层负责把尾斜杠目录显示成文件夹名。
    let r = run(dir, &["status", "--porcelain=v2"]);
    if !r.ok {
        return vec![];
    }
    r.output
        .lines()
        .filter_map(parse_status_v2_line)
        .collect()
}

/// 暂存单个文件。
pub fn stage_file(dir: &Path, path: &str) -> OpResult {
    run(dir, &["add", "--", path])
}

/// 取消暂存单个文件(改动保留在工作区)。
pub fn unstage_file(dir: &Path, path: &str) -> OpResult {
    run(dir, &["restore", "--staged", "--", path])
}

/// 暂存全部改动(含未跟踪)。
pub fn stage_all(dir: &Path) -> OpResult {
    run(dir, &["add", "-A"])
}

/// 取消全部暂存(改动保留在工作区)。
pub fn unstage_all(dir: &Path) -> OpResult {
    run(dir, &["restore", "--staged", "--", "."])
}

/// 只提交暂存区(与 commit_all 不同,不自动 add)。
pub fn commit_staged(dir: &Path, message: &str) -> OpResult {
    run(dir, &["commit", "-m", message])
}

// ───────────────────────── Merge Request / Pull Request ─────────────────────────

/// 「新建 MR/PR」请求:浏览器可直接打开的创建页链接。
#[derive(Debug, Clone)]
pub struct MrRequest {
    pub url: String,
    pub source: String,
    pub target: String,
    /// push 阶段的输出(供 toast 附带展示;未 push 时为空)
    pub push_output: String,
}

/// origin 的 remote URL(无 origin 时 None)。
pub fn remote_url(dir: &Path) -> Option<String> {
    let r = run(dir, &["remote", "get-url", "origin"]);
    if r.ok && !r.output.trim().is_empty() {
        Some(r.output.trim().to_string())
    } else {
        None
    }
}

/// 某 ref 是否存在(`refspec` 为完整形式,如 `refs/heads/x` / `refs/remotes/origin/x`)。
fn ref_exists(dir: &Path, refspec: &str) -> bool {
    run(dir, &["show-ref", "--verify", "--quiet", refspec]).ok
}

/// 仓库默认(主)分支:优先 origin/HEAD 指向;否则依次找 main / master;兜底 "main"。
/// 已合并进主分支的引用集合(本地分支名 + `origin/x` 远程分支名)。
///
/// 判定规则与托管平台「创建 MR 显示无变更」一致 —— 两步:
/// 1. **快路径**:tip 是主分支祖先(`git branch --all --merged`),常规 merge;
/// 2. **试合并**:其余分支逐个 `git merge-tree --write-tree <主> <分支>`
///    (纯内存合并,不碰工作区/索引),合并后的树 == 主分支树 ⇒ 该分支
///    再发 MR 不会有任何 diff ⇒ 已合并。**覆盖 squash / rebase 合并**;
///    有冲突或有真实新改动的分支自然不满足。需 git ≥ 2.38,老版本
///    merge-tree 调用失败即自动退化为仅快路径。
///
/// 比较目标优先 `origin/<主分支>`(自动 fetch 后比本地新,远端刚合的
/// MR 能更快被识别);排除主分支自身及其远程对应、origin/HEAD 指针。
/// 成本:仅对非祖先分支各跑一次 merge-tree 子进程,放后台调用。
/// 比较基准:优先 `origin/<主分支>` —— 自动 fetch 后它比本地新,远端刚合掉的
/// MR 能更早被认出来。
fn merge_target(dir: &Path, base: &str) -> String {
    if ref_exists(dir, &format!("refs/remotes/origin/{base}")) {
        format!("origin/{base}")
    } else {
        base.to_string()
    }
}

/// 试合并:`<r>` 并进 `<target>` 后的树是否与 target 现有的树完全一致。
/// 一致 ⇒ 这个分支再发 MR 不会有任何 diff ⇒ 已经合过了(**squash / rebase 也算**)。
///
/// `merge-tree --write-tree` 是纯内存合并,不碰工作区和索引。需要 git ≥ 2.38,
/// 老版本调用失败会返回 false,退化成只认祖先关系。
fn merges_clean_into(dir: &Path, target: &str, target_tree: &str, r: &str) -> bool {
    let out = run(dir, &["merge-tree", "--write-tree", target, r]);
    // 成功时首行是合并树 oid;有冲突则 exit≠0(ok=false),自然不算已合并
    out.ok && out.output.lines().next().map(str::trim) == Some(target_tree)
}

/// `<r>` 是不是 `<target>` 的祖先(常规 merge 的快路径)。
fn is_ancestor(dir: &Path, r: &str, target: &str) -> bool {
    run(dir, &["merge-base", "--is-ancestor", r, target]).ok
}

/// **单个**分支是否已合并进主分支。判定规则与 [`merged_refs`] 完全一致
/// (含 squash / rebase),区别只是范围。
///
/// 存在的理由是成本:`merged_refs` 要给仓库里**每个**分支定状态,几百个分支就是
/// 几百次 merge-tree 子进程(实测 350 分支的仓库要 7 秒)。而「这几个 worktree
/// 各自的分支合了没」只需要问几次 —— 别为了几个答案把整个仓库算一遍。
pub fn is_merged(dir: &Path, branch: &str) -> bool {
    if branch.is_empty() {
        return false;
    }
    let base = default_branch(dir);
    if branch == base || branch == format!("origin/{base}") {
        return false; // 主分支自身谈不上「合并进主分支」
    }
    let target = merge_target(dir, &base);
    if is_ancestor(dir, branch, &target) {
        return true;
    }
    let tree = run(dir, &["rev-parse", &format!("{target}^{{tree}}")]);
    if !tree.ok {
        return false;
    }
    merges_clean_into(dir, &target, tree.output.trim(), branch)
}

/// 只认常规合并(分支是主分支的祖先),一次 `merge-base --is-ancestor`,几十毫秒。
/// squash / rebase 合并认不出 —— 要认得出用 [`is_merged`](要试合并,慢)。
pub fn is_merged_fast(dir: &Path, rev: &str) -> bool {
    if rev.is_empty() {
        return false;
    }
    let base = default_branch(dir);
    if rev == base || rev == format!("origin/{base}") {
        return false;
    }
    is_ancestor(dir, rev, &merge_target(dir, &base))
}

pub fn merged_refs(dir: &Path) -> Vec<String> {
    let base = default_branch(dir);
    let target = merge_target(dir, &base);
    let origin_base = format!("origin/{base}");
    let skip = |n: &str| {
        n.is_empty()
            || n == base
            || n == origin_base
            || n == "origin/HEAD"
            || n.starts_with("origin/HEAD ")
    };

    // ① 快路径:祖先(常规 merge)
    let mut merged: Vec<String> = vec![];
    let r = run(
        dir,
        &["branch", "--all", "--merged", &target, "--format=%(refname:short)"],
    );
    if r.ok {
        merged.extend(
            r.output
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|n| !skip(n)),
        );
    }

    // ② 试合并:覆盖 squash / rebase 合并
    let base_tree = {
        let r = run(dir, &["rev-parse", &format!("{target}^{{tree}}")]);
        if !r.ok {
            return merged;
        }
        r.output.trim().to_string()
    };
    let all = run(dir, &["branch", "--all", "--format=%(refname:short)"]);
    if all.ok {
        for n in all.output.lines().map(str::trim) {
            if skip(n) || merged.iter().any(|m| m == n) {
                continue;
            }
            if merges_clean_into(dir, &target, &base_tree, n) {
                merged.push(n.to_string());
            }
        }
    }
    merged
}

pub fn default_branch(dir: &Path) -> String {
    let r = run(dir, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]);
    if r.ok {
        if let Some(b) = r.output.trim().strip_prefix("origin/") {
            if !b.is_empty() {
                return b.to_string();
            }
        }
    }
    for cand in ["main", "master"] {
        if ref_exists(dir, &format!("refs/heads/{cand}"))
            || ref_exists(dir, &format!("refs/remotes/origin/{cand}"))
        {
            return cand.to_string();
        }
    }
    "main".into()
}

/// 这条线和主分支比:(主分支名, 领先几个提交, 落后几个提交)。和 `origin/<主分支>` 比(拉取后最准),
/// 没有远端就和本地主分支比;两个都没有返回 None。只算一条线,开销是一次 `rev-list`。
pub fn vs_default(dir: &Path) -> Option<(String, u32, u32)> {
    let main = default_branch(dir);
    let base = if ref_exists(dir, &format!("refs/remotes/origin/{main}")) {
        format!("origin/{main}")
    } else if ref_exists(dir, &format!("refs/heads/{main}")) {
        main.clone()
    } else {
        return None;
    };
    let r = run(dir, &["rev-list", "--left-right", "--count", &format!("{base}...HEAD")]);
    if !r.ok {
        return None;
    }
    let mut it = r.output.split_whitespace();
    let behind = it.next()?.parse().ok()?;
    let ahead = it.next()?.parse().ok()?;
    Some((main, ahead, behind))
}

/// 当前分支名(detached HEAD 时 None)。
pub fn current_branch(dir: &Path) -> Option<String> {
    let r = run(dir, &["rev-parse", "--abbrev-ref", "HEAD"]);
    if !r.ok {
        return None;
    }
    let name = r.output.trim().to_string();
    if name.is_empty() || name == "HEAD" {
        None
    } else {
        Some(name)
    }
}

/// 百分号编码(保留 RFC 3986 unreserved 字符;`/` 也编码,分支名进 query 安全)。
pub(crate) fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 把 remote URL(https / ssh:// / scp 形式 `git@host:org/repo.git`)归一为
/// https 的仓库 web 首页(去 `.git` 后缀、凭证段与 ssh 端口)。
pub fn remote_web_url(remote: &str) -> Option<String> {
    let r = remote.trim().trim_end_matches('/');
    let strip_git = |s: &str| s.strip_suffix(".git").unwrap_or(s).to_string();
    if let Some(rest) = r.strip_prefix("http://").or_else(|| r.strip_prefix("https://")) {
        // 去掉凭证段 user[:token]@
        let rest = rest.rsplit_once('@').map(|(_, h)| h).unwrap_or(rest);
        return Some(format!("https://{}", strip_git(rest)));
    }
    if let Some(rest) = r.strip_prefix("ssh://") {
        let rest = rest.rsplit_once('@').map(|(_, h)| h).unwrap_or(rest);
        let (host, path) = rest.split_once('/')?;
        let host = host.split(':').next()?; // 去掉 ssh 端口(web 用默认 443)
        return Some(format!("https://{host}/{}", strip_git(path)));
    }
    // scp 形式:git@host:org/repo.git(冒号后是路径,host 段不含 /)
    if let Some((userhost, path)) = r.split_once(':') {
        if !path.is_empty() && !userhost.contains('/') {
            let host = userhost.rsplit_once('@').map(|(_, h)| h).unwrap_or(userhost);
            return Some(format!("https://{host}/{}", strip_git(path)));
        }
    }
    None
}

/// 按托管平台拼「新建 MR/PR」链接:host 含 github → PR compare 页;
/// 含 bitbucket → PR 创建页;其余(gitlab.com 与自建 GitLab)→ GitLab MR 创建页。
pub fn new_mr_url(web: &str, source: &str, target: &str) -> String {
    let host = web
        .strip_prefix("https://")
        .unwrap_or(web)
        .split('/')
        .next()
        .unwrap_or("");
    if host.contains("github") {
        // GitHub 的 compare 路径接受裸分支名(含 /)
        format!("{web}/compare/{target}...{source}?expand=1")
    } else if host.contains("bitbucket") {
        format!(
            "{web}/pull-requests/new?source={}&dest={}",
            url_encode(source),
            url_encode(target)
        )
    } else {
        format!(
            "{web}/-/merge_requests/new?merge_request%5Bsource_branch%5D={}&merge_request%5Btarget_branch%5D={}",
            url_encode(source),
            url_encode(target)
        )
    }
}

/// 一站式准备 MR:确定源分支(空 = 当前分支)与主分支 → push 源分支到 origin
/// (确保远端存在且最新)→ 推导平台「新建 MR」链接。
/// push 失败但远程分支已存在时降级继续(链接仍可用,输出附提示)。
pub fn prepare_mr(dir: &Path, source: &str) -> Result<MrRequest, String> {
    let source = if source.trim().is_empty() {
        current_branch(dir).ok_or("当前处于 detached HEAD,请先切换到分支")?
    } else {
        source.trim().to_string()
    };
    let target = default_branch(dir);
    if source == target {
        return Err(format!("「{source}」就是主分支,请在特性分支上创建 MR"));
    }
    let remote = remote_url(dir).ok_or("没有 origin 远程,无法创建 MR")?;
    let web = remote_web_url(&remote)
        .ok_or_else(|| format!("无法从 remote 推导 web 地址: {remote}"))?;

    // 本地存在该分支才 push;纯远程分支(本地未签出)直接用远端现状
    let mut push_output = String::new();
    if ref_exists(dir, &format!("refs/heads/{source}")) {
        let p = push_branch(dir, &source);
        if p.ok {
            push_output = p.output;
        } else if ref_exists(dir, &format!("refs/remotes/origin/{source}")) {
            push_output = format!("(push 失败,远程分支已存在,仍打开链接)\n{}", p.output);
        } else {
            return Err(format!("push 分支「{source}」失败:\n{}", p.output));
        }
    }

    Ok(MrRequest {
        url: new_mr_url(&web, &source, &target),
        source,
        target,
        push_output,
    })
}

#[cfg(test)]
mod mr_tests {
    use super::*;

    #[test]
    fn web_url_from_remote_forms() {
        assert_eq!(
            remote_web_url("git@github.com:org/repo.git").as_deref(),
            Some("https://github.com/org/repo")
        );
        assert_eq!(
            remote_web_url("ssh://git@git.example.com:7999/org/repo.git").as_deref(),
            Some("https://git.example.com/org/repo")
        );
        assert_eq!(
            remote_web_url("https://user:tok@gitlab.com/org/repo.git").as_deref(),
            Some("https://gitlab.com/org/repo")
        );
        assert_eq!(remote_web_url("/local/path"), None);
    }

    #[test]
    fn mr_url_by_host() {
        assert_eq!(
            new_mr_url("https://github.com/o/r", "feat/x", "main"),
            "https://github.com/o/r/compare/main...feat/x?expand=1"
        );
        assert_eq!(
            new_mr_url("https://git.example.com/o/r", "feat/x", "main"),
            "https://git.example.com/o/r/-/merge_requests/new?merge_request%5Bsource_branch%5D=feat%2Fx&merge_request%5Btarget_branch%5D=main"
        );
        assert!(new_mr_url("https://bitbucket.org/o/r", "f", "main")
            .starts_with("https://bitbucket.org/o/r/pull-requests/new?source=f&dest=main"));
    }
}

/// 相对上游(@{u})的 ahead / behind 提交数。无上游时返回 None。
/// 分支在 origin 上是否已存在 —— 也就是「推过了没有」。
///
/// 为什么不看 `ahead_behind`:那个函数在**没有上游**时返回 `None`(调用方普遍
/// 兜底成 `(0, 0)`),与「已推送且完全同步」的 `(0, 0)` 长得一模一样。要区分
/// 「还没推」和「推了没落后」,只能直接查远程跟踪引用。
///
/// 看的是本地缓存的 `refs/remotes/origin/*`,所以**取决于最后一次 fetch**。
/// GUI 里有自动拉取兜着;外部调用如果在意时效,先 fetch 一次。
pub fn has_remote_branch(dir: &Path, branch: &str) -> bool {
    ref_exists(dir, &format!("refs/remotes/origin/{branch}"))
}

pub fn ahead_behind(dir: &Path) -> Option<(u32, u32)> {
    let r = run(dir, &["rev-list", "--left-right", "--count", "@{u}...HEAD"]);
    if !r.ok {
        return None;
    }
    let mut it = r.output.split_whitespace();
    let behind = it.next()?.parse().ok()?;
    let ahead = it.next()?.parse().ok()?;
    Some((ahead, behind))
}

/// 文件的一条提交记录(文件页「提交历史」)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCommit {
    pub oid: String,
    /// 第一个父提交;根提交没有
    pub parent: Option<String>,
    pub author: String,
    /// unix 秒
    pub time: i64,
    pub subject: String,
    /// 那次提交时这个文件的路径(之后改过名的话和现在不同)
    pub path: String,
}

/// 动过 `rel` 的提交,新的在前,最多 `limit` 条;跟着改名往回找。
/// 读操作本该走 gix,但它没有现成的改名追踪,这里用 `git log --follow`。
pub fn file_history(dir: &Path, rel: &str, limit: usize) -> Vec<FileCommit> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.quotepath=off", "log", "--follow", "--name-only"])
        .arg(format!("-n{limit}"))
        .arg("--format=%x1e%H%x1f%P%x1f%an%x1f%at%x1f%s")
        .arg("--")
        .arg(rel)
        .output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else {
        return Vec::new();
    };
    parse_file_history(&String::from_utf8_lossy(&out.stdout), rel)
}

fn parse_file_history(raw: &str, rel: &str) -> Vec<FileCommit> {
    raw.split('\x1e')
        .filter_map(|rec| {
            let mut lines = rec.lines();
            let head = lines.next()?;
            let mut f = head.split('\x1f');
            let oid = f.next()?.trim().to_string();
            if oid.is_empty() {
                return None;
            }
            let parent = f.next()?.split_whitespace().next().map(str::to_string);
            let author = f.next()?.to_string();
            let time = f.next()?.trim().parse().unwrap_or(0);
            let subject = f.next().unwrap_or("").to_string();
            // 合并提交默认不列文件,那就当路径没变
            let path = lines.map(str::trim).find(|l| !l.is_empty()).unwrap_or(rel).to_string();
            Some(FileCommit { oid, parent, author, time, subject, path })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?} failed");
    }

    #[test]
    fn 未提交行数含暂存未暂存和新文件() {
        let dir = std::env::temp_dir().join(format!("gtree-lines-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("a.txt"), "1\n2\n3\n").unwrap();
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "init"]);
        assert_eq!(uncommitted_lines(&dir), LineStat::default());

        std::fs::write(dir.join("a.txt"), "1\nx\n3\n4\n").unwrap(); // 改 1 行、加 1 行
        git(&dir, &["add", "a.txt"]); // 暂存的也算
        std::fs::write(dir.join("new.txt"), "a\nb").unwrap(); // 新文件,最后一行没换行
        std::fs::write(dir.join("bin.dat"), [0u8, 1, 2]).unwrap(); // 二进制不数行
        assert_eq!(uncommitted_lines(&dir), LineStat { added: 2 + 2, removed: 1, new_files: 2, files: 3 });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 变基后和远端分叉能认出来_别人推了新东西不算() {
        let base = std::env::temp_dir().join(format!("gtree-rewritten-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let remote = base.join("remote.git");
        let work = base.join("work");
        git(&base, &["init", "-q", "--bare", "-b", "main", remote.to_str().unwrap()]);
        git(&base, &["clone", "-q", remote.to_str().unwrap(), work.to_str().unwrap()]);
        std::fs::write(work.join("a"), "1").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "init"]);
        git(&work, &["push", "-q", "-u", "origin", "main"]);
        git(&work, &["switch", "-q", "-c", "feat"]);
        std::fs::write(work.join("f"), "f").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "feat"]);
        git(&work, &["push", "-q", "-u", "origin", "feat"]);
        assert!(!rewritten_vs_upstream(&work), "同步时不算");
        // main 往前走,feat 变基上去 → 和 origin/feat 分叉,但远端那个提交的改动本地有
        git(&work, &["switch", "-q", "main"]);
        std::fs::write(work.join("m"), "m").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-q", "-m", "main moves"]);
        git(&work, &["switch", "-q", "feat"]);
        git(&work, &["rebase", "-q", "main"]);
        assert!(rewritten_vs_upstream(&work), "变基后应认出来");
        // 远端又多了一个本地没有的改动 → 不能覆盖
        let other = base.join("other");
        git(&base, &["clone", "-q", "-b", "feat", remote.to_str().unwrap(), other.to_str().unwrap()]);
        std::fs::write(other.join("o"), "o").unwrap();
        git(&other, &["add", "."]);
        git(&other, &["commit", "-q", "-m", "someone else"]);
        git(&other, &["push", "-q"]);
        git(&work, &["fetch", "-q"]);
        assert!(!rewritten_vs_upstream(&work), "别人推了新东西不能当成变基");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn 已推送与未推送分得开() {
        let base = std::env::temp_dir().join(format!("gtree-pushed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let remote = base.join("remote.git");
        let work = base.join("work");
        git(&base, &["init", "-q", "--bare", "-b", "main", remote.to_str().unwrap()]);
        git(&base, &["clone", "-q", remote.to_str().unwrap(), work.to_str().unwrap()]);
        git(&work, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&work, &["push", "-q", "-u", "origin", "main"]);

        git(&work, &["checkout", "-q", "-b", "feat/local"]);
        git(&work, &["commit", "-q", "--allow-empty", "-m", "w"]);

        assert!(has_remote_branch(&work, "main"), "推过的分支要判为已推送");
        assert!(!has_remote_branch(&work, "feat/local"), "只在本地的分支不算已推送");

        // 关键:此时本地分支没有上游,ahead_behind 兜底成 (0,0),
        // 与「已推送且同步」不可区分 —— has_remote_branch 才分得开
        assert_eq!(ahead_behind(&work).unwrap_or((0, 0)), (0, 0));

        git(&work, &["push", "-q", "-u", "origin", "feat/local"]);
        assert!(has_remote_branch(&work, "feat/local"), "推完就该判为已推送");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn merged_refs_covers_merge_and_squash() {
        let base = std::env::temp_dir().join(format!("gtree-merged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        git(&base, &["init", "-q", "-b", "main"]);
        git(&base, &["commit", "-q", "--allow-empty", "-m", "init"]);

        // 常规 merge
        git(&base, &["checkout", "-q", "-b", "feat/merged"]);
        git(&base, &["commit", "-q", "--allow-empty", "-m", "w"]);
        git(&base, &["checkout", "-q", "main"]);
        git(&base, &["merge", "-q", "--no-edit", "feat/merged"]);

        // squash merge(多 commit)
        git(&base, &["checkout", "-q", "-b", "feat/squashed"]);
        std::fs::write(base.join("a.txt"), "a").unwrap();
        git(&base, &["add", "-A"]);
        git(&base, &["commit", "-q", "-m", "c1"]);
        std::fs::write(base.join("b.txt"), "b").unwrap();
        git(&base, &["add", "-A"]);
        git(&base, &["commit", "-q", "-m", "c2"]);
        git(&base, &["checkout", "-q", "main"]);
        git(&base, &["merge", "--squash", "-q", "feat/squashed"]);
        git(&base, &["commit", "-q", "-m", "squash"]);

        // 未合并(有真实新改动)
        git(&base, &["checkout", "-q", "-b", "feat/open"]);
        std::fs::write(base.join("x.txt"), "x").unwrap();
        git(&base, &["add", "-A"]);
        git(&base, &["commit", "-q", "-m", "open"]);
        git(&base, &["checkout", "-q", "main"]);

        let merged = merged_refs(&base);
        assert!(merged.iter().any(|n| n == "feat/merged"), "{merged:?}");
        assert!(merged.iter().any(|n| n == "feat/squashed"), "squash 应被识别: {merged:?}");
        assert!(!merged.iter().any(|n| n == "feat/open"), "{merged:?}");
        assert!(!merged.iter().any(|n| n == "main"), "{merged:?}");

        // 单分支版必须给出与全量版**完全一致**的结论 —— 它存在的理由只是省成本,
        // 一旦两者判定漂移,GUI 的分支标记和 CLI 的输出就会互相打架
        for b in ["feat/merged", "feat/squashed", "feat/open", "main"] {
            assert_eq!(
                is_merged(&base, b),
                merged.iter().any(|n| n == b),
                "is_merged 与 merged_refs 对 {b} 的判定不一致"
            );
        }
        assert!(!is_merged(&base, ""), "空分支名不该崩,也不该判为已合并");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn 文件历史新的在前且跟着改名() {
        let dir = std::env::temp_dir().join(format!("gtree-filehist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        let commit = |msg: &str, ts: &str| {
            let date = format!("@{ts} +0000");
            let ok = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", msg])
                .env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date)
                .status()
                .unwrap()
                .success();
            assert!(ok);
        };
        std::fs::write(dir.join("old.txt"), "1\n2\n3\n4\n5\n").unwrap();
        git(&dir, &["add", "-A"]);
        commit("add old", "1000");
        std::fs::write(dir.join("other.txt"), "x").unwrap();
        git(&dir, &["add", "-A"]);
        commit("unrelated", "1001");
        git(&dir, &["mv", "old.txt", "new.txt"]);
        commit("rename", "1002");
        std::fs::write(dir.join("new.txt"), "1\n2\n3\n4\n5\n6\n").unwrap();
        git(&dir, &["add", "-A"]);
        commit("edit", "1003");

        let h = file_history(&dir, "new.txt", 10);
        assert_eq!(h.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["edit", "rename", "add old"]);
        assert_eq!(h[2].path, "old.txt", "改名前的提交记着当时的路径");
        assert_eq!(h[0].path, "new.txt");
        assert_eq!(h[0].time, 1003);
        assert!(h[2].parent.is_none(), "根提交没有父提交");
        assert_eq!(h[0].parent.as_deref(), Some(h[1].oid.as_str()));
        assert_eq!(file_history(&dir, "new.txt", 1).len(), 1);
        assert!(file_history(&dir, "nope.txt", 10).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
