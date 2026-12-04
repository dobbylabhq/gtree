//! 内嵌终端里的图片:按住 ⌘ 悬停图片路径(`/tmp/x.png`、`~/Desktop/a.jpg`、相对当前目录的)或
//! Claude Code 的「[Image #N]」出下划线,⌘ 点击在 gtree 里弹出预览(按窗口缩放、下面写路径、可在访达中显示)。
//!
//! 以前终端里只看得到文字:agent 截了图、你粘了图,想看还得自己去 Finder 里找。
//! 识别和点击是 gpui-term 的通用口子(`Terminal::set_link_patterns` / `TerminalView::set_link_handler`),
//! 这里只放 gtree 的规则和「[Image #N]」→ 文件(`gtree_core::claude_images`)。

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    anchored, deferred, div, img, point, px, relative, App, Context, Entity, FontWeight, IntoElement, KeyDownEvent, ObjectFit, Pixels, Point,
    WeakEntity, Window,
};
use gpui_component::notification::{Notification, NotificationType};
use gpui_component::{h_flex, v_flex, ActiveTheme, WindowExt as _};
use gpui_term::{Terminal, TerminalView};

use super::common::licon;
use super::root::{ActiveTab, RootView};

/// 图片文件的路径:可带 `~` / `./` / `../` 开头,到空白、引号、括号为止,以常见图片扩展名结尾(不分大小写)。
/// 中文 / 全角标点(`：` `，` `「` `（` `“` …)也算边界:Agent 常写「列表页全貌:/private/…/a.png」,冒号前后不空格,
/// 不挡的话前面的「列表页全貌:」被并进路径,⌘ 悬停预览说「找不到」(2026-11-16 用户报过)。中文文件名照样认(汉字不在这些范围里)。
pub(crate) const IMAGE_PATH_PATTERN: &str =
    r#"(?:~|\.{1,2})?/?[^\s"'<>()\[\]{}|,;`\x{2018}-\x{201F}\x{2026}\x{3000}-\x{303F}\x{FF01}-\x{FF0F}\x{FF1A}-\x{FF20}\x{FF3B}-\x{FF40}\x{FF5B}-\x{FF65}]+\.(?i:png|jpe?g|gif|webp|bmp|svg|tiff?|ico|heic)"#;
/// Claude Code 里粘贴的图片,终端里显示成这样
pub(crate) const IMAGE_REF_PATTERN: &str = r"\[Image #[0-9]+\]";

/// 文件(可带行列):`src/main.rs:20:5`、`./a/b.toml`、`/abs/x.rs:3`、`~/notes.md`。要有扩展名(不然满屏的单词都算);
/// 只看字面,文件真存在才算链接(`set_link_filter`),⌘ 点在编辑器里打开、定位到那一行(`views/open_paths.rs`)。
pub(crate) const FILE_POS_PATTERN: &str =
    r#"(?:~|\.{1,2})?/?(?:[^\s"'<>()\[\]{}|,;`:\x{2018}-\x{201F}\x{2026}\x{3000}-\x{303F}\x{FF01}-\x{FF0F}\x{FF1A}-\x{FF20}\x{FF3B}-\x{FF40}\x{FF5B}-\x{FF65}]+/)*[^\s"'<>()\[\]{}|,;`:/\x{2018}-\x{201F}\x{2026}\x{3000}-\x{303F}\x{FF01}-\x{FF0F}\x{FF1A}-\x{FF20}\x{FF3B}-\x{FF40}\x{FF5B}-\x{FF65}]+\.[A-Za-z0-9_]+(?::[0-9]+){0,2}"#;

const IMAGE_EXTS: [&str; 12] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "tif", "tiff", "ico", "heic", "heif"];

fn is_url(text: &str) -> bool {
    text.contains("://") || text.starts_with("mailto:")
}

/// 终端里的 `conversation://<id>` 链接(Antigravity 等 agent 的子对话 / 会话引用)→ 会话 id。
pub(crate) fn parse_conversation_url(text: &str) -> Option<String> {
    let rest = text.strip_prefix("conversation://")?;
    let rest = rest.split_once(['?', '#']).map_or(rest, |(a, _)| a);
    let id = rest.trim().trim_end_matches('/');
    if id.is_empty() || id.contains(['/', '\\']) || id.contains("..") {
        return None;
    }
    Some(id.to_string())
}

