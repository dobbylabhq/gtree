use anyhow::Result;
use std::collections::HashMap;
use std::path::PathBuf;

/// ref 类型:本地分支 / 远程分支 / tag。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    LocalBranch,
    RemoteBranch,
    Tag,
    /// agent 的检查点(`refs/gtree/agent/<会话>`,见 gtree-net 的 memory):每轮结束时的工作区,
    /// 不是分支 —— 只读看,不能切换 / 合并
    Agent,
}

/// 指向某 commit 的一个引用标签。
#[derive(Debug, Clone)]
pub struct RefLabel {
    pub name: String,
    pub kind: RefKind,
    /// 仅本地分支:同名远程分支(origin/<name>)也指向同一 commit(已同步,
    /// 两个标签已合并为这一个,UI 在 chip 尾部加云标记)。
    pub synced: bool,
}

#[derive(Debug, Clone)]
pub struct CommitNode {
    pub oid: String,
    pub parents: Vec<String>,
    /// 标题首行(渲染到 Graph 单行行高;多行主题会被截断为第一行)。
    pub message: String,
    /// 完整提交信息(标题 + 正文,trim 后),供 hover/抽屉展示。
    pub full_message: String,
    pub author: String,
    pub timestamp: i64,
    pub refs: Vec<RefLabel>,
    pub diff_stat: DiffStat,
    pub lane: usize,
}

#[derive(Debug, Clone, Default)]
pub struct DiffStat {
    pub files_changed: u32,
    pub insertions: u32,
    pub deletions: u32,
    pub modules: Vec<String>,
}

// ───────────────────────── 图形布局(供 GPU 绘制) ─────────────────────────

/// 一行内的一段连线。行高归一为 0.0(顶边)→ 1.0(底边),0.5 为节点圆心高度。
/// `color` 为「拥有这条线的泳道索引」,UI 据此从调色板取色(同一分支线沿途同色)。
#[derive(Debug, Clone, Copy)]
pub struct GraphEdge {
    pub from_lane: usize,
    pub to_lane: usize,
    pub from_y: f32,
    pub to_y: f32,
    pub color: usize,
}

/// 单行的图形渲染数据(自包含,可单独绘制,适配虚拟滚动)。
#[derive(Debug, Clone, Default)]
pub struct GraphRow {
    pub node_lane: usize,
    pub node_color: usize,
    pub edges: Vec<GraphEdge>,
    /// 本行涉及的列数(最大列+1),用于估算缩进
    pub lane_count: usize,
}

/// `must_include` 找不到时最多多走多少条。老分支可能落在很后面,但也不能为了
/// 一个 oid 把整个仓库历史都走完 —— 到顶就放弃,让 UI 去说明情况。
const MUST_INCLUDE_EXTRA: usize = 2000;

pub fn load_graph(repo_path: &PathBuf, limit: usize) -> Result<Vec<CommitNode>> {
    load_graph_filtered(repo_path, limit, &[], None, None)
}

