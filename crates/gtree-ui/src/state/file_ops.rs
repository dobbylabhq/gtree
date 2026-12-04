//! 文件树里的写操作(新建 / 重命名 / 移动 / 删除):在后台做,做完马上重读 git 状态和文件树
//! (不等 2 秒一次的轮询)。真正动磁盘的是 `gtree_core::fs_ops`(删除是 `crate::trash`)。
//!
//! 返回的 `Task` 给界面层等:成功后它还要同步打开着的标签(新建的打开、改名的跟着改、删掉的关掉)。

use gpui::{Context, Task};

use super::workspace::WorkspaceState;

/// 一次写操作。路径都相对当前 worktree 根。
#[derive(Clone, Debug)]
pub enum FsOp {
    NewFile(String),
    NewDir(String),
    Rename { from: String, to: String },
    /// 移到废纸篓;`permanent` = 废纸篓不可用、用户确认过之后的永久删除
    Delete { rel: String, permanent: bool },
}

/// 结果。删除时多一种:进不了废纸篓(原因),界面去问要不要永久删除。
pub enum FsOpResult {
    Done,
    TrashUnavailable(String),
    Failed(String),
}

impl WorkspaceState {
    /// 在当前 worktree 里做一次写操作。成功后刷新状态 + 文件树;改名时把展开 / 折叠状态挪到新路径上。
    pub fn fs_op(&mut self, op: FsOp, cx: &mut Context<Self>) -> Task<FsOpResult> {
        let Some(root) = self.active_worktree_info().map(|w| w.path.clone()) else {
            return Task::ready(FsOpResult::Failed(String::new()));
        };
        let op2 = op.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    use gtree_core::fs_ops;
                    let r = match &op2 {
                        FsOp::NewFile(rel) => fs_ops::create_file(&root, rel),
                        FsOp::NewDir(rel) => fs_ops::create_dir(&root, rel),
                        FsOp::Rename { from, to } => fs_ops::rename(&root, from, to),
                        FsOp::Delete { rel, permanent: true } => fs_ops::remove(&root, rel),
                        FsOp::Delete { rel, permanent: false } => match crate::trash::trash(&root.join(rel)) {
                            crate::trash::Trashed::Ok => Ok(()),
                            crate::trash::Trashed::Unavailable(why) => return FsOpResult::TrashUnavailable(why),
                        },
                    };
                    match r {
                        Ok(()) => FsOpResult::Done,
                        Err(e) => FsOpResult::Failed(crate::i18n::core_message(&format!("{e:#}"))),
                    }
                })
                .await;
            if matches!(res, FsOpResult::Done) {
                let _ = this.update(cx, |ws, cx| {
                    if let FsOp::Rename { from, to } = &op {
                        let moved: Vec<String> = ws
                            .files_collapsed
                            .iter()
                            .filter_map(|p| gtree_core::fs_ops::moved_path(p, from, to))
                            .collect();
                        ws.files_collapsed.retain(|p| !gtree_core::fs_ops::is_under(p, from));
                        ws.files_collapsed.extend(moved);
                    }
                    ws.reload_status(cx);
                });
            }
            res
        })
    }
}
