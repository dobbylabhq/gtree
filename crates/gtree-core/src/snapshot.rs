//! 未提交工作区的快照时间线。
//!
//! AI 工具(Claude Code 等)可在每轮对话结束时通过 hook 调用 `record`,
//! gtree 把当前工作区相对 HEAD 的改动文件内容存为一轮快照,环形保留最近
//! [`MAX_ROUNDS`] 轮。用户随后可对比任意两轮、定位"哪一轮把代码改坏了",
//! 并可回滚到某一轮。
//!
//! 存储:`<common_dir>/gtree/snap-<key>.json`,每个 worktree 一份。
//! 仅记录文本文件内容(二进制/过大跳过),只存改动文件,体积可控。

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::diff::{ChangeStatus, FileDiff};

/// 每个 worktree 最多保留的快照轮数(环形)。
pub const MAX_ROUNDS: usize = 5;
const MAX_FILE_SIZE: usize = 512 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Snapshot {
    /// Unix 时间戳(秒)
    pub ts: i64,
    /// 标签(来自 hook 传入,如 AI 对话摘要)
    pub label: String,
    /// 记录时的 HEAD 短 oid
    pub head: String,
    /// 改动文件(相对 HEAD):路径 -> 文本内容;删除的文件内容为空串
    pub files: BTreeMap<String, String>,
    /// 因二进制/过大而跳过内容的文件
    pub skipped: Vec<String>,
}

impl Snapshot {
    pub fn changed_count(&self) -> usize {
        self.files.len() + self.skipped.len()
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    rounds: Vec<Snapshot>,
}

/// 真正记录了一轮快照后返回的信息(供推送通知)。
#[derive(Debug, Clone)]
pub struct Recorded {
    /// worktree 展示名(工作目录最后一级)
    pub worktree: String,
    /// 本轮改动文件数
    pub changed: usize,
    /// 记录后保留的总轮数
    pub rounds: usize,
}

/// 记录一轮快照。`None` 表示内容与上一轮相同被去重、未新增轮次。
pub fn record(repo_path: &Path, label: &str) -> Result<Option<Recorded>> {
    let now_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let repo = gix::open(repo_path).context("open repo")?;
    let workdir = repo
        .workdir()
        .map(|p| p.to_path_buf())
        .context("repo has no workdir")?;
    let worktree = workdir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| workdir.to_string_lossy().to_string());

    let mut snap = build_current(&repo, &workdir);
    snap.ts = now_ts;
    snap.label = label.to_string();
    let changed = snap.files.len() + snap.skipped.len();

    let path = store_path(&repo)?;
    let mut store = load_store(&path);

    // 去重:内容与上一轮完全相同则不记录,这样 hook 每轮触发也无害
    if let Some(last) = store.rounds.last() {
        if last.head == snap.head && last.files == snap.files && last.skipped == snap.skipped {
            return Ok(None);
        }
    }

    store.rounds.push(snap);
    let len = store.rounds.len();
    if len > MAX_ROUNDS {
        store.rounds.drain(0..len - MAX_ROUNDS);
    }
    save_store(&path, &store)?;
    Ok(Some(Recorded {
        worktree,
        changed,
        rounds: store.rounds.len(),
    }))
}

/// 列出某 worktree 的快照(由旧到新)。
pub fn list(repo_path: &Path) -> Result<Vec<Snapshot>> {
    let repo = gix::open(repo_path).context("open repo")?;
    let path = store_path(&repo)?;
    Ok(load_store(&path).rounds)
}

/// 对比两轮快照(round 索引,基于 list 的顺序)。
/// 缺失的文件以当前 HEAD 内容补齐,保证 revert 到 HEAD 的情况也能正确显示。
pub fn diff_rounds(repo_path: &Path, left: usize, right: usize) -> Result<Vec<FileDiff>> {
    let repo = gix::open(repo_path).context("open repo")?;
    let path = store_path(&repo)?;
    let store = load_store(&path);
    let a = store.rounds.get(left).context("left round out of range")?;
    let b = store.rounds.get(right).context("right round out of range")?;
    Ok(diff_two(&repo, a, b))
}

