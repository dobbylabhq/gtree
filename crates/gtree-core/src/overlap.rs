//! 跨 worktree 文件重叠检测。
//!
//! gtree 用真实 git worktree 做物理隔离,代价是「不同 worktree 同改一个文件」
//! 的冲突被延迟到 merge 时才暴露。本模块把它变成提前预警:对全部 worktree
//! 做集合运算,找出三类重叠(严重度递减):
//!
//! 1. **dirty × dirty** —— 双方都在改且未提交,最危险;
//! 2. **dirty × committed** —— 一方未提交的文件,另一方分支已提交且未合并;
//! 3. **committed × committed** —— 两分支自 merge-base 之后各自都提交过同一文件。
//!
//! detached HEAD(无分支)的 worktree 只参与 dirty 类比较(其「已提交未合并」
//! 集合无明确语义,不计算)。worktree 数通常 ≤6,两两 merge-base 开销可接受;
//! 重计算应放调用方的后台线程。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::process::Command;

use crate::worktree::WorktreeInfo;

/// 重叠类型,按严重度从高到低排列(`severity()` 数值越小越严重)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlapKind {
    /// 双方工作区都有该文件的未提交改动
    DirtyDirty,
    /// 一方未提交改动,另一方分支已提交(自 merge-base 起)且未合并
    DirtyCommitted,
    /// 两分支自 merge-base 之后各自都提交过该文件
    CommittedCommitted,
}

impl OverlapKind {
    /// 严重度排名:0 最严重。
    pub fn severity(&self) -> u8 {
        match self {
            OverlapKind::DirtyDirty => 0,
            OverlapKind::DirtyCommitted => 1,
            OverlapKind::CommittedCommitted => 2,
        }
    }

    /// 简短中文标签(UI 摘要用)。
    pub fn label(&self) -> &'static str {
        match self {
            OverlapKind::DirtyDirty => "双方未提交",
            OverlapKind::DirtyCommitted => "未提交 ✕ 已提交",
            OverlapKind::CommittedCommitted => "双方已提交",
        }
    }
}

/// 重叠参与方在该文件上的角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlapSide {
    /// 工作区未提交改动
    Dirty,
    /// 分支上已提交(自 merge-base 起)的改动
    Committed,
}

/// 一个参与重叠的 worktree。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlapParty {
    /// worktree 展示名(WorktreeInfo.name)
    pub worktree: String,
    /// 所在分支(detached 时为 `(oid)` 形式,与 WorktreeInfo.branch 一致)
    pub branch: String,
    pub side: OverlapSide,
}

/// 一个重叠文件。同一文件涉及多对 worktree 时合并为一条(parties 聚合,
/// kind 取最严重的一类)。
#[derive(Debug, Clone)]
pub struct OverlapEntry {
    /// 仓库相对纯路径(无 rename 箭头、无引号)
    pub path: String,
    pub kind: OverlapKind,
    pub parties: Vec<OverlapParty>,
}

/// worktree 是否 detached(无分支)。与 worktree.rs 的 branch 约定一致:
/// detached 时 branch 为 `(短oid)`,极端情况下为 "HEAD"。
fn is_detached(w: &WorktreeInfo) -> bool {
    w.branch.starts_with('(') || w.branch == "HEAD" || w.branch.is_empty()
}

/// 参与 merge-base / diff 的 rev:有分支用分支名,detached 用短 oid。
fn rev_of(w: &WorktreeInfo) -> String {
    if is_detached(w) {
        w.head.clone()
    } else {
        w.branch.clone()
    }
}

