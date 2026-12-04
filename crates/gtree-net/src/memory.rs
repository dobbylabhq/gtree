//! 记忆(P2):agent 每一轮做了什么,存下来给后来的会话看。
//!
//! 普通 git log 只有结果,agent 接手一条线时最想知道的是「上次做到哪、试过什么、为什么」。
//! 每轮结束(Stop hook)记两样东西:
//! - **一轮记录**(账本 `turns` 表):用户这轮的提问、claude 最后那段回复(交接摘要)、动了哪些文件;
//! - **检查点**(影子提交):这一刻的工作区存成一个 git 提交,挂在 `refs/gtree/agent/<会话>` 上。
//!   用临时 index 拼树,**不碰用户的暂存区、分支和 log**;同一会话的检查点首尾相连,
//!   在分支图上就是一条从 HEAD 长出来的虚线泳道。删掉 ref 就没了,不影响仓库。
//!
//! 记录走 hook 子进程,检查点要 hash 改动的文件,放到 `gtree checkpoint` 后台进程里做,
//! 不拖住 Claude 的这一轮。

use crate::ledger::{now_secs, Ledger};
use anyhow::{bail, Context, Result};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;

/// 检查点 ref 的前缀;后面接会话 id。
pub const REF_PREFIX: &str = "refs/gtree/agent/";
/// 未跟踪文件超过这个大小就不收进检查点(免得把数据集、产物塞进对象库)。
const MAX_UNTRACKED: u64 = 1024 * 1024;
/// 交接摘要最多保留多少字。
const SUMMARY_CHARS: usize = 800;

/// 一轮的记录。
#[derive(Debug, Clone)]
pub struct Turn {
    pub id: i64,
    pub ts: i64,
    pub session: String,
    pub workdir: PathBuf,
    pub branch: String,
    /// 这一轮开始时 HEAD(检查点的基)
    pub head: String,
    pub prompt: String,
    /// claude 这一轮最后那段回复
    pub summary: String,
    /// 检查点提交(空 = 这一轮工作区没变)
    pub checkpoint: String,
    /// 这一轮相对上一个检查点(或 HEAD)动了的文件
    pub files: Vec<String>,
}

