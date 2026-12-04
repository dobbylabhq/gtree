//! 分支对应的 MR / PR:编号、合没合、链接。
//!
//! 走用户本机的 `glab`(GitLab,含自建)/ `gh`(GitHub)查 —— 和写操作 shell 调系统 git 一个道理:
//! 继承用户自己的登录态,gtree 不碰 token。命令放在用户的登录 shell 里跑(`$SHELL -lic`):
//! 从 Finder 打开的 .app 没有用户的 PATH 和 `GITLAB_TOKEN` 这类环境变量。
//! 没装、没登录、查不到都静默返回空 —— 界面上就是不显示 MR 标记。

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MrState {
    /// 还开着(没合)
    Open,
    Merged,
    /// 关掉了、没合
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MrInfo {
    /// 平台上的编号(GitLab 的 `!iid`、GitHub 的 `#number`)
    pub number: u64,
    pub state: MrState,
    pub url: String,
    pub title: String,
    /// GitHub 叫 PR(`#12`),其余叫 MR(`!12`)
    pub github: bool,
}

impl MrInfo {
    /// 「!4283」/「#12」
    pub fn label(&self) -> String {
        if self.github {
            format!("#{}", self.number)
        } else {
            format!("!{}", self.number)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Host {
    GitLab,
    GitHub,
}

fn host_of(dir: &Path) -> Option<Host> {
    let web = crate::git_ops::remote_web_url(&crate::git_ops::remote_url(dir)?)?;
    let host = web.strip_prefix("https://").unwrap_or(&web).split('/').next().unwrap_or("").to_string();
    if host.contains("github") {
        Some(Host::GitHub)
    } else if host.contains("bitbucket") {
        None
    } else {
        Some(Host::GitLab)
    }
}

/// 每条分支在 shell 输出里的分隔行(后面跟分支下标)。登录 shell 可能先打印些别的(motd 等),按它切开就不受影响。
const MARK: &str = "@@GTREE_MR@@";

/// 查这些分支各自最新的 MR(开着 / 已合并 / 关掉了)。
/// 整个过程一次 shell 调用(登录 shell 起一次要半秒多),超过 30 秒放弃。
pub fn lookup(dir: &Path, branches: &[String]) -> HashMap<String, MrInfo> {
    let mut out = HashMap::new();
    if branches.is_empty() {
        return out;
    }
    let Some(host) = host_of(dir) else { return out };
    let mut script = String::new();
    match host {
        Host::GitLab => {
            script.push_str("command -v glab >/dev/null 2>&1 || exit 0\n");
            for (i, b) in branches.iter().enumerate() {
                let q = format!(
                    "projects/:id/merge_requests?source_branch={}&state=all&per_page=10&order_by=updated_at",
                    crate::git_ops::url_encode(b)
                );
                script.push_str(&format!("printf '\\n{MARK} {i}\\n'; glab api {} 2>/dev/null\n", sh_quote(&q)));
            }
        }
        Host::GitHub => {
            script.push_str("command -v gh >/dev/null 2>&1 || exit 0\n");
            for (i, b) in branches.iter().enumerate() {
                script.push_str(&format!(
                    "printf '\\n{MARK} {i}\\n'; gh pr list --head {} --state all --limit 10 --json number,state,url,title 2>/dev/null\n",
                    sh_quote(b)
                ));
            }
        }
    }
    let Some(text) = run_login_shell(dir, &script, Duration::from_secs(30)) else { return out };
    for (i, body) in split_marked(&text) {
        let Some(branch) = branches.get(i) else { continue };
        if let Some(mr) = pick(parse(host, body)) {
            out.insert(branch.clone(), mr);
        }
    }
    out
}

/// 按分隔行切开:(分支下标, 那段 JSON)
fn split_marked(text: &str) -> Vec<(usize, &str)> {
    let mut v = Vec::new();
    let mut rest = text;
    while let Some(p) = rest.find(MARK) {
        rest = &rest[p + MARK.len()..];
        let line_end = rest.find('\n').unwrap_or(rest.len());
        let ix = rest[..line_end].trim().parse::<usize>().ok();
        rest = &rest[line_end..];
        let end = rest.find(MARK).unwrap_or(rest.len());
        if let Some(ix) = ix {
            v.push((ix, rest[..end].trim()));
        }
    }
    v
}

fn parse(host: Host, body: &str) -> Vec<MrInfo> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(body) else { return Vec::new() };
    items
        .iter()
        .filter_map(|m| {
            let s = |k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let (number, state, url) = match host {
                Host::GitLab => (m.get("iid")?.as_u64()?, s("state"), s("web_url")),
                Host::GitHub => (m.get("number")?.as_u64()?, s("state"), s("url")),
            };
            let state = match state.to_ascii_lowercase().as_str() {
                "opened" | "open" | "locked" => MrState::Open,
                "merged" => MrState::Merged,
                "closed" => MrState::Closed,
                _ => return None,
            };
            (!url.is_empty()).then(|| MrInfo { number, state, url, title: s("title"), github: host == Host::GitHub })
        })
        .collect()
}

/// 平台按「最近更新」倒序给,只取最新的那个(旧的关掉重开过也以最新为准)。
fn pick(mrs: Vec<MrInfo>) -> Option<MrInfo> {
    mrs.into_iter().next()
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// 在用户的登录 shell 里跑一段脚本,拿 stdout;超时就杀掉返回 None。
fn run_login_shell(dir: &Path, script: &str, timeout: Duration) -> Option<String> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    let mut child = Command::new(shell)
        .arg("-lic")
        .arg(script)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // 边跑边读,免得输出多了把管道写满、子进程卡住
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    reader.join().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_pick() {
        let text = "motd junk\n@@GTREE_MR@@ 0\n[{\"iid\":3,\"state\":\"closed\",\"web_url\":\"u3\",\"title\":\"c\"},\
                    {\"iid\":2,\"state\":\"merged\",\"web_url\":\"u2\",\"title\":\"m\"}]\n\
                    @@GTREE_MR@@ 1\n[]\n@@GTREE_MR@@ 2\n\
                    [{\"iid\":5,\"state\":\"merged\",\"web_url\":\"u5\",\"title\":\"m\"},{\"iid\":6,\"state\":\"opened\",\"web_url\":\"u6\",\"title\":\"o\"}]";
        let parts = split_marked(text);
        assert_eq!(parts.len(), 3);
        let a = pick(parse(Host::GitLab, parts[0].1)).unwrap();
        assert_eq!((a.number, a.state), (3, MrState::Closed));
        assert!(pick(parse(Host::GitLab, parts[1].1)).is_none());
        let c = pick(parse(Host::GitLab, parts[2].1)).unwrap();
        assert_eq!((c.number, c.state, c.label()), (5, MrState::Merged, "!5".to_string()));
    }

    #[test]
    fn github_states() {
        let body = r#"[{"number":12,"state":"MERGED","url":"https://github.com/o/r/pull/12","title":"t"}]"#;
        let m = pick(parse(Host::GitHub, body)).unwrap();
        assert_eq!((m.state, m.label()), (MrState::Merged, "#12".to_string()));
    }
}