/// 图片路径(不带行号):还走原来的预览
fn is_image_path(text: &str) -> bool {
    std::path::Path::new(text).extension().and_then(|e| e.to_str()).is_some_and(|e| IMAGE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// 终端里的文字 → 要在编辑器里打开的文件(存在才算)。
/// - `file://…`(含 OSC-8 超链接、可带 `#L10-L20` / `:10:5`):解码后走 gtree 内置编辑器,不再甩给系统外部编辑器;
/// - 其它网址(`https://` / `conversation://`)、「[Image #N]」、不带行号的图片路径不归这里。
pub(crate) fn file_target(text: &str, cwd: &std::path::Path) -> Option<crate::open_request::OpenRequest> {
    if text.starts_with("file://") {
        let req = crate::open_request::from_url(text)?;
        if req.line.is_none() && is_image_path(&req.path.to_string_lossy()) {
            return None;
        }
        return req.path.exists().then_some(req);
    }
    if is_url(text) || text.starts_with("[Image #") {
        return None;
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let req = crate::open_request::parse_target(text, cwd, home.as_deref());
    if req.line.is_none() && is_image_path(&req.path.to_string_lossy()) {
        return None;
    }
    req.path.is_file().then_some(req)
}

/// 太大的不在这里解(和文件页看图同一个上限):解出来的位图常驻内存
const MAX_BYTES: u64 = 30 << 20;

/// 「[Image #N]」属于哪个会话:开着的终端 tab 按 tab 标记去 agent 状态里查(会话 id 要等 hook 报上来),
/// 回放的历史会话直接知道。
#[derive(Clone)]
pub(crate) enum SessionOf {
    Tab { tab: String, repo_root: PathBuf },
    Session(String),
}

impl SessionOf {
    fn session_id(&self) -> Option<String> {
        match self {
            SessionOf::Session(s) => Some(s.clone()),
            SessionOf::Tab { tab, repo_root } => gtree_core::agent::load_sessions(&repo_root.join(".git"))
                .into_iter()
                .find(|a| a.tab == *tab)
                .map(|a| a.session),
        }
    }
}

/// 按住 ⌘ 悬停时浮在鼠标旁边的小预览(不用点)。
pub(crate) struct HoverPreview {
    path: Option<PathBuf>,
    label: String,
    /// 开始悬停时鼠标在窗口里的位置(卡片贴着它浮出,鼠标在同一个链接上挪动时不跟着跑)
    at: Point<Pixels>,
}

/// 悬停预览的图片框大小(固定尺寸,图片按它缩放)
const HOVER_W: f32 = 360.;
const HOVER_H: f32 = 240.;

pub(crate) struct ImagePreview {
    /// 找到的文件;None = 没找到(「[Image #N]」被 Claude Code 清理了之类)
    path: Option<PathBuf>,
    /// 终端里点的那段文字(找不到时告诉人点的是什么)
    label: String,
}

/// 终端里点的文字 → 图片文件。不是图片规则认出来的(网址)返回 None,交还给终端用浏览器打开。
fn resolve(text: &str, cwd: &std::path::Path, of: &SessionOf) -> Option<Option<PathBuf>> {
    if text.starts_with("file://") {
        let req = crate::open_request::from_url(text)?;
        if req.line.is_none() && is_image_path(&req.path.to_string_lossy()) {
            return Some(req.path.is_file().then_some(req.path));
        }
        return None;
    }
    if text.contains("://") || text.starts_with("mailto:") {
        return None;
    }
    if let Some(n) = text.strip_prefix("[Image #").and_then(|s| s.strip_suffix(']')).and_then(|s| s.parse::<u32>().ok()) {
        let session = of.session_id();
        return Some(gtree_core::claude_images::pasted_image(cwd, session.as_deref(), n));
    }
    let p = if let Some(rest) = text.strip_prefix("~/") {
        PathBuf::from(std::env::var_os("HOME")?).join(rest)
    } else if text.starts_with('/') {
        PathBuf::from(text)
    } else {
        cwd.join(text)
    };
    Some(p.is_file().then_some(p))
}

/// 给一个内嵌终端加上「图片 / 本地文件 / 对话链接能点」:
/// - `file://…` 与本地代码路径:⌘ 点击在 gtree 内置编辑器打开(图片则内置预览),绝不甩给外部编辑器;
/// - `conversation://<id>`:⌘ 点击切到已有标签或在 gtree 内置只读回放里查看;
/// - 其它网址(`http(s)://` / `mailto:`):交还给系统浏览器。
pub(crate) fn attach(terminal: &Entity<Terminal>, view: &Entity<TerminalView>, cwd: PathBuf, of: SessionOf, root: WeakEntity<RootView>, cx: &mut App) {
    terminal.update(cx, |t, _| t.set_link_patterns(&[IMAGE_PATH_PATTERN, IMAGE_REF_PATTERN, FILE_POS_PATTERN]));
    let (hover_cwd, hover_of, hover_root) = (cwd.clone(), of.clone(), root.clone());
    let filter_cwd = cwd.clone();
    view.update(cx, |v, _| {
        // 网址、图片照旧;只有「文件:行」这条规则认出来的,要文件真存在才算链接(不然 e.g. 这类字也出下划线)
        v.set_link_filter(move |text| {
            is_url(text) || text.starts_with("[Image #") || is_image_path(text) || file_target(text, &filter_cwd).is_some()
        });
        // ⌘ 悬停:就在鼠标旁边浮出预览;松开 ⌘ / 移开 / 离开终端就收起
        v.set_link_hover_handler(move |text, at, window, cx| {
            let text = text.filter(|t| file_target(t, &hover_cwd).is_none());
            let hover = text.and_then(|t| resolve(t, &hover_cwd, &hover_of).map(|p| HoverPreview { path: p, label: t.to_string(), at }));
            let root = hover_root.clone();
            window.defer(cx, move |_window, cx| {
                let _ = root.update(cx, |this, cx| {
                    this.image_hover = hover;
                    cx.notify();
                });
            });
        });
        v.set_link_handler(move |text, window, cx| {
            // Agent 对话链接(`conversation://<id>`):在 gtree 内置回放查看(或切到对应标签),绝不交给系统 open_url
            if let Some(id) = parse_conversation_url(text) {
                let root = root.clone();
                let cwd = cwd.clone();
                window.defer(cx, move |window, cx| {
                    let _ = root.update(cx, |this, cx| this.open_conversation_link(id, cwd, window, cx));
                });
                return true;
            }
            // 文件(含 `file://` OSC-8 与 `path:line:col`):在主区域的内置编辑器里打开,和 `gtree <路径>` 同一个入口
            if let Some(req) = file_target(text, &cwd) {
                let root = root.clone();
                window.defer(cx, move |window, cx| {
                    let _ = root.update(cx, |this, cx| this.open_requests(vec![req], window, cx));
                });
                return true;
            }
            if let Some(found) = resolve(text, &cwd, &of) {
                let (root, label) = (root.clone(), text.to_string());
                // 这时终端视图正被 update(它在处理鼠标),推到这一轮之后再动 RootView
                window.defer(cx, move |window, cx| {
                    let _ = root.update(cx, |this, cx| this.open_image_preview(found, label, window, cx));
                });
                return true;
            }
            // `file://` 但文件不存在:交给 `open_requests` 弹出 gtree 的「找不到文件」提示,
            // 绝不返回 false 让系统用外部编辑器打开
            if text.starts_with("file://") {
                if let Some(req) = crate::open_request::from_url(text) {
                    let root = root.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = root.update(cx, |this, cx| this.open_requests(vec![req], window, cx));
                    });
                }
                return true;
            }
            false
        })
    });
}

impl RootView {
    /// 打开终端里点击的 `conversation://<id>` 链接:
    /// 1. 已经开在 gtree 某个终端标签里 → 直接切过去;
    /// 2. 否则在后台找本地记录(Antigravity transcript 或 Claude/Codex 索引)→ 在内置只读回放里打开;
    /// 3. 找不到 → 弹轻提示,不静默吞掉。
    pub(crate) fn open_conversation_link(&mut self, id: String, cwd: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((workdir, ix)) = self.session_tab(&id, cx) {
            let root = self.network.read(cx).project_root_of(&workdir);
            self.jump_to(workdir.clone(), root, None, window, cx);
            self.reveal_term(&workdir, ix);
            cx.notify();
            return;
        }
        let index = self.history.read(cx).index_handle();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn({
                    let id = id.clone();
                    async move {
                        if let Some(h) = home.as_deref() {
                            if let Some(s) = gtree_core::claude_sessions::antigravity_session_summary(&id, h, Some(cwd.clone())) {
                                return Some(s);
                            }
                        }
                        if let Some(index) = index {
                            let mut idx = index.lock().unwrap_or_else(|e| e.into_inner());
                            idx.refresh();
                            if let Some(s) = idx.session(&id) {
                                return Some(s);
                            }
                        }
                        None
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match found {
                Some(summary) => {
                    this.set_tab(ActiveTab::Chat, cx);
                    this.select_history(Some(summary), false, cx);
                }
                None => {
                    let msg = (crate::i18n::t().root.open_missing)(&format!("conversation://{id}"));
                    let n = Notification::new().with_type(NotificationType::Warning).message(msg);
                    window.push_notification(n, cx);
                }
            });
        })
        .detach();
    }
    pub(crate) fn open_image_preview(&mut self, path: Option<PathBuf>, label: String, window: &mut Window, cx: &mut Context<Self>) {
        // 点开大图了,悬停的小预览收起
        self.image_hover = None;
        self.image_preview = Some(ImagePreview { path, label });
        window.focus(&self.image_preview_focus, cx);
        cx.notify();
    }

    pub(crate) fn close_image_preview(&mut self, cx: &mut Context<Self>) {
        if self.image_preview.take().is_some() {
            // 焦点还给终端,接着打字
            self.ai_focus_pending = true;
            cx.notify();
        }
    }

    pub(crate) fn render_image_preview(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, bg, accent) = (theme.foreground, theme.muted_foreground, theme.border, theme.popover, theme.accent);
        let t = &crate::i18n::t().ai;
        let Some(p) = self.image_preview.as_ref() else { return div().into_any_element() };
        let size = p.path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len());
        let body = match (&p.path, size) {
            // 图片要拿到**确定的**宽高才会缩放:flex_1 分到的高度对子元素来说不算确定,img 会按原尺寸排、
            // 撑出预览框(手机截图那种又高又大的图就整张铺出去,用户报过)。外框定位、图片绝对定位铺满它
            // 图片的框按窗口算出像素宽高(面板占窗口 80%,减去内边距和下面那行):百分比在这里算不出确定的高度,
            // 长图会按宽度铺满、下半截被裁掉(用户报过)
            (Some(path), Some(n)) if n <= MAX_BYTES => {
                let vp = window.viewport_size();
                let (w, h) = (f32::from(vp.width) * 0.8 - 24., f32::from(vp.height) * 0.8 - 24. - 36.);
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(img(path.clone()).w(px(w.max(80.))).h(px(h.max(80.))).object_fit(ObjectFit::ScaleDown))
                    .into_any_element()
            }
            (Some(_), Some(n)) => message((crate::i18n::t().file.image_too_large)(n / 1024), muted),
            _ => message((t.image_missing)(&p.label), muted),
        };
        let caption = p.path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| p.label.clone());
        let reveal = p.path.clone();
        let panel = v_flex()
            .occlude()
            .w(relative(0.8))
            .h(relative(0.8))
            .p_3()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(bg)
            .shadow_lg()
            .child(body)
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .child(licon("image").size_3p5().flex_none().text_color(muted))
                    .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(fg).child(caption))
                    .when_some(reveal, |d, path| {
                        d.child(
                            div()
                                .id("image-preview-reveal")
                                .flex_none()
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .border_1()
                                .border_color(border)
                                .text_color(fg)
                                .cursor_pointer()
                                .hover(move |s| s.bg(accent))
                                .child(crate::i18n::t().file.m_reveal)
                                .on_click(move |_, _, cx| cx.reveal_path(&path)),
                        )
                    })
                    .child(
                        div()
                            .id("image-preview-close")
                            .flex_none()
                            .p_1()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(muted)
                            .hover(move |s| s.bg(accent).text_color(fg))
                            .child(licon("x").size_3p5())
                            .on_click(cx.listener(|this, _, _, cx| this.close_image_preview(cx))),
                    ),
            );
        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .track_focus(&self.image_preview_focus)
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| {
                    if ev.keystroke.key == "escape" {
                        this.close_image_preview(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .id("image-preview-scrim")
                        .absolute()
                        .size_full()
                        .bg(gpui::black().opacity(0.35))
                        .on_click(cx.listener(|this, _, _, cx| this.close_image_preview(cx))),
                )
                .child(h_flex().absolute().size_full().items_center().justify_center().child(panel)),
        )
        .with_priority(3)
        .into_any_element()
    }
}