fn git(dir: &Path, args: &[&str], index: Option<&Path>) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    if let Some(i) = index {
        cmd.env("GIT_INDEX_FILE", i);
    }
    // 检查点的作者:一眼看得出是 agent 留下的,不是用户的提交
    cmd.env("GIT_AUTHOR_NAME", "Claude · gtree 检查点")
        .env("GIT_AUTHOR_EMAIL", "checkpoint@gtree.local")
        .env("GIT_COMMITTER_NAME", "Claude · gtree 检查点")
        .env("GIT_COMMITTER_EMAIL", "checkpoint@gtree.local");
    let out = cmd.output().with_context(|| format!("git {}", args.join(" ")))?;
    if !out.status.success() {
        bail!("git {} 失败: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// 当前工作区(含未暂存改动、1MB 以内的未跟踪文件)拼成的树。用临时 index,不碰用户的。
pub(crate) fn worktree_tree(workdir: &Path) -> Result<String> {
    // 再带一个进程内序号:macOS 的时间只精确到微秒,同进程里并行的两次(测试)会撞名
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let index = std::env::temp_dir().join(format!(
        "gtree-ckpt-{}-{}-{}.index",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let result = (|| {
        git(workdir, &["read-tree", "HEAD"], Some(&index))?;
        // 已跟踪文件的改动(含删除)
        git(workdir, &["add", "-u", "--", "."], Some(&index))?;
        // 未跟踪的:只收小文件
        let untracked = git(workdir, &["ls-files", "-o", "--exclude-standard", "-z"], Some(&index))?;
        let small: Vec<&str> = untracked
            .split('\0')
            .filter(|p| !p.is_empty())
            .filter(|p| std::fs::metadata(workdir.join(p)).is_ok_and(|m| m.is_file() && m.len() <= MAX_UNTRACKED))
            .collect();
        for chunk in small.chunks(200) {
            let mut args = vec!["add", "--"];
            args.extend(chunk.iter().copied());
            git(workdir, &args, Some(&index))?;
        }
        git(workdir, &["write-tree"], Some(&index))
    })();
    let _ = std::fs::remove_file(&index);
    result
}

/// 打一个检查点:工作区和上一个检查点(或 HEAD)不同才打。返回 (检查点提交, 动了的文件, 基 HEAD)。
/// `latest`:这个 worktree 上最近一个检查点(不论哪个会话)。新会话从它接着长,
/// 这样「这一轮动了什么」不会把上个会话没提交的改动也算进来。
pub fn checkpoint(
    workdir: &Path,
    session: &str,
    message: &str,
    latest: Option<&str>,
) -> Result<Option<(String, Vec<String>, String)>> {
    if session.is_empty() {
        bail!("没有会话 id");
    }
    let head = git(workdir, &["rev-parse", "HEAD"], None)?;
    let ref_name = format!("{REF_PREFIX}{session}");
    let prev = git(workdir, &["rev-parse", "-q", "--verify", &format!("{ref_name}^{{commit}}")], None).ok();
    // 上一个检查点是从当前 HEAD 长出来的,才接在它后面;用户中间提交过(HEAD 动了),
    // 就从新 HEAD 重新长 —— 泳道始终挂在当前 HEAD 上。这个 worktree 最近的检查点优先
    // (可能是别的会话的),其次本会话自己的
    let parent = [latest.map(str::to_string), prev]
        .into_iter()
        .flatten()
        .find(|p| git(workdir, &["merge-base", "--is-ancestor", &head, p], None).is_ok())
        .unwrap_or_else(|| head.clone());
    let tree = worktree_tree(workdir)?;
    let parent_tree = git(workdir, &["rev-parse", &format!("{parent}^{{tree}}")], None)?;
    if tree == parent_tree {
        return Ok(None);
    }
    let oid = git(workdir, &["commit-tree", &tree, "-p", &parent, "-m", message], None)?;
    git(workdir, &["update-ref", &ref_name, &oid], None)?;
    let files: Vec<String> = git(workdir, &["diff-tree", "-r", "--name-only", "--no-commit-id", &parent, &oid], None)?
        .lines()
        .map(str::to_string)
        .collect();
    Ok(Some((oid, files, head)))
}

/// 从会话记录(jsonl)尾部找 claude 最后那段文字回复。读末尾一段就够,文件可能有几十 MB。
pub fn last_assistant_text(transcript: &Path) -> Option<String> {
    let mut f = std::fs::File::open(transcript).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(768 * 1024);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = String::new();
    // 从中间截断可能切在多字节字符中间:按字节读再有损转换
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    buf.push_str(&String::from_utf8_lossy(&bytes));
    for line in buf.lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        // API 错误记录(额度用完、断网……)也是 assistant 消息,但不是它的回复
        if v.get("isApiErrorMessage").and_then(|b| b.as_bool()) == Some(true) {
            continue;
        }
        for adapter in gtree_core::hook_adapter::ALL_ADAPTERS {
            if let Some(text) = adapter.extract_transcript_reply(&v) {
                return Some(clip(&text, SUMMARY_CHARS));
            }
        }
    }
    None
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// `gtree checkpoint` 的本体:记一轮(有改动顺带打检查点)。尽力而为,失败只影响记忆本身。
/// `reply`:hook 直接给了这一轮最后的回复(Codex 的 Stop 带 `last_assistant_message`)就用它;
/// 没给(Claude Code)才去读对话记录文件 —— 那是 Claude 的 jsonl 格式,Codex 的记录读不出来。
pub fn record_turn(workdir: &Path, session: &str, prompt: &str, transcript: Option<&Path>, reply: Option<&str>) -> Result<Turn> {
    let summary = reply
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(str::to_string)
        .or_else(|| transcript.and_then(last_assistant_text))
        .unwrap_or_default();
    let branch = git(workdir, &["rev-parse", "--abbrev-ref", "HEAD"], None).unwrap_or_default();
    let title = if prompt.trim().is_empty() { "(没有提问)".to_string() } else { clip(prompt.trim(), 72).replace('\n', " ") };
    let message = format!("[agent] {title}\n\n提问:{}\n\n回复:{}", prompt.trim(), summary);
    let ledger = Ledger::open_default()?;
    let latest = ledger
        .turns_for_workdir(workdir, 50)
        .unwrap_or_default()
        .into_iter()
        .find(|t| !t.checkpoint.is_empty())
        .map(|t| t.checkpoint);
    let (checkpoint, files, head) = match checkpoint(workdir, session, &message, latest.as_deref()) {
        Ok(Some(c)) => c,
        _ => (String::new(), vec![], git(workdir, &["rev-parse", "HEAD"], None).unwrap_or_default()),
    };
    let turn = Turn {
        id: 0,
        ts: now_secs(),
        session: session.to_string(),
        workdir: workdir.to_path_buf(),
        branch,
        head,
        prompt: prompt.to_string(),
        summary,
        checkpoint,
        files,
    };
    let id = ledger.record_turn(&turn)?;
    Ok(Turn { id, ..turn })
}

/// 清掉 `keep_days` 天前结束的会话:账本里的轮次和仓库里的检查点 ref 一起删(对象由 git gc 回收);
/// 顺带清账本里别的旧记录(事件流水、改文件记录、往来,见 [`Ledger::prune_old`])。
/// 一天最多真正扫一次(记在 `~/.gtree/last-prune`),每轮结束都调也不费事;界面启动后和之后每隔几小时也调一次
/// (不用 hook 的人也清得到)。
pub fn prune(keep_days: i64) {
    let Some(stamp) = crate::ledger::default_path().map(|p| p.with_file_name("last-prune")) else { return };
    let last: i64 = std::fs::read_to_string(&stamp).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let now = now_secs();
    if now - last < 86_400 {
        return;
    }
    let _ = std::fs::write(&stamp, now.to_string());
    let Ok(ledger) = Ledger::open_default() else { return };
    for (workdir, session) in ledger.prune_turns(keep_days).unwrap_or_default() {
        if workdir.is_dir() {
            let _ = git(&workdir, &["update-ref", "-d", &format!("{REF_PREFIX}{session}")], None);
        }
    }
    let t0 = std::time::Instant::now();
    match ledger.prune_old(now) {
        Ok(st) => tracing::info!(?st, elapsed = ?t0.elapsed(), "账本清理"),
        Err(e) => tracing::warn!("账本清理失败: {e:#}"),
    }
}

/// 新会话的「上次进展」:这条线上最近一个(别的)会话做到哪。没有就 None。
pub fn last_progress(ledger: &Ledger, workdir: &Path, own_session: &str, now: i64) -> Option<String> {
    let turns = ledger.turns_for_workdir(workdir, 60).ok()?;
    let last_session = turns.iter().find(|t| t.session != own_session)?.session.clone();
    let mut mine: Vec<&Turn> = turns.iter().filter(|t| t.session == last_session).collect();
    mine.reverse(); // 时间正序
    let last = mine.last()?;
    let ago = crate::look::ago(now, last.ts);
    let en = crate::en();
    let mut s = if en {
        format!("The previous session on this worktree (ended {ago}, {} turns):\n", mine.len())
    } else {
        format!("这个 worktree 上一个会话({ago}结束,{} 轮):\n", mine.len())
    };
    for t in mine.iter().rev().take(6).collect::<Vec<_>>().into_iter().rev() {
        if !t.prompt.trim().is_empty() {
            s.push_str(&format!("{}{}\n", crate::tr("- 问:", "- Asked: "), clip(t.prompt.trim(), 100).replace('\n', " ")));
        }
    }
    if !last.summary.is_empty() {
        s.push_str(&format!("{}{}\n", crate::tr("它最后说:", "Its last words: "), clip(&last.summary, 400).replace('\n', " ")));
    }
    let mut files: Vec<&str> = mine.iter().flat_map(|t| t.files.iter().map(String::as_str)).collect();
    files.sort();
    files.dedup();
    if !files.is_empty() {
        let shown: Vec<&str> = files.iter().take(10).copied().collect();
        s.push_str(&format!(
            "{}{}{}\n",
            crate::tr("动过的文件:", "Files touched: "),
            shown.join(crate::look::sep()),
            if files.len() > 10 { " …" } else { "" }
        ));
    }
    if let Some(ck) = mine.iter().rev().find(|t| !t.checkpoint.is_empty()) {
        let ck = &ck.checkpoint[..ck.checkpoint.len().min(8)];
        s.push_str(&if en {
            format!("Its final working tree is saved as checkpoint {ck} (`git diff HEAD {REF_PREFIX}{last_session}` shows what it changed).\n")
        } else {
            format!("它最后的工作区存在检查点 {ck}(`git diff HEAD {REF_PREFIX}{last_session}` 看它改了什么)。\n")
        });
    }
    Some(s)
}

/// 把某一轮动过的文件恢复成那一轮结束时的样子(检查点里有的写回,没有的删掉)。
/// 只动工作区,不碰暂存区和分支;别的文件原样不动。返回恢复了几个文件。
pub fn restore(workdir: &Path, checkpoint: &str, files: &[String]) -> Result<usize> {
    if checkpoint.is_empty() {
        bail!("这一轮没有检查点(没改文件)");
    }
    git(workdir, &["cat-file", "-e", &format!("{checkpoint}^{{commit}}")], None)
        .context("检查点已被清理,无法恢复")?;
    let mut n = 0;
    for rel in files {
        let abs = workdir.join(rel);
        let out = Command::new("git")
            .arg("-C")
            .arg(workdir)
            .args(["cat-file", "blob", &format!("{checkpoint}:{rel}")])
            .output()
            .with_context(|| format!("读取 {rel}"))?;
        if out.status.success() {
            if let Some(dir) = abs.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&abs, out.stdout).with_context(|| format!("写入 {rel}"))?;
        } else if abs.exists() {
            // 那一轮结束时这个文件不存在(被删了)
            std::fs::remove_file(&abs).with_context(|| format!("删除 {rel}"))?;
        }
        n += 1;
    }
    Ok(n)
}

/// 跨项目搜以前的轮次:提问或回复里包含全部关键词(空格分隔,不分大小写)。新的在前。
pub fn recall(ledger: &Ledger, query: &str, limit: usize) -> Result<Vec<Turn>> {
    let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
    if words.is_empty() {
        return Ok(vec![]);
    }
    ledger.search_turns(&words, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gtree-mem-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            assert!(Command::new("git").arg("-C").arg(&dir).args(args)
                .env("GIT_AUTHOR_DATE", "@1000 +0000").env("GIT_COMMITTER_DATE", "@1000 +0000")
                .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t")
                .output().unwrap().status.success());
        };
        run(&["init", "-q"]);
        std::fs::write(dir.join("a.txt"), "1\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "init"]);
        dir
    }

    #[test]
    fn checkpoint_leaves_index_and_branch_alone() {
        let dir = repo("ckpt");
        let head = git(&dir, &["rev-parse", "HEAD"], None).unwrap();
        // 干净的工作区不打检查点
        assert!(checkpoint(&dir, "s1", "m", None).unwrap().is_none());

        std::fs::write(dir.join("a.txt"), "2\n").unwrap();
        std::fs::write(dir.join("new.txt"), "x\n").unwrap();
        // 用户自己暂存了一点东西:检查点不能动它
        std::fs::write(dir.join("staged.txt"), "s\n").unwrap();
        git(&dir, &["add", "staged.txt"], None).unwrap();
        let status_before = git(&dir, &["status", "--porcelain"], None).unwrap();

        let (oid, files, base) = checkpoint(&dir, "s1", "第一轮", None).unwrap().unwrap();
        assert_eq!(base, head);
        assert_eq!(git(&dir, &["rev-parse", "HEAD"], None).unwrap(), head, "分支没动");
        assert_eq!(git(&dir, &["status", "--porcelain"], None).unwrap(), status_before, "暂存区和工作区没动");
        assert_eq!(files, ["a.txt", "new.txt", "staged.txt"]);
        assert_eq!(git(&dir, &["rev-parse", "refs/gtree/agent/s1"], None).unwrap(), oid);

        // 没新改动:不重复打
        assert!(checkpoint(&dir, "s1", "m", None).unwrap().is_none());
        // 再改一点:接在上一个检查点后面,只报这一轮动的文件
        std::fs::write(dir.join("a.txt"), "3\n").unwrap();
        let (oid2, files2, _) = checkpoint(&dir, "s1", "第二轮", None).unwrap().unwrap();
        assert_eq!(git(&dir, &["rev-parse", &format!("{oid2}^")], None).unwrap(), oid);
        assert_eq!(files2, ["a.txt"]);

        // 换了个会话:从这个 worktree 最近的检查点接着长,只报自己这一轮动的
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        assert!(checkpoint(&dir, "s2", "别的会话", None).unwrap().unwrap().1.len() > 1, "不给提示时从 HEAD 算");
        git(&dir, &["update-ref", "-d", "refs/gtree/agent/s2"], None).unwrap();
        let (oid3, files3, _) = checkpoint(&dir, "s2", "别的会话", Some(&oid2)).unwrap().unwrap();
        assert_eq!(git(&dir, &["rev-parse", &format!("{oid3}^")], None).unwrap(), oid2);
        assert_eq!(files3, ["b.txt"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn restore_brings_back_turn_files_only() {
        let dir = repo("restore");
        std::fs::write(dir.join("a.txt"), "2\n").unwrap();
        std::fs::write(dir.join("new.txt"), "x\n").unwrap();
        let (oid, files, _) = checkpoint(&dir, "s", "m", None).unwrap().unwrap();
        // 之后又改坏了:a 改了、new 删了、多了个别的文件
        std::fs::write(dir.join("a.txt"), "broken\n").unwrap();
        std::fs::remove_file(dir.join("new.txt")).unwrap();
        std::fs::write(dir.join("other.txt"), "keep\n").unwrap();
        let status = git(&dir, &["diff", "--cached", "--name-only"], None).unwrap();

        assert_eq!(restore(&dir, &oid, &files).unwrap(), 2);
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "2\n");
        assert_eq!(std::fs::read_to_string(dir.join("new.txt")).unwrap(), "x\n");
        assert_eq!(std::fs::read_to_string(dir.join("other.txt")).unwrap(), "keep\n", "别的文件不动");
        assert_eq!(git(&dir, &["diff", "--cached", "--name-only"], None).unwrap(), status, "暂存区不动");

        // 那一轮里被删掉的文件,恢复时也删掉
        std::fs::remove_file(dir.join("a.txt")).unwrap();
        let (oid2, files2, _) = checkpoint(&dir, "s", "删 a", None).unwrap().unwrap();
        std::fs::write(dir.join("a.txt"), "back\n").unwrap();
        restore(&dir, &oid2, &files2).unwrap();
        assert!(!dir.join("a.txt").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn big_untracked_files_stay_out() {
        let dir = repo("big");
        std::fs::write(dir.join("big.bin"), vec![0u8; (MAX_UNTRACKED + 1) as usize]).unwrap();
        std::fs::write(dir.join("small.txt"), "ok\n").unwrap();
        let (_, files, _) = checkpoint(&dir, "s", "m", None).unwrap().unwrap();
        assert_eq!(files, ["small.txt"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn last_assistant_text_skips_metadata_lines() {
        let dir = std::env::temp_dir().join(format!("gtree-mem-tr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.jsonl");
        std::fs::write(
            &p,
            [
                r#"{"type":"user","message":{"content":"改一下登录"}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"早一点的回复"}]}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit"}]}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"改好了:refresh 放在 auth.rs"}]}}"#,
                r#"{"type":"last-prompt","lastPrompt":"x"}"#,
                r#"{"type":"cost-state","totalCostUSD":0.1}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        assert_eq!(last_assistant_text(&p).as_deref(), Some("改好了:refresh 放在 auth.rs"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
