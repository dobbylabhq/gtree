//! 按块(hunk)暂存 / 取消暂存 / 撤销(未提交改动视图里每一块标题上的按钮)。
//!
//! 做法和 `git add -p` 一样:把这一块写成只含它自己的补丁,交给系统 git 打 ——
//! 暂存 = `git apply --cached`,取消暂存 = `git apply --cached -R`,撤销 = `git apply -R`(只动工作区)。
//!
//! 界面传来的是它显示的那一块([`DiffHunk`])。动手前**重新读**两边的内容、用同一个
//! [`line_hunks`] 再算一遍,找到完全相同的那一块才做 —— 界面显示之后文件又被改过(agent 正在写)
//! 就对不上,报 [`HunkError::Changed`],不会把补丁打到别的地方。
//!
//! 补丁按原文的字节切(和 [`crate::diff::revert_hunk`] 同一套切行),`\r\n`、文末没有换行都原样带上;
//! 上下文最多 3 行,只取两块之间没改过的行,所以计数总是准的,不用 `--recount`。
use std::path::Path;

use crate::diff::{line_hunks, DiffHunk};
use crate::git_ops::OpResult;

/// 对一块做什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkAction {
    /// 未暂存的一块 → 暂存区
    Stage,
    /// 已暂存的一块 → 退回未暂存(工作区不动)
    Unstage,
    /// 未暂存的一块 → 工作区里改回暂存区的样子(不可逆)
    Discard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HunkError {
    /// 界面显示之后文件又变了,这一块已经对不上(刷新后再试)
    Changed,
    /// 不是能按行处理的文件(二进制、过大、非 UTF-8、符号链接、子模块):只能整个文件暂存 / 撤销
    Unsupported,
    /// git 报错(原文)
    Git(String),
}

/// 一边的内容:`None` = 这一边没有这个文件;`mode` 是 git 的八进制文件模式。
struct Side {
    text: Option<String>,
    mode: &'static str,
}

/// 补丁里每块上下各带几行没改过的行(同 git 默认)
const CONTEXT: usize = 3;

/// 对 `dir`(某个 worktree 的根)里 `path` 的这一块做 `action`。`hunk` 是界面显示的那一块:
/// 暂存 / 撤销时是「暂存区 → 工作区」的块,取消暂存时是「HEAD → 暂存区」的块。
pub fn apply_hunk(dir: &Path, path: &str, hunk: &DiffHunk, action: HunkAction) -> Result<(), HunkError> {
    let (old, new) = read_sides(dir, path, action)?;
    let o = old.text.as_deref().unwrap_or("");
    let n = new.text.as_deref().unwrap_or("");
    let (hunks, _, _) = line_hunks(o, n);
    let k = hunks.iter().position(|h| h == hunk).ok_or(HunkError::Changed)?;
    let patch = hunk_patch(path, &old, &new, &hunks, k);
    let args: &[&str] = match action {
        HunkAction::Stage => &["apply", "--cached", "--whitespace=nowarn", "-"],
        HunkAction::Unstage => &["apply", "--cached", "-R", "--whitespace=nowarn", "-"],
        HunkAction::Discard => &["apply", "-R", "--whitespace=nowarn", "-"],
    };
    let r: OpResult = crate::git_ops::run_input(dir, args, patch.as_bytes());
    if r.ok {
        Ok(())
    } else {
        Err(HunkError::Git(r.output))
    }
}

