//! 彻底卸载 gtree(设置 → 卸载 gtree)。
//!
//! 顺序有讲究:
//! 1. **先卸 Claude Code 集成**(hook 条目、脚本、MCP 注册)—— 它靠 `~/.gtree/settings.json` 里的
//!    安装记录找出装过的所有位置,`~/.gtree` 先没了就找不全;settings.json 是坏 JSON 时它拒绝改动,
//!    整个卸载就此停下,别的什么都不删。
//! 2. **清各仓库里的 gtree 数据**:公共 git 目录下的 `gtree/`(agent 状态)和 `refs/gtree/*`
//!    (时间线检查点)。仓库列表从账本和「最近打开」里读,也得赶在删 `~/.gtree` 之前。
//! 3. **退出之后**再删 `~/.gtree`、偏好设置、窗口状态,并把 app 挪进废纸篓 —— 这些在退出时
//!    还会被写一次(窗口状态就是退出时存的),进程里删了会被写回来。由一个等本进程退出的
//!    shell 脚本来做(同 `updater::relaunch_after_exit`)。
//!
//! 「保留数据」时只删配置(settings.json、hook 用的启动入口 `bin/`),账本、最近打开、
//! 仓库里的状态和检查点都留着,重装后接着用。
//!
//! 从下载处直接打开的(被 macOS 转移运行的)app,进程看到的是临时的只读位置,原件在哪不知道 ——
//! 这种情况不挪 app,提示用户自己把它拖进废纸篓。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};

use crate::claude_integration;

/// 偏好设置 / 窗口状态用的 bundle id:正式版和本地打包的 Dev 版都清。
const BUNDLE_IDS: [&str; 2] = ["com.dobbylab.gtree", "com.dobbylab.gtree.dev"];

/// 卸载前要告诉用户的情况(确认区里显示)。
pub struct Plan {
    /// 退出后挪进废纸篓的 app;Dev 版 / `cargo run` / 被转移运行的是 None
    pub bundle: Option<PathBuf>,
    /// 被 macOS 转移运行:原件得用户自己删
    pub translocated: bool,
}

pub fn plan() -> Plan {
    let current = std::env::current_exe().ok().and_then(|exe| {
        exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
    });
    let translocated = current.as_deref().is_some_and(crate::updater::is_translocated);
    Plan { bundle: current.filter(|_| !translocated), translocated }
}

/// 第 1、2 步。慢(起 agent / git 子进程),放后台跑。返回清理过数据的仓库数。
/// 遍历 `AgentRegistry` 里的每一个 provider,逐一卸载它们写过的 hook / 脚本 / MCP 配置,
/// 以后新增任何 agent 只要实现了 `AgentProvider::integration()` 都会自动清理干净。
pub fn run(keep_data: bool) -> Result<usize> {
    let env = claude_integration::Env::current().context("HOME")?;
    for provider in crate::agent_providers::init_registry().all() {
        let Some(integration) = provider.integration() else { continue };
        if let Err(e) = integration.uninstall(&env, true) {
            if provider.id() == "claude" {
                bail!("{e}");
            }
            tracing::warn!("卸载 {} 集成没完成:{e}", provider.name());
        }
    }
    // 「gtree 命令」:各候选目录里指向入口的软链、各 shell 配置里带标记的那行(入口 `~/.gtree/bin` 随后就删了,留着就是坏链接)
    if let Some(cenv) = crate::cli_install::Env::current() {
        if let Err(e) = crate::cli_install::uninstall(&cenv) {
            tracing::warn!("卸载 gtree 命令没完成:{e}");
        }
    }
    if keep_data {
        return Ok(0);
    }
    Ok(repo_roots().iter().filter(|r| clean_repo(r)).count())
}

/// 第 3 步:起一个等本进程退出的脚本。调用后应立刻退出应用。
pub fn finish_after_exit(keep_data: bool, plan: &Plan) -> Result<()> {
    let home = PathBuf::from(std::env::var_os("HOME").context("HOME")?);
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", AFTER_EXIT, "sh"])
        .arg(std::process::id().to_string())
        .arg(home.join(".gtree"))
        .arg(if keep_data { "0" } else { "1" })
        .arg(plan.bundle.as_deref().unwrap_or(Path::new("")))
        .arg(home.join(".Trash"))
        .arg(home.join("Library"))
        .args(BUNDLE_IDS);
    cmd.spawn().context("uninstall script")?;
    Ok(())
}

/// 参数:pid、gtree 目录、是否删数据(1/0)、要挪走的 app(可空)、废纸篓、~/Library、bundle id…
/// 挪不进废纸篓(重名、跨卷)就直接删 —— 用户要的是卸载,留着原地不动才是错。
const AFTER_EXIT: &str = r#"
pid=$1; dir=$2; data=$3; app=$4; trash=$5; lib=$6; shift 6
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
if [ "$data" = 1 ]; then
  rm -rf "$dir"
else
  rm -f "$dir/settings.json"; rm -rf "$dir/bin"
fi
for id in "$@"; do
  defaults delete "$id" >/dev/null 2>&1
  rm -f "$lib/Preferences/$id.plist"
  rm -rf "$lib/Saved Application State/$id.savedState"
