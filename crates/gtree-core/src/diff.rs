use anyhow::Result;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct FileDiff {
    pub path: String,
    pub status: ChangeStatus,
    /// 行级变更块。二进制/超大文件为空（UI 显示省略提示）。
    pub hunks: Vec<DiffHunk>,
    /// 新增行数 / 删除行数（用于文件列表统计）
    pub insertions: u32,
    pub deletions: u32,
    /// 二进制或过大，未做行级 diff
    pub binary: bool,
    /// 旧侧(基准)完整文本,UI 用它 + hunks 还原整份文件。新增文件为空串;
    /// 只有二进制 / 过大(无行级 diff)时为 None。Arc 让 FileDiff 的 clone 保持廉价。
    pub old_text: Option<std::sync::Arc<str>>,
    /// 未提交改动里属于哪一边(按块暂存要把已暂存 / 未暂存分开看);两个提交之间的对比、快照对比为 None。
    pub side: Option<DiffSide>,
}

/// 未提交改动的一个文件属于哪一边。部分暂存的文件两边各出现一次(和右面板「暂存区 / 更改」两组一致)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffSide {
    /// 已暂存:HEAD → 暂存区。块上能「取消暂存」
    Staged,
    /// 未暂存:暂存区 → 工作区(含未跟踪的新文件)。块上能「暂存」「撤销」
    Unstaged,
    /// 合并冲突中:HEAD → 工作区,不给按块操作(冲突要先解决)
    Conflicted,
}

impl FileDiff {
    /// 在一份 diff 里认这个文件的键:部分暂存的文件同一路径出现两次,已暂存那份另起一个键。
    pub fn key(&self) -> String {
        diff_key(&self.path, self.side)
    }
}

