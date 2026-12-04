//! 工作区文件监听的事件过滤与路由:哪些改动 git 会关心、落在哪条 worktree 上。
//!
//! 以前监听回调只排除 `.git` / `target` / `node_modules`,别的路径一变就把整个项目全量重载一遍
//! (每条 worktree 起几个 git 子进程、文件树三次全仓库 `ls-files`、提交图枚举全部 ref)。
//! 构建产物(dist、.next…)、编辑器临时文件、AI 临时 worktree 里的改动都会触发 ——
//! agent 干活时几乎每 1.5 秒全量一次。这里把事件路径:
//!
//! 1. 按 worktree 归位(最长前缀;落在 `.git` 里的交给 `.git` 签名那条,不在这里算);
//! 2. 按那条 worktree 的忽略规则(各级 `.gitignore`、`info/exclude`、`core.excludesFile`)过滤 ——
//!    被忽略、又没被跟踪的文件,git status 看不见,改了也不用刷新。
//!
//! 只说「哪几条 worktree 要刷新」,刷新本身由调用方做(只刷这几条)。

use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

/// 回调里就能扔掉的路径(不读任何文件):`.git` 里面的(`.git` 签名负责)、
/// 历来量极大的构建产物目录 `target` / `node_modules`。
pub fn obviously_noise(path: &Path) -> bool {
    path.components().any(|c| {
        matches!(c, Component::Normal(s) if s == ".git" || s == "target" || s == "node_modules")
    })
}

/// 事件路径归到哪条 worktree:取路径前缀最长的那条(`.claude/worktrees/agent-x` 在主工作树里面,
/// 它自己的改动归它自己)。返回 (下标, 相对路径)。下面这些不算:
/// - 不在任何 worktree 里;
/// - 就是 worktree 目录本身(目录的 mtime 跟着里面的文件变,文件自己会另报一条);
/// - 在 `.git` 里(含子模块 / 嵌套仓库的 `.git`):`.git` 签名那条负责;
/// - 在 `.claude/worktrees/` 下、却没归到更深的那条 worktree 上:AI 工具的临时 worktree,
///   还没登记进列表(登记时 `.git/worktrees` 会变,走全量刷新)或者根本不是 worktree。
pub fn route(path: &Path, worktrees: &[PathBuf]) -> Option<(usize, PathBuf)> {
    let (ix, wt) = worktrees
        .iter()
        .enumerate()
        .filter(|(_, w)| path.starts_with(w))
        .max_by_key(|(_, w)| w.components().count())?;
    let rel = path.strip_prefix(wt).ok()?.to_path_buf();
    if rel.as_os_str().is_empty() {
        return None;
    }
    if rel.components().any(|c| matches!(c, Component::Normal(s) if s == ".git")) {
        return None;
    }
    if crate::worktree::is_ai_temp_path(&rel) {
        return None;
    }
    Some((ix, rel))
}

/// 每条 worktree 一份忽略规则,跨批次复用。`.gitignore` 本身变了(事件里出现它)就把那条的规则作废重建;
/// 全量刷新(`.git` 变了,可能换了分支、改了 `info/exclude`)时调用方 [`IgnoreCache::clear`]。
#[derive(Default)]
pub struct IgnoreCache {
    map: HashMap<PathBuf, Option<Rules>>,
}

struct Rules {
    repo: gix::ThreadSafeRepository,
    stack: gix::worktree::Stack,
}

impl Rules {
    fn build(wt: &Path) -> Option<Rules> {
        let ts = gix::open(wt).ok()?.into_sync();
        let repo = ts.to_thread_local();
        // 只要忽略规则,用空索引建:索引只在工作区里没有 `.gitignore` 文件时拿来找已暂存的那份,
        // 读整个索引在大仓库里要几十毫秒,不值得每次建规则都付
        let empty = gix::index::State::new(repo.object_hash());
        let stack = repo
            .excludes(&empty, None, gix::worktree::stack::state::ignore::Source::WorktreeThenIdMappingIfNotSkipped)
            .ok()?
            .detach();
        Some(Rules { repo: ts, stack })
    }

