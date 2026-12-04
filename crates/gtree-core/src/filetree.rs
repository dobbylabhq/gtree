//! worktree 的文件树 —— **从 git 的视角看**,而不是遍历文件系统。
//!
//! 文件清单来自 `git ls-files`:已跟踪 + 未跟踪(**逐个文件**,`--others`)+ 被忽略的
//! (`--others --ignored --directory`,整个被忽略的目录只报一行)。这么选有三个好处:
//!   - 和 VSCode 一样**几乎所有文件都看得到**(`.env`、`target/`、`node_modules/` 也在,灰着显示),
//!     但被忽略的目录不展开、不遍历 —— 用户点开时才读一层(`list_dir`),几十万个文件的
//!     `node_modules` 也不拖慢建树;
//!   - 拿到的就是「git 认识的文件」,与 Diff / 快照 / 重叠预警说的是同一批东西;
//!   - 大仓库下比递归 walk 快得多(几次子进程 vs 几十万次 stat)。
//!
//! **未跟踪文件别从 `git status` 拿**:整个目录都是新建的时候,status 只报一行
//! `assets/new-dir/`(带尾斜杠、不展开),当成文件路径一切分,树里就多出一行名字为空的
//! 「文件」,下面的真文件反而一个都不出现(用户报过)。
//!
//! 产出是**扁平数组 + depth**,不是嵌套结构:UI 用 `uniform_list` 虚拟滚动要求
//! 等高行,扁平化后折叠只是过滤,不用重建树。

use anyhow::{Context, Result};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::process::Command;

use crate::git_ops::StatusEntry;

/// 文件在 git 眼里的状态。顺序即"值得注意"的程度,目录取子项的最大值。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum FileGitStatus {
    #[default]
    Clean,
    /// 未跟踪的新文件
    Untracked,
    /// 已暂存
    Staged,
    /// 有未暂存改动
    Modified,
    /// 冲突(unmerged)
    Conflicted,
}

impl FileGitStatus {
    pub fn label(self) -> &'static str {
        match self {
            FileGitStatus::Clean => "",
            FileGitStatus::Untracked => "未跟踪",
            FileGitStatus::Staged => "已暂存",
            FileGitStatus::Modified => "已修改",
            FileGitStatus::Conflicted => "冲突",
        }
    }
}

/// 树里的一行(文件或目录)。
#[derive(Clone, Debug)]
pub struct FileNode {
    /// 相对仓库根的路径,如 `crates/gtree-core/src/agent.rs`;目录不带尾斜杠
    pub path: String,
    /// 显示名(最后一段)
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
    /// 目录取子项里最"值得注意"的那个状态
    pub status: FileGitStatus,
    /// 该文件在别的 worktree 上也被改了(跨 worktree 重叠预警)
    pub overlap: bool,
    /// 被 `.gitignore` 忽略(灰着显示,快速跳转 / 搜索不收)。目录:下面全是被忽略的才算
    pub ignored: bool,
    /// 内容还没列出来的目录(被忽略的整个目录):展开时才读一层,见 `list_dir`
    pub lazy: bool,
}

/// 文件树里不显示的名字:系统生成的杂物,与 VSCode 默认的 `files.exclude` 一致。
fn hidden_name(name: &str) -> bool {
    matches!(name, ".DS_Store" | "Thumbs.db" | ".git")
}

fn ls_files(workdir: &Path, args: &[&str]) -> Result<Vec<String>> {
    let out = Command::new("git")
        .arg("ls-files")
        .args(args)
        .arg("-z")
        .current_dir(workdir)
        .output()
        .context("git ls-files 执行失败")?;
    if !out.status.success() {
        anyhow::bail!("git ls-files 返回非零");
    }
    // -z:NUL 分隔,避免路径里有空格/引号/换行时被切错
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect())
}

