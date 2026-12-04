//! git 操作的名字、输入提示、二次确认说明,以及 workspace 状态里冒到界面上的提示。
//!
//! 操作名 / 提示 / 确认说明用「每种语言一个 match 函数」:`GitOp` 加了新成员而某种语言
//! 没跟上,match 不完整就是编译错误 —— 和结构体字段一样防漏翻,又不用拆出七十个字段。

use crate::state::workspace::GitOp;

pub struct Workspace {
    pub op_label: fn(GitOp) -> &'static str,
    pub op_hint: fn(GitOp) -> &'static str,
    pub op_confirm: fn(GitOp, &str) -> String,

    pub stage_failed: fn(&str) -> String,
    pub unstage_failed: fn(&str) -> String,
    pub stage_all_failed: fn(&str) -> String,
    pub unstage_all_failed: fn(&str) -> String,
    pub auto_pulled: &'static str,
    pub checkpoint_expired: &'static str,
    pub restored_turn: fn(usize) -> String,
    pub restore_failed: fn(&str) -> String,
    pub rolled_back_file: fn(&str, usize) -> String,
    pub rollback_file_failed: fn(&str) -> String,
    pub rolled_back_round: fn(usize, usize) -> String,
    pub rollback_failed: fn(&str) -> String,
    pub diff_parent: &'static str,
    pub diff_root_commit: &'static str,
    pub diff_working_tree: &'static str,
}

fn label_en(op: GitOp) -> &'static str {
    use GitOp::*;
    match op {
        Push => "Push",
        PushForce => "Force push (--force-with-lease)",
        PushBranch => "Push branch",
        PushTag => "Push tag",
        Pull => "Pull",
        PullRebase => "Pull --rebase",
        Fetch => "Fetch",
        CreateMr => "Create merge request",
        Rebase => "Rebase",
        Merge => "Merge branch",
        CherryPick => "Cherry-pick",
        Commit => "Commit",
        CommitStaged => "Commit staged",
        Amend => "Amend last commit",
        Discard => "Discard uncommitted changes",
        DiscardFile => "Discard file changes",
        ResetSoft => "Reset --soft",
        ResetMixed => "Reset --mixed",
        ResetHard => "Reset --hard",
        BranchNew => "New branch",
        BranchSwitch => "Switch branch",
        BranchDelete => "Delete branch",
        WorktreeAdd => "New worktree",
        WorktreeRemove => "Remove worktree",
        StashPush => "Stash changes",
        StashApply => "Apply stash",
        StashPop => "Pop stash",
        StashDrop => "Drop stash",
        Revert => "Revert commit",
        CreateBranchAt => "Create branch here",
        AddTag => "Add tag here",
        BranchDeleteRemote => "Delete remote branch",
        BranchDeleteBoth => "Delete local + remote branch",
        TagDelete => "Delete tag",
        TagDeleteRemote => "Delete remote tag",
        TagDeleteBoth => "Delete local + remote tag",
        MergeAbort => "Abort merge",
        MergeContinue => "Continue merge",
        RebaseAbort => "Abort rebase",
        RebaseContinue => "Continue rebase",
        CherryPickAbort => "Abort cherry-pick",
        CherryPickContinue => "Continue cherry-pick",
        Init => "Create Git repository",
        StageHunk => "Stage hunk",
        UnstageHunk => "Unstage hunk",
        DiscardHunk => "Discard hunk",
    }
}

fn label_ja(op: GitOp) -> &'static str {
    use GitOp::*;
    match op {
        Push => "プッシュ",
        PushForce => "強制プッシュ (--force-with-lease)",
        PushBranch => "ブランチをプッシュ",
        PushTag => "タグをプッシュ",
        Pull => "プル",
        PullRebase => "プル (--rebase)",
        Fetch => "フェッチ",
        CreateMr => "マージリクエストを作成",
        Rebase => "リベース",
        Merge => "ブランチをマージ",
        CherryPick => "チェリーピック",
        Commit => "コミット",
        CommitStaged => "ステージ済みをコミット",
        Amend => "直前のコミットを修正 (amend)",
        Discard => "未コミットの変更を破棄",
        DiscardFile => "ファイルの変更を破棄",
        ResetSoft => "reset --soft",
        ResetMixed => "reset --mixed",
        ResetHard => "reset --hard",
        BranchNew => "新規ブランチ",
        BranchSwitch => "ブランチを切り替え",
        BranchDelete => "ブランチを削除",
        WorktreeAdd => "新規 worktree",
        WorktreeRemove => "worktree を削除",
        StashPush => "変更をスタッシュ",
        StashApply => "スタッシュを適用",
        StashPop => "スタッシュをポップ",
        StashDrop => "スタッシュを破棄",
        Revert => "コミットを取り消す (revert)",
        CreateBranchAt => "ここにブランチを作成",
        AddTag => "ここにタグを付ける",
        BranchDeleteRemote => "リモートブランチを削除",
        BranchDeleteBoth => "ローカル+リモートのブランチを削除",
        TagDelete => "タグを削除",
        TagDeleteRemote => "リモートタグを削除",
        TagDeleteBoth => "ローカル+リモートのタグを削除",
        MergeAbort => "マージを中止",
        MergeContinue => "マージを続行",
        RebaseAbort => "リベースを中止",
        RebaseContinue => "リベースを続行",
        CherryPickAbort => "チェリーピックを中止",
        CherryPickContinue => "チェリーピックを続行",
        Init => "Git リポジトリを作成",
        StageHunk => "ハンクをステージ",
        UnstageHunk => "ハンクのステージを取り消す",
        DiscardHunk => "ハンクを破棄",
    }
}

