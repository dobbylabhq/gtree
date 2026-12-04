//! 打开外面给的路径:`gtree <路径>[:行[:列]]`(单实例通道)、Finder「打开方式」/ `open -a gtree <路径>`、
//! 内嵌终端里 ⌘ 点 `path:line:col`。入口都是 [`RootView::open_requests`](外层见 `app::dispatch_open`)。
//!
//! - **文件夹**:找到它所在的仓库(项目)和 worktree —— 项目没打开就加进来,已经开着就切过去,再切到那条线。
//!   不在任何 git 仓库里的文件夹照样打开成项目(和「打开文件夹」一样,开始页里能建仓库)。
//! - **文件**:同上切到那个项目、那条线,等 worktree 列表读出来、真切过去了,再在主区域打开(焦点块是文档块就放那,
//!   否则最近用过的文档块,都没有就往右分出一块,同 ⌘P);带行号的把光标放到那一行那一列。
//! - **不在任何 git 仓库里的文件**:不为它把整个所在目录加成项目(`gtree ~/Downloads/a.txt` 不该在侧栏里多出一个
//!   「Downloads」),在单独的文件窗口里打开(同「在新窗口打开」;那里不定位行号)。
//! - 路径已经不在了:通知一句。
//!
//! 找仓库要读磁盘(gix discover),放后台。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::*;
use gpui_component::notification::{Notification, NotificationType};
use gpui_component::WindowExt as _;

use super::root::RootView;
use crate::open_request::OpenRequest;

/// 切到那条线之后要打开的文件。
pub(crate) struct PendingOpen {
    worktree: PathBuf,
    rel: String,
    /// 同 `open_file_in_main` 的 `at`(从 0 数)
    at: Option<(usize, Option<(usize, usize)>)>,
    /// 等太久(worktree 一直没出现在列表里)就算了
    until: Instant,
}

#[derive(Debug, PartialEq)]
enum Resolved {
    Missing(PathBuf),
    /// `root` 是项目(主仓库)根,`worktree` 是它所在的那条线;不在 git 里的两者都是它自己
    Folder { root: PathBuf, worktree: PathBuf },
    File { root: PathBuf, worktree: PathBuf, rel: String, line: Option<u32>, col: Option<u32> },
    /// 不在任何 git 仓库里的文件
    Loose { dir: PathBuf, name: String },
}

fn resolve(r: OpenRequest) -> Resolved {
    let Ok(path) = std::fs::canonicalize(&r.path) else { return Resolved::Missing(r.path) };
    let place = |dir: &Path| -> Option<(PathBuf, PathBuf)> {
        let root = gtree_core::worktree::discover_workspace_root(dir).ok()?;
        let wt = gtree_core::worktree::worktree_of(dir).ok()?;
        let wt = std::fs::canonicalize(&wt).unwrap_or(wt);
        Some((root, wt))
    };
    if path.is_dir() {
        return match place(&path) {
            Some((root, worktree)) => Resolved::Folder { root, worktree },
            None => Resolved::Folder { root: path.clone(), worktree: path },
        };
    }
    let dir = path.parent().unwrap_or(Path::new("/")).to_path_buf();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match place(&dir) {
        Some((root, worktree)) => match path.strip_prefix(&worktree) {
            Ok(rel) => Resolved::File {
                root,
                worktree: worktree.clone(),
                rel: rel.to_string_lossy().into_owned(),
                line: r.line,
                col: r.col,
            },
            Err(_) => Resolved::Loose { dir, name },
        },
        None => Resolved::Loose { dir, name },
    }
}