/// 构建文件树。
///
/// - `status`:当前 worktree 的 porcelain 状态,用于打标记 + 补上未跟踪文件
/// - `overlaps`:跨 worktree 重叠的路径集合,用于打橙色角标
pub fn build(
    workdir: &Path,
    status: &[StatusEntry],
    overlaps: &HashSet<String>,
) -> Result<Vec<FileNode>> {
    // 还不是 git 仓库的普通文件夹:没有 ls-files 可用,直接扫目录
    let Ok(tracked) = ls_files(workdir, &[]) else {
        let (paths, ignored) = scan_plain(workdir);
        return Ok(assemble(&paths, &HashMap::new(), overlaps, &ignored));
    };
    let mut paths: BTreeSet<String> = tracked.into_iter().collect();
    // 已跟踪、但在工作区里删掉了(或改名挪走了)的:`ls-files` 照样列,树里不该再有 —— 点开只会报「文件不存在」,
    // 在树里改名之后旧名字也会留着一行(要看删了什么去「改动」)
    for e in status.iter().filter(|e| e.worktree == 'D') {
        paths.remove(&e.path);
    }
    // 未跟踪的逐个文件列(见模块注释:别用 status 里那行折起来的目录)
    paths.extend(ls_files(workdir, &["--others", "--exclude-standard"]).unwrap_or_default());
    // 被忽略的:目录只报一行(尾斜杠),文件照常
    let mut ignored: HashSet<String> = HashSet::new();
    for p in ls_files(workdir, &["--others", "--ignored", "--exclude-standard", "--directory"]).unwrap_or_default() {
        ignored.insert(p.clone());
        paths.insert(p);
    }

    let mut marks: HashMap<&str, FileGitStatus> = HashMap::new();
    for e in status {
        let st = if e.conflicted {
            FileGitStatus::Conflicted
        } else if e.untracked {
            FileGitStatus::Untracked
        } else if e.worktree != '.' {
            FileGitStatus::Modified
        } else if e.index != '.' {
            FileGitStatus::Staged
        } else {
            FileGitStatus::Clean
        };
        marks.insert(e.path.as_str(), st);
    }
    // status 对新建的整个目录只报 `dir/`:它下面的文件都算未跟踪
    let untracked_dirs: Vec<&str> = status
        .iter()
        .filter(|e| e.untracked && e.path.ends_with('/'))
        .map(|e| e.path.as_str())
        .collect();
    for p in &paths {
        if !marks.contains_key(p.as_str()) && untracked_dirs.iter().any(|d| p.starts_with(d)) {
            marks.insert(p.as_str(), FileGitStatus::Untracked);
        }
    }

    Ok(assemble(&paths, &marks, overlaps, &ignored))
}

/// 普通文件夹(还不是 git 仓库)的文件清单:直接扫目录。没有 .gitignore 可看,
/// 依赖、构建产物这类大目录(`node_modules`、`target`…)只报一行、标成被忽略,展开时才读(同 git 的 `--directory`);
/// 最多收这么多个,超大的文件夹不至于卡住。返回 (路径集合, 被忽略的目录)。
const PLAIN_MAX: usize = 20_000;
fn scan_plain(workdir: &Path) -> (BTreeSet<String>, HashSet<String>) {
    const HEAVY: &[&str] = &["node_modules", "target", "dist", "build", ".next", ".venv", "venv", "__pycache__", "vendor", "Pods", ".gradle", ".idea"];
    let mut paths = BTreeSet::new();
    let mut ignored = HashSet::new();
    let mut stack: Vec<String> = vec![String::new()];
    while let Some(rel) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(workdir.join(&rel)) else { continue };
        for e in rd.flatten() {
            if paths.len() >= PLAIN_MAX {
                return (paths, ignored);
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if hidden_name(&name) {
                continue;
            }
            let p = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if HEAVY.contains(&name.as_str()) {
                    let d = format!("{p}/");
                    ignored.insert(d.clone());
                    paths.insert(d);
                } else {
                    stack.push(p);
                }
            } else {
                paths.insert(p);
            }
        }
    }
    (paths, ignored)
}