done
if [ -n "$app" ] && [ -d "$app" ]; then
  mkdir -p "$trash"
  mv "$app" "$trash/gtree $(date +%Y-%m-%d\ %H.%M.%S).app" 2>/dev/null || rm -rf "$app"
fi
exit 0
"#;

/// 用过 gtree 的仓库:账本里登记过的 + 最近打开的。
fn repo_roots() -> Vec<PathBuf> {
    let mut roots: BTreeSet<PathBuf> = crate::recent::load().into_iter().collect();
    if let Ok(l) = gtree_net::ledger::Ledger::open_default() {
        roots.extend(l.projects().unwrap_or_default().into_iter().map(|p| p.root));
    }
    roots.into_iter().filter(|r| r.exists()).collect()
}

/// 删掉一个仓库里 gtree 写的东西:公共 git 目录下的 `gtree/`、`refs/gtree/*`。别的 ref 不碰。
/// 有东西被删返回 true。
fn clean_repo(root: &Path) -> bool {
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(root).args(args).output().ok().filter(|o| o.status.success());
    let Some(out) = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]) else { return false };
    let common = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    let mut cleaned = std::fs::remove_dir_all(common.join("gtree")).is_ok();
    let refs = git(&["for-each-ref", "--format=%(refname)", "refs/gtree/"]).map(|o| String::from_utf8_lossy(&o.stdout).to_string());
    for r in refs.iter().flat_map(|s| s.lines()).filter(|l| l.starts_with("refs/gtree/")) {
        cleaned |= git(&["update-ref", "-d", r]).is_some();
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn tmp(tag: &str) -> Tmp {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let p = std::env::temp_dir().join(format!("gtree-uninstall-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p.canonicalize().unwrap())
    }
    fn git(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_DATE", "@1000 +0000")
            .env("GIT_COMMITTER_DATE", "@1000 +0000")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    #[test]
    fn clean_repo_removes_only_gtree_things() {
        let t = tmp("repo");
        let repo = t.0.join("r");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "a"]);
        let head = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["update-ref", "refs/gtree/agent/s1", &head]);
        git(&repo, &["update-ref", "refs/gtree/agent/s2", &head]);
        git(&repo, &["update-ref", "refs/keep/me", &head]);
        std::fs::create_dir_all(repo.join(".git/gtree")).unwrap();
        std::fs::write(repo.join(".git/gtree/agent-x.json"), "{}").unwrap();

        assert!(clean_repo(&repo));
        assert!(!repo.join(".git/gtree").exists());
        assert_eq!(git(&repo, &["for-each-ref", "refs/gtree/"]), "");
        assert_eq!(git(&repo, &["rev-parse", "refs/keep/me"]), head);
        // 再来一次:没东西可删
        assert!(!clean_repo(&repo));
    }

    /// 跑一遍退出后的脚本(pid 用一个已经退出的进程)。
    fn after_exit(t: &Tmp, keep_data: bool, app: &Path) {
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        let st = Command::new("/bin/sh")
            .args(["-c", AFTER_EXIT, "sh"])
            .arg(pid.to_string())
            .arg(t.0.join(".gtree"))
            .arg(if keep_data { "0" } else { "1" })
            .arg(app)
            .arg(t.0.join(".Trash"))
            .arg(t.0.join("Library"))
            .arg("com.example.gtree-uninstall-test")
            .status()
            .unwrap();
        assert!(st.success());
    }

    fn seed(t: &Tmp) -> PathBuf {
        let g = t.0.join(".gtree");
        std::fs::create_dir_all(g.join("bin")).unwrap();
        for f in ["settings.json", "gtree.db", "recent.json"] {
            std::fs::write(g.join(f), "x").unwrap();
        }
        let prefs = t.0.join("Library/Preferences");
        std::fs::create_dir_all(&prefs).unwrap();
        std::fs::write(prefs.join("com.example.gtree-uninstall-test.plist"), "x").unwrap();
        std::fs::create_dir_all(t.0.join("Library/Saved Application State/com.example.gtree-uninstall-test.savedState")).unwrap();
        let app = t.0.join("Applications/gtree.app");
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        app
    }

    #[test]
    fn after_exit_removes_everything_and_trashes_app() {
        let t = tmp("all");
        let app = seed(&t);
        after_exit(&t, false, &app);
        assert!(!t.0.join(".gtree").exists());
        assert!(!t.0.join("Library/Preferences/com.example.gtree-uninstall-test.plist").exists());
        assert!(!t.0.join("Library/Saved Application State/com.example.gtree-uninstall-test.savedState").exists());
        assert!(!app.exists());
        let trashed: Vec<_> = std::fs::read_dir(t.0.join(".Trash")).unwrap().flatten().collect();
        assert_eq!(trashed.len(), 1);
    }

    #[test]
    fn after_exit_keep_data_only_drops_config() {
        let t = tmp("keep");
        let app = seed(&t);
        after_exit(&t, true, Path::new(""));
        let g = t.0.join(".gtree");
        assert!(!g.join("settings.json").exists() && !g.join("bin").exists());
        assert!(g.join("gtree.db").exists() && g.join("recent.json").exists());
        // 没给 app:原样不动
        assert!(app.exists());
    }
}
