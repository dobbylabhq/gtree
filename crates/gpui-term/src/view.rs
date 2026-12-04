//! 终端视图:焦点、键盘、输入法、复制粘贴、鼠标选区、滚轮。绘制在 [`crate::element`]。

use std::cell::Cell;
use std::rc::Rc;

use alacritty_terminal::index::Side;
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::TermMode;
use gpui::*;

use crate::element::TerminalElement;
use crate::keys::{self, KeyMode};
use crate::mouse::{self, MouseAction, MouseMods};
use crate::terminal::{dropped_paths_text, Link, Terminal};

/// 终端用的字体。
#[derive(Clone, Debug)]
pub struct TerminalFont {
    pub family: SharedString,
    pub size: Pixels,
    /// 行高 = 字号 × 这个倍数(取整到像素,避免行与行之间出现缝)
    pub line_height: f32,
}

impl Default for TerminalFont {
    fn default() -> Self {
        let family = if cfg!(target_os = "macos") {
            "Menlo"
        } else if cfg!(target_os = "windows") {
            "Consolas"
        } else {
            "DejaVu Sans Mono"
        };
        Self { family: family.into(), size: px(13.), line_height: 1.25 }
    }
}

/// 上一次绘制时的网格几何。鼠标坐标 → 行列要用它。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Grid {
    pub origin: Point<Pixels>,
    pub cell_width: Pixels,
    pub line_height: Pixels,
    pub columns: usize,
    pub lines: usize,
}

impl Grid {
    /// 像素位置 → (屏幕行, 列, 落在单元格的左半还是右半)。超出网格的夹到边上。
    fn cell_at(&self, pos: Point<Pixels>) -> (usize, usize, Side) {
        let x = f32::from(pos.x - self.origin.x).max(0.);
        let y = f32::from(pos.y - self.origin.y).max(0.);
        let cw = f32::from(self.cell_width);
        let col = ((x / cw) as usize).min(self.columns.saturating_sub(1));
        let line = ((y / f32::from(self.line_height)) as usize).min(self.lines.saturating_sub(1));
        let side = if x - col as f32 * cw < cw / 2. { Side::Left } else { Side::Right };
        (line, col, side)
    }
}

pub struct TerminalView {
    terminal: Entity<Terminal>,
    focus: FocusHandle,
    pub font: TerminalFont,
    /// 把 Option 当 Meta(Option+b 按词后退)。macOS 上默认关:Option 用来打特殊字符
    pub option_as_meta: bool,
    /// 输入法正在拼写、还没上屏的文字
    pub(crate) marked: Option<String>,
    pub(crate) grid: Rc<Cell<Option<Grid>>>,
    /// 触控板的滚动是像素级的,攒够一行才滚
    scroll_px: f32,
    /// 正在拖选(终端自己的选区,而不是报给程序)
    selecting: bool,
    /// 上一次报给程序的格子:拖动 / 移动只在换格子时报
    last_reported: Option<(usize, usize)>,
    /// 按住 Cmd 时鼠标下的链接:画下划线、光标变手形,点一下打开
    pub(crate) hovered_link: Option<Link>,
    /// 宿主接管链接点击(返回 true = 处理了);没接管的网址用浏览器打开
    link_handler: Option<Rc<dyn Fn(&str, &mut Window, &mut App) -> bool>>,
    /// 按住 Cmd 悬停的链接变了(换了一个 / 没了)时告诉宿主:链接文字和鼠标在窗口里的位置
    link_hover_handler: Option<Rc<dyn Fn(Option<&str>, Point<Pixels>, &mut Window, &mut App)>>,
    /// 宿主对认出来的链接再把一道关(返回 false = 不算链接:不画下划线、点了也不管)
    link_filter: Option<Rc<dyn Fn(&str) -> bool>>,
    /// 手机占着尺寸时,顶上留给宿主提示条(「手机正在用 · 点这里收回」)的高度
    pub remote_inset: Pixels,
    _subs: Vec<Subscription>,
}