/// 对比某一轮快照与**当前实时工作区**。用于回滚后/随时确认工作区现状。
pub fn diff_round_vs_worktree(repo_path: &Path, round: usize) -> Result<Vec<FileDiff>> {
    let repo = gix::open(repo_path).context("open repo")?;
    let workdir = repo
        .workdir()
        .map(|p| p.to_path_buf())
        .context("repo has no workdir")?;
    let path = store_path(&repo)?;
    let store = load_store(&path);
    let a = store.rounds.get(round).context("round out of range")?;
    let cur = build_current(&repo, &workdir);
    Ok(diff_two(&repo, a, &cur))
}

/// 两个快照(任一可为"当前工作区")的文件级 + 行级 diff。
fn diff_two(repo: &gix::Repository, a: &Snapshot, b: &Snapshot) -> Vec<FileDiff> {
    let mut paths: Vec<&String> = a.files.keys().chain(b.files.keys()).collect();
    paths.sort();
    paths.dedup();

    let mut out = Vec::new();
    for p in paths {
        let old = a
            .files
            .get(p)
            .cloned()
            .unwrap_or_else(|| head_text(repo, p).unwrap_or_default());
        let new = b
            .files
            .get(p)
            .cloned()
            .unwrap_or_else(|| head_text(repo, p).unwrap_or_default());
        if old == new {
            continue;
        }
        let status = if old.is_empty() {
            ChangeStatus::Added
        } else if new.is_empty() {
            ChangeStatus::Deleted
        } else {
            ChangeStatus::Modified
        };
        let (hunks, insertions, deletions) = crate::diff::line_hunks(&old, &new);
        out.push(FileDiff {
            path: p.clone(),
            status,
            hunks,
            insertions,
            deletions,
            binary: false,
            old_text: Some(old.as_str().into()),
            side: None,
        });
    }
    out
}

/// 构建"当前实时工作区"的快照(不落盘),用于对比。
fn build_current(repo: &gix::Repository, workdir: &Path) -> Snapshot {
    let head = repo
        .head_id()
        .ok()
        .map(|id| id.to_string().chars().take(7).collect::<String>())
        .unwrap_or_default();
    let mut files = BTreeMap::new();
    let mut skipped = Vec::new();
    for rel in changed_paths(repo) {
        let abs = workdir.join(&rel);
        match std::fs::read(&abs) {
            Ok(bytes) => {
                if bytes.len() > MAX_FILE_SIZE || bytes.contains(&0) {
                    skipped.push(rel);
                } else {
                    files.insert(rel, String::from_utf8_lossy(&bytes).into_owned());
                }
            }
            Err(_) => {
                files.insert(rel, String::new());
            }
        }
    }
    Snapshot {
        ts: 0,
        label: String::new(),
        head,
        files,
        skipped,
    }
}

/// 把工作区回滚到某一轮快照(覆盖对应文件)。返回写回的文件数。
pub fn restore(repo_path: &Path, round: usize) -> Result<usize> {
    let repo = gix::open(repo_path).context("open repo")?;
    let workdir = repo
        .workdir()
        .map(|p| p.to_path_buf())
        .context("repo has no workdir")?;
    let path = store_path(&repo)?;
    let store = load_store(&path);
    let snap = store.rounds.get(round).context("round out of range")?;

    let mut n = 0;

    // 先处理「该轮之后才出现的改动」:当前已改动、但目标轮里没有的文件,
    // 说明目标轮时它与 HEAD 一致 → 还原成 HEAD 内容,或删除(HEAD 中不存在)。
    for rel in changed_paths(&repo) {
        if snap.files.contains_key(&rel) || snap.skipped.contains(&rel) {
            continue;
        }
        let abs = workdir.join(&rel);
        if head_has_path(&repo, &rel) {
            if let Some(content) = head_text(&repo, &rel) {
                if let Some(parent) = abs.parent() {
                    std::fs::create_dir_all(parent).ok();
                }
                std::fs::write(&abs, content).ok();
                n += 1;
            }
        } else {
            // HEAD 中没有 = 目标轮之后新增的未跟踪文件 → 删除
            if std::fs::remove_file(&abs).is_ok() {
                n += 1;
            }
        }
    }

    for (rel, content) in &snap.files {
        let abs = workdir.join(rel);
        if content.is_empty() {
            // 空内容代表当时该文件被删除 → 删除它
            let _ = std::fs::remove_file(&abs);
        } else {
            if let Some(parent) = abs.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            std::fs::write(&abs, content).with_context(|| format!("write {rel}"))?;
        }
        n += 1;
    }
    Ok(n)
}

