//! 一个打开着的文件的内容(「文档」),所有显示它的地方共享这一份。
//!
//! 主区域里同一个文件可以开在好几块里(拆分编辑器),「在新窗口打开」的窗口也是它:每处有自己的编辑器
//! (自己的滚动、选区、查找条),内容只有这一份 —— 一处改了,别处跟着变(各自在下一次画的时候拉过去,
//! 见 `views/file_tab.rs` 的 `pull`);存盘一次;「有没有没存的修改」也只有一个。
//!
//! 读写磁盘都在后台。`base` 是载入 / 上次保存时磁盘上的样子:`text` 跟它比 = 有没有没存的修改;
//! 保存前磁盘跟它比 = 别人(AI)有没有改过(改过就不覆盖,提示冲突)。

use std::path::PathBuf;

use gpui::{Context, EntityId, EventEmitter};

/// 文件页顶上的提示。
pub(crate) enum FileNote {
    /// 打开后磁盘上的文件被别处改过,这次没存;让用户选重新载入还是覆盖
    Conflict,
    Failed(String),
}

/// 读出来是什么。
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum BufKind {
    Loading,
    Text,
    /// 直接看图(绝对路径)。svg 点「看源码」时按文本读
    Image(PathBuf),
    /// PDF 预览插件接手(绝对路径)
    Pdf(PathBuf),
    /// 二进制 / 过大 / 读不到
    Error(String),
}

pub(crate) enum BufEvent {
    /// 存上了(工作区该刷新 git 状态了)
    Saved,
}

pub(crate) struct FileBuffer {
    /// 哪个 worktree(保存写回这里,哪怕之后切了 worktree)
    pub dir: PathBuf,
    pub rel: String,
    pub kind: BufKind,
    /// svg 这种本身是文本的图片:true = 看图,false = 看源码(能改)
    pub as_image: bool,
    pub base: String,
    /// 现在的内容(哪一处改的都算)
    pub text: String,
    /// 内容是原样读到的(合法 UTF-8)。不是的话只能看、不能存
    pub lossless: bool,
    /// 大文件(2–20MB,见 `filetree::LARGE_TEXT`):只读,不高亮、不算 git 改动竖条、不建符号大纲 / 跳到定义
    pub large: bool,
    /// 超过 20MB 没读(`kind` 是 `Error`):文件页给「用默认程序打开」
    pub too_large: bool,
    /// 从磁盘(重新)读进来一次加一:各处的编辑器看到它变了就整份重灌
    pub version: u64,
    /// 改一次加一:各处的编辑器看到它变了、又不是自己改的,就把改动拉过去
    pub edit_gen: u64,
    /// 最近一次是哪个编辑器改的(它自己不用再拉)
    pub last_editor: Option<EntityId>,
    /// `text != base`
    pub edited: bool,
    pub note: Option<FileNote>,
    /// 读文件的次数(过期的结果丢掉)
    load_seq: u64,
    /// HEAD 里这个文件的内容(编辑器行号旁改动标记的基准)。None = 不在 HEAD 里 / 不是仓库 / 还没读到 —— 不画标记
    pub head: Option<std::sync::Arc<str>>,
    /// 现在的内容相对 `head` 的行级改动(新增 / 修改 / 删除各是一块),见 `views/git_gutter.rs`
    pub changes: std::sync::Arc<Vec<gtree_core::DiffHunk>>,
    /// 算改动的后台任务(防抖:再改就换掉上一个)
    changes_task: Option<gpui::Task<()>>,
}

impl EventEmitter<BufEvent> for FileBuffer {}

impl FileBuffer {
    pub fn new(dir: PathBuf, rel: String) -> Self {
        Self {
            dir,
            rel,
            kind: BufKind::Loading,
            as_image: true,
            base: String::new(),
            text: String::new(),
            lossless: true,
            large: false,
            too_large: false,
            version: 0,
            edit_gen: 0,
            last_editor: None,
            edited: false,
            note: None,
            load_seq: 0,
            head: None,
            changes: Default::default(),
            changes_task: None,
        }
    }

    pub fn abs(&self) -> PathBuf {
        self.dir.join(&self.rel)
    }

    pub fn editable(&self) -> bool {
        self.kind == BufKind::Text && self.lossless && !self.large
    }

    /// 某个编辑器里改了:记下新内容。和现在的一样(别处的改动刚被拉过来时自己又报一次)就当没发生,返回 false。
    pub fn edit_from(&mut self, editor: EntityId, text: &str, cx: &mut Context<Self>) -> bool {
        if text == self.text {
            return false;
        }
        self.text = text.to_string();
        self.edit_gen += 1;
        self.last_editor = Some(editor);
        self.edited = self.text != self.base;
        // 输入时改动标记跟着变:停手 300ms 再算(每个键都算一遍大文件白烧)
        self.refresh_changes(std::time::Duration::from_millis(300), false, cx);
        cx.notify();
        true
    }