impl TerminalView {
    /// 接管 Cmd+点击链接:拿到链接文字,返回 true 表示处理了(不再用浏览器打开)。
    /// 配合 [`Terminal::set_link_patterns`] 让文件路径之类的也能点。
    pub fn set_link_handler(&mut self, f: impl Fn(&str, &mut Window, &mut App) -> bool + 'static) {
        self.link_handler = Some(Rc::new(f));
    }

    /// 按住 Cmd 悬停的链接变了时回调(`None` = 没有了:松开 Cmd、移开、鼠标离开终端)。
    /// 宿主可以在鼠标旁边浮出预览(比如图片)。
    pub fn set_link_hover_handler(&mut self, f: impl Fn(Option<&str>, Point<Pixels>, &mut Window, &mut App) + 'static) {
        self.link_hover_handler = Some(Rc::new(f));
    }

    /// 认出来的链接要不要算:返回 false 的当没认出来(不画下划线、点了不打开)。
    /// 比如「`src/main.rs:20` 这种文字只有文件真存在时才算」—— 规则([`Terminal::set_link_patterns`])只看字面。
    pub fn set_link_filter(&mut self, f: impl Fn(&str) -> bool + 'static) {
        self.link_filter = Some(Rc::new(f));
    }

    pub fn new(terminal: Entity<Terminal>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let subs = vec![
            // 终端有新输出 → 重绘视图
            cx.observe(&terminal, |_, _, cx| cx.notify()),
            cx.on_focus_in(&focus, window, |this, _w, cx| {
                // 切到这个终端(换标签、点进来)= 电脑在用:手机占着尺寸的话收回来
                this.terminal.update(cx, |t, cx| {
                    t.set_focused(true);
                    t.desktop_claim(cx);
                });
                cx.notify();
            }),
            cx.on_focus_out(&focus, window, |this, _, _w, cx| {
                this.terminal.update(cx, |t, _| t.set_focused(false));
                cx.notify();
            }),
        ];
        Self {
            terminal,
            focus,
            font: TerminalFont::default(),
            option_as_meta: false,
            marked: None,
            grid: Rc::default(),
            scroll_px: 0.,
            selecting: false,
            last_reported: None,
            hovered_link: None,
            link_handler: None,
            link_hover_handler: None,
            link_filter: None,
            remote_inset: px(0.),
            _subs: subs,
        }
    }

    pub fn terminal(&self) -> &Entity<Terminal> {
        &self.terminal
    }