fn label_zh(op: GitOp) -> &'static str {
    use GitOp::*;
    match op {
        Push => "push",
        PushForce => "强制推送 (--force-with-lease)",
        PushBranch => "push 分支",
        PushTag => "推送 tag",
        Pull => "pull",
        PullRebase => "pull --rebase",
        Fetch => "fetch",
        CreateMr => "创建 Merge Request",
        Rebase => "rebase",
        Merge => "merge 分支",
        CherryPick => "cherry-pick",
        Commit => "commit",
        CommitStaged => "提交已暂存",
        Amend => "amend 上次提交",
        Discard => "丢弃未提交改动",
        DiscardFile => "丢弃文件改动",
        ResetSoft => "reset --soft",
        ResetMixed => "reset --mixed",
        ResetHard => "reset --hard",
        BranchNew => "新建分支",
        BranchSwitch => "切换分支",
        BranchDelete => "删除分支",
        WorktreeAdd => "新建 worktree",
        WorktreeRemove => "删除 worktree",
        StashPush => "暂存改动",
        StashApply => "应用 stash",
        StashPop => "弹出 stash",
        StashDrop => "丢弃 stash",
        Revert => "revert 提交",
        CreateBranchAt => "在此创建分支",
        AddTag => "在此打 tag",
        BranchDeleteRemote => "删除远程分支",
        BranchDeleteBoth => "删除本地+远程分支",
        TagDelete => "删除 tag",
        TagDeleteRemote => "删除远程 tag",
        TagDeleteBoth => "删除本地+远程 tag",
        MergeAbort => "中止 merge",
        MergeContinue => "继续 merge",
        RebaseAbort => "中止 rebase",
        RebaseContinue => "继续 rebase",
        CherryPickAbort => "中止 cherry-pick",
        CherryPickContinue => "继续 cherry-pick",
        Init => "创建 Git 仓库",
        StageHunk => "暂存这一块",
        UnstageHunk => "取消暂存这一块",
        DiscardHunk => "撤销这一块",
    }
}

fn hint_en(op: GitOp) -> &'static str {
    use GitOp::*;
    match op {
        Commit => "Commit message",
        Amend => "New commit message (leave empty and press Return to keep the original)",
        BranchNew => "New branch name, e.g. feat/xxx",
        BranchSwitch => "Branch to switch to",
        BranchDelete => "Branch to delete",
        Rebase => "Rebase onto, e.g. main / origin/main",
        ResetSoft | ResetMixed | ResetHard => "Reset to, e.g. HEAD~1 / origin/main / <commit>",
        WorktreeAdd => "Branch name for the new worktree, e.g. feat/xxx",
        CreateBranchAt => "New branch name (from this commit), e.g. feat/xxx",
        AddTag => "Tag name, e.g. v1.2.0",
        _ => "",
    }
}

fn hint_ja(op: GitOp) -> &'static str {
    use GitOp::*;
    match op {
        Commit => "コミットメッセージ",
        Amend => "新しいコミットメッセージ(空のまま Return で元のメッセージを維持)",
        BranchNew => "新しいブランチ名(例:feat/xxx)",
        BranchSwitch => "切り替え先のブランチ名",
        BranchDelete => "削除するブランチ名",
        Rebase => "リベース先(例:main / origin/main)",
        ResetSoft | ResetMixed | ResetHard => "reset 先(例:HEAD~1 / origin/main / <commit>)",
        WorktreeAdd => "新しい worktree のブランチ名(例:feat/xxx)",
        CreateBranchAt => "新しいブランチ名(このコミットから。例:feat/xxx)",
        AddTag => "タグ名(例:v1.2.0)",
        _ => "",
    }
}

