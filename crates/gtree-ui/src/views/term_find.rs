//! 终端里的查找(⌘F)。焦点在终端时按 ⌘F,终端右上角浮出查找条,在全部内容(含回滚)里找 ——
//! 同 iTerm / VS Code 终端:人在哪儿,⌘F 就搜哪儿,而不是被弹到 Graph。
//! 一打开就定位到**最近的**(最下面的)那处;↩ 往上一处(更早的输出),⇧↩ 往下,esc 关掉并把键盘还给终端。
//! 高亮、定位、输出变了重找都在 gpui-term 的 `Terminal::find` 一侧。
//!
//! 注意:Claude Code 这类全屏程序跑在备用屏里、没有回滚区,只能搜到屏上那一页。

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{div, px, App, Context, Entity, Focusable, KeyDownEvent, Subscription, Window};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, ActiveTheme, Sizable};
use gpui_term::{Terminal, TerminalView};

use super::ai_terminal::AiTerminal;
use super::common::licon;
use super::root::RootView;

/// 查找条的宽度(块再窄就贴着左右边)
const BAR_W: f32 = 340.0;

/// 开着的那个终端查找条:属于哪条线的哪个终端标签。
pub(crate) struct TermFind {
    pub cwd: PathBuf,
    pub id: String,
    pub input: Entity<InputState>,
    _sub: Subscription,
}

/// 选中框里全部的字:再按 ⌘F / 换词时直接打就盖掉。
fn select_all(input: &Entity<InputState>, cx: &mut App) {
    input.update(cx, |s, cx| {
        let len = s.value().len();
        s.set_selected_range(0..len, cx);
    });
}

impl RootView {
    /// 现在拿着键盘的那个实时终端:(worktree, 标签 id, 视图)。
    pub(crate) fn focused_ai_term(&self, window: &Window, cx: &App) -> Option<(PathBuf, String, Entity<TerminalView>)> {
        self.ai_terminals.iter().find_map(|(cwd, wt)| {
            wt.tabs.iter().find_map(|t| match t {
                AiTerminal::Running(v, _) if v.focus_handle(cx).is_focused(window) => {
                    Some((cwd.clone(), t.id().to_string(), v.clone()))
                }
                _ => None,
            })
        })
    }

    fn term_view_of(&self, cwd: &Path, id: &str) -> Option<Entity<TerminalView>> {
        self.ai_terminals.get(cwd)?.tabs.iter().find_map(|t| match t {
            AiTerminal::Running(v, _) if t.id() == id => Some(v.clone()),
            _ => None,
        })
    }

    fn term_find_terminal(&self, cx: &App) -> Option<Entity<Terminal>> {
        let f = self.term_find.as_ref()?;
        Some(self.term_view_of(&f.cwd, &f.id)?.read(cx).terminal().clone())
    }