impl RootView {
    /// 打开一组路径(见模块说明)。调用方负责把窗口提到前台。
    pub(crate) fn open_requests(&mut self, reqs: Vec<OpenRequest>, window: &mut Window, cx: &mut Context<Self>) {
        if reqs.is_empty() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let resolved: Vec<Resolved> = cx.background_executor().spawn(async move { reqs.into_iter().map(resolve).collect() }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                for r in resolved {
                    this.apply_resolved(r, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_resolved(&mut self, r: Resolved, window: &mut Window, cx: &mut Context<Self>) {
        tracing::info!(?r, "open path");
        match r {
            Resolved::Missing(p) => {
                let n = Notification::new().with_type(NotificationType::Warning).message((crate::i18n::t().root.open_missing)(&p.to_string_lossy()));
                window.push_notification(n, cx);
            }
            Resolved::Folder { root, worktree } => {
                self.open_project_of(root, window, cx);
                self.pending_worktree = Some(worktree);
                self.apply_pending_worktree(cx);
            }
            Resolved::File { root, worktree, rel, line, col } => {
                self.open_project_of(root, window, cx);
                self.pending_worktree = Some(worktree.clone());
                self.apply_pending_worktree(cx);
                let at = line.map(|l| (l.saturating_sub(1) as usize, Some((col.unwrap_or(1).saturating_sub(1) as usize, 0))));
                self.pending_open = Some(PendingOpen { worktree, rel, at, until: Instant::now() + Duration::from_secs(20) });
                self.apply_pending_open(cx);
            }
            Resolved::Loose { dir, name } => self.open_file_window(dir, name, cx),
        }
    }

    /// 打开项目:已经开着(路径写法不同也算,比如 /tmp 和 /private/tmp)就切过去,否则加进来。
    fn open_project_of(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.workspaces.iter().position(|w| gtree_net::look::same_path(&w.read(cx).root, &root));
        match open {
            Some(i) => self.switch_ws(i, cx),
            None => self.open_workspace(root, window, cx),
        }
    }

    /// 那条线已经切过去了就打开文件(每帧看一眼,和 `apply_pending_worktree` 一起)。
    pub(crate) fn apply_pending_open(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.pending_open else { return };
        if Instant::now() > p.until {
            tracing::info!(rel = %p.rel, "open path: worktree never showed up, dropped");
            self.pending_open = None;
            return;
        }
        if self.workspaces.is_empty() || self.pending_worktree.is_some() || !gtree_net::look::same_path(&self.pane_wt(cx), &p.worktree) {
            return;
        }
        let Some(p) = self.pending_open.take() else { return };
        // 可能正在画:推到这一轮之后再动布局
        let view = cx.entity();
        cx.defer(move |cx| {
            view.update(cx, |this, cx| {
                tracing::info!(rel = %p.rel, at = ?p.at, "open path: opening file");
                this.open_file_in_main(p.rel, p.at, cx);
                cx.notify();
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{resolve, Resolved};
    use crate::open_request::OpenRequest;
    use std::path::PathBuf;

    fn git(dir: &std::path::Path, args: &[&str]) {
        let ok = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().status.success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn 认出项目_线_相对路径() {
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("gtree-openpaths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("src/main.rs"), "fn main() {}\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        git(&repo, &["worktree", "add", "-q", "-b", "feat", base.join("wt").to_str().unwrap()]);
        let loose = base.join("loose.txt");
        std::fs::write(&loose, "x").unwrap();

        let req = |p: PathBuf, line| OpenRequest { path: p, line, col: None };
        assert_eq!(
            resolve(req(base.join("wt/src/main.rs"), Some(3))),
            Resolved::File { root: repo.clone(), worktree: base.join("wt"), rel: "src/main.rs".into(), line: Some(3), col: None }
        );
        assert_eq!(resolve(req(repo.join("src"), None)), Resolved::Folder { root: repo.clone(), worktree: repo.clone() });
        assert_eq!(resolve(req(loose.clone(), None)), Resolved::Loose { dir: base.clone(), name: "loose.txt".into() });
        assert_eq!(resolve(req(base.join("nope"), None)), Resolved::Missing(base.join("nope")));
        let _ = std::fs::remove_dir_all(&base);
    }
}