/// 加载提交图。`branches` 非空时只以这些分支 tip 为遍历起点(只显示它们的历史);
/// 为空时以全部分支 tip + HEAD 为起点(完整多分支图)。
///
/// `must_include`(短或全 oid)是**必须出现在结果里**的提交,通常是当前 worktree 的
/// HEAD。存在的理由:遍历是「全分支 tip 按提交时间倒序取前 limit 条」,活跃仓库里
/// 一个几天前切出来的分支,它的 tip 可能排在几百位开外 —— 直接被 limit 砍掉,
/// 于是**整个分支在图上根本不存在**,用户切过去只看到一张没有自己的图。
/// 给定这个参数后,遍历不会在 limit 处硬停,而是继续走到遇见它为止
/// (上限 `MUST_INCLUDE_EXTRA`),这样图仍是时间连续的,不会凭空插进一段孤立历史。
/// `agent_since`:把 `refs/gtree/agent/*` 里检查点时间不早于它(unix 秒)的也当起点,
/// 图上就多出一条条从 HEAD 长出来的 agent 泳道;None = 不显示。只在不按分支筛选时生效。
pub fn load_graph_filtered(
    repo_path: &PathBuf,
    limit: usize,
    branches: &[String],
    must_include: Option<&str>,
    agent_since: Option<i64>,
) -> Result<Vec<CommitNode>> {
    use gix::revision::walk::Sorting;
    use gix::traverse::commit::simple::CommitTimeOrder;

    let repo = gix::open(repo_path)?;
    let all_branches = branches.is_empty();

    // oid(全) → 指向它的 ref 短名列表(本地/远程分支、tag);同时收集遍历起点。
    // 只从 HEAD 出发只能看到 HEAD 的祖先(一条主链),必须以分支 tip 为起点才能画出分支图。
    let mut ref_map: HashMap<String, Vec<RefLabel>> = HashMap::new();
    let mut tips: Vec<gix::ObjectId> = Vec::new();
    if let Ok(platform) = repo.references() {
        if let Ok(all) = platform.all() {
            for reference in all.flatten() {
                let short = reference.name().shorten().to_string();
                if short == "HEAD" || short.ends_with("/HEAD") {
                    continue;
                }
                // agent 检查点:不是分支,单独处理(只收最近的,老会话不占泳道)
                let full = reference.name().as_bstr().to_string();
                if let Some(session) = full.strip_prefix("refs/gtree/agent/") {
                    let (Some(since), true) = (agent_since, all_branches) else { continue };
                    let Ok(id) = reference.into_fully_peeled_id() else { continue };
                    let oid = id.detach();
                    let recent = repo
                        .find_commit(oid)
                        .ok()
                        .and_then(|c| c.time().ok())
                        .is_some_and(|t| t.seconds >= since);
                    if recent {
                        let short_id: String = session.chars().take(8).collect();
                        ref_map.entry(oid.to_string()).or_default().push(RefLabel {
                            name: format!("claude · {short_id}"),
                            kind: RefKind::Agent,
                            synced: false,
                        });
                        tips.push(oid);
                    }
                    continue;
                }
                // 按引用类别判定 kind;非分支/tag(notes/pseudo 等)跳过
                let kind = match reference.name().category() {
                    Some(gix::refs::Category::LocalBranch) => RefKind::LocalBranch,
                    Some(gix::refs::Category::RemoteBranch) => RefKind::RemoteBranch,
                    Some(gix::refs::Category::Tag) => RefKind::Tag,
                    _ => continue,
                };
                let is_branch = matches!(kind, RefKind::LocalBranch | RefKind::RemoteBranch);
                if let Ok(id) = reference.into_fully_peeled_id() {
                    let oid = id.detach();
                    // ref 标签始终收集(供展示);遍历起点按筛选决定(只用分支)
                    ref_map
                        .entry(oid.to_string())
                        .or_default()
                        .push(RefLabel { name: short.clone(), kind, synced: false });
                    if is_branch && (all_branches || branches.iter().any(|b| b == &short)) {
                        tips.push(oid);
                    }
                }
            }
        }
    }
    // 未筛选时确保 HEAD 也是起点(detached HEAD 或无分支引用时)
    if all_branches {
        if let Ok(head) = repo.head_commit() {
            tips.push(head.id);
        }
    }
    tips.sort();
    tips.dedup();

    let mut nodes = Vec::new();
    let walk = repo
        .rev_walk(tips)
        .sorting(Sorting::ByCommitTime(CommitTimeOrder::NewestFirst))
        .all()?;
    // 达到 limit 后是否还要继续走 —— 只为了把 must_include 收进来
    let must = must_include.filter(|m| !m.is_empty());
    let mut found_must = must.is_none();
    let hard_cap = limit.saturating_add(MUST_INCLUDE_EXTRA);

    for info in walk {
        if nodes.len() >= limit && (found_must || nodes.len() >= hard_cap) {
            break;
        }
        let info = info?;
        let commit = info.object()?;
        if let Some(m) = must {
            if !found_must && info.id().to_string().starts_with(m) {
                found_must = true;
            }
        }

        // 只取标题第一行:gix 的 title 是「首个空行前的全部内容」,可能含换行(多行主题),
        // 渲染到单行行高里会溢出、与相邻行重叠。这里截断到第一行并 trim。
        // 完整提交信息(标题 + 正文):供 hover/抽屉展示。
        let full_message = commit
            .message()
            .map(|m| {
                let title = m.title.to_string();
                let body = m.body.map(|b| b.to_string()).unwrap_or_default();
                if body.trim().is_empty() {
                    title.trim().to_string()
                } else {
                    format!("{}\n\n{}", title.trim_end(), body.trim_end())
                }
            })
            .unwrap_or_default();
        // 单行 message:截断到完整信息的第一行,渲染到单行行高不溢出。
        let message = full_message
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let author = commit.author().map(|a| a.name.to_string()).unwrap_or_default();
        let timestamp = commit.time().map(|t| t.seconds).unwrap_or(0);
        let parents = commit.parent_ids().map(|id| format!("{}", id)).collect();
        let oid = format!("{}", info.id);
        let mut refs = ref_map.get(&oid).cloned().unwrap_or_default();
        // 本地分支优先、其次远程、最后 tag;同类按名称
        refs.sort_by(|a, b| {
            let rank = |k: RefKind| match k {
                RefKind::LocalBranch => 0,
                RefKind::RemoteBranch => 1,
                RefKind::Tag => 2,
                RefKind::Agent => 3,
            };
            rank(a.kind).cmp(&rank(b.kind)).then_with(|| a.name.cmp(&b.name))
        });
        // 降噪:本地分支与同名 origin/<name> 同指此 commit → 合并为一个带 synced
        // 标记的本地标签(本地已排在前,遍历到远程时回查即可)
        let mut merged: Vec<RefLabel> = Vec::with_capacity(refs.len());
        for r in refs {
            if r.kind == RefKind::RemoteBranch {
                if let Some(bare) = r.name.strip_prefix("origin/") {
                    if let Some(local) = merged
                        .iter_mut()
                        .find(|l| l.kind == RefKind::LocalBranch && l.name == bare)
                    {
                        local.synced = true;
                        continue;
                    }
                }
            }
            merged.push(r);
        }
        let refs = merged;

        nodes.push(CommitNode {
            oid,
            parents,
            message,
            full_message,
            author,
            timestamp,
            refs,
            diff_stat: DiffStat::default(),
            lane: 0,
        });
    }

    Ok(nodes)
}