/// `git -C dir diff --name-only base...tip` —— tip 相对 merge-base(base, tip)
/// 改动过的文件(三点语法由 git 自动取 merge-base)。失败(如无公共祖先)返回空。
fn committed_since_base(dir: &Path, base_rev: &str, tip_rev: &str) -> HashSet<String> {
    let spec = format!("{base_rev}...{tip_rev}");
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["diff", "--name-only", &spec])
        .output();
    let Ok(out) = out else {
        return HashSet::new();
    };
    if !out.status.success() {
        return HashSet::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().trim_matches('"').to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// 检测全部 worktree 间的文件重叠。
///
/// 输出按严重度(再按路径)排序;同文件多对重叠合并为一条,parties 去重聚合。
/// 内部跑若干 `git status` / `git diff --name-only`,调用方应放后台线程。
pub fn detect_overlaps(worktrees: &[WorktreeInfo]) -> Vec<OverlapEntry> {
    detect_overlaps_cached(worktrees, &mut OverlapCache::default(), None)
}

/// 重叠检测的中间结果缓存,跨次复用:
/// - 各 worktree 的未暂存文件集合(`git status -uall`),只有 `stale` 里的 worktree 重算;
/// - 两分支间「自 merge-base 起提交过的文件」(`git diff base...tip`),只依赖分支 tip,
///   键里带着双方的 rev 和 HEAD,ref 变了(commit / checkout / fetch)键就对不上、自然重算。
///
/// 只改了一个 worktree 的工作区文件时,刷新重叠只需对那一条跑一次 `status`,不必每条都跑、
/// 每对分支都 diff 一遍(agent 持续写文件时每 1.5 秒一轮,省下的是一串子进程)。
#[derive(Debug, Default)]
pub struct OverlapCache {
    dirty: HashMap<std::path::PathBuf, HashSet<String>>,
    committed: HashMap<(std::path::PathBuf, String, String, String, String), HashSet<String>>,
}

impl OverlapCache {
    /// 全部作废(ref 可能变了的全量刷新用)。
    pub fn clear(&mut self) {
        self.dirty.clear();
        self.committed.clear();
    }
}

/// 同 [`detect_overlaps`],但复用 `cache`。`stale` 为 `None` 表示所有 worktree 的未提交改动都要重读;
/// `Some(paths)` 表示只有这些 worktree 的工作区变了,其余用缓存里的(没缓存的照样读)。
pub fn detect_overlaps_cached(
    worktrees: &[WorktreeInfo],
    cache: &mut OverlapCache,
    stale: Option<&HashSet<std::path::PathBuf>>,
) -> Vec<OverlapEntry> {
    // AI 工具临时建的 worktree 不算:用完即删,改动由父会话收回
    let kept: Vec<WorktreeInfo> = worktrees.iter().filter(|w| !w.is_ai_temp()).cloned().collect();
    let worktrees = &kept[..];
    let n = worktrees.len();
    // 已经不在的 worktree 的缓存顺手清掉
    cache.dirty.retain(|p, _| worktrees.iter().any(|w| &w.path == p));
    if n < 2 {
        return vec![];
    }

    // 各 worktree 的 dirty 文件集合(change_count == 0 直接跳过 status,省一次子进程)
    let dirty: Vec<HashSet<String>> = worktrees
        .iter()
        .map(|w| {
            if w.change_count == 0 {
                cache.dirty.insert(w.path.clone(), HashSet::new());
                return HashSet::new();
            }
            let fresh = stale.is_none_or(|s| s.contains(&w.path));
            match cache.dirty.get(&w.path) {
                Some(d) if !fresh => d.clone(),
                _ => {
                    let d: HashSet<String> = crate::git_ops::unstaged_paths(&w.path).into_iter().collect();
                    cache.dirty.insert(w.path.clone(), d.clone());
                    d
                }
            }
        })
        .collect();

    // committed[(i, j)] = i 的分支自 merge-base(i, j) 之后改动过的文件
    // (惰性计算 + 缓存;detached 的 i 不计算)
    let committed = &mut cache.committed;
    let mut used = HashSet::new();
    let mut committed_of = |i: usize, j: usize| -> HashSet<String> {
        if is_detached(&worktrees[i]) {
            return HashSet::new();
        }
        // 同一分支(同 rev)之间无「未合并提交」可言
        if rev_of(&worktrees[i]) == rev_of(&worktrees[j]) {
            return HashSet::new();
        }
        let key = (
            worktrees[i].path.clone(),
            rev_of(&worktrees[i]),
            worktrees[i].head.clone(),
            rev_of(&worktrees[j]),
            worktrees[j].head.clone(),
        );
        used.insert(key.clone());
        committed
            .entry(key)
            .or_insert_with(|| {
                committed_since_base(
                    &worktrees[i].path,
                    &rev_of(&worktrees[j]),
                    &rev_of(&worktrees[i]),
                )
            })
            .clone()
    };

    // path → entry,聚合多对重叠
    let mut entries: BTreeMap<String, OverlapEntry> = BTreeMap::new();
    let mut add = |path: &str, kind: OverlapKind, a: OverlapParty, b: OverlapParty| {
        let e = entries.entry(path.to_string()).or_insert_with(|| OverlapEntry {
            path: path.to_string(),
            kind,
            parties: vec![],
        });
        // kind 取最严重
        if kind.severity() < e.kind.severity() {
            e.kind = kind;
        }
        for p in [a, b] {
            if !e.parties.contains(&p) {
                e.parties.push(p);
            }
        }
    };

    let party = |i: usize, side: OverlapSide| OverlapParty {
        worktree: worktrees[i].name.clone(),
        branch: worktrees[i].branch.clone(),
        side,
    };

    for i in 0..n {
        for j in (i + 1)..n {
            // ① dirty × dirty
            for p in dirty[i].intersection(&dirty[j]) {
                add(
                    p,
                    OverlapKind::DirtyDirty,
                    party(i, OverlapSide::Dirty),
                    party(j, OverlapSide::Dirty),
                );
            }
            // ② dirty × committed(双向)
            let cj = committed_of(j, i);
            for p in dirty[i].intersection(&cj) {
                add(
                    p,
                    OverlapKind::DirtyCommitted,
                    party(i, OverlapSide::Dirty),
                    party(j, OverlapSide::Committed),
                );
            }
            let ci = committed_of(i, j);
            for p in dirty[j].intersection(&ci) {
                add(
                    p,
                    OverlapKind::DirtyCommitted,
                    party(j, OverlapSide::Dirty),
                    party(i, OverlapSide::Committed),
                );
            }
            // ③ committed × committed
            for p in ci.intersection(&cj) {
                add(
                    p,
                    OverlapKind::CommittedCommitted,
                    party(i, OverlapSide::Committed),
                    party(j, OverlapSide::Committed),
                );
            }
        }
    }

    // 这一轮没用到的(分支动过、worktree 删了)不留着
    drop(add);
    cache.committed.retain(|k, _| used.contains(k));
    let mut result: Vec<OverlapEntry> = entries.into_values().collect();
    result.sort_by(|a, b| {
        a.kind
            .severity()
            .cmp(&b.kind.severity())
            .then_with(|| a.path.cmp(&b.path))
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@test.local",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn write(dir: &Path, rel: &str, content: &str) {
        std::fs::write(dir.join(rel), content).unwrap();
    }

    fn info(name: &str, path: PathBuf, branch: &str) -> WorktreeInfo {
        let change_count = crate::git_ops::status_paths(&path).len() as u32;
        WorktreeInfo {
            is_detached: false,
            name: name.into(),
            path,
            branch: branch.into(),
            head: String::new(),
            is_main: false,
            is_locked: false,
            is_dirty: change_count > 0,
            change_count,
            lines_added: 0,
            lines_removed: 0,
            new_files: 0,
            changed_files: 0,
            ahead: 0,
            behind: 0,
        }
    }

    /// 在临时仓库实测三类重叠:建两个 worktree,分别改同一文件
    /// (都不提交 / 一方提交 / 双方提交),验证三类检测全部命中且分类正确。
    #[test]
    fn detects_three_overlap_kinds() {
        let base = std::env::temp_dir().join(format!(
            "gtree-overlap-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let main = base.join("main");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-b", "main"]);
        write(&main, "dd.txt", "base\n");
        write(&main, "dc.txt", "base\n");
        write(&main, "cc.txt", "base\n");
        write(&main, "solo.txt", "base\n");
        git(&main, &["add", "-A"]);
        git(&main, &["commit", "-m", "base"]);

        // 第二个 worktree,分支 feat
        let wt = base.join("feat");
        git(
            &main,
            &["worktree", "add", wt.to_str().unwrap(), "-b", "feat"],
        );

        // ① dirty × dirty:双方都改 dd.txt 不提交
        write(&main, "dd.txt", "main dirty\n");
        write(&wt, "dd.txt", "feat dirty\n");

        // ② dirty × committed:main 改 dc.txt 不提交,feat 提交 dc.txt
        write(&main, "dc.txt", "main dirty\n");
        write(&wt, "dc.txt", "feat committed\n");
        git(&wt, &["add", "dc.txt"]);
        git(&wt, &["commit", "-m", "feat: dc"]);

        // ③ committed × committed:双方各自提交 cc.txt
        write(&main, "cc.txt", "main committed\n");
        git(&main, &["add", "cc.txt"]);
        git(&main, &["commit", "-m", "main: cc"]);
        write(&wt, "cc.txt", "feat committed\n");
        git(&wt, &["add", "cc.txt"]);
        git(&wt, &["commit", "-m", "feat: cc"]);

        // 干扰项:只有一方动过的文件,不应出现
        write(&main, "solo.txt", "main only\n");

        let wts = vec![
            info("main", main.clone(), "main"),
            info("feat", wt.clone(), "feat"),
        ];
        let overlaps = detect_overlaps(&wts);

        // 排序:严重度递增
        let kinds: Vec<(&str, OverlapKind)> = overlaps
            .iter()
            .map(|e| (e.path.as_str(), e.kind))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("dd.txt", OverlapKind::DirtyDirty),
                ("dc.txt", OverlapKind::DirtyCommitted),
                ("cc.txt", OverlapKind::CommittedCommitted),
            ],
            "overlaps: {overlaps:#?}"
        );

        // 口径:已全部暂存 = 用户确认的改动,不再算「正在修改」——
        // main 把 dd.txt 暂存后,该文件只剩 feat 一方 dirty,重叠应消失
        git(&main, &["add", "dd.txt"]);
        let overlaps2 = detect_overlaps(&wts);
        assert!(
            !overlaps2.iter().any(|e| e.path == "dd.txt"),
            "暂存后 dd.txt 不应再报重叠: {overlaps2:#?}"
        );

        // parties 角色正确
        let dc = &overlaps[1];
        assert!(dc
            .parties
            .iter()
            .any(|p| p.worktree == "main" && p.side == OverlapSide::Dirty));
        assert!(dc
            .parties
            .iter()
            .any(|p| p.worktree == "feat" && p.side == OverlapSide::Committed));

        // cc.txt 在 main 也是 dirty?不是 —— 提交后工作区干净;但 main 的
        // solo.txt dirty 不与任何一方重叠,不应出现
        assert!(!overlaps.iter().any(|e| e.path == "solo.txt"));

        let _ = std::fs::remove_dir_all(&base);
    }

    /// detached HEAD 的 worktree 只参与 dirty 类比较。
    #[test]
    fn detached_only_dirty() {
        let base = std::env::temp_dir().join(format!(
            "gtree-overlap-detached-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let main = base.join("main");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-b", "main"]);
        write(&main, "f.txt", "base\n");
        git(&main, &["add", "-A"]);
        git(&main, &["commit", "-m", "base"]);

        // detached worktree
        let wt = base.join("det");
        git(
            &main,
            &["worktree", "add", "--detach", wt.to_str().unwrap()],
        );

        // 双方 dirty 同一文件 → 仍应检出 DirtyDirty
        write(&main, "f.txt", "main dirty\n");
        write(&wt, "f.txt", "det dirty\n");

        // head 短 oid
        let head = {
            let out = Command::new("git")
                .arg("-C")
                .arg(&wt)
                .args(["rev-parse", "--short=7", "HEAD"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let mut det = info("det", wt.clone(), &format!("({head})"));
        det.head = head;

        let wts = vec![info("main", main.clone(), "main"), det];
        let overlaps = detect_overlaps(&wts);
        assert_eq!(overlaps.len(), 1, "overlaps: {overlaps:#?}");
        assert_eq!(overlaps[0].kind, OverlapKind::DirtyDirty);

        let _ = std::fs::remove_dir_all(&base);
    }

    /// 缓存:只重读 `stale` 里那几条的未提交改动,别的用上次的;传 `None` 全部重读。
    #[test]
    fn cached_only_rereads_stale_worktrees() {
        let base = std::env::temp_dir().join(format!("gtree-overlap-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let main = base.join("main");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-b", "main"]);
        write(&main, "f.txt", "base\n");
        git(&main, &["add", "-A"]);
        git(&main, &["commit", "-m", "base"]);
        let wt = base.join("feat");
        git(&main, &["worktree", "add", "-b", "feat", wt.to_str().unwrap()]);

        write(&main, "f.txt", "main dirty\n");
        write(&wt, "f.txt", "feat dirty\n");
        let mut cache = OverlapCache::default();
        let wts = || vec![info("main", main.clone(), "main"), info("feat", wt.clone(), "feat")];
        let all = wts();
        assert_eq!(detect_overlaps_cached(&all, &mut cache, None).len(), 1);

        // feat 又多改了一个文件,main 也改了它:只说 main 变了时,feat 用缓存(看不到新文件)
        write(&main, "g.txt", "g\n");
        git(&main, &["add", "g.txt"]);
        git(&main, &["commit", "-m", "g"]);
        git(&wt, &["merge", "-q", "main"]);
        write(&main, "g.txt", "main g\n");
        write(&wt, "g.txt", "feat g\n");
        let all = wts();
        let only_main: HashSet<_> = [main.clone()].into_iter().collect();
        let got = detect_overlaps_cached(&all, &mut cache, Some(&only_main));
        assert!(got.iter().all(|o| o.path != "g.txt"), "{got:#?}");
        // feat 也算变了:两条都重读,g.txt 出现
        let both: HashSet<_> = [main.clone(), wt.clone()].into_iter().collect();
        let got = detect_overlaps_cached(&all, &mut cache, Some(&both));
        assert!(got.iter().any(|o| o.path == "g.txt" && o.kind == OverlapKind::DirtyDirty), "{got:#?}");

        let _ = std::fs::remove_dir_all(&base);
    }
}