/// 见 [`FileDiff::key`]。界面「选中哪个文件」「哪个文件收起 / 显示全文」都按它记。
pub fn diff_key(path: &str, side: Option<DiffSide>) -> String {
    match side {
        Some(DiffSide::Staged) => format!("{path}\u{1}staged"),
        _ => path.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeStatus {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    pub old_start: u32,
    pub old_lines: Vec<String>,
    pub new_start: u32,
    pub new_lines: Vec<String>,
}

/// 单个文件的内容超过该阈值（字节）则不做行级 diff，标记为 binary。
const MAX_BLOB_SIZE: usize = 1024 * 1024;
/// 最多比较的文件数，避免极端大 diff 卡住后台线程。
const MAX_FILES: usize = 1000;

/// Diff 计算结果:文件列表 + 两端解析出的具体提交短 oid + 是否被截断。
#[derive(Debug, Clone, Default)]
pub struct DiffResult {
    pub files: Vec<FileDiff>,
    pub left_oid: String,
    pub right_oid: String,
    /// 变更文件数超过 MAX_FILES 上限被截断
    pub truncated: bool,
}

/// 比较两个 rev（分支名 / 标签 / 提交 oid）的树差异。
///
/// 本质是「两端各自解析到的具体提交」的 tree-to-tree diff。
/// `workspace_root` 用于定位共享仓库（同一 common dir，所有分支/worktree 共享 odb）。
pub fn compute_ref_diff(
    workspace_root: &Path,
    left_rev: &str,
    right_rev: &str,
) -> Result<DiffResult> {
    let main = gix::discover(workspace_root)?;
    let (left_tree, left_oid) = resolve_tree(&main, left_rev)?;
    let (right_tree, right_oid) = resolve_tree(&main, right_rev)?;
    let changes = main.diff_tree_to_tree(Some(&left_tree), Some(&right_tree), None)?;
    let truncated = changes.len() > MAX_FILES;
    let files = diff_changes(&main, changes)?;
    Ok(DiffResult {
        files,
        left_oid,
        right_oid,
        truncated,
    })
}

/// 把 rev 解析为 (提交树, 短 oid)。
fn resolve_tree<'r>(repo: &'r gix::Repository, rev: &str) -> Result<(gix::Tree<'r>, String)> {
    let id = repo.rev_parse_single(rev)?;
    let commit = id.object()?.try_into_commit()?;
    let oid = commit.id().to_string().chars().take(7).collect::<String>();
    Ok((commit.tree()?, oid))
}

fn diff_changes(
    main: &gix::Repository,
    changes: Vec<gix::object::tree::diff::ChangeDetached>,
) -> Result<Vec<FileDiff>> {
    use gix::object::tree::diff::ChangeDetached as C;

    let mut files = Vec::new();
    for change in changes.into_iter().take(MAX_FILES) {
        let (path, status, old_id, new_id, mode) = match change {
            C::Addition { location, id, entry_mode, .. } => {
                (location, ChangeStatus::Added, None, Some(id), entry_mode)
            }
            C::Deletion { location, id, entry_mode, .. } => {
                (location, ChangeStatus::Deleted, Some(id), None, entry_mode)
            }
            C::Modification {
                location,
                previous_id,
                id,
                entry_mode,
                ..
            } => (location, ChangeStatus::Modified, Some(previous_id), Some(id), entry_mode),
            C::Rewrite {
                location,
                source_id,
                id,
                entry_mode,
                ..
            } => (location, ChangeStatus::Modified, Some(source_id), Some(id), entry_mode),
        };

        // 只保留文件(blob/可执行/符号链接);跳过目录(tree)与 submodule(commit)条目 ——
        // tree-to-tree diff 会把变更的中间目录也列出来,否则文件树里会冒出一堆「目录当文件」。
        if matches!(
            mode.kind(),
            gix::object::tree::EntryKind::Tree | gix::object::tree::EntryKind::Commit
        ) {
            continue;
        }

        let path = path.to_string();
        let old_content = old_id.and_then(|id| blob_text(main, id));
        let new_content = new_id.and_then(|id| blob_text(main, id));

        // 任一侧二进制/过大 → 不做行级 diff
        let binary = (old_id.is_some() && old_content.is_none())
            || (new_id.is_some() && new_content.is_none());

        let (hunks, insertions, deletions) = if binary {
            (Vec::new(), 0, 0)
        } else {
            line_hunks(
                old_content.as_deref().unwrap_or(""),
                new_content.as_deref().unwrap_or(""),
            )
        };

        files.push(FileDiff {
            path,
            status,
            hunks,
            insertions,
            deletions,
            binary,
            old_text: (!binary).then(|| old_content.unwrap_or_default().into()),
            side: None,
        });
    }

    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// 计算当前工作区的未提交改动,供「未提交改动」视图:已暂存的(HEAD → 暂存区)和未暂存的(暂存区 → 工作区,
/// 含未跟踪)分开算,部分暂存的文件两边各出一份 —— 按块暂存 / 取消暂存要知道每一块在哪一边。
/// 已暂存的在前,各自按路径排。冲突中的文件按 HEAD → 工作区算一份(`DiffSide::Conflicted`)。
pub fn compute_worktree_diff(repo_path: &Path) -> Result<DiffResult> {
    let repo = gix::discover(repo_path).or_else(|_| gix::open(repo_path))?;
    let workdir = repo
        .workdir()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| anyhow::anyhow!("无工作区(bare 仓库)"))?;
    let head_tree = repo.head_commit().ok().and_then(|c| c.tree().ok());
    let index = repo.index_or_empty().ok();

    // 改动路径用 git status(继承全局 exclude,与命令行一致)。
    // -uall 展开未跟踪目录为具体文件;--no-renames 让「改名」拆成删 + 增,两边各自能按块操作。
    let entries = status_z(repo_path);
    let truncated = entries.len() > MAX_FILES;
    let head = |p: &str| match &head_tree {
        Some(t) => tree_blob(&repo, t, p),
        None => Blob::Missing,
    };
    let staged_blob = |p: &str| match &index {
        Some(ix) => index_blob(&repo, ix, p),
        None => Blob::Missing,
    };
    let mut staged = Vec::new();
    let mut unstaged = Vec::new();
    for e in entries.into_iter().take(MAX_FILES) {
        let p = e.path.as_str();
        if e.conflicted {
            unstaged.push(side_diff(p, DiffSide::Conflicted, head(p), work_blob(&workdir, p)));
            continue;
        }
        if !e.untracked && e.index != '.' {
            staged.push(side_diff(p, DiffSide::Staged, head(p), staged_blob(p)));
        }
        if e.untracked || e.worktree != '.' {
            let base = if e.untracked { Blob::Missing } else { staged_blob(p) };
            unstaged.push(side_diff(p, DiffSide::Unstaged, base, work_blob(&workdir, p)));
        }
    }
    staged.sort_by(|a, b| a.path.cmp(&b.path));
    unstaged.sort_by(|a, b| a.path.cmp(&b.path));
    staged.extend(unstaged);
    Ok(DiffResult {
        files: staged,
        left_oid: "HEAD".into(),
        right_oid: "工作区".into(),
        truncated,
    })
}

/// 某一边里这个文件的内容。
pub(crate) enum Blob {
    /// 这一边没有这个文件(新增 / 删除)
    Missing,
    Data(Vec<u8>),
    /// 有,但不是能按行比的东西(子模块、读不出来)
    Opaque,
}

impl Blob {
    fn exists(&self) -> bool {
        !matches!(self, Blob::Missing)
    }
}

/// 一边是 `old` → `new` 的一个文件。任一边二进制 / 过大 / 读不出来 → 不做行级 diff。
fn side_diff(path: &str, side: DiffSide, old: Blob, new: Blob) -> FileDiff {
    let status = match (old.exists(), new.exists()) {
        (false, _) => ChangeStatus::Added,
        (true, false) => ChangeStatus::Deleted,
        _ => ChangeStatus::Modified,
    };
    let text = |b: &Blob| -> Option<Option<String>> {
        match b {
            Blob::Missing => Some(None),
            Blob::Opaque => None,
            Blob::Data(d) if d.len() > MAX_BLOB_SIZE || d.contains(&0) => None,
            Blob::Data(d) => Some(Some(String::from_utf8_lossy(d).into_owned())),
        }
    };
    let (Some(o), Some(n)) = (text(&old), text(&new)) else {
        return FileDiff {
            path: path.to_string(),
            status,
            hunks: Vec::new(),
            insertions: 0,
            deletions: 0,
            binary: true,
            old_text: None,
            side: Some(side),
        };
    };
    let (o, n) = (o.unwrap_or_default(), n.unwrap_or_default());
    let (hunks, insertions, deletions) = line_hunks(&o, &n);
    FileDiff {
        path: path.to_string(),
        status,
        hunks,
        insertions,
        deletions,
        binary: false,
        old_text: Some(o.into()),
        side: Some(side),
    }
}

/// HEAD 树里的这个文件。
pub(crate) fn tree_blob(repo: &gix::Repository, tree: &gix::Tree<'_>, path: &str) -> Blob {
    let Ok(Some(e)) = tree.clone().lookup_entry_by_path(Path::new(path)) else {
        return Blob::Missing;
    };
    if !e.mode().is_blob() {
        return Blob::Opaque;
    }
    match repo.find_object(e.object_id()) {
        Ok(o) => Blob::Data(o.data.clone()),
        Err(_) => Blob::Opaque,
    }
}

/// 暂存区里的这个文件(只看没冲突的那一份)。
pub(crate) fn index_blob(repo: &gix::Repository, index: &gix::index::State, path: &str) -> Blob {
    use gix::bstr::ByteSlice;
    let Some(e) = index.entry_by_path_and_stage(path.as_bytes().as_bstr(), gix::index::entry::Stage::Unconflicted) else {
        return Blob::Missing;
    };
    if e.mode == gix::index::entry::Mode::COMMIT {
        return Blob::Opaque;
    }
    match repo.find_object(e.id) {
        Ok(o) => Blob::Data(o.data.clone()),
        Err(_) => Blob::Opaque,
    }
}

/// 工作区里的这个文件。符号链接按 git 的存法取链接目标,不跟过去读。
pub(crate) fn work_blob(workdir: &Path, path: &str) -> Blob {
    let abs = workdir.join(path);
    let Ok(meta) = std::fs::symlink_metadata(&abs) else {
        return Blob::Missing;
    };
    if meta.file_type().is_symlink() {
        return match std::fs::read_link(&abs) {
            Ok(t) => Blob::Data(t.to_string_lossy().into_owned().into_bytes()),
            Err(_) => Blob::Opaque,
        };
    }
    if !meta.is_file() {
        // 目录(子模块 / 嵌套仓库)
        return Blob::Opaque;
    }
    if meta.len() as usize > MAX_BLOB_SIZE {
        return Blob::Opaque;
    }
    match std::fs::read(&abs) {
        Ok(d) => Blob::Data(d),
        Err(_) => Blob::Opaque,
    }
}

/// `git status --porcelain=v2 -z --no-renames -uall` 的一条。
#[derive(Debug, Clone)]
pub(crate) struct StatusZ {
    pub path: String,
    pub index: char,
    pub worktree: char,
    pub untracked: bool,
    pub conflicted: bool,
}

/// 读工作区状态。`-z`:路径原样给(带空格、中文、引号都不转义);`--no-renames`:改名拆成删 + 增。
pub(crate) fn status_z(dir: &Path) -> Vec<StatusZ> {
    let out = match std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["status", "--porcelain=v2", "-z", "--no-renames", "-uall"])
        .output()
    {
        Ok(o) if o.status.success() => o.stdout,
        _ => return Vec::new(),
    };
    parse_status_z(&String::from_utf8_lossy(&out))
}

