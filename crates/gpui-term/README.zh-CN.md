# gpui-term

> English: [README.md](README.md)

一个能嵌进 [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) 应用的极简终端:PTY 子进程 +
[`alacritty_terminal`](https://crates.io/crates/alacritty_terminal) 解析终端协议,用 GPUI 画出来。它只做一件事:
**把一个终端程序完整地跑在你的窗口里**。shell、vim 或 Claude Code 这类 TUI,表现和在系统终端里一样。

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
// view 当普通子元素放进布局;聚焦它就能打字。
cx.subscribe(&terminal, |_, event, cx| { /* TitleChanged / Bell / Exited(code) */ }).detach();
```

在独立窗口里试:

```sh
cargo run -p gpui-term --example demo                  # 默认 shell
cargo run -p gpui-term --example demo -- htop          # 直接跑一个程序
GPUI_TERM_KEYS="e c h o space h i enter" cargo run -p gpui-term --example demo   # 模拟按键(冒烟测试)
# 另有 wheelup / wheeldown(模拟滚轮)、GPUI_TERM_DUMP(导出文字)、GPUI_TERM_FIND(搜索),见 demo.rs 开头
```

## 包含

- 任意程序,默认用户的 shell;可设工作目录、环境变量和回滚大小
- 16 / 256 色和 24 位真彩;粗体、斜体、下划线、删除线、暗淡、反色
- 中日韩宽字符、emoji、组合字符;光标形状(方块 / 竖线 / 下划线,失焦时空心)
- 传统 xterm 编码的键盘(方向键、功能键、Ctrl 组合、应用光标模式、Shift+Enter)
- 输入法(预编辑文字显示在光标处,候选窗跟随光标)
- 复制(Cmd+C)、粘贴(Cmd+V,支持括号粘贴)、OSC 52 剪贴板;拖文件进来打出路径
- Cmd+点击链接:OSC 8 超链接和文字里的网址(硬折行的也能接起来认);`set_link_patterns` 加自定义规则,
  `TerminalView::set_link_handler` / `set_link_filter` 自己决定怎么打开或拒绝
- 鼠标选区:拖动、双击选词、三击选行(程序要鼠标时按住 Shift)
- 鼠标上报(SGR / X10):点击、拖动、移动、滚轮 —— Claude Code、vim、htop 这类全屏程序在自己的备用屏里翻页,没有它滚轮就没反应
- 滚轮:程序要鼠标就上报给程序;备用屏里(less、man)转成方向键;否则滚动回滚区
- 回滚搜索:`find(&["词", ...])` 搜全部内容(不分大小写,任一词命中即算),高亮所有结果,`select_match(i)` 滚到第 i 个;
  改尺寸重排后自动重搜
- 只显示模式:`Terminal::display` + `feed(bytes)`,不起程序 —— 看日志、回放录制用
- 行列跟随布局;回答终端查询(颜色、尺寸、光标位置)—— TUI 据背景色选深浅主题
- 焦点上报;事件:标题变化、响铃、进程退出

## 不包含

标签页、分屏、搜索框界面(搜索能力有,输入框和「第 n / m 个」由应用自己做)、配置文件、kitty 键盘协议、图片协议。需要的话在外面做,
或以后按需加。

## 嵌入时注意

- **快捷键冲突**:终端视图的 key context 是 `"Terminal"`。应用绑了全局 Ctrl 快捷键(如 `ctrl-p`)的,要在这个 context 里绑成
  `NoAction`,否则 shell 收不到这个键。
- **环境变量会继承**:子进程继承应用的环境。应用若是从别的工具里启动的(如某个 Claude Code 会话),那个工具的标记变量会传下去,
  可能改变子进程的行为。必要时启动前清掉。
- `startup_input` 在 shell 起来之前写入,会回显一次。想「跑一条命令、退出后留在 shell 里」,用 `zsh -lic '命令; exec zsh -l'` 更干净。

## 文件

| 文件 | 用途 |
|---|---|
| `terminal.rs` | PTY + 终端状态(Entity);事件处理、输入、粘贴、尺寸、滚动、选区 |
| `view.rs` | 焦点、键盘、复制粘贴、鼠标、滚轮 |
| `element.rs` | 绘制:背景格、文字段、选区、光标、输入法;文字输入处理 |
| `keys.rs` | 按键 → 字节(纯函数,有测试) |
| `mouse.rs` | 鼠标事件 → 字节(纯函数,有测试) |
| `theme.rs` | 颜色与颜色解析(纯函数,有测试) |
| `prompt.rs` | 读出用户在 Claude Code 输入框里打的字(忽略暗淡的建议文字) |
| `frozen.rs` | 把看不见的终端的旧回滚压缩以省内存;无损还原 |
| `ansi.rs`、`timeline.rs`、`size_owner.rs` | 把终端镜像到另一个终端模拟器:以 ANSI 发整屏快照 / 差量、滚出屏幕的行的只追加日志、PTY 尺寸归谁 |

许可:MIT OR Apache-2.0