/// 读这次操作的两边:暂存 / 撤销是「暂存区 → 工作区」,取消暂存是「HEAD → 暂存区」。
fn read_sides(dir: &Path, path: &str, action: HunkAction) -> Result<(Side, Side), HunkError> {
    use crate::diff::Blob;
    let repo = gix::discover(dir).map_err(|e| HunkError::Git(e.to_string()))?;
    let workdir = repo.workdir().map(|p| p.to_path_buf()).ok_or(HunkError::Unsupported)?;
    let index = repo.index_or_empty().map_err(|e| HunkError::Git(e.to_string()))?;
    let text = |b: Blob| -> Result<Option<String>, HunkError> {
        match b {
            Blob::Missing => Ok(None),
            Blob::Opaque => Err(HunkError::Unsupported),
            Blob::Data(d) if d.contains(&0) => Err(HunkError::Unsupported),
            Blob::Data(d) => String::from_utf8(d).map(Some).map_err(|_| HunkError::Unsupported),
        }
    };

    // 暂存区那一份
    let staged = || -> Result<Side, HunkError> {
        use gix::bstr::ByteSlice;
        let e = index.entry_by_path_and_stage(path.as_bytes().as_bstr(), gix::index::entry::Stage::Unconflicted);
        let mode = match e.map(|e| e.mode) {
            None => "100644",
            Some(m) if m == gix::index::entry::Mode::FILE => "100644",
            Some(m) if m == gix::index::entry::Mode::FILE_EXECUTABLE => "100755",
            Some(_) => return Err(HunkError::Unsupported),
        };
        Ok(Side { text: text(crate::diff::index_blob(&repo, &index, path))?, mode })
    };
    match action {
        HunkAction::Stage | HunkAction::Discard => {
            let old = staged()?;
            let abs = workdir.join(path);
            let mode = match std::fs::symlink_metadata(&abs) {
                Ok(m) if m.file_type().is_symlink() => return Err(HunkError::Unsupported),
                Ok(m) if is_executable(&m) => "100755",
                _ => "100644",
            };
            let new = Side { text: text(crate::diff::work_blob(&workdir, path))?, mode };
            Ok((old, new))
        }
        HunkAction::Unstage => {
            let tree = repo.head_commit().ok().and_then(|c| c.tree().ok());
            let (blob, mode) = match &tree {
                None => (Blob::Missing, "100644"),
                Some(t) => {
                    let mode = match t.clone().lookup_entry_by_path(Path::new(path)) {
                        Ok(Some(e)) => match e.mode().kind() {
                            gix::object::tree::EntryKind::Blob => "100644",
                            gix::object::tree::EntryKind::BlobExecutable => "100755",
                            _ => return Err(HunkError::Unsupported),
                        },
                        _ => "100644",
                    };
                    (crate::diff::tree_blob(&repo, t, path), mode)
                }
            };
            let old = Side { text: text(blob)?, mode };
            Ok((old, staged()?))
        }
    }
}

#[cfg(unix)]
fn is_executable(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_m: &std::fs::Metadata) -> bool {
    false
}

/// 只含 `hunks[k]` 这一块的补丁(`old` → `new` 方向)。一边不存在时写成新建 / 删除文件。
fn hunk_patch(path: &str, old: &Side, new: &Side, hunks: &[DiffHunk], k: usize) -> String {
    let o = old.text.as_deref().unwrap_or("");
    let n = new.text.as_deref().unwrap_or("");
    // 每行带着自己的换行符(和 line_hunks 的切法一致),最后一行可能没有
    let ol: Vec<&str> = o.split_inclusive('\n').collect();
    let nl: Vec<&str> = n.split_inclusive('\n').collect();
    let h = &hunks[k];
    let (os, oe) = (h.old_start as usize, h.old_start as usize + h.old_lines.len());
    let (ns, ne) = (h.new_start as usize, h.new_start as usize + h.new_lines.len());
    // 上下文只取两块之间没改过的行(两边相同),不越过前后相邻的块
    let prev_end = if k == 0 { 0 } else { hunks[k - 1].old_start as usize + hunks[k - 1].old_lines.len() };
    let next_start = hunks.get(k + 1).map_or(ol.len(), |x| x.old_start as usize);
    let lead = (os - prev_end).min(CONTEXT);
    let trail = (next_start - oe).min(CONTEXT);
    let old_count = lead + (oe - os) + trail;
    let new_count = lead + (ne - ns) + trail;
    // 计数为 0 时起点写「在它之后」的那一行(0 = 文件开头),同 git
    let range = |from: usize, count: usize| if count == 0 { format!("{from},0") } else { format!("{},{count}", from + 1) };

    let a = quote_path(&format!("a/{path}"));
    let b = quote_path(&format!("b/{path}"));
    let mut out = format!("diff --git {a} {b}\n");
    match (old.text.is_some(), new.text.is_some()) {
        (false, _) => out.push_str(&format!("new file mode {}\n--- /dev/null\n+++ {b}\n", new.mode)),
        (true, false) => out.push_str(&format!("deleted file mode {}\n--- {a}\n+++ /dev/null\n", old.mode)),
        _ => out.push_str(&format!("--- {a}\n+++ {b}\n")),
    }
    out.push_str(&format!("@@ -{} +{} @@\n", range(os - lead, old_count), range(ns - lead, new_count)));
    let mut line = |prefix: char, l: &str| {
        out.push(prefix);
        out.push_str(l);
        if !l.ends_with('\n') {
            out.push_str("\n\\ No newline at end of file\n");
        }
    };
    ol[os - lead..os].iter().for_each(|l| line(' ', l));
    ol[os..oe].iter().for_each(|l| line('-', l));
    nl[ns..ne].iter().for_each(|l| line('+', l));
    ol[oe..oe + trail].iter().for_each(|l| line(' ', l));
    out
}