fn parse_status_z(raw: &str) -> Vec<StatusZ> {
    let mut v = Vec::new();
    for rec in raw.split('\0').filter(|r| !r.is_empty()) {
        let Some((tag, rest)) = rec.split_once(' ') else { continue };
        let xy = |s: &str| {
            let mut c = s.chars();
            (c.next().unwrap_or('.'), c.next().unwrap_or('.'))
        };
        match tag {
            "1" => {
                let Some(path) = rest.splitn(8, ' ').nth(7) else { continue };
                let (index, worktree) = xy(rest);
                v.push(StatusZ { path: path.to_string(), index, worktree, untracked: false, conflicted: false });
            }
            "u" => {
                let Some(path) = rest.splitn(10, ' ').nth(9) else { continue };
                v.push(StatusZ { path: path.to_string(), index: '.', worktree: '.', untracked: false, conflicted: true });
            }
            "?" => v.push(StatusZ { path: rest.to_string(), index: '.', worktree: '.', untracked: true, conflicted: false }),
            _ => {}
        }
    }
    v
}

/// 读取 blob 文本。二进制（含 NUL）或超过阈值返回 None。
fn blob_text(repo: &gix::Repository, id: gix::ObjectId) -> Option<String> {
    let obj = repo.find_object(id).ok()?;
    let data = &obj.data;
    if data.len() > MAX_BLOB_SIZE || data.contains(&0) {
        return None;
    }
    Some(String::from_utf8_lossy(data).into_owned())
}

