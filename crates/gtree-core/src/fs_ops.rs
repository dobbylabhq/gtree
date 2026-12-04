//! 文件树里的写操作:新建文件 / 文件夹、重命名(移动)、删除。
//!
//! 路径一律是**相对 worktree 根**的(和文件树、文件标签用的一样),每个操作先过 [`safe_rel`]:
//! 不许绝对路径、不许 `..`、不许空段 —— 名字是用户在树里敲的,别让它写到 worktree 外面去。
//!
//! 「移到废纸篓」要平台接口(macOS 的 `NSFileManager`),在界面层(`gtree-ui` 的 `trash.rs`);
//! 这里的 [`remove`] 是它不可用时、用户确认过之后的永久删除。

use anyhow::{bail, Context, Result};
use std::path::{Component, Path, PathBuf};

/// 新名字哪里不行。界面按它显示行内提示(文字在界面层按语言给)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    /// 空的
    Empty,
    /// 以 `/` 开头 / 结尾、有空段(`a//b`)、`.` / `..`、太长、含 NUL
    Invalid,
    /// 某一段首尾有空格(多半是手滑;VS Code 同样不让)
    Whitespace,
    /// 那里已经有同名的文件 / 文件夹
    Exists,
}

/// 把 `parent`(目录,空串 = 根)和用户敲的 `name`(可以带 `/`,如 `a/b/c.ts`)拼成相对路径,并检查能不能用。
/// `renaming`:重命名时原来的路径 —— 只改大小写(`readme.md` → `README.md`)在不分大小写的磁盘上「已存在」的就是它自己,不算重名。
pub fn check_new_path(workdir: &Path, parent: &str, name: &str, renaming: Option<&str>) -> std::result::Result<String, NameProblem> {
    if name.trim().is_empty() {
        return Err(NameProblem::Empty);
    }
    if name.starts_with('/') || name.ends_with('/') || name.contains('\0') {
        return Err(NameProblem::Invalid);
    }
    for seg in name.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.len() > 255 {
            return Err(NameProblem::Invalid);
        }
        if seg.trim() != seg {
            return Err(NameProblem::Whitespace);
        }
    }
    let rel = if parent.is_empty() { name.to_string() } else { format!("{parent}/{name}") };
    if renaming == Some(rel.as_str()) {
        return Ok(rel);
    }
    let case_only = renaming.is_some_and(|r| r.to_lowercase() == rel.to_lowercase());
    if !case_only && std::fs::symlink_metadata(workdir.join(&rel)).is_ok() {
        return Err(NameProblem::Exists);
    }
    Ok(rel)
}

/// `rel` 能安全地拼到 worktree 根下面:相对、没有 `..`、不是根本身。
fn safe_rel(workdir: &Path, rel: &str) -> Result<PathBuf> {
    let p = Path::new(rel);
    if rel.is_empty() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("路径不合法:{rel}");
    }
    Ok(workdir.join(p))
}

/// 建一个空文件(中间缺的目录一起建)。已经有了就报错,不覆盖。
pub fn create_file(workdir: &Path, rel: &str) -> Result<()> {
    let full = safe_rel(workdir, rel)?;
    if let Some(dir) = full.parent() {
        std::fs::create_dir_all(dir).context("建目录失败")?;
    }
    std::fs::OpenOptions::new().write(true).create_new(true).open(&full).with_context(|| format!("新建文件失败:{rel}"))?;
    Ok(())
}

/// 建文件夹(中间缺的一起建)。已经有了就报错。
pub fn create_dir(workdir: &Path, rel: &str) -> Result<()> {
    let full = safe_rel(workdir, rel)?;
    if std::fs::symlink_metadata(&full).is_ok() {
        bail!("已经存在:{rel}");
    }
    std::fs::create_dir_all(&full).with_context(|| format!("新建文件夹失败:{rel}"))
}

/// 重命名 / 移动(`to` 的上级目录不存在就建)。目标已存在就报错(只改大小写的除外)。
pub fn rename(workdir: &Path, from: &str, to: &str) -> Result<()> {
    let (src, dst) = (safe_rel(workdir, from)?, safe_rel(workdir, to)?);
    if from == to {
        return Ok(());
    }
    // 不能挪进自己里面(`a` → `a/b`)
    if to.starts_with(&format!("{from}/")) {
        bail!("不能移到自己里面:{from} → {to}");
    }
    std::fs::symlink_metadata(&src).with_context(|| format!("找不到:{from}"))?;
    let case_only = from.to_lowercase() == to.to_lowercase();
    if !case_only && std::fs::symlink_metadata(&dst).is_ok() {
        bail!("已经存在:{to}");
    }
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir).context("建目录失败")?;
    }
    std::fs::rename(&src, &dst).with_context(|| format!("重命名失败:{from} → {to}"))
}

/// 永久删除(文件,或整个文件夹)。只在移到废纸篓不可用、用户又确认过时用。
pub fn remove(workdir: &Path, rel: &str) -> Result<()> {
    let full = safe_rel(workdir, rel)?;
    let meta = std::fs::symlink_metadata(&full).with_context(|| format!("找不到:{rel}"))?;
    if meta.is_dir() {
        std::fs::remove_dir_all(&full)
    } else {
        std::fs::remove_file(&full)
    }
    .with_context(|| format!("删除失败:{rel}"))
}

