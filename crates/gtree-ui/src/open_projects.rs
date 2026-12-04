//! 关掉 gtree 前打开着哪些项目、停在哪个项目、每个项目选中了哪条 worktree —— 下次从 Dock / Finder
//! 打开时照原样恢复(以前每次都回欢迎页,要重新加一遍项目)。存在偏好里(`prefs`)。
//!
//! 截图 / 调试用的临时实例(`--snapshot`)不写:它们常用 `--repo` 打开别的仓库,写了会把用户的记录盖掉
//! (调试版和 gtree Dev 共用偏好)。

use std::path::PathBuf;

const KEY: &str = "open_projects";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OpenProjects {
    /// (项目根, 选中的 worktree 目录)
    pub projects: Vec<(PathBuf, PathBuf)>,
    /// 停在第几个项目
    pub active: usize,
}

/// 这个实例的状态要不要记下来:截图用的临时实例不记。
pub fn enabled() -> bool {
    !std::env::args().any(|a| a == "--snapshot")
}

/// 读记录;已经不存在的目录跳过(项目被删了、移走了)。
pub fn load() -> OpenProjects {
    let Some(s) = crate::prefs::get_str(KEY) else { return OpenProjects::default() };
    parse(&s)
}

fn parse(s: &str) -> OpenProjects {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(s) else { return OpenProjects::default() };
    let want = v.get("active").and_then(|a| a.as_u64()).unwrap_or(0) as usize;
    let mut projects: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut active = 0;
    for (i, p) in v.get("projects").and_then(|p| p.as_array()).into_iter().flatten().enumerate() {
        let Some(root) = p.get("root").and_then(|r| r.as_str()).map(PathBuf::from) else { continue };
        if !root.is_dir() {
            continue;
        }
        let wt = p.get("worktree").and_then(|w| w.as_str()).map(PathBuf::from).unwrap_or_else(|| root.clone());
        // 原来停在的那个项目还在:跟着它走(前面有被跳过的,下标会变)
        if i == want {
            active = projects.len();
        }
        projects.push((root, wt));
    }
    OpenProjects { projects, active }
}

pub fn save(state: &OpenProjects) {
    if !enabled() {
        return;
    }
    let projects: Vec<serde_json::Value> = state
        .projects
        .iter()
        .map(|(root, wt)| serde_json::json!({ "root": root.to_string_lossy(), "worktree": wt.to_string_lossy() }))
        .collect();
    let v = serde_json::json!({ "active": state.active, "projects": projects });
    crate::prefs::set_str(KEY, &v.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 读回来跳过已经不在的目录() {
        let here = std::env::temp_dir();
        let s = serde_json::json!({
            "active": 1,
            "projects": [
                { "root": "/definitely/not/here", "worktree": "/definitely/not/here" },
                { "root": here.to_string_lossy(), "worktree": here.join("wt").to_string_lossy() },
            ]
        })
        .to_string();
        let p = parse(&s);
        assert_eq!(p.projects, vec![(here.clone(), here.join("wt"))]);
        // 原来停在第 2 个,前一个没了 —— 跟着它走,变成第 1 个
        assert_eq!(p.active, 0);
        assert_eq!(parse("not json"), OpenProjects::default());
    }
}