fn hint_zh(op: GitOp) -> &'static str {
    use GitOp::*;
    match op {
        Commit => "提交信息(commit message)",
        Amend => "新提交信息(留空 = 保留原信息,直接回车)",
        BranchNew => "新分支名,如 feat/xxx",
        BranchSwitch => "要切换到的分支名",
        BranchDelete => "要删除的分支名",
        Rebase => "rebase 目标,如 main / origin/main",
        ResetSoft | ResetMixed | ResetHard => "reset 目标,如 HEAD~1 / origin/main / <commit>",
        WorktreeAdd => "新 worktree 的分支名,如 feat/xxx",
        CreateBranchAt => "新分支名(基于该提交),如 feat/xxx",
        AddTag => "tag 名,如 v1.2.0",
        _ => "",
    }
}

fn confirm_en(op: GitOp, arg: &str) -> String {
    use GitOp::*;
    match op {
        PushForce => "Force push (--force-with-lease): overwrite the remote with your local branch. \
                      Rejected if someone else has updated the remote. Push?"
            .into(),
        ResetSoft => format!("Reset --soft to \"{arg}\": moves HEAD, keeps staged and working-tree changes. Continue?"),
        ResetMixed => format!("Reset --mixed to \"{arg}\": moves HEAD and unstages, keeps working-tree changes. Continue?"),
        ResetHard => format!(
            "⚠ Reset --hard to \"{arg}\": moves HEAD and discards ALL staged and working-tree changes. This can't be undone! Continue?"
        ),
        WorktreeRemove => "Remove this worktree? Any uncommitted changes in it will be discarded.".into(),
        StashDrop => "Drop this stash? Its changes will be deleted permanently.".into(),
        Merge => format!(
            "Merge branch \"{arg}\" into the current branch? (May create a merge commit; conflicts must be resolved by hand.)"
        ),
        CherryPick => format!("Cherry-pick commit \"{arg}\" onto the current branch? It's copied as a new commit."),
        Discard => "⚠ Discard all uncommitted changes? Tracked files are restored to HEAD and new untracked files \
                    are deleted (can't be undone)."
            .into(),
        DiscardFile => format!(
            "⚠ Discard uncommitted changes to \"{arg}\"? A tracked file is restored to HEAD; an untracked file is deleted (can't be undone)."
        ),
        DiscardHunk => format!("⚠ Discard this unstaged hunk ({arg})? The file goes back to its staged version there (can't be undone)."),
        Revert => format!("Revert commit \"{arg}\"? This creates a new commit that undoes its changes."),
        Rebase => format!("Rebase the current branch onto \"{arg}\"? This rewrites commit history."),
        BranchDelete => format!("Delete local branch \"{arg}\"?"),
        BranchDeleteRemote => format!("Delete remote branch \"origin/{arg}\"?"),
        BranchDeleteBoth => format!("Delete local branch \"{arg}\" and its remote \"origin/{arg}\"?"),
        TagDelete => format!("Delete tag \"{arg}\"?"),
        TagDeleteRemote => format!("Delete remote tag \"{arg}\"?"),
        TagDeleteBoth => format!("Delete tag \"{arg}\" locally and on the remote?"),
        MergeAbort => "Abort the merge in progress? Returns to the state before the merge; conflict resolutions are lost.".into(),
        RebaseAbort => "Abort the rebase in progress? Returns to the state before the rebase; conflict resolutions are lost.".into(),
        CherryPickAbort => {
            "Abort the cherry-pick in progress? Returns to the state before it; conflict resolutions are lost.".into()
        }
        _ => format!("Run \"{}\"?", label_en(op)),
    }
}