    /// 输入法上屏的文字,或其他要原样打进去的文本。
    pub(crate) fn commit_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.marked = None;
        if !text.is_empty() {
            let bytes = text.as_bytes().to_vec();
            self.terminal.update(cx, |t, cx| {
                t.desktop_claim(cx);
                t.input(bytes, cx)
            });
        }
        cx.notify();
    }

    fn key_down(&mut self, e: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        // 在电脑上按键 = 电脑在用:手机占着尺寸的话收回来(⌘ 组合多半是应用快捷键,不算)
        if !ks.modifiers.platform {
            self.terminal.update(cx, |t, cx| t.desktop_claim(cx));
        }
        if ks.modifiers.platform {
            match ks.key.as_str() {
                "c" => {
                    if let Some(text) = self.terminal.read(cx).selection_text() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        cx.stop_propagation();
                    }
                    return;
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.terminal.update(cx, |t, cx| {
                            t.desktop_claim(cx);
                            t.paste(&text, cx)
                        });
                    }
                    cx.stop_propagation();
                    return;
                }
                _ if self.terminal.read(cx).is_display_only() => return,
                _ => {}
            }
            // 其余 Cmd 组合:行首行尾那几个(见 keys::encode)往下走,别的是应用的快捷键
        }
        // 只显示的终端没有程序接收按键:方向键、翻页键直接翻回滚内容
        if self.terminal.read(cx).is_display_only() {
            let page = self.terminal.read(cx).size().lines as i32 - 1;
            let lines = match ks.key.as_str() {
                "up" => 1,
                "down" => -1,
                "pageup" => page,
                "pagedown" => -page,
                "home" => i32::MAX / 2,
                "end" => -(i32::MAX / 2),
                _ => return,
            };
            self.terminal.update(cx, |t, cx| t.scroll(lines, cx));
            cx.stop_propagation();
            return;
        }
        let mode = KeyMode {
            app_cursor: self.terminal.read(cx).mode().contains(TermMode::APP_CURSOR),
            option_as_meta: self.option_as_meta,
        };
        if let Some(bytes) = keys::encode(ks, mode) {
            self.terminal.update(cx, |t, cx| t.input(bytes, cx));
            // 截住:不让它再变成文字输入(否则回车会再打一个换行)
            cx.stop_propagation();
        }
        // 普通字符不截,交给文字输入通道(见 element.rs 的 InputHandler),输入法才能工作
    }

    /// 程序要不要鼠标事件。按住 Shift 时不给 —— 那是终端自己的选区(各终端的通行规则),
    /// 否则开了鼠标上报的程序里就没法选中文字复制了。
    fn reporting(&self, shift: bool, cx: &App) -> Option<TermMode> {
        let mode = self.terminal.read(cx).mode();
        (mode.intersects(TermMode::MOUSE_MODE) && !shift).then_some(mode)
    }

    fn report(&mut self, action: MouseAction, pos: Point<Pixels>, m: &Modifiers, mode: TermMode, cx: &mut Context<Self>) {
        let Some(grid) = self.grid.get() else { return };
        let (line, col, _) = grid.cell_at(pos);
        // 拖动 / 移动只在换了格子时报,一格内的像素移动不必刷给程序
        if matches!(action, MouseAction::Drag(_) | MouseAction::Move) {
            if self.last_reported == Some((line, col)) {
                return;
            }
        }
        self.last_reported = Some((line, col));
        let mods = MouseMods { shift: m.shift, alt: m.alt, control: m.control };
        if let Some(bytes) = mouse::encode(action, line, col, mods, mode.contains(TermMode::SGR_MOUSE)) {
            self.terminal.update(cx, |t, _| t.write(bytes));
        }
    }

    /// 按住 Cmd 时更新鼠标下的链接;松开 Cmd 就清掉。
    fn update_hovered_link(&mut self, pos: Point<Pixels>, cmd: bool, window: &mut Window, cx: &mut Context<Self>) {
        let link = match (cmd, self.grid.get()) {
            (true, Some(grid)) => {
                let (line, col, _) = grid.cell_at(pos);
                self.terminal.update(cx, |t, _| t.links_at(line, col))
            }
            _ => Vec::new(),
        };
        // 候选按优先顺序排(折行接起来的在前),取第一个宿主认的
        let link = link.into_iter().find(|l| self.link_filter.as_ref().is_none_or(|f| f(&l.url)));
        if link != self.hovered_link {
            self.hovered_link = link;
            if let Some(h) = self.link_hover_handler.clone() {
                h(self.hovered_link.as_ref().map(|l| l.url.as_str()), pos, window, cx);
            }
            cx.notify();
        }
    }

    fn modifiers_changed(&mut self, e: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.update_hovered_link(window.mouse_position(), e.modifiers.platform, window, cx);
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // 在电脑上点了终端 = 电脑在用:手机占着尺寸的话收回来
        self.terminal.update(cx, |t, cx| t.desktop_claim(cx));
        // Cmd+点击打开链接(各终端的通行做法),哪怕程序开着鼠标上报
        if e.modifiers.platform {
            self.update_hovered_link(e.position, true, window, cx);
            if let Some(link) = self.hovered_link.clone() {
                let handled = self.link_handler.clone().is_some_and(|h| h(&link.url, window, cx));
                // 宿主加的规则认出来的(比如文件路径)不是网址,没人接管就什么也不做
                if !handled && link.url.contains(':') {
                    cx.open_url(&link.url);
                }
                return;
            }
        }
        if let Some(mode) = self.reporting(e.modifiers.shift, cx) {
            self.terminal.update(cx, |t, cx| t.clear_selection(cx));
            self.report(MouseAction::Press(0), e.position, &e.modifiers, mode, cx);
            return;
        }
        let Some(grid) = self.grid.get() else { return };
        let (line, col, side) = grid.cell_at(e.position);
        let ty = match e.click_count {
            2 => SelectionType::Semantic,
            3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        self.selecting = true;
        self.terminal.update(cx, |t, cx| t.start_selection(line, col, side, ty, cx));
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pressed = e.pressed_button == Some(MouseButton::Left);
        self.update_hovered_link(e.position, e.modifiers.platform && !pressed, window, cx);
        if !self.selecting {
            if let Some(mode) = self.reporting(e.modifiers.shift, cx) {
                if pressed && mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                    self.report(MouseAction::Drag(0), e.position, &e.modifiers, mode, cx);
                } else if !pressed && mode.contains(TermMode::MOUSE_MOTION) {
                    self.report(MouseAction::Move, e.position, &e.modifiers, mode, cx);
                }
                return;
            }
        }
        if !self.selecting || !pressed {
            return;
        }
        let Some(grid) = self.grid.get() else { return };
        let (line, col, side) = grid.cell_at(e.position);
        self.terminal.update(cx, |t, cx| t.update_selection(line, col, side, cx));
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            if let Some(mode) = self.reporting(e.modifiers.shift, cx) {
                self.report(MouseAction::Release(0), e.position, &e.modifiers, mode, cx);
            }
        }
        self.selecting = false;
    }

    /// 从 Finder 拖进来的文件:把路径打进命令行(走粘贴通道 —— Claude Code 据此认出拖进来的图片)。
    fn drop_paths(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal.read(cx).is_display_only() || paths.paths().is_empty() {
            return;
        }
        let text = dropped_paths_text(paths.paths());
        self.terminal.update(cx, |t, cx| t.paste(&text, cx));
        window.focus(&self.focus, cx);
    }

    /// 滚轮,按优先级:
    /// 1. 程序开了鼠标上报(Claude Code、vim 的 `mouse=a`…)→ 报给它,它自己翻页;
    /// 2. 在备用屏里、开了「备用屏滚动」(less、man)→ 转成上下方向键;
    /// 3. 否则翻终端自己的回滚历史。
    fn scroll_wheel(&mut self, e: &ScrollWheelEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid.get() else { return };
        let line_h = f32::from(grid.line_height);
        self.scroll_px += f32::from(e.delta.pixel_delta(grid.line_height).y);
        let lines = (self.scroll_px / line_h) as i32;
        if lines == 0 {
            return;
        }
        self.scroll_px -= lines as f32 * line_h;
        let mode = self.terminal.read(cx).mode();
        if let Some(mode) = self.reporting(e.modifiers.shift, cx) {
            let action = if lines > 0 { MouseAction::WheelUp } else { MouseAction::WheelDown };
            for _ in 0..lines.unsigned_abs() {
                // 每行一次;滚轮不去重同一格
                self.last_reported = None;
                self.report(action, e.position, &e.modifiers, mode, cx);
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let app = mode.contains(TermMode::APP_CURSOR);
            let key: &[u8] = match (lines > 0, app) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            let bytes = key.repeat(lines.unsigned_abs() as usize);
            self.terminal.update(cx, |t, _| t.write(bytes));
        } else {
            self.terminal.update(cx, |t, cx| t.scroll(lines, cx));
        }
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        div()
            .id("gpui-term")
            // 应用可以按这个 context 让快捷键给终端让路(比如 shell 要用的 ctrl-p)
            .key_context("Terminal")
            .track_focus(&self.focus)
            .size_full()
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll_wheel(cx.listener(Self::scroll_wheel))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            // 鼠标离开终端:悬停的链接就没了(宿主浮出的预览要收起)
            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                if !*hovered {
                    this.update_hovered_link(window.mouse_position(), false, window, cx);
                }
            }))
            .on_drop(cx.listener(Self::drop_paths))
            .child(TerminalElement::new(
                cx.entity(),
                self.terminal.clone(),
                self.focus.clone(),
                self.font.clone(),
                self.marked.clone(),
                focused,
                self.grid.clone(),
                self.remote_inset,
            ))
    }
}