    /// 重算改动标记:等 `delay`(防抖),在后台 diff `head` 和**现在的内容**(没存的修改也算)。
    /// `reload_head`:顺便重读 HEAD 里的版本(载入、回到前台时 —— 期间可能提交过)。
    pub fn refresh_changes(&mut self, delay: std::time::Duration, reload_head: bool, cx: &mut Context<Self>) {
        // 大文件不算:diff 几 MB 的两份全文每次都要几百毫秒,竖条也不画
        if self.kind != BufKind::Text || self.large {
            return;
        }
        self.changes_task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Ok((dir, rel, text, head)) = this.read_with(cx, |b, _| (b.dir.clone(), b.rel.clone(), b.text.clone(), b.head.clone())) else {
                return;
            };
            let (head, hunks) = cx
                .background_executor()
                .spawn(async move {
                    let head: Option<std::sync::Arc<str>> =
                        if reload_head { gtree_core::diff::head_text(&dir, &rel).map(Into::into) } else { head };
                    let hunks = head.as_deref().map(|h| gtree_core::diff::line_hunks(h, &text).0).unwrap_or_default();
                    (head, hunks)
                })
                .await;
            let _ = this.update(cx, |b, cx| {
                b.head = head;
                b.changes = std::sync::Arc::new(hunks);
                b.changes_task = None;
                cx.notify();
            });
        }));
    }

    /// 从磁盘读(打开、窗口回到前台、点「重新载入」)。
    /// - 手上没有没存的修改:磁盘内容变了才换进来(版本加一,各处重灌);没变就什么都不动(光标、滚动都留着);
    /// - 有没存的修改:不覆盖它;磁盘也被别处改过的话提示冲突,让用户选。
    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.load_seq += 1;
        let seq = self.load_seq;
        let abs = self.abs();
        // 有插件接手的二进制格式:不当文本读
        if crate::plugins::viewer_for(&self.rel) == Some(crate::plugins::Plugin::PdfPreview) {
            self.set_kind(BufKind::Pdf(abs), cx);
            return;
        }
        if self.as_image && crate::state::workspace::is_image(&self.rel) {
            // 解出来的位图常驻内存(gif 每一帧都解),太大的不在这里看
            let max: u64 = if self.rel.to_lowercase().ends_with(".gif") { 8 << 20 } else { 30 << 20 };
            let kind = match std::fs::metadata(&abs) {
                Ok(m) if m.len() > max => BufKind::Error((crate::i18n::t().file.image_too_large)(m.len() / 1024)),
                Ok(_) => BufKind::Image(abs),
                Err(e) => BufKind::Error(crate::i18n::core_message(&e.to_string())),
            };
            self.set_kind(kind, cx);
            return;
        }
        let (dir, rel) = (self.dir.clone(), self.rel.clone());
        cx.spawn(async move |this, cx| {
            let t0 = std::time::Instant::now();
            let res = cx.background_executor().spawn(async move { gtree_core::filetree::read_text(&dir, &rel) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.load_seq != seq {
                    return;
                }
                this.too_large = res.as_ref().err().is_some_and(|e| e.downcast_ref::<gtree_core::filetree::TooLarge>().is_some());
                match res {
                    Ok((t, lossless)) => {
                        this.large = gtree_core::filetree::is_large_text(t.len() as u64);
                        if this.large {
                            this.changes = Default::default();
                            tracing::info!(file = %this.rel, kb = t.len() / 1024, read_ms = t0.elapsed().as_millis() as u64, "large file read");
                        }
                        this.loaded(t, lossless, cx)
                    }
                    Err(e) => this.set_kind(BufKind::Error(crate::i18n::core_message(&e.to_string())), cx),
                }
            });
        })
        .detach();
    }

    fn set_kind(&mut self, kind: BufKind, cx: &mut Context<Self>) {
        if self.kind != kind {
            self.kind = kind;
            self.version += 1;
            cx.notify();
        }
    }

    /// 磁盘上读到了 `disk`。
    fn loaded(&mut self, disk: String, lossless: bool, cx: &mut Context<Self>) {
        let first = self.kind != BufKind::Text;
        self.kind = BufKind::Text;
        self.lossless = lossless;
        // 改动标记:每次读盘(打开、回到前台)都重读 HEAD 的版本 —— 期间可能提交过。任务在这一轮之后才读内容
        self.refresh_changes(std::time::Duration::ZERO, true, cx);
        if self.edited && !first {
            // 手上有没存的修改:别拿磁盘内容盖掉它。磁盘没变就当没发生;变了(别处改过)就提示
            if disk != self.base {
                self.note = Some(FileNote::Conflict);
                cx.notify();
            }
            return;
        }
        if !first && disk == self.text {
            // 内容没变(重读、回到前台):别重灌 —— 各处的光标、选区和滚动位置都留着
            self.base = disk;
            return;
        }
        self.base = disk.clone();
        self.text = disk;
        self.edited = false;
        self.note = None;
        self.version += 1;
        cx.notify();
    }

    /// 文件改了名 / 挪了位置(文件树里):之后读写都按新路径;HEAD 里的基准按新路径重读(多半没有 —— 还没提交的改名)。
    pub fn renamed(&mut self, rel: String, cx: &mut Context<Self>) {
        self.rel = rel;
        self.refresh_changes(std::time::Duration::ZERO, true, cx);
        cx.notify();
    }

    /// 冲突提示里的「重新载入」:丢掉没存的修改,按磁盘重读。
    pub fn discard_and_reload(&mut self, cx: &mut Context<Self>) {
        self.edited = false;
        self.text = self.base.clone();
        self.note = None;
        self.version += 1;
        self.load(cx);
        cx.notify();
    }

    /// svg:看图 / 看源码切换。
    pub fn set_as_image(&mut self, as_image: bool, cx: &mut Context<Self>) {
        if self.as_image != as_image {
            self.as_image = as_image;
            self.kind = BufKind::Loading;
            self.load(cx);
            cx.notify();
        }
    }

    /// 存盘。`force`:用户看过冲突提示、选了「仍然覆盖」。
    /// 写在后台;只有磁盘上还是打开时的样子才写,否则提示冲突、不动文件(见 `write_text_if_unchanged`)。
    pub fn save(&mut self, force: bool, cx: &mut Context<Self>) {
        if !self.editable() || (!self.edited && !force) {
            return;
        }
        let (dir, rel, base, text) = (self.dir.clone(), self.rel.clone(), self.base.clone(), self.text.clone());
        cx.spawn(async move |this, cx| {
            let t = text.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    if force {
                        gtree_core::filetree::write_text(&dir, &rel, &t).map(|_| true)
                    } else {
                        gtree_core::filetree::write_text_if_unchanged(&dir, &rel, &base, &t)
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.note = match res {
                    Ok(true) => None,
                    Ok(false) => Some(FileNote::Conflict),
                    Err(ref e) => Some(FileNote::Failed(crate::i18n::core_message(&e.to_string()))),
                };
                if matches!(res, Ok(true)) {
                    this.base = text;
                    this.edited = this.text != this.base;
                    cx.emit(BufEvent::Saved);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// 把 `old` 改成 `new` 只需要动哪一段:(old 里的字节范围, 换成的文字)。两边一样返回 None。
/// 别处的改动拉进编辑器时只替换这一段,光标、滚动、撤销记录都不受影响(整份 `set_value` 会全部重置)。
pub(crate) fn diff_span(old: &str, new: &str) -> Option<(std::ops::Range<usize>, String)> {
    if old == new {
        return None;
    }
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(pre) || !new.is_char_boundary(pre) {
        pre -= 1;
    }
    let max_suf = (a.len() - pre).min(b.len() - pre);
    let mut suf = a.iter().rev().zip(b.iter().rev()).take(max_suf).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(a.len() - suf) || !new.is_char_boundary(b.len() - suf) {
        suf -= 1;
    }
    Some((pre..a.len() - suf, new[pre..b.len() - suf].to_string()))
}

#[cfg(test)]
mod tests {
    use super::diff_span;

    fn apply(old: &str, new: &str) -> String {
        match diff_span(old, new) {
            None => old.to_string(),
            Some((r, t)) => format!("{}{}{}", &old[..r.start], t, &old[r.end..]),
        }
    }

    #[test]
    fn 只换改了的那一段() {
        assert_eq!(diff_span("abc", "abc"), None);
        assert_eq!(diff_span("hello world", "hello brave world"), Some((6..6, "brave ".into())));
        assert_eq!(diff_span("abcdef", "abef"), Some((2..4, String::new())));
        assert_eq!(diff_span("", "x"), Some((0..0, "x".into())));
        for (a, b) in [("中文测试", "中文好测试"), ("aaa", "aa"), ("aa", "aaa"), ("ab中", "ab文"), ("x\ny\n", "x\nz\ny\n"), ("é", "e")] {
            assert_eq!(apply(a, b), b, "{a:?} → {b:?}");
        }
    }
}
