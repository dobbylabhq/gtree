//! Claude Code 里粘贴的图片(终端里显示成「[Image #N]」)存在哪:
//! `/tmp/claude-<uid>/<工作目录换成的目录名>/<会话 id>/images/<N>.png`。
//! 内嵌终端里 ⌘ 点「[Image #N]」时用它找到文件、在 gtree 里预览。
//!
//! 这是 Claude Code 自己的存放方式,不是公开约定 —— 找不到就返回 None,界面上说「找不到这张图」。

use std::path::{Path, PathBuf};

/// Claude Code 把工作目录换成目录名的规则:不是字母数字的字符都换成 `-`
/// (`/Users/a/.wt/x` → `-Users-a--wt-x`,和 `~/.claude/projects/` 下的目录名一样)。
pub fn dir_slug(cwd: &Path) -> String {
    cwd.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// 可能放着 Claude Code 临时文件的根目录:`/tmp/claude-<uid>`,以及系统临时目录下的同名目录。
pub fn temp_roots() -> Vec<PathBuf> {
    // SAFETY: getuid 总是成功、没有副作用
    let uid = unsafe { libc::getuid() };
    let name = format!("claude-{uid}");
    let mut v = vec![PathBuf::from("/tmp").join(&name), PathBuf::from("/private/tmp").join(&name), std::env::temp_dir().join(&name)];
    v.dedup();
    v
}

/// 第 `n` 张粘贴的图片。知道会话 id 就只在那个会话里找;不知道(比如会话不是从 gtree 起的)
/// 就在这个工作目录最近的会话里按编号找。
pub fn pasted_image(cwd: &Path, session: Option<&str>, n: u32) -> Option<PathBuf> {
    pasted_image_in(&temp_roots(), cwd, session, n)
}

pub fn pasted_image_in(roots: &[PathBuf], cwd: &Path, session: Option<&str>, n: u32) -> Option<PathBuf> {
    let slug = dir_slug(cwd);
    for root in roots {
        let proj = root.join(&slug);
        if !proj.is_dir() {
            continue;
        }
        if let Some(s) = session {
            if let Some(p) = image_file(&proj.join(s).join("images"), n) {
                return Some(p);
            }
            continue;
        }
        // 不知道是哪个会话:按会话目录的修改时间从新到旧找
        let mut sessions: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&proj)
            .ok()?
            .flatten()
            .filter(|e| e.path().join("images").is_dir())
            .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
            .collect();
        sessions.sort_by(|a, b| b.0.cmp(&a.0));
        if let Some(p) = sessions.iter().find_map(|(_, d)| image_file(&d.join("images"), n)) {
            return Some(p);
        }
    }
    None
}

/// `images/` 里编号是 `n` 的那张(扩展名不限)。
fn image_file(dir: &Path, n: u32) -> Option<PathBuf> {
    let stem = n.to_string();
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.file_stem().is_some_and(|s| s.to_string_lossy() == stem) && p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 目录名规则同_claude_code() {
        assert_eq!(dir_slug(Path::new("/Users/me/code/gtree")), "-Users-me-code-gtree");
        assert_eq!(dir_slug(Path::new("/a/.claude-worktrees/x_y")), "-a--claude-worktrees-x-y");
    }

    #[test]
    fn 按会话和编号找粘贴的图片() {
        let root = std::env::temp_dir().join(format!("gtree-pasted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cwd = Path::new("/work/proj");
        let proj = root.join(dir_slug(cwd));
        for (s, n) in [("s-old", "1.png"), ("s-new", "1.jpg"), ("s-new", "2.png")] {
            std::fs::create_dir_all(proj.join(s).join("images")).unwrap();
            std::fs::write(proj.join(s).join("images").join(n), b"x").unwrap();
        }
        // 让 s-new 更新
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(proj.join("s-new").join("images").join("2.png"), b"y").unwrap();
        let roots = vec![root.clone()];
        assert_eq!(pasted_image_in(&roots, cwd, Some("s-old"), 1), Some(proj.join("s-old/images/1.png")));
        assert_eq!(pasted_image_in(&roots, cwd, Some("s-old"), 2), None, "指定了会话就不去别的会话找");
        assert_eq!(pasted_image_in(&roots, cwd, None, 2), Some(proj.join("s-new/images/2.png")));
        assert!(pasted_image_in(&roots, Path::new("/other"), None, 1).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
