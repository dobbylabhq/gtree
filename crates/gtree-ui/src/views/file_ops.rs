//! 文件树里的新建 / 重命名 / 删除 / 拖动移动(同 VS Code 的资源管理器)。
//!
//! - **新建、重命名在树里就地改名**:一行变成输入框(`TreeEdit`),回车确认、esc 取消;失焦时名字能用就确认,
//!   不能用(空的、非法、重名)就取消 —— 和 VS Code 一样。名字不行时输入框下面直接提示,不弹窗。
//!   名字里可以带 `/`(`a/b/c.ts`),中间的目录自动建。
//! - **删除移到废纸篓**,先确认(文件夹说里面有几项,有没存的修改也说);进不了废纸篓再问一次要不要永久删除。
//! - 磁盘操作在 `state/file_ops.rs`(后台做、做完马上刷新树);这里管输入框和**打开着的标签**:
//!   新建的文件直接打开,改名 / 挪动的标签路径、标题、共享内容的键跟着换,删掉的标签关掉。

use std::path::{Path, PathBuf};

use gpui::*;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::WindowExt;
use gtree_core::fs_ops::{self, NameProblem};

use super::root::RootView;
use crate::state::file_ops::{FsOp, FsOpResult};

actions!(gtree, [NewFileInTree, NewFolderInTree, RenameInTree, DeleteInTree, RenameSelectedInTree]);

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum EditKind {
    NewFile,
    NewDir,
    Rename { from: String, is_dir: bool },
}

/// 文件树里正在就地编辑的那一行。
pub(crate) struct TreeEdit {
    pub kind: EditKind,
    pub wt: PathBuf,
    /// 新建在哪个目录里(空串 = 根);重命名时是它原来所在的目录
    pub parent: String,
    pub input: Entity<InputState>,
    /// 名字不行的提示(行内显示)
    pub error: Option<String>,
    /// 已经交给后台在做了(回车之后):失焦别再做一次
    pub busy: bool,
    /// 滚到这一行了没有(只滚一次;渲染时记,所以是 Cell)
    pub revealed: std::cell::Cell<bool>,
    _sub: Subscription,
}

impl TreeEdit {
    pub fn is_dir(&self) -> bool {
        match &self.kind {
            EditKind::NewDir => true,
            EditKind::Rename { is_dir, .. } => *is_dir,
            EditKind::NewFile => false,
        }
    }
}

fn parent_of(rel: &str) -> String {
    rel.rsplit_once('/').map_or(String::new(), |(p, _)| p.to_string())
}