    /// ⌘F 在这里接住时:焦点在终端 → 打开它的查找条;焦点已经在查找框里 → 全选里面的词,接着打。
    /// 返回 false = 不归终端管,交给别的搜索。
    pub(crate) fn term_find_from_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(f) = &self.term_find {
            let h = f.input.read(cx).focus_handle(cx);
            if h.is_focused(window) {
                select_all(&f.input.clone(), cx);
                return true;
            }
        }
        let Some((cwd, id, view)) = self.focused_ai_term(window, cx) else { return false };
        self.open_term_find(cwd, id, view, window, cx);
        true
    }

    fn open_term_find(&mut self, cwd: PathBuf, id: String, view: Entity<TerminalView>, window: &mut Window, cx: &mut Context<Self>) {
        // 终端里选着一段(单行)字:拿来当搜索词,同 iTerm / VS Code
        let terminal = view.read(cx).terminal().clone();
        let picked = terminal
            .read(cx)
            .selection_text()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.contains('\n') && s.chars().count() <= 200);

        if self.term_find.as_ref().is_some_and(|f| f.cwd == cwd && f.id == id) {
            let input = self.term_find.as_ref().unwrap().input.clone();
            if let Some(q) = picked {
                input.update(cx, |s, cx| s.set_value(q, window, cx));
                self.term_find_run(cx);
            }
            select_all(&input, cx);
            input.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        // 别的终端开着查找条:先收掉它(清高亮)
        self.close_term_find(false, window, cx);

        let input = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t().find.ph_terminal));
        let sub = cx.subscribe(&input, |this, _input, ev: &InputEvent, cx| match ev {
            InputEvent::Change => this.term_find_run(cx),
            // ↩ 往上(更早的输出),⇧↩ 往下
            InputEvent::PressEnter { shift, .. } => {
                this.term_find_step(if *shift { 1 } else { -1 }, cx);
            }
            _ => {}
        });
        self.term_find = Some(TermFind { cwd, id, input: input.clone(), _sub: sub });
        if let Some(q) = picked {
            // set_value 不发 Change,自己跑一次
            input.update(cx, |s, cx| s.set_value(q, window, cx));
            self.term_find_run(cx);
        }
        select_all(&input, cx);
        input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// 词变了:重找,定位到最近的(最下面的)那处。
    fn term_find_run(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &self.term_find else { return };
        let q = f.input.read(cx).value().to_string();
        let Some(term) = self.term_find_terminal(cx) else { return };
        term.update(cx, |t, cx| {
            let n = t.find(&[q.as_str()], cx);
            if n > 0 {
                t.select_match(n as isize - 1, cx);
            }
        });
        cx.notify();
    }

    /// 在命中间跳(⌘G / ⌘⇧G、↩ / ⇧↩、查找条上的箭头)。返回 false = 查找条没开。
    pub(crate) fn term_find_step(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(term) = self.term_find_terminal(cx) else { return false };
        term.update(cx, |t, cx| {
            let i = t.active_match().unwrap_or(0) as isize;
            t.select_match(i + delta, cx);
        });
        cx.notify();
        true
    }

    /// 关掉查找条、清掉高亮。`refocus`:把键盘还给那个终端(esc / 点 ×)。
    pub(crate) fn close_term_find(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.term_find.take() else { return };
        if let Some(view) = self.term_view_of(&f.cwd, &f.id) {
            let term = view.read(cx).terminal().clone();
            term.update(cx, |t, cx| {
                t.find(&[], cx);
            });
            if refocus {
                window.focus(&view.focus_handle(cx), cx);
            }
        }
        cx.notify();
    }

    /// 浮在终端右上角的查找条;不是这个终端的就 None。
    pub(crate) fn render_term_find(&self, cwd: &Path, id: &str, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let f = self.term_find.as_ref().filter(|f| f.cwd == cwd && f.id == id)?;
        let (n, cur) = self
            .term_view_of(cwd, id)
            .map(|v| {
                let t = v.read(cx).terminal().read(cx);
                (t.match_count(), t.active_match())
            })
            .unwrap_or((0, None));
        let empty = f.input.read(cx).value().is_empty();
        let tr = crate::i18n::t();
        let theme = cx.theme();
        let (fg, muted, border, popover, secondary) =
            (theme.foreground, theme.muted_foreground, theme.border, theme.popover, theme.secondary);
        let pos = match cur {
            _ if empty => String::new(),
            Some(i) if n > 0 => format!("{} / {n}", i + 1),
            _ => tr.find.no_match.to_string(),
        };
        let btn = |eid: &'static str, icon: &'static str, tip: &'static str, enabled: bool| {
            div()
                .id(eid)
                .flex_none()
                .p_1()
                .rounded_md()
                .when(enabled, |d| d.cursor_pointer().hover(move |s| s.bg(secondary)))
                .child(licon(icon).size_3p5().text_color(if enabled { fg } else { muted }))
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        };
        Some(
            h_flex()
                .id("term-find")
                .absolute()
                .top_2()
                .right_3()
                .w(px(BAR_W))
                .max_w_full()
                .gap_1()
                .pl_2()
                .pr_1()
                .py_0p5()
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(popover)
                .shadow_md()
                // 挡住点击:别漏到下面的终端(会把焦点抢走、清掉选区)
                .occlude()
                // Input 不处理 esc(往上冒),在这一层先接住
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        this.close_term_find(true, window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(licon("search").size_3p5().flex_none().text_color(muted))
                .child(div().flex_1().min_w_0().child(Input::new(&f.input).small().appearance(false)))
                .child(div().flex_none().text_xs().text_color(muted).child(pos))
                .child(btn("term-find-prev", "chevron-up", tr.find.term_prev, n > 1).on_click(
                    cx.listener(|this, _, _w, cx| {
                        this.term_find_step(-1, cx);
                    }),
                ))
                .child(btn("term-find-next", "chevron-down", tr.find.term_next, n > 1).on_click(
                    cx.listener(|this, _, _w, cx| {
                        this.term_find_step(1, cx);
                    }),
                ))
                .child(btn("term-find-close", "x", tr.find.key_close, true).on_click(cx.listener(
                    |this, _, window, cx| this.close_term_find(true, window, cx),
                )))
                .into_any_element(),
        )
    }
}