/// 用 gix 自带的 imara-diff 计算行级 hunk(供 diff / snapshot 复用)。
pub fn line_hunks(old: &str, new: &str) -> (Vec<DiffHunk>, u32, u32) {
    use gix::diff::blob::{diff_with_slider_heuristics, Algorithm, InternedInput};

    let input = InternedInput::new(old, new);
    let diff = diff_with_slider_heuristics(Algorithm::Histogram, &input);

    let mut hunks = Vec::new();
    let mut insertions = 0u32;
    let mut deletions = 0u32;

    for hunk in diff.hunks() {
        let old_lines: Vec<String> = (hunk.before.start..hunk.before.end)
            .map(|i| {
                let tok = input.before[i as usize];
                trim_eol(&input.interner[tok])
            })
            .collect();
        let new_lines: Vec<String> = (hunk.after.start..hunk.after.end)
            .map(|i| {
                let tok = input.after[i as usize];
                trim_eol(&input.interner[tok])
            })
            .collect();

        deletions += old_lines.len() as u32;
        insertions += new_lines.len() as u32;

        hunks.push(DiffHunk {
            old_start: hunk.before.start,
            old_lines,
            new_start: hunk.after.start,
            new_lines,
        });
    }

    (hunks, insertions, deletions)
}

fn trim_eol(line: &str) -> String {
    line.trim_end_matches('\n').trim_end_matches('\r').to_string()
}

/// HEAD 里这个文件的内容(编辑器里的改动标记拿它当基准)。不在 HEAD 里(新文件、未跟踪)、
/// 不是 git 仓库、二进制 / 过大都给 None —— 这些情况不画改动标记。
pub fn head_text(workdir: &Path, rel: &str) -> Option<String> {
    let repo = gix::discover(workdir).ok()?;
    let tree = repo.head_commit().ok()?.tree().ok()?;
    let entry = tree.lookup_entry_by_path(Path::new(rel)).ok()??;
    if !entry.mode().is_blob() {
        return None;
    }
    blob_text(&repo, entry.object_id())
}

/// 编辑器行号旁那条改动标记是哪种。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineChange {
    /// 只多了几行(绿)
    Added,
    /// 改了几行(旧的换成了新的,不论行数是否相同)
    Modified,
    /// 只少了几行:在删除处画一个小三角
    Deleted,
}

impl DiffHunk {
    pub fn kind(&self) -> LineChange {
        match (self.old_lines.is_empty(), self.new_lines.is_empty()) {
            (true, _) => LineChange::Added,
            (false, true) => LineChange::Deleted,
            (false, false) => LineChange::Modified,
        }
    }
}