    /// `rel` 被忽略:自己或任何一级上层目录命中忽略规则(git 不会进被忽略的目录里找)。
    fn excluded(&mut self, repo: &gix::Repository, rel: &Path) -> bool {
        let comps: Vec<_> = rel.components().collect();
        let mut prefix = PathBuf::new();
        for (i, c) in comps.iter().enumerate() {
            prefix.push(c);
            let last = i + 1 == comps.len();
            // 中间几级一定是目录;最后一级不知道(文件,或整个目录被删 / 挪走),按文件查,
            // 带尾斜杠的规则(`dist/`)由上层目录那一步认
            let mode = (!last).then_some(gix::index::entry::Mode::DIR);
            match self.stack.at_path(prefix.as_path(), mode, &repo.objects) {
                Ok(p) if p.is_excluded() => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    }
}

impl IgnoreCache {
    pub fn clear(&mut self) {
        self.map.clear();
    }

    /// 作废某条 worktree 的规则(它的 `.gitignore` 变了)。
    pub fn invalidate(&mut self, wt: &Path) {
        self.map.remove(wt);
    }

    /// `rel`(相对 `wt`)的改动 git 看不看得见:被忽略且没被跟踪的看不见。
    /// 读不了规则(不是 git 仓库等)时一律当看得见 —— 宁可多刷一次。
    pub fn is_ignored(&mut self, wt: &Path, rel: &Path) -> bool {
        let rules = self.map.entry(wt.to_path_buf()).or_insert_with(|| Rules::build(wt));
        let Some(rules) = rules else { return false };
        let repo = rules.repo.to_thread_local();
        if !rules.excluded(&repo, rel) {
            return false;
        }
        // 被忽略规则命中、但已经被跟踪的文件,git 照样看它的改动(规则只管未跟踪的)
        !is_tracked(&repo, rel)
    }
}

/// `rel` 是索引里的文件,或者是索引里某些文件的上层目录。
fn is_tracked(repo: &gix::Repository, rel: &Path) -> bool {
    use gix::bstr::ByteSlice;
    let Ok(index) = repo.index_or_empty() else { return false };
    let Some(s) = rel.to_str() else { return false };
    let s = s.replace('\\', "/");
    if index.entry_by_path(s.as_bytes().as_bstr()).is_some() {
        return true;
    }
    let dir = format!("{s}/");
    index.prefixed_entries(dir.as_bytes().as_bstr()).is_some_and(|e| !e.is_empty())
}

/// 一批事件路径要刷新哪几条 worktree(`worktrees` 的下标)。
/// 同一批里出现了某条 worktree 的 `.gitignore`,先作废它的规则再判(新规则马上生效),`.gitignore` 自己也算改动。
pub fn affected(paths: &[PathBuf], worktrees: &[PathBuf], cache: &mut IgnoreCache) -> BTreeSet<usize> {
    let routed: Vec<(usize, PathBuf)> = paths.iter().filter_map(|p| route(p, worktrees)).collect();
    for (ix, rel) in &routed {
        if rel.file_name().is_some_and(|n| n == ".gitignore") {
            cache.invalidate(&worktrees[*ix]);
        }
    }
    let mut out = BTreeSet::new();
    for (ix, rel) in routed {
        if out.contains(&ix) {
            continue;
        }
        if !cache.is_ignored(&worktrees[ix], &rel) {
            out.insert(ix);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_DATE", "@1000 +0000")
            .env("GIT_COMMITTER_DATE", "@1000 +0000")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn 按最长前缀归到_worktree() {
        let wts = vec![
            PathBuf::from("/r/repo"),
            PathBuf::from("/r/wt-a"),
            PathBuf::from("/r/repo/.claude/worktrees/agent-1"),
        ];
        assert_eq!(route(Path::new("/r/repo/src/a.rs"), &wts), Some((0, PathBuf::from("src/a.rs"))));
        assert_eq!(route(Path::new("/r/wt-a/src/a.rs"), &wts), Some((1, PathBuf::from("src/a.rs"))));
        // 主工作树里面的 AI worktree:归它自己,不触发主工作树
        assert_eq!(
            route(Path::new("/r/repo/.claude/worktrees/agent-1/src/a.rs"), &wts),
            Some((2, PathBuf::from("src/a.rs")))
        );
        // 没登记的 AI 临时 worktree、`.git` 里面、不在任何 worktree 里、worktree 目录本身:都不算
        assert_eq!(route(Path::new("/r/repo/.claude/worktrees/agent-9/src/a.rs"), &wts), None);
        assert_eq!(route(Path::new("/r/repo/.git/index"), &wts), None);
        assert_eq!(route(Path::new("/r/repo/vendor/x/.git/HEAD"), &wts), None);
        assert_eq!(route(Path::new("/r/other/a.rs"), &wts), None);
        assert_eq!(route(Path::new("/r/repo"), &wts), None);
        // 前缀要按路径段比:wt-a 不是 wt 的子目录
        assert_eq!(route(Path::new("/r/wt-ab/a.rs"), &wts), None);
        // `.claude` 下别的东西(如 settings)照常算
        assert_eq!(
            route(Path::new("/r/repo/.claude/settings.json"), &wts),
            Some((0, PathBuf::from(".claude/settings.json")))
        );
    }

    #[test]
    fn 噪声目录预筛() {
        assert!(obviously_noise(Path::new("/r/repo/.git/index")));
        assert!(obviously_noise(Path::new("/r/repo/web/node_modules/x/a.js")));
        assert!(obviously_noise(Path::new("/r/repo/target/debug/x")));
        assert!(!obviously_noise(Path::new("/r/repo/.github/workflows/ci.yml")));
        assert!(!obviously_noise(Path::new("/r/repo/src/targets.rs")));
    }

    /// 被 .gitignore 忽略的(dist/、*.log、嵌套 .gitignore 里的)不触发;普通源码、被忽略却已跟踪的触发;
    /// 改了 .gitignore 后新规则马上生效;改动按 worktree 归位,只报受影响的那条。
    #[test]
    fn 忽略规则过滤_只报受影响的_worktree() {
        let base = std::env::temp_dir().join(format!("gtree-fsfilter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::create_dir_all(repo.join("web")).unwrap();
        std::fs::write(repo.join(".gitignore"), "dist/\n*.log\n.claude/worktrees/\n").unwrap();
        std::fs::write(repo.join("web/.gitignore"), ".next/\n").unwrap();
        std::fs::write(repo.join("src/a.rs"), "a").unwrap();
        std::fs::create_dir_all(repo.join("dist")).unwrap();
        std::fs::write(repo.join("dist/kept.js"), "k").unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "."]);
        // 被忽略目录里强行跟踪一个文件
        git(&repo, &["add", "-f", "dist/kept.js"]);
        git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        let wt = base.join("wt-a");
        git(&repo, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
        let agent = repo.join(".claude/worktrees/agent-1");
        git(&repo, &["worktree", "add", "-q", "-b", "agent", agent.to_str().unwrap()]);

        let wts = vec![repo.clone(), wt.clone(), agent.clone()];
        let mut cache = IgnoreCache::default();
        let hit = |cache: &mut IgnoreCache, ps: &[PathBuf]| -> Vec<usize> { affected(ps, &wts, cache).into_iter().collect() };

        // 只改被忽略的:一条都不刷
        let ignored = [
            repo.join("dist/bundle.js"),
            repo.join("dist/deep/x.js"),
            repo.join("debug.log"),
            repo.join("web/.next/cache/a"),
            repo.join(".claude/worktrees/agent-9/x.rs"),
            repo.join(".git/index"),
        ];
        assert!(hit(&mut cache, &ignored).is_empty());
        // 普通源码:只刷那一条
        assert_eq!(hit(&mut cache, &[repo.join("src/a.rs")]), vec![0]);
        assert_eq!(hit(&mut cache, &[wt.join("src/new.rs")]), vec![1]);
        assert_eq!(hit(&mut cache, &[agent.join("src/a.rs")]), vec![2]);
        // 被忽略目录里、但已跟踪的文件:git 看得见,要刷
        assert_eq!(hit(&mut cache, &[repo.join("dist/kept.js")]), vec![0]);
        // 混在一起:各报各的
        assert_eq!(hit(&mut cache, &[repo.join("dist/a.js"), wt.join("README.md"), agent.join("debug.log")]), vec![1]);

        // 改 .gitignore:不再忽略 *.log,同一批里马上按新规则算
        std::fs::write(repo.join(".gitignore"), "dist/\n.claude/worktrees/\n").unwrap();
        assert_eq!(hit(&mut cache, &[repo.join(".gitignore"), repo.join("debug.log")]), vec![0]);
        assert_eq!(hit(&mut cache, &[repo.join("debug.log")]), vec![0]);

        let _ = std::fs::remove_dir_all(&base);
    }
}