/// 补丁头里的路径:有引号、反斜杠、控制字符时按 git 的 C 风格加引号转义(中文、空格原样)。
fn quote_path(p: &str) -> String {
    if !p.chars().any(|c| c == '"' || c == '\\' || (c as u32) < 0x20 || c == '\u{7f}') {
        return p.to_string();
    }
    let mut s = String::from("\"");
    for c in p.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\t' => s.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => s.push_str(&format!("\\{:03o}", c as u32)),
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{compute_worktree_diff, DiffSide, FileDiff};
    use std::path::PathBuf;

    struct Repo(PathBuf);

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Repo {
        fn new(tag: &str) -> Repo {
            let d = std::env::temp_dir().join(format!("gtree-hunk-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let r = Repo(d);
            r.git(&["init", "-q"]);
            r.git(&["config", "core.autocrlf", "false"]);
            r
        }
        fn git(&self, args: &[&str]) -> String {
            let o = std::process::Command::new("git")
                .args(args)
                .current_dir(&self.0)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .env("GIT_AUTHOR_DATE", "@1000 +0000")
                .env("GIT_COMMITTER_DATE", "@1000 +0000")
                .output()
                .unwrap();
            assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).into_owned()
        }
        fn write(&self, p: &str, s: &str) {
            std::fs::write(self.0.join(p), s).unwrap();
        }
        fn commit(&self, p: &str, s: &str) {
            self.write(p, s);
            self.git(&["add", "--", p]);
            self.git(&["commit", "-qm", "init"]);
        }
        /// 未提交改动里 `path` 在 `side` 那一边的那份
        fn file(&self, path: &str, side: DiffSide) -> Option<FileDiff> {
            compute_worktree_diff(&self.0).unwrap().files.into_iter().find(|f| f.path == path && f.side == Some(side))
        }
        fn staged_text(&self, p: &str) -> String {
            self.git(&["show", &format!(":{p}")])
        }
    }

    /// 1..=20 每行一个数
    fn numbers() -> String {
        (1..=20).map(|i| format!("{i}\n")).collect()
    }

    /// 改第 2、10、18 行:三块
    fn edited() -> String {
        numbers().replace("\n2\n", "\ntwo\n").replace("\n10\n", "\nten\n").replace("\n18\n", "\neighteen\n")
    }

    #[test]
    fn 只暂存中间一块() {
        let r = Repo::new("stage-mid");
        r.commit("a.txt", &numbers());
        r.write("a.txt", &edited());
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        assert_eq!(f.hunks.len(), 3);
        apply_hunk(&r.0, "a.txt", &f.hunks[1], HunkAction::Stage).unwrap();

        let cached = r.git(&["diff", "--cached"]);
        assert!(cached.contains("-10\n+ten\n"), "{cached}");
        assert!(!cached.contains("two") && !cached.contains("eighteen"), "{cached}");
        let work = r.git(&["diff"]);
        assert!(work.contains("+two") && work.contains("+eighteen") && !work.contains("ten\n+"), "{work}");
        assert_eq!(r.staged_text("a.txt"), numbers().replace("\n10\n", "\nten\n"));
        // 界面上同一文件两边各一份:已暂存 1 块、未暂存 2 块
        assert_eq!(r.file("a.txt", DiffSide::Staged).unwrap().hunks.len(), 1);
        assert_eq!(r.file("a.txt", DiffSide::Unstaged).unwrap().hunks.len(), 2);
        // 工作区不动
        assert_eq!(std::fs::read_to_string(r.0.join("a.txt")).unwrap(), edited());
    }

    #[test]
    fn 取消暂存一块() {
        let r = Repo::new("unstage");
        r.commit("a.txt", &numbers());
        r.write("a.txt", &edited());
        r.git(&["add", "a.txt"]);
        let f = r.file("a.txt", DiffSide::Staged).unwrap();
        assert_eq!(f.hunks.len(), 3);
        assert!(r.file("a.txt", DiffSide::Unstaged).is_none());
        apply_hunk(&r.0, "a.txt", &f.hunks[0], HunkAction::Unstage).unwrap();

        assert_eq!(r.staged_text("a.txt"), edited().replace("\ntwo\n", "\n2\n"));
        let work = r.git(&["diff"]);
        assert!(work.contains("-2\n+two\n") && !work.contains("ten") && !work.contains("eighteen"), "{work}");
        assert_eq!(std::fs::read_to_string(r.0.join("a.txt")).unwrap(), edited());
    }

    #[test]
    fn 撤销一块只动工作区() {
        let r = Repo::new("discard");
        r.commit("a.txt", &numbers());
        r.write("a.txt", &edited());
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        apply_hunk(&r.0, "a.txt", &f.hunks[2], HunkAction::Discard).unwrap();
        assert_eq!(std::fs::read_to_string(r.0.join("a.txt")).unwrap(), edited().replace("eighteen", "18"));
        assert_eq!(r.git(&["diff", "--cached"]), "", "暂存区不动");
    }

    #[test]
    fn 部分暂存后撤销未暂存的一块_以暂存区为准() {
        let r = Repo::new("discard-partial");
        r.commit("a.txt", &numbers());
        r.write("a.txt", &edited());
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        apply_hunk(&r.0, "a.txt", &f.hunks[1], HunkAction::Stage).unwrap();
        // 剩下两块:撤销第一块(2 → two)
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        assert_eq!(f.hunks.len(), 2);
        apply_hunk(&r.0, "a.txt", &f.hunks[0], HunkAction::Discard).unwrap();
        assert_eq!(
            std::fs::read_to_string(r.0.join("a.txt")).unwrap(),
            numbers().replace("\n10\n", "\nten\n").replace("\n18\n", "\neighteen\n")
        );
    }

    #[test]
    fn 文件末尾没有换行() {
        let r = Repo::new("no-eol");
        let old: String = (1..=10).map(|i| i.to_string()).collect::<Vec<_>>().join("\n"); // 末行 "10" 不带换行
        r.commit("a.txt", &old);
        let new = old.replace("\n2\n", "\ntwo\n") + "\n11"; // 末尾加一行,仍不带换行
        r.write("a.txt", &new);
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        assert_eq!(f.hunks.len(), 2);
        // 只暂存末尾那块
        apply_hunk(&r.0, "a.txt", &f.hunks[1], HunkAction::Stage).unwrap();
        assert_eq!(r.staged_text("a.txt"), old.clone() + "\n11");
        // 再把它取消暂存,回到原样
        let s = r.file("a.txt", DiffSide::Staged).unwrap();
        apply_hunk(&r.0, "a.txt", &s.hunks[0], HunkAction::Unstage).unwrap();
        assert_eq!(r.staged_text("a.txt"), old);
        // 撤销末尾那块:工作区末行回到没有换行的 "10"
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        apply_hunk(&r.0, "a.txt", &f.hunks[1], HunkAction::Discard).unwrap();
        assert_eq!(std::fs::read_to_string(r.0.join("a.txt")).unwrap(), old.replace("\n2\n", "\ntwo\n"));
    }

    #[test]
    fn 新文件的一块() {
        let r = Repo::new("new-file");
        r.commit("a.txt", "a\n");
        r.write("新 文件.txt", "x\ny\n");
        let f = r.file("新 文件.txt", DiffSide::Unstaged).unwrap();
        assert_eq!(f.hunks.len(), 1);
        apply_hunk(&r.0, "新 文件.txt", &f.hunks[0], HunkAction::Stage).unwrap();
        assert_eq!(r.staged_text("新 文件.txt"), "x\ny\n");
        assert!(r.file("新 文件.txt", DiffSide::Unstaged).is_none());
        // 取消暂存:回到未跟踪
        let s = r.file("新 文件.txt", DiffSide::Staged).unwrap();
        apply_hunk(&r.0, "新 文件.txt", &s.hunks[0], HunkAction::Unstage).unwrap();
        assert!(r.git(&["status", "--porcelain", "-z"]).contains("?? 新 文件.txt"));
        // 撤销新文件的唯一一块 = 删掉它
        let f = r.file("新 文件.txt", DiffSide::Unstaged).unwrap();
        apply_hunk(&r.0, "新 文件.txt", &f.hunks[0], HunkAction::Discard).unwrap();
        assert!(!r.0.join("新 文件.txt").exists());
    }

    #[test]
    fn 删除的文件() {
        let r = Repo::new("deleted");
        r.commit("a.txt", "a\nb\n");
        std::fs::remove_file(r.0.join("a.txt")).unwrap();
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        assert_eq!(f.status, crate::ChangeStatus::Deleted);
        apply_hunk(&r.0, "a.txt", &f.hunks[0], HunkAction::Stage).unwrap();
        assert!(r.git(&["diff", "--cached", "--name-status"]).starts_with("D\ta.txt"));
        let s = r.file("a.txt", DiffSide::Staged).unwrap();
        apply_hunk(&r.0, "a.txt", &s.hunks[0], HunkAction::Unstage).unwrap();
        assert_eq!(r.git(&["diff", "--cached"]), "");
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        apply_hunk(&r.0, "a.txt", &f.hunks[0], HunkAction::Discard).unwrap();
        assert_eq!(std::fs::read_to_string(r.0.join("a.txt")).unwrap(), "a\nb\n");
    }

    #[test]
    fn crlf_文件() {
        let r = Repo::new("crlf");
        let old: String = (1..=12).map(|i| format!("{i}\r\n")).collect();
        r.commit("a.txt", &old);
        let new = old.replace("\n2\r\n", "\ntwo\r\n").replace("\n11\r\n", "\neleven\r\n");
        r.write("a.txt", &new);
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        assert_eq!(f.hunks.len(), 2);
        apply_hunk(&r.0, "a.txt", &f.hunks[1], HunkAction::Stage).unwrap();
        // 暂存区里还是 \r\n,只多了这一处
        assert_eq!(r.staged_text("a.txt"), old.replace("\n11\r\n", "\neleven\r\n"));
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        apply_hunk(&r.0, "a.txt", &f.hunks[0], HunkAction::Discard).unwrap();
        assert_eq!(std::fs::read(r.0.join("a.txt")).unwrap(), old.replace("\n11\r\n", "\neleven\r\n").into_bytes());
    }

    #[test]
    fn 文件又变了就不动() {
        let r = Repo::new("changed");
        r.commit("a.txt", &numbers());
        r.write("a.txt", &edited());
        let f = r.file("a.txt", DiffSide::Unstaged).unwrap();
        // 界面显示之后 agent 又改了这一块
        r.write("a.txt", &edited().replace("ten", "TEN"));
        assert_eq!(apply_hunk(&r.0, "a.txt", &f.hunks[1], HunkAction::Stage), Err(HunkError::Changed));
        assert_eq!(r.git(&["diff", "--cached"]), "");
        // 别的块没变,照样能暂存
        apply_hunk(&r.0, "a.txt", &f.hunks[0], HunkAction::Stage).unwrap();
        assert!(r.git(&["diff", "--cached"]).contains("+two"));
    }

    #[test]
    fn 二进制不按块() {
        let r = Repo::new("binary");
        r.commit("a.bin", "a\0b");
        r.write("a.bin", "a\0c");
        let f = r.file("a.bin", DiffSide::Unstaged).unwrap();
        assert!(f.binary && f.hunks.is_empty());
        let h = DiffHunk { old_start: 0, old_lines: vec![], new_start: 0, new_lines: vec![] };
        assert_eq!(apply_hunk(&r.0, "a.bin", &h, HunkAction::Stage), Err(HunkError::Unsupported));
    }

    #[test]
    fn 路径加引号() {
        assert_eq!(quote_path("a/src/中 文.rs"), "a/src/中 文.rs");
        assert_eq!(quote_path("a/x\"y"), "\"a/x\\\"y\"");
        assert_eq!(quote_path("a/x\ty"), "\"a/x\\ty\"");
    }
}