/// 列出一个目录的直接子项(展开被忽略的目录时用,不经过 git —— git 本来就不管它们)。
/// 子目录标成 `lazy`,再展开时再读;排序与 `assemble` 相同(目录在前、不分大小写)。
pub fn list_dir(workdir: &Path, rel: &str, depth: usize) -> Vec<FileNode> {
    let Ok(rd) = std::fs::read_dir(workdir.join(rel)) else {
        return Vec::new();
    };
    let mut out: Vec<FileNode> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if hidden_name(&name) {
                return None;
            }
            let is_dir = e.file_type().ok()?.is_dir();
            Some(FileNode {
                path: format!("{rel}/{name}"),
                name,
                depth,
                is_dir,
                status: FileGitStatus::Clean,
                overlap: false,
                ignored: true,
                lazy: is_dir,
            })
        })
        .collect();
    out.sort_by_cached_key(|n| (u8::from(!n.is_dir), n.name.to_lowercase(), n.name.clone()));
    out
}

/// 把已读出的懒目录内容插回树里(紧跟在那个目录之后),子目录里读过的也一层层插进去。
/// 重建文件树(`build`)会丢掉这些,所以每次建完都要按「用户展开过的懒目录」重插一次。
pub fn splice(nodes: Vec<FileNode>, children: &HashMap<String, Vec<FileNode>>) -> Vec<FileNode> {
    fn push(out: &mut Vec<FileNode>, mut n: FileNode, children: &HashMap<String, Vec<FileNode>>) {
        let kids = n.lazy.then(|| children.get(&n.path)).flatten();
        if kids.is_some() {
            n.lazy = false;
        }
        out.push(n);
        for k in kids.into_iter().flatten() {
            push(out, k.clone(), children);
        }
    }
    if children.is_empty() {
        return nodes;
    }
    let mut out = Vec::with_capacity(nodes.len());
    for n in nodes {
        push(&mut out, n, children);
    }
    out
}

/// 每层的排序键:**目录在前、文件在后,同类按名称不分大小写排**,
/// 与 VSCode / Zed 的文件树一致。
///
/// 不能直接按全路径字典序排(那是这里最早的做法)—— 那样 `apps/CLAUDE.md` 会跑到
/// `apps/discover/…` 前面(`C` < `d`),顶层的 `AGENTS.md` 也会排在 `apps/` 前面
/// (ASCII 里大写全在小写之前)。所以拆成**逐段**的键:每段带一个「是不是文件」
/// 的前缀位,比较时先比这一位,目录自然沉在同层文件之上。
///
/// 第三个分量是原名,只用来给「只差大小写」的同名项一个确定顺序,免得列表抖动。
pub fn tree_sort_key(path: &str) -> Vec<(u8, String, String)> {
    // 尾斜杠的整段都是目录(被忽略的目录)
    let dir_only = path.ends_with('/');
    let segs: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    let last = segs.len() - 1;
    segs.iter()
        .enumerate()
        // 中间段必然是目录;只有最后一段才可能是文件
        .map(|(i, s)| (u8::from(i == last && !dir_only), s.to_lowercase(), s.to_string()))
        .collect()
}

/// 把路径列表摊成带 depth 的行,并沿途插入目录节点。
///
/// 拆成独立函数是为了能脱离 git 单测 —— 树形逻辑(目录去重、状态上卷、排序)才是
/// 容易出错的部分,不该只能靠起一个真仓库来验证。
fn assemble(
    paths: &BTreeSet<String>,
    marks: &HashMap<&str, FileGitStatus>,
    overlaps: &HashSet<String>,
    ignored: &HashSet<String>,
) -> Vec<FileNode> {
    let mut out: Vec<FileNode> = Vec::with_capacity(paths.len() * 2);
    let mut seen_dirs: HashSet<String> = HashSet::new();

    // 同一目录下的路径在这个序下必然连成一块,所以目录节点还是「首次遇到就插入」,
    // 插进去的位置正好在它那一整块子孙之前 —— 上卷(倒序累积)也就仍然成立。
    let mut ordered: Vec<&String> = paths.iter().collect();
    ordered.sort_by_cached_key(|p| tree_sort_key(p));

    for p in ordered {
        // 尾斜杠 = 整个目录(被忽略的目录只报这一行):是目录节点,内容展开时再读。
        // 绝不能把它当文件切 —— 切出来最后一段是空串,就是一行没名字的「文件」
        let dir_only = p.ends_with('/');
        let trimmed = p.trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let segs: Vec<&str> = trimmed.split('/').collect();
        if hidden_name(segs[segs.len() - 1]) {
            continue;
        }
        // 沿路补齐还没出现过的父目录。上面的排序保证同一目录的路径连成一块,
        // 首次遇到即插入,位置正好在整块子孙之前。
        for i in 0..segs.len().saturating_sub(1) {
            let dir = segs[..=i].join("/");
            if seen_dirs.insert(dir.clone()) {
                out.push(FileNode {
                    name: segs[i].to_string(),
                    path: dir,
                    depth: i,
                    is_dir: true,
                    status: FileGitStatus::Clean,
                    overlap: false,
                    ignored: false,
                    lazy: false,
                });
            }
        }
        if dir_only && !seen_dirs.insert(trimmed.to_string()) {
            continue;
        }
        out.push(FileNode {
            name: segs[segs.len() - 1].to_string(),
            path: trimmed.to_string(),
            depth: segs.len() - 1,
            is_dir: dir_only,
            status: marks.get(p.as_str()).copied().unwrap_or_default(),
            overlap: overlaps.contains(p),
            ignored: ignored.contains(p),
            lazy: dir_only,
        });
    }

    roll_up(&mut out);
    out
}