fn confirm_ja(op: GitOp, arg: &str) -> String {
    use GitOp::*;
    match op {
        PushForce => "強制プッシュ(--force-with-lease):ローカルブランチでリモートを上書きします。\
                      ほかの人がリモートを更新していた場合は拒否されます。プッシュしますか?"
            .into(),
        ResetSoft => format!("「{arg}」へ reset --soft:HEAD を移動し、ステージとワーキングツリーの変更は残します。実行しますか?"),
        ResetMixed => format!("「{arg}」へ reset --mixed:HEAD を移動してステージを解除し、ワーキングツリーの変更は残します。実行しますか?"),
        ResetHard => format!(
            "⚠「{arg}」へ reset --hard:HEAD を移動し、ステージとワーキングツリーの変更をすべて破棄します。元に戻せません!実行しますか?"
        ),
        WorktreeRemove => "この worktree を削除しますか?未コミットの変更も破棄されます。".into(),
        StashDrop => "このスタッシュを破棄しますか?変更は完全に削除されます。".into(),
        Merge => format!(
            "ブランチ「{arg}」を現在のブランチにマージしますか?(マージコミットが作られる場合があります。コンフリクトは手動で解決します)"
        ),
        CherryPick => format!("コミット「{arg}」を現在のブランチにチェリーピックしますか?新しいコミットとしてコピーされます。"),
        Discard => "⚠ 未コミットの変更をすべて破棄しますか?追跡中のファイルは HEAD に戻り、未追跡の新規ファイルは削除されます(元に戻せません)。".into(),
        DiscardFile => format!(
            "⚠「{arg}」の未コミットの変更を破棄しますか?追跡中なら HEAD に戻し、未追跡ならファイルを削除します(元に戻せません)。"
        ),
        DiscardHunk => format!("⚠ 未ステージのこのハンク({arg})を破棄しますか?その部分はステージ済みの内容に戻ります(元に戻せません)。"),
        Revert => format!("コミット「{arg}」を取り消しますか?その変更を打ち消す新しいコミットが作られます。"),
        Rebase => format!("現在のブランチを「{arg}」にリベースしますか?コミット履歴が書き換わります。"),
        BranchDelete => format!("ローカルブランチ「{arg}」を削除しますか?"),
        BranchDeleteRemote => format!("リモートブランチ「origin/{arg}」を削除しますか?"),
        BranchDeleteBoth => format!("ローカルブランチ「{arg}」とリモートの「origin/{arg}」を削除しますか?"),
        TagDelete => format!("タグ「{arg}」を削除しますか?"),
        TagDeleteRemote => format!("リモートのタグ「{arg}」を削除しますか?"),
        TagDeleteBoth => format!("ローカルとリモートのタグ「{arg}」を削除しますか?"),
        MergeAbort => "進行中のマージを中止しますか?マージ前の状態に戻り、解決済みのコンフリクトは失われます。".into(),
        RebaseAbort => "進行中のリベースを中止しますか?リベース前の状態に戻り、解決済みのコンフリクトは失われます。".into(),
        CherryPickAbort => "進行中のチェリーピックを中止しますか?操作前の状態に戻り、解決済みのコンフリクトは失われます。".into(),
        _ => format!("「{}」を実行しますか?", label_ja(op)),
    }
}

fn confirm_zh(op: GitOp, arg: &str) -> String {
    use GitOp::*;
    match op {
        PushForce => "强制推送(--force-with-lease):用本地分支覆盖远程,若远程已被他人更新会被拒绝。确认推送?".into(),
        ResetSoft => format!("reset --soft 到「{arg}」:移动 HEAD,保留暂存区与工作区改动。确认?"),
        ResetMixed => format!("reset --mixed 到「{arg}」:移动 HEAD 并取消暂存,保留工作区改动。确认?"),
        ResetHard => format!("⚠ reset --hard 到「{arg}」:移动 HEAD 并丢弃暂存区与工作区的所有改动,不可恢复!确认?"),
        WorktreeRemove => "删除该 worktree(含未提交改动将一并丢弃),确认?".into(),
        StashDrop => "丢弃这条 stash(改动将永久删除),确认?".into(),
        Merge => format!("把分支「{arg}」merge 进当前分支(可能产生合并提交;冲突时需手动解决)。确认?"),
        CherryPick => format!("cherry-pick 提交「{arg}」到当前分支:复制该提交生成一个新提交。确认?"),
        Discard => "⚠ 丢弃全部未提交改动:已跟踪文件恢复到 HEAD,未跟踪的新文件删除(不可恢复)。确认?".into(),
        DiscardFile => format!("⚠ 丢弃「{arg}」的未提交改动:已跟踪恢复到 HEAD,未跟踪则删除该文件(不可恢复)。确认?"),
        DiscardHunk => format!("⚠ 撤销这一块未暂存的改动({arg}):这几行改回已暂存的样子(不可恢复)。确认?"),
        Revert => format!("revert 提交「{arg}」:生成一个撤销该提交改动的新提交。确认?"),
        Rebase => format!("rebase 当前分支到「{arg}」:会改写提交历史。确认?"),
        BranchDelete => format!("删除本地分支「{arg}」,确认?"),
        BranchDeleteRemote => format!("删除远程分支「origin/{arg}」,确认?"),
        BranchDeleteBoth => format!("删除本地分支「{arg}」及其远程「origin/{arg}」,确认?"),
        TagDelete => format!("删除 tag「{arg}」,确认?"),
        TagDeleteRemote => format!("删除远程 tag「{arg}」,确认?"),
        TagDeleteBoth => format!("删除本地与远程 tag「{arg}」,确认?"),
        MergeAbort => "中止进行中的 merge:回到 merge 前状态,已做的冲突解决将丢弃。确认?".into(),
        RebaseAbort => "中止进行中的 rebase:回到 rebase 前状态,已做的冲突解决将丢弃。确认?".into(),
        CherryPickAbort => "中止进行中的 cherry-pick:回到操作前状态,已做的冲突解决将丢弃。确认?".into(),
        _ => format!("确认执行 {}?", label_zh(op)),
    }
}