fn first_free(active: &mut Vec<Option<String>>) -> usize {
    if let Some(i) = active.iter().position(|o| o.is_none()) {
        i
    } else {
        active.push(None);
        active.len() - 1
    }
}

/// 提交图最多画几条泳道。分支多到超过它时自动只挑一部分分支画([`load_graph_auto`]),
/// 仍超出(已合并的老分支在合并点之前也占泳道)的那几条不画线、只留圆点。
pub const MAX_LANES: usize = 14;

/// 这张图最多同时有几条泳道。
pub fn max_lanes(rows: &[GraphRow]) -> usize {
    rows.iter().map(|r| r.lane_count).max().unwrap_or(0)
}

/// 自动挑分支的结果:`shown` 为 None 表示全部分支都画得下(没挑)。
pub struct AutoGraph {
    pub nodes: Vec<CommitNode>,
    pub rows: Vec<GraphRow>,
    pub shown: Option<Vec<String>>,
}

/// 不筛选时画全部分支;泳道超过 `max` 就按 `priority`(优先的在前,包含全部分支名)挑前 k 个,
/// k 取「泳道不超过 `max`」的最大值(二分,泳道数随分支增多基本单调)。至少留第一个。
/// 本地分支挑上时连同它的 `origin/<名字>` 一起(同一条线,远端可能领先几个提交);`all_names` 是仓库里全部分支名,用来认有没有这个远端分支。
pub fn load_graph_auto(
    repo_path: &PathBuf,
    limit: usize,
    priority: &[String],
    all_names: &[String],
    must_include: Option<&str>,
    agent_since: Option<i64>,
    max: usize,
) -> Result<AutoGraph> {
    let nodes = load_graph_filtered(repo_path, limit, &[], must_include, agent_since)?;
    let rows = layout(&nodes);
    if max_lanes(&rows) <= max || priority.len() <= 1 {
        return Ok(AutoGraph { nodes, rows, shown: None });
    }
    let names: std::collections::HashSet<&str> = all_names.iter().map(String::as_str).collect();
    let pick = |k: usize| -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for b in priority.iter().take(k) {
            if !v.contains(b) {
                v.push(b.clone());
            }
            let remote = format!("origin/{b}");
            if !b.starts_with("origin/") && names.contains(remote.as_str()) && !v.contains(&remote) {
                v.push(remote);
            }
        }
        v
    };
    let try_k = |k: usize| -> Result<(Vec<CommitNode>, Vec<GraphRow>)> {
        let n = load_graph_filtered(repo_path, limit, &pick(k), must_include, agent_since)?;
        let r = layout(&n);
        Ok((n, r))
    };
    // 不变式:lo 画得下(或 lo == 1),hi 画不下
    let (mut lo, mut hi) = (1usize, priority.len());
    let mut best = try_k(1)?;
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        let got = try_k(mid)?;
        if max_lanes(&got.1) <= max {
            lo = mid;
            best = got;
        } else {
            hi = mid;
        }
    }
    Ok(AutoGraph { nodes: best.0, rows: best.1, shown: Some(pick(lo)) })
}

