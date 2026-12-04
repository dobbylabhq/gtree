# gpui-term

A minimal terminal you can embed in a [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) app.
It is a PTY child process plus [`alacritty_terminal`](https://crates.io/crates/alacritty_terminal), painted with GPUI.

一个能嵌进 GPUI 应用的极简终端:PTY 子进程 + `alacritty_terminal` 解析终端协议,用 GPUI 画出来。
它只做一件事:**把一个终端程序完整地跑在你的窗口里**。跑 shell、vim,或 Claude Code 这类 TUI,
得到的体验和在系统终端里一致。

## 用法

```rust
use gpui_term::{Terminal, TerminalOptions, TerminalTheme, TerminalView};

let terminal = Terminal::spawn(
    TerminalOptions {
        program: Some("/bin/zsh".into()),
        args: vec!["-lic".into(), "claude".into()], // 交互式登录 shell:PATH 与用户终端一致
        cwd: Some(repo_path),
        ..Default::default()
    },
    TerminalTheme::dark(),
    cx,
)?;
let view = cx.new(|cx| TerminalView::new(terminal.clone(), window, cx));
// 把 view 当普通子元素放进布局;聚焦它就能打字。
cx.subscribe(&terminal, |_, event, cx| { /* TitleChanged / Bell / Exited(code) */ }).detach();
```

单独开一个窗口试:

```sh
cargo run -p gpui-term --example demo                  # 默认 shell
cargo run -p gpui-term --example demo -- htop          # 直接跑某个程序
GPUI_TERM_KEYS="e c h o space h i enter" cargo run -p gpui-term --example demo   # 模拟按键(冒烟测试)
# 还有 wheelup / wheeldown(模拟滚轮)、GPUI_TERM_DUMP(导出文本)、GPUI_TERM_FIND(搜索),见 demo.rs 开头
```

## 包含

- 任意程序,默认用户 shell;工作目录、环境变量、回滚行数可设
- 16 色 / 256 色 / 24 位真彩;粗体、斜体、下划线、删除线、暗淡、反色
- 中文等宽字符、emoji、组合字符;光标形状(块 / 竖线 / 下划线,失焦变空心)
- 键盘按 xterm 传统编码(方向键、功能键、Ctrl 组合、应用光标模式、Shift+回车)
- 中文输入法(拼写中的文字显示在光标处,候选框跟着光标)
- 复制(Cmd+C)、粘贴(Cmd+V,支持括号粘贴模式)、OSC 52 剪贴板
- 鼠标选区:拖选、双击选词、三击选行(程序要鼠标时按住 Shift 选)
- 鼠标上报(SGR / X10):点击、拖动、移动、滚轮 —— Claude Code、vim、htop 这类全屏程序
  在备用屏里自己翻页,不上报的话滚轮就没反应
- 滚轮:程序要鼠标就报给它;备用屏里转成方向键(less、man);否则翻回滚历史
- 回滚搜索:`find(&["词", ...])` 在全部内容里找(不分大小写,任一词命中),高亮全部、
  `select_match(i)` 滚到第 i 处;窗口变宽变窄重新折行后自动重搜
- 只显示模式:`Terminal::display` + `feed(字节)`,不跑程序,用来看日志、回放记录
- 行列数跟随布局;回答终端查询(颜色、尺寸、光标位置)—— TUI 靠背景色判断深浅主题
- 事件:标题变化、响铃、进程退出

## 不包含

标签页、分屏、搜索框界面(搜索能力有,输入框和「第几处」由应用自己画)、超链接、
配置文件、kitty 键盘协议、图片协议。
需要的话在外面做,或者以后按需加。

## 嵌入时注意

- **快捷键冲突**:终端视图的 key context 是 `"Terminal"`。应用如果绑了 Ctrl 组合的全局快捷键
  (比如 `ctrl-p`),在这个 context 里把它绑到 `NoAction`,否则 shell 收不到这个键。
- **环境变量会被继承**:子进程继承应用自己的环境。如果应用是从别的工具(比如一个 Claude Code
  会话)里启动的,那边的标记变量也会传下去,可能改变子程序的行为。需要的话启动前清掉。
- `startup_input` 是在 shell 起来之前就写进去的,会被回显一次;想「跑一个命令、退出后留在
  shell 里」,更干净的做法是 `zsh -lic '命令; exec zsh -l'`。

## 结构

| 文件 | 做什么 |
|---|---|
| `terminal.rs` | PTY + 终端状态(Entity);事件处理、输入、粘贴、尺寸、滚动、选区 |
| `view.rs` | 焦点、键盘、复制粘贴、鼠标、滚轮 |
| `element.rs` | 绘制:背景块、文字段、选区、光标、输入法;文字输入通道 |
| `keys.rs` | 按键 → 字节(纯函数,有测试) |
| `mouse.rs` | 鼠标事件 → 字节(纯函数,有测试) |
| `theme.rs` | 配色与颜色解析(纯函数,有测试) |

License: MIT OR Apache-2.0