impl RootView {
    /// ⌘ 悬停的小预览:贴着鼠标右下方浮出,靠窗口边时收回窗口里;不挡鼠标(它只是看看)。
    pub(crate) fn render_image_hover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (fg, muted, border, bg) = (theme.foreground, theme.muted_foreground, theme.border, theme.popover);
        let Some(h) = self.image_hover.as_ref() else { return div().into_any_element() };
        let size = h.path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len());
        let picture = match (&h.path, size) {
            // 宽高写死像素:百分比(size_full)在浮层里算不出确定的高度,长图会按宽度铺满、下半截被裁掉
            // 外层用弹性居中容器(同大图那份):普通块容器里 img 的高度在浮层里会被按内容撑开、溢出卡片
            (Some(path), Some(n)) if n <= MAX_BYTES => div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(HOVER_W))
                .h(px(HOVER_H))
                .overflow_hidden()
                .child(img(path.clone()).flex_none().w(px(HOVER_W)).h(px(HOVER_H)).object_fit(ObjectFit::ScaleDown))
                .into_any_element(),
            (Some(_), Some(n)) => small_note((crate::i18n::t().file.image_too_large)(n / 1024), muted),
            _ => small_note((crate::i18n::t().ai.image_missing)(&h.label), muted),
        };
        let name = h
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| h.label.clone());
        deferred(
            anchored().position(h.at + point(px(14.), px(18.))).snap_to_window_with_margin(px(8.)).child(
                v_flex()
                    .p_1p5()
                    .gap_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .shadow_lg()
                    .child(picture)
                    .child(
                        h_flex()
                            .max_w(px(HOVER_W))
                            .gap_1()
                            .items_center()
                            .text_xs()
                            .child(div().flex_1().min_w_0().truncate().text_color(fg).child(name))
                            .child(div().flex_none().text_color(muted).child(crate::i18n::t().ai.image_click_hint)),
                    ),
            ),
        )
        .with_priority(3)
        .into_any_element()
    }
}