/// 计算整张提交图的泳道分配与逐行连线。纯 CPU,O(N · lanes),对 200 条提交极快。
///
/// 算法(经典 git log --graph 列分配):自新到旧遍历,维护 `active[泳道] = 期望出现的
/// 下一个 commit oid`。每个 commit:汇入指向它的所有泳道(取最左为节点列),其余清空;
/// 第一个父接续节点列,其余父分叉到新列。每行只产出「本行」的线段(顶半段 + 底半段)。
pub fn layout(nodes: &[CommitNode]) -> Vec<GraphRow> {
    let mut active: Vec<Option<String>> = Vec::new();
    let mut rows = Vec::with_capacity(nodes.len());

    for node in nodes {
        let oid = &node.oid;
        let top = active.clone();

        // 1. 指向本提交的所有泳道(可能多个 child 合并)
        let merge_lanes: Vec<usize> = active
            .iter()
            .enumerate()
            .filter(|(_, o)| o.as_deref() == Some(oid.as_str()))
            .map(|(j, _)| j)
            .collect();

        let node_lane = if let Some(&first) = merge_lanes.first() {
            first
        } else {
            first_free(&mut active)
        };

        let mut edges: Vec<GraphEdge> = Vec::new();

        // 2. 顶半段:从顶边(y=0)到节点高度(y=0.5)
        for (l, o) in top.iter().enumerate() {
            if o.is_none() {
                continue;
            }
            if merge_lanes.contains(&l) {
                // 汇入节点(l==node_lane 时即一条直线)
                edges.push(GraphEdge {
                    from_lane: l,
                    to_lane: node_lane,
                    from_y: 0.0,
                    to_y: 0.5,
                    color: l,
                });
            } else {
                // 穿行(与本节点无关的分支线继续向下)
                edges.push(GraphEdge {
                    from_lane: l,
                    to_lane: l,
                    from_y: 0.0,
                    to_y: 0.5,
                    color: l,
                });
            }
        }

        // 3. 清空已汇入的泳道(节点列保留)
        for &j in &merge_lanes {
            if j != node_lane {
                active[j] = None;
            }
        }

        // 4. 处理父提交 → 底半段(y=0.5 → y=1.0)
        let parents = &node.parents;
        if parents.is_empty() {
            // root:节点列到此为止
            active[node_lane] = None;
        } else {
            // 第一个父接续节点列
            active[node_lane] = Some(parents[0].clone());
            edges.push(GraphEdge {
                from_lane: node_lane,
                to_lane: node_lane,
                from_y: 0.5,
                to_y: 1.0,
                color: node_lane,
            });
            // 其余父:已有泳道则连过去,否则分叉到新列
            for p in &parents[1..] {
                if let Some(l) = active.iter().position(|o| o.as_deref() == Some(p.as_str())) {
                    edges.push(GraphEdge {
                        from_lane: node_lane,
                        to_lane: l,
                        from_y: 0.5,
                        to_y: 1.0,
                        color: l,
                    });
                } else {
                    let l = first_free(&mut active);
                    active[l] = Some(p.clone());
                    edges.push(GraphEdge {
                        from_lane: node_lane,
                        to_lane: l,
                        from_y: 0.5,
                        to_y: 1.0,
                        color: l,
                    });
                }
            }
        }

        // 5. 底半段穿行:顶部占用且未变化的泳道(非节点列)继续向下
        for l in 0..active.len() {
            if l == node_lane {
                continue;
            }
            if top.get(l).map(|o| o.is_some()).unwrap_or(false) && top.get(l) == active.get(l) {
                edges.push(GraphEdge {
                    from_lane: l,
                    to_lane: l,
                    from_y: 0.5,
                    to_y: 1.0,
                    color: l,
                });
            }
        }

        // 修剪尾部空列,保持列数紧凑
        while matches!(active.last(), Some(None)) {
            active.pop();
        }

        let lane_count = edges
            .iter()
            .map(|e| e.from_lane.max(e.to_lane))
            .max()
            .unwrap_or(node_lane)
            .max(node_lane)
            + 1;

        rows.push(GraphRow {
            node_lane,
            node_color: node_lane,
            edges,
            lane_count,
        });
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    /// 8 条各自没合并的分支 → 9 条泳道;上限 4 时按优先顺序挑,泳道不超过 4
    #[test]
    fn auto_pick_keeps_lanes_under_max() {
        let dir = std::env::temp_dir().join(format!("gtree-graph-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git_at(&dir, 1000, &["init", "-q", "-b", "main"]);
        git_at(&dir, 1000, &["commit", "-q", "--allow-empty", "-m", "root"]);
        for i in 0..8 {
            let b = format!("b{i}");
            git_at(&dir, 1000, &["checkout", "-q", "-b", &b, "main"]);
            git_at(&dir, 2000 + i, &["commit", "-q", "--allow-empty", "-m", &b]);
        }
        git_at(&dir, 1000, &["checkout", "-q", "main"]);
        git_at(&dir, 3000, &["commit", "-q", "--allow-empty", "-m", "main-2"]);
        let all = layout(&load_graph_filtered(&dir, 200, &[], None, None).unwrap());
        assert!(max_lanes(&all) > 4);
        let priority: Vec<String> = ["main", "b7", "b6", "b5", "b4", "b3", "b2", "b1", "b0"].iter().map(|s| s.to_string()).collect();
        let got = load_graph_auto(&dir, 200, &priority, &priority, None, None, 4).unwrap();
        let shown = got.shown.expect("画不下时要挑");
        assert!(max_lanes(&got.rows) <= 4);
        assert_eq!(shown[0], "main");
        assert!(shown.len() >= 2 && shown.len() < priority.len());
        assert_eq!(shown[1], "b7", "按优先顺序挑");
        // 画得下就不挑
        assert!(load_graph_auto(&dir, 200, &priority, &priority, None, None, 20).unwrap().shown.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `ts` 是**提交时间**(unix 秒),必须显式给 —— 图是按提交时间排序的,
    /// 让所有 commit 落在同一秒会让顺序变成不确定的:单独跑时进程启动慢、
    /// 恰好跨过秒边界就过了,并行跑挤在同一秒就挂。钉死时间才有可复现的用例。
    fn git_at(dir: &Path, ts: i64, args: &[&str]) {
        // `@` 前缀才是 unix 时间戳,不加会 fatal: invalid date format
        let date = format!("@{ts} +0000");
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?} failed");
    }

    /// 造一个「老分支被 limit 砍掉」的仓库:先在 side 上提交,再让 main 大幅超前。
    /// 按提交时间倒序排,side 的 tip 就落在 main 那堆新提交后面。
    fn repo_with_stale_branch(tag: &str, main_commits: usize) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("gtree-graph-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git_at(&dir, 1000, &["init", "-q", "-b", "main"]);
        git_at(&dir, 1000, &["commit", "-q", "--allow-empty", "-m", "root"]);

        // side 的 tip 定在 2000,比后面每一个 main 提交都老 → 时间倒序时排在它们之后
        git_at(&dir, 2000, &["checkout", "-q", "-b", "side"]);
        git_at(&dir, 2000, &["commit", "-q", "--allow-empty", "-m", "side-tip"]);
        let tip = {
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        git_at(&dir, 2000, &["checkout", "-q", "main"]);
        for i in 0..main_commits {
            let ts = 3000 + i as i64;
            git_at(&dir, ts, &["commit", "-q", "--allow-empty", "-m", &format!("main-{i}")]);
        }
        (dir, tip)
    }

    #[test]
    fn must_include_把被_limit_砍掉的分支_tip_捞回来() {
        let (dir, tip) = repo_with_stale_branch("must", 30);

        // 不给 must_include:side 的 tip 排在 30 个 main 提交之后,被 limit 砍掉,
        // 于是**整个分支在图上不存在** —— 这正是用户报的「切过去看不到自己的分支」
        let without = load_graph_filtered(&dir, 10, &[], None, None).unwrap();
        assert_eq!(without.len(), 10);
        assert!(
            !without.iter().any(|c| c.oid == tip),
            "前提不成立:tip 本就在 limit 内,这个用例没测到东西"
        );

        let with = load_graph_filtered(&dir, 10, &[], Some(&tip), None).unwrap();
        let pos = with.iter().position(|c| c.oid == tip).expect("tip 必须在图里");
        assert_eq!(
            with.len(),
            pos + 1,
            "找到就该停:多走的每一条都是白算的,不能一路走到 hard_cap"
        );
        // 图仍是时间连续的(没有凭空插进一段孤立历史):前 limit 条与不带参数时逐条相同
        let oids = |v: &[CommitNode]| v.iter().map(|c| c.oid.clone()).collect::<Vec<_>>();
        assert_eq!(oids(&with[..10]), oids(&without[..10]));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn must_include_用短_oid_也能匹配() {
        let (dir, tip) = repo_with_stale_branch("short", 30);
        // WorktreeInfo.head 是 7 位短 oid,调用方直接把它传进来
        let with = load_graph_filtered(&dir, 10, &[], Some(&tip[..7]), None).unwrap();
        assert!(with.iter().any(|c| c.oid == tip), "短 oid 要能命中");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn must_include_给了不存在的_oid_也要能停下来() {
        let (dir, _) = repo_with_stale_branch("ghost", 30);
        // 历史一共 32 条;找不到就该走到尽头收手,不能挂起
        let g = load_graph_filtered(&dir, 5, &[], Some("deadbeef"), None).unwrap();
        assert!(g.len() >= 5 && g.len() <= 32 + 1, "实际 {}", g.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 不给_must_include_时行为不变() {
        let (dir, _) = repo_with_stale_branch("plain", 30);
        assert_eq!(load_graph(&dir, 7).unwrap().len(), 7, "limit 必须是硬上限");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