/// 把**单个文件**回滚到某一轮快照时的内容。
pub fn restore_file(repo_path: &Path, round: usize, rel: &str) -> Result<()> {
    let repo = gix::open(repo_path).context("open repo")?;
    let workdir = repo
        .workdir()
        .map(|p| p.to_path_buf())
        .context("repo has no workdir")?;
    let path = store_path(&repo)?;
    let store = load_store(&path);
    let snap = store.rounds.get(round).context("round out of range")?;
    let abs = workdir.join(rel);

    if let Some(content) = snap.files.get(rel) {
        if content.is_empty() {
            let _ = std::fs::remove_file(&abs);
        } else {
            if let Some(parent) = abs.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            std::fs::write(&abs, content).with_context(|| format!("write {rel}"))?;
        }
    } else if snap.skipped.iter().any(|s| s == rel) {
        anyhow::bail!("该文件在第 {} 轮为二进制/过大,未保存内容,无法回滚", round + 1);
    } else {
        // 该轮时此文件与 HEAD 一致 → 还原成 HEAD 内容或删除
        if head_has_path(&repo, rel) {
            if let Some(content) = head_text(&repo, rel) {
                if let Some(parent) = abs.parent() {
                    std::fs::create_dir_all(parent).ok();
                }
                std::fs::write(&abs, content).with_context(|| format!("write {rel}"))?;
            }
        } else {
            let _ = std::fs::remove_file(&abs);
        }
    }
    Ok(())
}

// ───────────────────────── 内部 ─────────────────────────

fn changed_paths(repo: &gix::Repository) -> Vec<String> {
    use std::collections::BTreeSet;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    if let Ok(platform) = repo.status(gix::progress::Discard) {
        if let Ok(iter) = platform.into_iter(std::iter::empty::<gix::bstr::BString>()) {
            for item in iter.flatten() {
                seen.insert(item.location().to_string());
            }
        }
    }
    seen.into_iter().collect()
}

fn head_has_path(repo: &gix::Repository, path: &str) -> bool {
    repo.head_commit()
        .ok()
        .and_then(|c| c.tree().ok())
        .and_then(|t| t.lookup_entry_by_path(path).ok().flatten())
        .is_some()
}

fn head_text(repo: &gix::Repository, path: &str) -> Option<String> {
    let tree = repo.head_commit().ok()?.tree().ok()?;
    let entry = tree.lookup_entry_by_path(path).ok()??;
    let obj = entry.object().ok()?;
    let data = &obj.data;
    if data.len() > MAX_FILE_SIZE || data.contains(&0) {
        return None;
    }
    Some(String::from_utf8_lossy(data).into_owned())
}

/// 每个 worktree 一份存储文件,放在共享 common_dir 下。
fn store_path(repo: &gix::Repository) -> Result<PathBuf> {
    let common = repo.common_dir().to_path_buf();
    let key = repo
        .workdir()
        .map(|p| sanitize(&p.to_string_lossy()))
        .unwrap_or_else(|| "default".into());
    let dir = common.join("gtree");
    std::fs::create_dir_all(&dir).ok();
    Ok(dir.join(format!("snap-{key}.json")))
}

pub(crate) fn sanitize(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    // 限长,尾部附简单长度指纹避免碰撞
    if out.len() > 60 {
        let tail = out.len();
        out = format!("{}-{tail}", &out[out.len() - 50..]);
    }
    out
}

fn load_store(path: &Path) -> Store {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_store(path: &Path, store: &Store) -> Result<()> {
    let json = serde_json::to_string(store)?;
    std::fs::write(path, json).context("write snapshot store")?;
    Ok(())
}