fn name_of(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

impl RootView {
    /// 挂到根节点上的文件树命令(菜单、命令面板、F2)。
    pub(crate) fn file_ops_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(|this, _: &NewFileInTree, window, cx| this.tree_new_here(false, window, cx)))
            .on_action(cx.listener(|this, _: &NewFolderInTree, window, cx| this.tree_new_here(true, window, cx)))
            .on_action(cx.listener(|this, _: &RenameInTree, window, cx| {
                if let Some(rel) = this.workspace.read(cx).file_open.clone() {
                    this.start_tree_edit(EditKind::Rename { from: rel.clone(), is_dir: false }, &parent_of(&rel), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DeleteInTree, window, cx| {
                if let Some(rel) = this.workspace.read(cx).file_open.clone() {
                    this.delete_tree_path(rel, false, window, cx);
                }
            }))
    }

    /// 文件树里当前选中的行:点过的那一行(打开的文件后来换了就不算),否则是打开着的文件。(路径, 是不是目录)
    pub(crate) fn tree_selection(&self, cx: &App) -> Option<(String, bool)> {
        let ws = self.workspace.read(cx);
        let path = match &self.tree_selected {
            Some((p, at)) if *at == ws.file_open => p.clone(),
            _ => ws.file_open.clone()?,
        };
        let is_dir = ws.files.iter().find(|n| n.path == path).map(|n| n.is_dir)?;
        Some((path, is_dir))
    }

    /// 焦点在文件树上按 F2 / ↩:就地重命名选中的那一行(同 macOS Finder / VS Code mac 的 ↩)。
    pub(crate) fn rename_tree_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tree_edit.is_some() {
            return;
        }
        let Some((rel, is_dir)) = self.tree_selection(cx) else { return };
        self.tree_refocus = true;
        self.start_tree_edit(EditKind::Rename { from: rel.clone(), is_dir }, &parent_of(&rel), window, cx);
    }

    /// 改完 / 取消后把键盘还回去:从树上按键开始的还给树,其余给根视图。
    fn refocus_after_tree_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.tree_refocus) {
            window.focus(&self.file_tree_focus, cx);
        } else {
            window.focus(&self.focus_handle, cx);
        }
    }

    /// 顶上的「新建文件 / 文件夹」按钮、命令面板:建在当前文件(树里高亮的那行)所在的目录,没有就建在根上。
    pub(crate) fn tree_new_here(&mut self, dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        let parent = self.workspace.read(cx).file_open.as_deref().map(parent_of).unwrap_or_default();
        self.start_tree_edit(if dir { EditKind::NewDir } else { EditKind::NewFile }, &parent, window, cx);
    }

    /// 右键菜单:在目录上 = 建在它里面,在文件上 = 建在同级。
    pub(crate) fn tree_new_at(&mut self, rel: &str, is_dir: bool, dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        let parent = if is_dir { rel.to_string() } else { parent_of(rel) };
        self.start_tree_edit(if dir { EditKind::NewDir } else { EditKind::NewFile }, &parent, window, cx);
    }

    /// 开始就地编辑一行:展开它所在的目录、换出输入框、把键盘给它。重命名时预填原名、选中扩展名之前的部分。
    pub(crate) fn start_tree_edit(&mut self, kind: EditKind, parent: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wt) = self.workspace.read(cx).active_worktree_info().map(|w| w.path.clone()) else { return };
        // 文件树在右面板的「文件」标签里:没开就打开
        if !self.files_panel.open || self.right_tab != super::root::RightTab::Files {
            self.show_right_tab(super::root::RightTab::Files, cx);
        }
        let parent = parent.to_string();
        self.workspace.update(cx, |ws, cx| {
            // 「它下面的一个文件」的各级目录都展开 = 它自己和祖先都展开
            if !parent.is_empty() {
                ws.reveal_file(&format!("{parent}/x"), cx);
            }
        });
        let initial = match &kind {
            EditKind::Rename { from, .. } => name_of(from).to_string(),
            _ => String::new(),
        };
        let input = cx.new(|cx| InputState::new(window, cx));
        if !initial.is_empty() {
            // 选中扩展名之前的部分(同 VS Code / Finder):最常见的是只改名字
            let stem = match initial.rfind('.') {
                Some(i) if i > 0 => i,
                _ => initial.len(),
            };
            input.update(cx, |i, cx| {
                i.set_value(initial.clone(), window, cx);
                i.set_selected_range(0..stem, cx);
            });
        }
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Change => {
                this.tree_edit_check(false, cx);
            }
            InputEvent::PressEnter { .. } => this.commit_tree_edit(true, window, cx),
            InputEvent::Blur => this.commit_tree_edit(false, window, cx),
            _ => {}
        });
        self.tree_edit = Some(TreeEdit { kind, wt, parent, input: input.clone(), error: None, busy: false, revealed: Default::default(), _sub: sub });
        // 菜单关掉时会把焦点还回去:等这一轮过了再给输入框
        window.defer(cx, move |window, cx| input.update(cx, |i, cx| i.focus(window, cx)));
        cx.notify();
    }

    /// 现在敲的名字行不行。`submit`:回车时 —— 空名字这时也算不行(敲着的时候不提示)。返回能用的相对路径。
    fn tree_edit_check(&mut self, submit: bool, cx: &mut Context<Self>) -> Option<String> {
        let edit = self.tree_edit.as_mut()?;
        let name = edit.input.read(cx).value().to_string();
        let renaming = match &edit.kind {
            EditKind::Rename { from, .. } => Some(from.as_str()),
            _ => None,
        };
        let t = &crate::i18n::t().file;
        let res = fs_ops::check_new_path(&edit.wt, &edit.parent, &name, renaming);
        edit.error = match &res {
            Ok(_) | Err(NameProblem::Empty) => None,
            Err(NameProblem::Invalid) => Some(t.name_invalid.to_string()),
            Err(NameProblem::Whitespace) => Some(t.name_whitespace.to_string()),
            Err(NameProblem::Exists) => Some((t.name_exists)(&name)),
        };
        let _ = submit;
        cx.notify();
        res.ok()
    }

    /// 回车(`enter`)或失焦:名字能用就做,不能用 —— 回车时留着让人改,失焦时取消。
    fn commit_tree_edit(&mut self, enter: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tree_edit.as_ref().is_none_or(|e| e.busy) {
            return;
        }
        let rel = self.tree_edit_check(true, cx);
        let Some(edit) = self.tree_edit.as_mut() else { return };
        let empty = edit.input.read(cx).value().trim().is_empty();
        let rel = match rel {
            // 重命名成原名 = 没改
            Some(r) if matches!(&edit.kind, EditKind::Rename { from, .. } if *from == r) => None,
            Some(r) if !empty => Some(r),
            _ => None,
        };
        let Some(rel) = rel else {
            // 回车时名字有问题:留着改;空的、没改的、失焦的:取消
            if !(enter && edit.error.is_some()) {
                self.cancel_tree_edit(enter, window, cx);
            }
            return;
        };
        edit.busy = true;
        let (kind, wt) = (edit.kind.clone(), edit.wt.clone());
        let op = match &kind {
            EditKind::NewFile => FsOp::NewFile(rel.clone()),
            EditKind::NewDir => FsOp::NewDir(rel.clone()),
            EditKind::Rename { from, .. } => FsOp::Rename { from: from.clone(), to: rel.clone() },
        };
        let task = self.workspace.update(cx, |ws, cx| ws.fs_op(op, cx));
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| match res {
                FsOpResult::Done => {
                    this.tree_edit = None;
                    match &kind {
                        EditKind::NewFile => {
                            *this.file_tree_revealed.borrow_mut() = None;
                            this.open_file_in_main(rel.clone(), None, cx);
                        }
                        EditKind::NewDir => {
                            this.workspace.update(cx, |ws, cx| ws.reveal_file(&format!("{rel}/x"), cx));
                            *this.tree_reveal.borrow_mut() = Some(rel.clone());
                            window.focus(&this.focus_handle, cx);
                        }
                        EditKind::Rename { from, .. } => {
                            this.sync_renamed(&wt, from, &rel, window, cx);
                            if this.tree_refocus || !this.file_tabs.keys().any(|k| k.0 == wt && fs_ops::is_under(&k.2, &rel)) {
                                this.refocus_after_tree_edit(window, cx);
                            }
                        }
                    }
                    cx.notify();
                }
                FsOpResult::Failed(msg) | FsOpResult::TrashUnavailable(msg) => {
                    // 留在输入框里,提示原因
                    if let Some(e) = this.tree_edit.as_mut() {
                        e.busy = false;
                        e.error = Some((crate::i18n::t().file.op_failed)(&msg));
                        let input = e.input.clone();
                        input.update(cx, |i, cx| i.focus(window, cx));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// esc / 失焦取消。`refocus`:键盘还给根视图(esc、回车时;失焦时焦点已经去了别处,别抢回来)。
    pub(crate) fn cancel_tree_edit(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tree_edit.take().is_some() {
            if refocus {
                self.refocus_after_tree_edit(window, cx);
            } else {
                self.tree_refocus = false;
            }
            cx.notify();
        }
    }

    /// 文件 / 文件夹改了名或挪了位置:打开着的标签、共享内容、「在新窗口打开」的窗口、文件树的高亮都换到新路径。
    pub(crate) fn sync_renamed(&mut self, wt: &Path, from: &str, to: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let map = |p: &str| fs_ops::moved_path(p, from, to);
        if let Some(l) = self.main_layouts.get_mut(wt) {
            l.rename_files(map);
        }
        // 共享内容:换键、改它记的路径(之后存盘写到新路径)
        let moved: Vec<(super::file_tab::BufKey, String)> =
            self.file_buffers.keys().filter(|k| k.0 == wt).filter_map(|k| map(&k.1).map(|n| (k.clone(), n))).collect();
        for (old, new) in moved {
            if let Some(b) = self.file_buffers.remove(&old) {
                b.update(cx, |b, cx| b.renamed(new.clone(), cx));
                self.file_buffers.insert((old.0, new), b);
            }
        }
        // 每块里的编辑器:换键;语言跟着扩展名变了就换高亮;跳到定义看的文件也换
        let tabs: Vec<(super::file_tab::TabKey, String)> =
            self.file_tabs.keys().filter(|k| k.0 == wt).filter_map(|k| map(&k.2).map(|n| (k.clone(), n))).collect();
        for (old, new) in tabs {
            let Some(tab) = self.file_tabs.remove(&old) else { continue };
            let new_key = (old.0.clone(), old.1, new.clone());
            if self.file_tabs.contains_key(&new_key) {
                continue;
            }
            let lang = crate::syntax::language_of(&new).unwrap_or("text");
            if crate::syntax::language_of(&old.2).unwrap_or("text") != lang {
                tab.editor.update(cx, |e, cx| e.set_highlighter(lang, cx));
            }
            let nav = tab.nav.clone();
            self.file_tabs.insert(new_key, tab);
            self.code_nav_loaded(&nav, wt, &new, cx);
        }
        for (abs, _, key) in self.file_windows.iter_mut() {
            if let Some((w, rel)) = key.as_mut() {
                if w.as_path() == wt {
                    if let Some(n) = map(rel) {
                        *abs = wt.join(&n);
                        *rel = n;
                    }
                }
            }
        }
        let open = self.workspace.read(cx).file_open.clone();
        // 树里点选的那一行跟着换名(打开的文件也会换,一起换掉它记的那份)
        if let Some((sel, at)) = self.tree_selected.as_mut() {
            if let Some(n) = map(sel) {
                *sel = n;
            }
            if let Some(n) = at.as_deref().and_then(map) {
                *at = Some(n);
            }
        }
        if let Some(n) = open.as_deref().and_then(map) {
            // 树里的高亮跟着挪过去,所在的目录展开(挪进了折着的文件夹也看得见)
            *self.file_tree_revealed.borrow_mut() = None;
            self.workspace.update(cx, |ws, cx| {
                ws.reveal_file(&n, cx);
                ws.set_current_file(Some(n), cx)
            });
        }
        cx.notify();
    }

    /// 删除(移到废纸篓):先确认 —— 文件夹说里面有几项;有没存的修改的文件也点名说会丢。
    pub(crate) fn delete_tree_path(&mut self, rel: String, is_dir: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wt) = self.workspace.read(cx).active_worktree_info().map(|w| w.path.clone()) else { return };
        let unsaved: Vec<String> = self
            .file_buffers
            .iter()
            .filter(|(k, b)| k.0 == wt && fs_ops::is_under(&k.1, &rel) && b.read(cx).edited)
            .map(|(k, _)| name_of(&k.1).to_string())
            .collect();
        const CAP: usize = 10_000;
        let (wt2, rel2) = (wt.clone(), rel.clone());
        let count = cx.background_executor().spawn(async move { if is_dir { Some(fs_ops::count_entries(&wt2, &rel2, CAP)) } else { None } });
        cx.spawn_in(window, async move |this, cx| {
            let count = count.await;
            let t = &crate::i18n::t().file;
            let name = name_of(&rel).to_string();
            let mut detail = Vec::new();
            if let Some(n) = count {
                detail.push((t.delete_items)(n, n >= CAP));
            }
            if !unsaved.is_empty() {
                detail.push((t.delete_unsaved)(&unsaved.join("、")));
            }
            detail.push(t.delete_detail.to_string());
            let detail = detail.join("\n");
            // 调试版验收用:GTREE_DEBUG_AUTOCONFIRM=1 跳过确认(确认框的文字照样打进日志)
            if cfg!(debug_assertions) && std::env::var("GTREE_DEBUG_AUTOCONFIRM").is_ok() {
                tracing::info!("delete-confirm: {} | {}", (t.delete_title)(&name), detail.replace('\n', " / "));
            } else {
                let Ok(answer) = this.update_in(cx, |_, window, cx| {
                    window.prompt(PromptLevel::Warning, &(t.delete_title)(&name), Some(&detail), &[t.delete_ok, crate::i18n::t().common.cancel], cx)
                }) else {
                    return;
                };
                if answer.await != Ok(0) {
                    return;
                }
            }
            let Ok(task) = this.update(cx, |this, cx| this.workspace.update(cx, |ws, cx| ws.fs_op(FsOp::Delete { rel: rel.clone(), permanent: false }, cx))) else {
                return;
            };
            let mut res = task.await;
            if let FsOpResult::TrashUnavailable(why) = &res {
                // 进不了废纸篓(网络盘、没有废纸篓的卷…):再问一次,说清楚这下找不回来
                let why = why.clone();
                let Ok(answer) = this.update_in(cx, |_, window, cx| {
                    window.prompt(
                        PromptLevel::Critical,
                        &(t.delete_permanent_title)(&name),
                        Some(&(t.delete_permanent_detail)(&why)),
                        &[t.delete_permanent_ok, crate::i18n::t().common.cancel],
                        cx,
                    )
                }) else {
                    return;
                };
                if answer.await != Ok(0) {
                    return;
                }
                let Ok(task) = this.update(cx, |this, cx| this.workspace.update(cx, |ws, cx| ws.fs_op(FsOp::Delete { rel: rel.clone(), permanent: true }, cx))) else {
                    return;
                };
                res = task.await;
            }
            let _ = this.update_in(cx, |this, window, cx| match res {
                FsOpResult::Done => this.sync_deleted(&wt, &rel, cx),
                FsOpResult::Failed(msg) | FsOpResult::TrashUnavailable(msg) => {
                    window.push_notification(gpui_component::notification::Notification::new().message((t.op_failed)(&msg)), cx);
                }
            });
        })
        .detach();
    }

    /// 删掉了:关掉它(或它下面)的标签 —— 没存的修改在确认时已经说过会丢。内容在下一帧没人用了就放掉。
    fn sync_deleted(&mut self, wt: &Path, rel: &str, cx: &mut Context<Self>) {
        let gone = |p: &str| fs_ops::is_under(p, rel);
        for (k, b) in &self.file_buffers {
            if k.0 == wt && gone(&k.1) {
                // 别让「关掉前要不要保存」再问一遍
                b.update(cx, |b, _| b.edited = false);
            }
        }
        if let Some(l) = self.main_layouts.get_mut(wt) {
            l.close_files(gone);
        }
        if self.workspace.read(cx).file_open.as_deref().is_some_and(gone) {
            self.workspace.update(cx, |ws, cx| ws.set_current_file(None, cx));
        }
        self.ai_focus_pending = true;
        cx.notify();
    }

    /// 文件树里把文件拖到一个文件夹上(拖到文件上 = 它所在的文件夹):挪过去。
    pub(crate) fn tree_move_into(&mut self, drag: &super::panes::FileRowDrag, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wt) = self.workspace.read(cx).active_worktree_info().map(|w| w.path.clone()) else { return };
        if drag.wt != wt || parent_of(&drag.rel) == dir || fs_ops::is_under(&dir, &drag.rel) {
            return;
        }
        let to = if dir.is_empty() { name_of(&drag.rel).to_string() } else { format!("{dir}/{}", name_of(&drag.rel)) };
        let from = drag.rel.clone();
        let task = self.workspace.update(cx, |ws, cx| ws.fs_op(FsOp::Rename { from: from.clone(), to: to.clone() }, cx));
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| match res {
                FsOpResult::Done => this.sync_renamed(&wt, &from, &to, window, cx),
                FsOpResult::Failed(msg) | FsOpResult::TrashUnavailable(msg) => {
                    window.push_notification(gpui_component::notification::Notification::new().message((crate::i18n::t().file.op_failed)(&msg)), cx);
                }
            });
        })
        .detach();
    }
}