/// 状态上卷:目录显示子孙里最值得注意的状态,折叠着也能看出「这下面有改动」。
fn roll_up(nodes: &mut [FileNode]) {
    // 倒着走:遇到文件就把状态记到它所有祖先路径上,遇到目录就取已累积的值。
    // (最值得注意的状态, 有重叠, 下面有没被忽略的)
    let mut acc: HashMap<String, (FileGitStatus, bool, bool)> = HashMap::new();
    for n in nodes.iter_mut().rev() {
        if n.is_dir && !n.lazy {
            if let Some((st, ov, kept)) = acc.get(&n.path) {
                n.status = *st;
                n.overlap = *ov;
                n.ignored = !*kept;
            }
        }
        let mut cur = n.path.as_str();
        while let Some(cut) = cur.rfind('/') {
            cur = &cur[..cut];
            let e = acc.entry(cur.to_string()).or_default();
            e.0 = e.0.max(n.status);
            e.1 |= n.overlap;
            e.2 |= !n.ignored;
        }
    }
}

/// 超过这么大的文本是「大文件」:只读打开,界面关掉语法高亮、git 改动竖条、跳到定义、符号大纲这些
/// 按全文算的东西(见 `is_large_text`)。
pub const LARGE_TEXT: u64 = 2 * 1024 * 1024;
/// 超过这么大的不在 gtree 里打开(交给默认程序)。
pub const MAX_TEXT: u64 = 20 * 1024 * 1024;

/// 这么多字节的文本算不算大文件。
pub fn is_large_text(len: u64) -> bool {
    len > LARGE_TEXT
}

/// 文件超过 [`MAX_TEXT`]、不读。Display 就是给人看的那句(界面按措辞翻成当前语言),
/// 界面另用 `downcast_ref::<TooLarge>()` 认出来,给「用默认程序打开」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLarge(pub u64);

impl std::fmt::Display for TooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "文件过大({} KB),不在此处查看", self.0 / 1024)
    }
}
impl std::error::Error for TooLarge {}

/// 读文件内容供查看 / 编辑。二进制与超过 [`MAX_TEXT`] 的不读(错误是 [`TooLarge`])—— 面板是用来看代码的,
/// 把上百 MB 的东西塞进编辑器只会把界面拖死;2–20MB 的读,界面按大文件只读显示。
/// 返回 (内容, 是否原样):不是合法 UTF-8 的文件按有损解码给人看,但**不能拿去保存**
/// (存回去就把那些字节改坏了),界面据此设成只读。
pub fn read_text(workdir: &Path, rel: &str) -> Result<(String, bool)> {
    let full = workdir.join(rel);
    let meta = std::fs::metadata(&full).context("文件不存在")?;
    if meta.len() > MAX_TEXT {
        return Err(TooLarge(meta.len()).into());
    }
    let bytes = std::fs::read(&full).context("读文件失败")?;
    if bytes.contains(&0) {
        anyhow::bail!("二进制文件,无法以文本查看");
    }
    Ok(match String::from_utf8(bytes) {
        Ok(t) => (t, true),
        Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), false),
    })
}