pub const EN: Workspace = Workspace {
    op_label: label_en,
    op_hint: hint_en,
    op_confirm: confirm_en,

    stage_failed: |e| format!("Stage failed: {e}"),
    unstage_failed: |e| format!("Unstage failed: {e}"),
    stage_all_failed: |e| format!("Stage all failed: {e}"),
    unstage_all_failed: |e| format!("Unstage all failed: {e}"),
    auto_pulled: "Pulled remote updates automatically",
    checkpoint_expired: "This turn's checkpoint has been cleaned up (older than 30 days); only the text remains",
    restored_turn: |n| {
        if n == 1 {
            "Restored 1 file to how it was at the end of this turn".into()
        } else {
            format!("Restored {n} files to how they were at the end of this turn")
        }
    },
    restore_failed: |e| format!("Restore failed: {e}"),
    rolled_back_file: |p, round| format!("Rolled \"{p}\" back to round {round}"),
    rollback_file_failed: |e| format!("Couldn't roll back the file: {e}"),
    rolled_back_round: |round, n| format!("Rolled back to round {round} ({n} files)"),
    rollback_failed: |e| format!("Rollback failed: {e}"),
    diff_parent: "Parent",
    diff_root_commit: "(root commit)",
    diff_working_tree: "Working tree (uncommitted)",
};

pub const JA: Workspace = Workspace {
    op_label: label_ja,
    op_hint: hint_ja,
    op_confirm: confirm_ja,

    stage_failed: |e| format!("ステージに失敗しました:{e}"),
    unstage_failed: |e| format!("ステージ解除に失敗しました:{e}"),
    stage_all_failed: |e| format!("すべてステージに失敗しました:{e}"),
    unstage_all_failed: |e| format!("すべてステージ解除に失敗しました:{e}"),
    auto_pulled: "リモートの更新を自動でプルしました",
    checkpoint_expired: "このターンのチェックポイントは削除済みです(30 日経過)。テキストの記録のみ残っています",
    restored_turn: |n| format!("このターンの {n} ファイルを終了時の状態に戻しました"),
    restore_failed: |e| format!("復元に失敗しました:{e}"),
    rolled_back_file: |p, round| format!("「{p}」を第 {round} ラウンドに戻しました"),
    rollback_file_failed: |e| format!("ファイルを戻せませんでした:{e}"),
    rolled_back_round: |round, n| format!("第 {round} ラウンドに戻しました({n} ファイル)"),
    rollback_failed: |e| format!("ロールバックに失敗しました:{e}"),
    diff_parent: "親コミット",
    diff_root_commit: "(ルートコミット)",
    diff_working_tree: "ワーキングツリー(未コミット)",
};

pub const ZH: Workspace = Workspace {
    op_label: label_zh,
    op_hint: hint_zh,
    op_confirm: confirm_zh,

    stage_failed: |e| format!("暂存失败: {e}"),
    unstage_failed: |e| format!("取消暂存失败: {e}"),
    stage_all_failed: |e| format!("全部暂存失败: {e}"),
    unstage_all_failed: |e| format!("取消全部暂存失败: {e}"),
    auto_pulled: "已自动拉取远程更新",
    checkpoint_expired: "这一轮的检查点已被清理(超过 30 天),只剩文字记录",
    restored_turn: |n| format!("已把这一轮的 {n} 个文件恢复到它结束时的样子"),
    restore_failed: |e| format!("恢复失败: {e}"),
    rolled_back_file: |p, round| format!("已回滚文件「{p}」到第 {round} 轮"),
    rollback_file_failed: |e| format!("回滚文件失败: {e}"),
    rolled_back_round: |round, n| format!("已回滚到第 {round} 轮({n} 个文件)"),
    rollback_failed: |e| format!("回滚失败: {e}"),
    diff_parent: "父提交",
    diff_root_commit: "(根提交)",
    diff_working_tree: "工作区(未提交)",
};