fn small_note(text: String, muted: gpui::Hsla) -> gpui::AnyElement {
    div().w(px(HOVER_W)).p_2().text_xs().text_color(muted).child(text).into_any_element()
}

fn message(text: String, muted: gpui::Hsla) -> gpui::AnyElement {
    v_flex().flex_1().items_center().justify_center().text_sm().text_color(muted).child(text).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{resolve, SessionOf};
    use std::path::Path;

    #[test]
    fn 中文标签和全角冒号不并进路径() {
        let img = regex::Regex::new(super::IMAGE_PATH_PATTERN).unwrap();
        let file = regex::Regex::new(super::FILE_POS_PATTERN).unwrap();
        let line = "- 列表页全貌：/private/tmp/x/list-zh-1280-full.png";
        assert_eq!(img.find(line).unwrap().as_str(), "/private/tmp/x/list-zh-1280-full.png");
        assert_eq!(file.find("见「src/main.rs:20」").unwrap().as_str(), "src/main.rs:20");
        // 中文文件名照样认
        assert_eq!(img.find("截图 ./设计稿/首页.png 已更新").unwrap().as_str(), "./设计稿/首页.png");
    }

    #[test]
    fn 网址交还给终端_路径按当前目录和家目录展开() {
        let of = SessionOf::Session("s".into());
        assert!(resolve("https://a.com/x.png", Path::new("/w"), &of).is_none(), "网址交还给终端");
        let dir = std::env::temp_dir().join(format!("gtree-imgprev-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("shots")).unwrap();
        std::fs::write(dir.join("shots/a.png"), b"x").unwrap();
        std::fs::write(dir.join("Feed.tsx"), b"export const x = 1;").unwrap();
        assert_eq!(resolve("shots/a.png", &dir, &of), Some(Some(dir.join("shots/a.png"))));
        assert_eq!(resolve("shots/none.png", &dir, &of), Some(None), "认得是图片路径,只是文件不在");

        // file:// 代码链接走 gtree 内置编辑器(支持 #L 行号),file:// 图片走内置预览
        let code_url = format!("file://{}#L12-L20", dir.join("Feed.tsx").display());
        let target = super::file_target(&code_url, &dir).unwrap();
        assert_eq!(target.path, dir.join("Feed.tsx"));
        assert_eq!(target.line, Some(12));
        let img_url = format!("file://{}", dir.join("shots/a.png").display());
        assert!(super::file_target(&img_url, &dir).is_none(), "file:// 图片不进代码编辑器");
        assert_eq!(resolve(&img_url, &dir, &of), Some(Some(dir.join("shots/a.png"))));

        // conversation:// 对话链接解析
        assert_eq!(
            super::parse_conversation_url("conversation://39e6820b-2197-49f8-8882-8360296a71bd").as_deref(),
            Some("39e6820b-2197-49f8-8882-8360296a71bd")
        );
        assert!(super::parse_conversation_url("conversation://../evil").is_none());
        assert!(super::parse_conversation_url("https://a.com").is_none());

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