/// 保存编辑:只在磁盘上的内容**仍是打开时读到的 `base`** 时才写入,返回 `Ok(false)` 表示
/// 别处(往往是 AI)已经改过 / 删掉了它 —— 这时覆盖就是把别人的改动悄悄抹掉,交给用户决定。
/// 原地写(不走临时文件 + rename),保住文件的权限位(脚本的可执行位)。
pub fn write_text_if_unchanged(workdir: &Path, rel: &str, base: &str, text: &str) -> Result<bool> {
    let full = workdir.join(rel);
    match std::fs::read(&full) {
        Ok(cur) if cur == base.as_bytes() => {}
        _ => return Ok(false),
    }
    write_text(workdir, rel, text)?;
    Ok(true)
}

/// 无条件写入(用户看过冲突提示、选了「仍然覆盖」)。
pub fn write_text(workdir: &Path, rel: &str, text: &str) -> Result<()> {
    std::fs::write(workdir.join(rel), text).context("写文件失败")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(v: &[&str]) -> BTreeSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn 行(nodes: &[FileNode]) -> Vec<String> {
        nodes
            .iter()
            .map(|n| {
                format!(
                    "{}{}{}",
                    "  ".repeat(n.depth),
                    n.name,
                    if n.is_dir { "/" } else { "" }
                )
            })
            .collect()
    }

    #[test]
    fn 目录只插一次且排在子项之前() {
        let n = assemble(
            &set(&["src/a.rs", "src/b.rs", "src/deep/c.rs", "README.md"]),
            &HashMap::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        assert_eq!(
            行(&n),
            vec![
                "src/",
                "  deep/",
                "    c.rs",
                "  a.rs",
                "  b.rs",
                "README.md",
            ]
        );
    }

    #[test]
    fn 每层都是目录在前文件在后() {
        let n = assemble(
            &set(&["AGENTS.md", "apps/CLAUDE.md", "apps/discover/x.ts", "Makefile"]),
            &HashMap::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        assert_eq!(
            行(&n),
            vec![
                "apps/",
                "  discover/",
                "    x.ts",
                "  CLAUDE.md",
                "AGENTS.md",
                "Makefile",
            ],
            "顶层:apps/ 要在大写文件之前;apps 内:discover/ 要在 CLAUDE.md 之前"
        );
    }

    #[test]
    fn 同层按名称不分大小写排() {
        let n = assemble(
            &set(&["b.rs", "A.rs", "c.rs"]),
            &HashMap::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        assert_eq!(行(&n), vec!["A.rs", "b.rs", "c.rs"], "不能把大写全甩到前面");
    }

    #[test]
    fn 只差大小写的同名项顺序稳定() {
        let a = 行(&assemble(&set(&["x/README.md", "x/readme.md"]), &HashMap::new(), &HashSet::new(), &HashSet::new()));
        let b = 行(&assemble(&set(&["x/readme.md", "x/README.md"]), &HashMap::new(), &HashSet::new(), &HashSet::new()));
        assert_eq!(a, b, "输入顺序不该影响结果,否则列表会抖");
    }

    #[test]
    fn 目录状态上卷到所有祖先() {
        let mut marks = HashMap::new();
        marks.insert("a/b/c.rs", FileGitStatus::Modified);
        let n = assemble(&set(&["a/b/c.rs", "a/x.rs"]), &marks, &HashSet::new(), &HashSet::new());
        let by = |p: &str| n.iter().find(|x| x.path == p).unwrap().status;
        assert_eq!(by("a"), FileGitStatus::Modified, "祖先目录要能看出下面有改动");
        assert_eq!(by("a/b"), FileGitStatus::Modified);
        assert_eq!(by("a/x.rs"), FileGitStatus::Clean, "同级干净文件不受影响");
    }

    #[test]
    fn 上卷取最值得注意的那个状态() {
        let mut marks = HashMap::new();
        marks.insert("s/m.rs", FileGitStatus::Modified);
        marks.insert("s/k.rs", FileGitStatus::Conflicted);
        marks.insert("s/u.rs", FileGitStatus::Untracked);
        let n = assemble(&set(&["s/m.rs", "s/k.rs", "s/u.rs"]), &marks, &HashSet::new(), &HashSet::new());
        let dir = n.iter().find(|x| x.path == "s").unwrap();
        assert_eq!(dir.status, FileGitStatus::Conflicted, "冲突优先级最高");
    }

    #[test]
    fn 重叠标记也上卷() {
        let ov: HashSet<String> = ["a/b/c.rs".to_string()].into_iter().collect();
        let n = assemble(&set(&["a/b/c.rs", "z.rs"]), &HashMap::new(), &ov, &HashSet::new());
        let by = |p: &str| n.iter().find(|x| x.path == p).unwrap().overlap;
        assert!(by("a") && by("a/b") && by("a/b/c.rs"));
        assert!(!by("z.rs"));
    }

    #[test]
    fn 深层单链目录逐级展开() {
        let n = assemble(&set(&["a/b/c/d.rs"]), &HashMap::new(), &HashSet::new(), &HashSet::new());
        assert_eq!(行(&n), vec!["a/", "  b/", "    c/", "      d.rs"]);
    }

    #[test]
    fn 空仓库不产生任何行() {
        assert!(assemble(&BTreeSet::new(), &HashMap::new(), &HashSet::new(), &HashSet::new()).is_empty());
    }

    #[test]
    fn 尾斜杠的整目录是目录节点_不是空名文件() {
        let ig: HashSet<String> = ["target/".to_string(), ".env".to_string()].into_iter().collect();
        let n = assemble(&set(&["target/", ".env", "src/a.rs"]), &HashMap::new(), &HashSet::new(), &ig);
        assert_eq!(行(&n), vec!["src/", "  a.rs", "target/", ".env"]);
        assert!(n.iter().all(|x| !x.name.is_empty()), "不许出现没名字的行");
        let t = n.iter().find(|x| x.path == "target").unwrap();
        assert!(t.is_dir && t.lazy && t.ignored);
        assert!(!n.iter().find(|x| x.path == "src").unwrap().ignored);
    }

    #[test]
    fn 系统杂物不显示() {
        let n = assemble(&set(&[".DS_Store", "a/.DS_Store", "a/b.rs"]), &HashMap::new(), &HashSet::new(), &HashSet::new());
        assert_eq!(行(&n), vec!["a/", "  b.rs"]);
    }

    #[test]
    fn 懒目录读出的内容插在它后面() {
        let dir = std::env::temp_dir().join(format!("gtree-lazy-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("nm/pkg")).unwrap();
        std::fs::write(dir.join("nm/z.js"), "").unwrap();
        std::fs::write(dir.join("nm/pkg/i.js"), "").unwrap();
        let ig: HashSet<String> = ["nm/".to_string()].into_iter().collect();
        let base = assemble(&set(&["nm/", "x.rs"]), &HashMap::new(), &HashSet::new(), &ig);
        let mut kids = HashMap::new();
        kids.insert("nm".to_string(), list_dir(&dir, "nm", 1));
        kids.insert("nm/pkg".to_string(), list_dir(&dir, "nm/pkg", 2));
        let n = splice(base, &kids);
        assert_eq!(行(&n), vec!["nm/", "  pkg/", "    i.js", "  z.js", "x.rs"]);
        assert!(!n[0].lazy && !n[1].lazy, "读过的就不再是懒目录");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn 普通文件夹也列得出文件_大目录只报一行() {
        // 还不是 git 仓库:ls-files 用不了,改为直接扫目录(⌘O 打开普通文件夹)
        let dir = std::env::temp_dir().join(format!("gtree-plain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "").unwrap();
        std::fs::write(dir.join("README.md"), "").unwrap();
        std::fs::write(dir.join("node_modules/pkg/i.js"), "").unwrap();
        std::fs::write(dir.join(".DS_Store"), "").unwrap();
        let n = build(&dir, &[], &HashSet::new()).unwrap();
        assert_eq!(行(&n), vec!["node_modules/", "src/", "  main.rs", "README.md"]);
        assert!(n[0].ignored && n[0].lazy, "大目录标成被忽略、展开时才读");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn 新建的整个目录逐个文件显示() {
        // 用户报的:status 只报 `assets/new/`,树里出现一行空名文件、真文件不见
        let dir = std::env::temp_dir().join(format!("gtree-untracked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("assets/new/1.0.0")).unwrap();
        let git = |args: &[&str]| {
            assert!(Command::new("git").args(args).current_dir(&dir).output().unwrap().status.success());
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("assets/.gitkeep"), "").unwrap();
        std::fs::write(dir.join(".gitignore"), "dist/\n").unwrap();
        git(&["add", "."]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        std::fs::write(dir.join("assets/new/1.0.0/shot.svg"), "<svg/>").unwrap();
        std::fs::create_dir_all(dir.join("dist")).unwrap();
        std::fs::write(dir.join("dist/out.js"), "").unwrap();
        let status = crate::git_ops::status_entries(&dir);
        let n = build(&dir, &status, &HashSet::new()).unwrap();
        assert_eq!(
            行(&n),
            vec!["assets/", "  new/", "    1.0.0/", "      shot.svg", "  .gitkeep", "dist/", ".gitignore"]
        );
        let shot = n.iter().find(|x| x.path == "assets/new/1.0.0/shot.svg").unwrap();
        assert_eq!(shot.status, FileGitStatus::Untracked);
        assert!(n.iter().find(|x| x.path == "dist").unwrap().ignored);
        // 已跟踪的文件在工作区里删掉 / 挪走了:树里不再列
        std::fs::rename(dir.join("assets/.gitkeep"), dir.join("assets/keep2")).unwrap();
        let status = crate::git_ops::status_entries(&dir);
        let n = build(&dir, &status, &HashSet::new()).unwrap();
        assert!(!n.iter().any(|x| x.path == "assets/.gitkeep"), "删掉的不列");
        assert!(n.iter().any(|x| x.path == "assets/keep2"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn 保存只在磁盘内容没被别人改过时写入() {
        let dir = std::env::temp_dir().join(format!("gtree-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "旧\n").unwrap();
        assert!(write_text_if_unchanged(&dir, "a.txt", "旧\n", "新\n").unwrap());
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "新\n");
        // 打开后被别处改了:不写,原样保留别人的内容
        assert!(!write_text_if_unchanged(&dir, "a.txt", "旧\n", "我的\n").unwrap());
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "新\n");
        // 被删掉了:也不写(不凭空建回来)
        assert!(!write_text_if_unchanged(&dir, "gone.txt", "", "x").unwrap());
        assert!(!dir.join("gone.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn 非_utf8_文件标记为不可原样保存() {
        let dir = std::env::temp_dir().join(format!("gtree-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ok.txt"), "中文").unwrap();
        std::fs::write(dir.join("latin1.txt"), [0x63u8, 0x61, 0x66, 0xe9]).unwrap();
        assert_eq!(read_text(&dir, "ok.txt").unwrap(), ("中文".to_string(), true));
        assert!(!read_text(&dir, "latin1.txt").unwrap().1);
        // 2–20MB:照样读(界面按大文件只读);超过 20MB:TooLarge,措辞不变(界面按它翻译)
        std::fs::write(dir.join("big.txt"), "x".repeat(3 << 20)).unwrap();
        let (t, ok) = read_text(&dir, "big.txt").unwrap();
        assert!(ok && is_large_text(t.len() as u64) && !is_large_text(LARGE_TEXT));
        let f = std::fs::File::create(dir.join("huge.txt")).unwrap();
        f.set_len(MAX_TEXT + 1).unwrap();
        let e = read_text(&dir, "huge.txt").unwrap_err();
        assert_eq!(e.downcast_ref::<TooLarge>(), Some(&TooLarge(MAX_TEXT + 1)));
        assert_eq!(e.to_string(), format!("文件过大({} KB),不在此处查看", (MAX_TEXT + 1) / 1024));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
