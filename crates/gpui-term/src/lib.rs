//! # gpui-term
//!
//! 一个能嵌进 GPUI 应用的极简终端:PTY 子进程 + [`alacritty_terminal`] 解析终端协议,
//! 用 GPUI 画出来。只做「把一个终端程序完整地跑在你的窗口里」这一件事。
//!
//! ```ignore
//! let terminal = Terminal::spawn(TerminalOptions::default(), TerminalTheme::dark(), cx)?;
//! let view = cx.new(|cx| TerminalView::new(terminal, window, cx));
//! // view 当普通子元素放进布局;聚焦它就能打字
//! ```
//!
//! 包含:shell / 任意程序、256 色与真彩、粗斜体下划线、中文等宽字符、光标形状、
//! 中文输入法、复制粘贴(含括号粘贴模式)、鼠标选区(双击选词、三击选行;程序要鼠标时
//! 按住 Shift 选)、Cmd+点击打开链接(OSC 8 超链接与文字里的网址)、拖入文件打进路径、鼠标上报(SGR / X10:点击、拖动、滚轮)、回滚、回滚搜索、只显示模式、
//! 尺寸跟随布局、回答终端查询(颜色、尺寸、光标位置)、标题与退出事件、焦点上报。
//!
//! 不包含(需要的话在外面做):标签页、分屏、搜索框界面、配置文件、
//! kitty 键盘协议、图片协议。
//!
//! 快捷键:终端视图的 key context 是 `"Terminal"`。应用如果绑了不带修饰的、或
//! Ctrl 组合的全局快捷键(比如 ctrl-p),在这个 context 里解绑(绑到 `NoAction`),
//! 否则 shell 收不到这些键。

pub mod ansi;
mod element;
pub mod frozen;
pub mod keys;
pub mod mouse;
pub mod prompt;
pub mod size_owner;
pub mod terminal;
pub mod theme;
pub mod timeline;
mod view;

pub use terminal::{Link, TermSize, Terminal, TerminalEvent, TerminalOptions};
pub use theme::TerminalTheme;
pub use view::{TerminalFont, TerminalView};