/// 每行的起始字节偏移,外加一个文末(`len`)。和 `line_hunks` 的切法一致:每行带着自己的换行符。
pub(crate) fn line_starts(s: &str) -> Vec<usize> {
    let mut v = vec![0];
    let mut at = 0;
    for l in s.split_inclusive('\n') {
        at += l.len();
        v.push(at);
    }
    if *v.last().unwrap() != s.len() {
        v.push(s.len());
    }
    v
}

/// 第 `from` 行起 `n` 行在 `s` 里的字节范围(含行尾换行符);越界夹到文末。
fn lines_range(s: &str, from: usize, n: usize) -> std::ops::Range<usize> {
    let st = line_starts(s);
    let at = |i: usize| st.get(i).copied().unwrap_or(s.len());
    at(from)..at(from + n)
}

/// 「撤销这一块」:把 `new` 里这一块换回 `old` 里对应的内容。给出 (new 里要替换的字节范围, 换成的文字)。
/// 用原文按字节切,不拿 `DiffHunk` 里去掉了换行符的行拼 —— 文末没有换行、`\r\n` 这些都原样还原。
pub fn revert_hunk(old: &str, new: &str, h: &DiffHunk) -> (std::ops::Range<usize>, String) {
    let from = lines_range(new, h.new_start as usize, h.new_lines.len());
    let to = lines_range(old, h.old_start as usize, h.old_lines.len());
    (from, old[to].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(new: &str, edit: (std::ops::Range<usize>, String)) -> String {
        format!("{}{}{}", &new[..edit.0.start], edit.1, &new[edit.0.end..])
    }

    #[test]
    fn 行级改动分成新增_修改_删除() {
        let old = "a\nb\nc\nd\ne\n";
        // 改第 2 行、在 c 后面加两行、删掉 e
        let new = "a\nB\nc\nx\ny\nd\n";
        let (hunks, ins, del) = line_hunks(old, new);
        let kinds: Vec<(LineChange, u32, usize)> = hunks.iter().map(|h| (h.kind(), h.new_start, h.new_lines.len())).collect();
        assert_eq!(kinds, vec![(LineChange::Modified, 1, 1), (LineChange::Added, 3, 2), (LineChange::Deleted, 6, 0)]);
        assert_eq!((ins, del), (3, 2));
    }

    #[test]
    fn 撤销一块还原成旧内容() {
        let old = "a\nb\nc\nd\ne\n";
        let new = "a\nB\nc\nx\ny\nd\n";
        let (hunks, _, _) = line_hunks(old, new);
        // 每一块单独撤销,其余不动
        assert_eq!(apply(new, revert_hunk(old, new, &hunks[0])), "a\nb\nc\nx\ny\nd\n");
        assert_eq!(apply(new, revert_hunk(old, new, &hunks[1])), "a\nB\nc\nd\n");
        assert_eq!(apply(new, revert_hunk(old, new, &hunks[2])), "a\nB\nc\nx\ny\nd\ne\n");
        // 文末没有换行、只改最后一行
        let (o, n) = ("x\ny", "x\nz");
        let (h, _, _) = line_hunks(o, n);
        assert_eq!(apply(n, revert_hunk(o, n, &h[0])), "x\ny");
        // 从头新增
        let (o, n) = ("", "new\n");
        let (h, _, _) = line_hunks(o, n);
        assert_eq!(h[0].kind(), LineChange::Added);
        assert_eq!(apply(n, revert_hunk(o, n, &h[0])), "");
    }

    #[test]
    fn 读_head_里的内容() {
        let d = std::env::temp_dir().join(format!("gtree-headtext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(args)
                .current_dir(&d)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .env("GIT_AUTHOR_DATE", "@1000 +0000")
                .env("GIT_COMMITTER_DATE", "@1000 +0000")
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(d.join("src/a.rs"), "fn a() {}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "init"]);
        std::fs::write(d.join("src/a.rs"), "改过了\n").unwrap();
        std::fs::write(d.join("new.rs"), "x").unwrap();
        assert_eq!(head_text(&d, "src/a.rs").as_deref(), Some("fn a() {}\n"), "拿的是 HEAD 的,不是工作区的");
        assert_eq!(head_text(&d, "new.rs"), None, "未跟踪的没有基准");
        assert_eq!(head_text(&d, "src"), None, "目录不算");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