/// 文件夹里一共有多少项(文件 + 子文件夹,递归;不跟符号链接),数到 `cap` 就停。删除确认里说「里面有 N 项」用。
pub fn count_entries(workdir: &Path, rel: &str, cap: usize) -> usize {
    let Ok(full) = safe_rel(workdir, rel) else { return 0 };
    let mut n = 0;
    let mut stack = vec![full];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            n += 1;
            if n >= cap {
                return n;
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(e.path());
            }
        }
    }
    n
}

/// 改了名之后,原来在 `from` 这个路径(或它下面)的东西现在在哪:`from` 本身 → `to`,`from/x` → `to/x`,别的不动(None)。
/// 界面用它同步已经打开的标签。
pub fn moved_path(path: &str, from: &str, to: &str) -> Option<String> {
    if path == from {
        return Some(to.to_string());
    }
    path.strip_prefix(from).and_then(|rest| rest.strip_prefix('/')).map(|rest| format!("{to}/{rest}"))
}

/// `path` 是不是 `dir` 本身或在它下面。
pub fn is_under(path: &str, dir: &str) -> bool {
    path == dir || path.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gtree-fsops-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn 名字检查() {
        let d = tmp("check");
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src/a.rs"), "").unwrap();
        assert_eq!(check_new_path(&d, "", "  ", None), Err(NameProblem::Empty));
        assert_eq!(check_new_path(&d, "", "/abs", None), Err(NameProblem::Invalid));
        assert_eq!(check_new_path(&d, "", "a//b", None), Err(NameProblem::Invalid));
        assert_eq!(check_new_path(&d, "", "a/", None), Err(NameProblem::Invalid));
        assert_eq!(check_new_path(&d, "src", "../x", None), Err(NameProblem::Invalid));
        assert_eq!(check_new_path(&d, "", " x.rs", None), Err(NameProblem::Whitespace));
        assert_eq!(check_new_path(&d, "src", "a.rs", None), Err(NameProblem::Exists));
        assert_eq!(check_new_path(&d, "", "src", None), Err(NameProblem::Exists), "目录也算重名");
        assert_eq!(check_new_path(&d, "src", "b.rs", None), Ok("src/b.rs".into()));
        assert_eq!(check_new_path(&d, "", "a/b/c.ts", None), Ok("a/b/c.ts".into()), "带 / 的自动建中间目录");
        // 重命名:原名不算重名;只改大小写也不算
        assert_eq!(check_new_path(&d, "src", "a.rs", Some("src/a.rs")), Ok("src/a.rs".into()));
        assert_eq!(check_new_path(&d, "src", "A.rs", Some("src/a.rs")), Ok("src/A.rs".into()));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn 新建文件和文件夹_中间目录自动建_不覆盖() {
        let d = tmp("create");
        create_file(&d, "a/b/c.ts").unwrap();
        assert!(d.join("a/b/c.ts").is_file());
        std::fs::write(d.join("a/b/c.ts"), "内容").unwrap();
        assert!(create_file(&d, "a/b/c.ts").is_err(), "已存在不覆盖");
        assert_eq!(std::fs::read_to_string(d.join("a/b/c.ts")).unwrap(), "内容");
        create_dir(&d, "x/y").unwrap();
        assert!(d.join("x/y").is_dir());
        assert!(create_dir(&d, "x/y").is_err());
        assert!(create_file(&d, "../escape.txt").is_err(), "不许写到 worktree 外面");
        assert!(!d.parent().unwrap().join("escape.txt").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn 重命名和移动() {
        let d = tmp("rename");
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src/a.rs"), "a").unwrap();
        std::fs::write(d.join("b.rs"), "b").unwrap();
        rename(&d, "src/a.rs", "lib/deep/a2.rs").unwrap();
        assert_eq!(std::fs::read_to_string(d.join("lib/deep/a2.rs")).unwrap(), "a");
        assert!(!d.join("src/a.rs").exists());
        assert!(rename(&d, "b.rs", "lib/deep/a2.rs").is_err(), "目标已存在不覆盖");
        assert_eq!(std::fs::read_to_string(d.join("lib/deep/a2.rs")).unwrap(), "a");
        rename(&d, "lib", "lib2").unwrap();
        assert!(d.join("lib2/deep/a2.rs").exists());
        assert!(rename(&d, "lib2", "lib2/inner").is_err(), "不能挪进自己里面");
        rename(&d, "b.rs", "B.rs").unwrap();
        assert!(std::fs::read_dir(&d).unwrap().flatten().any(|e| e.file_name() == "B.rs"), "只改大小写");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn 删除和数项数() {
        let d = tmp("remove");
        std::fs::create_dir_all(d.join("dir/sub")).unwrap();
        std::fs::write(d.join("dir/a"), "").unwrap();
        std::fs::write(d.join("dir/sub/b"), "").unwrap();
        std::fs::write(d.join("f"), "").unwrap();
        assert_eq!(count_entries(&d, "dir", 100), 3);
        assert_eq!(count_entries(&d, "dir", 2), 2, "数到上限就停");
        remove(&d, "f").unwrap();
        remove(&d, "dir").unwrap();
        assert!(!d.join("f").exists() && !d.join("dir").exists());
        assert!(remove(&d, "").is_err(), "不许删根");
        assert!(d.exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn 改名后的新路径() {
        assert_eq!(moved_path("src/a.rs", "src/a.rs", "src/b.rs").as_deref(), Some("src/b.rs"));
        assert_eq!(moved_path("src/x/y.rs", "src", "lib").as_deref(), Some("lib/x/y.rs"));
        assert_eq!(moved_path("src2/y.rs", "src", "lib"), None, "前缀相同但不是它下面");
        assert!(is_under("src/a", "src") && is_under("src", "src") && !is_under("srcx/a", "src"));
    }
}
