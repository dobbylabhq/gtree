//! 单独开一个窗口跑终端。
//!
//! ```sh
//! cargo run -p gpui-term --example demo                 # 默认 shell
//! cargo run -p gpui-term --example demo -- htop         # 直接跑某个程序
//! GPUI_TERM_INPUT='claude\r' cargo run -p gpui-term --example demo   # 起 shell 后自动敲一条命令
//! ```
//!
//! 冒烟测试:`GPUI_TERM_KEYS` 里空格分隔的按键(GPUI 写法:`a`、`enter`、`ctrl-c`…,
//! `sleep` 停 1 秒)会在启动后依次模拟。走的是和真实键盘一样的分发路径。
//! `GPUI_TERM_DUMP=秒数:文件[,秒数:文件…]` 在启动后若干秒把终端全部文本(含回滚)写进文件。
//! `GPUI_TERM_FIND=词` 启动 3 秒后在回滚里搜索并定位到第一处。

use gpui::*;
use gpui_term::{Terminal, TerminalOptions, TerminalTheme, TerminalView};

struct Demo {
    view: Entity<TerminalView>,
}

impl Render for Demo {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p_2().bg(rgb(0x1e1e1e)).child(self.view.clone())
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let program = args.next();
    let options = TerminalOptions {
        program,
        args: args.collect(),
        startup_input: std::env::var("GPUI_TERM_INPUT").ok().map(|s| s.replace("\\r", "\r")),
        ..Default::default()
    };

    gpui_platform::application().run(move |cx: &mut App| {
        // 菜单里没有 Quit 时,cmd-q 至少要能退出
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        // 字体系统要等 run loop 起来:窗口在异步任务里开(同 gtree 的 app.rs)
        cx.spawn(async move |cx| {
            cx.update(|cx| {
                let bounds = Bounds::centered(None, size(px(900.), px(560.)), cx);
                cx.open_window(
                    WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
                    |window, cx| {
                        let terminal = Terminal::spawn(options, TerminalTheme::dark(), cx).expect("起不来终端");
                        // 进程退出就关窗口
                        cx.subscribe(&terminal, |_, e, cx| {
                            if let gpui_term::TerminalEvent::Exited(_) = e {
                                cx.quit();
                            }
                        })
                        .detach();
                        // 可以有多个,逗号分隔:`5:a.txt,12:b.txt`
                        let dumps: Vec<(u64, String)> = std::env::var("GPUI_TERM_DUMP")
                            .unwrap_or_default()
                            .split(',')
                            .filter_map(|v| {
                                let (s, p) = v.split_once(':')?;
                                Some((s.parse::<u64>().ok()?, p.to_string()))
                            })
                            .collect();
                        for (secs, path) in dumps {
                            let t = terminal.clone();
                            cx.spawn(async move |cx| {
                                cx.background_executor().timer(std::time::Duration::from_secs(secs)).await;
                                let text = cx.update(|cx| {
                                    let t = t.read(cx);
                                    format!(
                                        "{}\n--display_offset={} matches={} active={:?} mode={:?}",
                                        t.text(), t.display_offset(), t.match_count(), t.active_match(), t.mode()
                                    )
                                });
                                let _ = std::fs::write(path, text);
                            })
                            .detach();
                        }
                        if let Ok(q) = std::env::var("GPUI_TERM_FIND") {
                            let t = terminal.clone();
                            cx.spawn(async move |cx| {
                                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                                cx.update(|cx| {
                                    t.update(cx, |t, cx| {
                                        let terms: Vec<&str> = q.split_whitespace().collect();
                                        t.find(&terms, cx);
                                        t.select_match(0, cx);
                                    })
                                });
                            })
                            .detach();
                        }
                        let view = cx.new(|cx| TerminalView::new(terminal, window, cx));
                        window.focus(&view.focus_handle(cx), cx);
                        if let Ok(keys) = std::env::var("GPUI_TERM_KEYS") {
                            play_keys(keys, window, cx);
                        }
                        cx.new(|_| Demo { view })
                    },
                )
                .expect("开不了窗口");
                cx.activate(true);
            });
        })
        .detach();
    });
}

actions!(demo, [Quit]);

/// 依次模拟按键,每个间隔 150ms(给程序反应时间);`sleep` 停 1 秒。
fn play_keys(keys: String, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
            for k in keys.split_whitespace() {
                let ms = if k == "sleep" { 1000 } else { 150 };
                if k == "wheelup" || k == "wheeldown" {
                    // 模拟滚轮:在窗口中间滚 3 行(正数 = 往上看更早的内容)
                    let y = if k == "wheelup" { 3. } else { -3. };
                    let _ = cx.update(|window, cx| {
                        window.dispatch_event(
                            PlatformInput::ScrollWheel(ScrollWheelEvent {
                                position: point(px(450.), px(300.)),
                                delta: ScrollDelta::Lines(point(0., y)),
                                modifiers: Modifiers::default(),
                                touch_phase: TouchPhase::Moved,
                            }),
                            cx,
                        )
                    });
                } else if k != "sleep" {
                    if let Ok(ks) = Keystroke::parse(k) {
                        let _ = cx.update(|window, cx| window.dispatch_keystroke(ks, cx));
                    }
                }
                cx.background_executor().timer(std::time::Duration::from_millis(ms)).await;
            }
        })
        .detach();
}
