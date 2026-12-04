use anyhow::Result;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct BranchInfo {
    pub name: String,
    pub is_remote: bool,
    /// 分支 tip commit 的 committer 时间(unix 秒),用于排序;未知为 0
    pub time: i64,
}

/// 分支列表:本地在前、远程在后,各自按最近提交时间倒序(新的在上)。
pub fn list_branches(repo_path: &PathBuf) -> Result<Vec<BranchInfo>> {
    let repo = gix::open(repo_path)?;

    // 取一个引用 tip commit 的时间(失败则 0,不影响排序稳定性)。
    let tip_time = |reference: gix::Reference| -> i64 {
        reference
            .into_fully_peeled_id()
            .ok()
            .and_then(|id| id.object().ok())
            .and_then(|obj| obj.try_into_commit().ok())
            .and_then(|c| c.time().ok())
            .map(|t| t.seconds)
            .unwrap_or(0)
    };

    let mut locals = Vec::new();
    for reference in repo.references()?.local_branches()? {
        let reference = reference.map_err(|e| anyhow::anyhow!("{e}"))?;
        let name = reference.name().shorten().to_string();
        let time = tip_time(reference);
        locals.push(BranchInfo {
            name,
            is_remote: false,
            time,
        });
    }

    // 远程分支(供 UI 按需展示;跳过 origin/HEAD 这类符号引用)
    let mut remotes = Vec::new();
    if let Ok(refs) = repo.references() {
        if let Ok(remote_branches) = refs.remote_branches() {
            for reference in remote_branches.flatten() {
                let name = reference.name().shorten().to_string();
                if name.ends_with("/HEAD") {
                    continue;
                }
                let time = tip_time(reference);
                remotes.push(BranchInfo {
                    name,
                    is_remote: true,
                    time,
                });
            }
        }
    }

    // 各组按最近提交时间倒序;时间相同时按名称稳定排序
    let by_time = |a: &BranchInfo, b: &BranchInfo| {
        b.time.cmp(&a.time).then_with(|| a.name.cmp(&b.name))
    };
    locals.sort_by(by_time);
    remotes.sort_by(by_time);
    locals.extend(remotes);
    Ok(locals)
}
