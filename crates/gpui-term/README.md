# gpui-term

> 中文版: [README.zh-CN.md](README.zh-CN.md)

A minimal terminal you can embed in a [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) app.
It is a PTY child process plus [`alacritty_terminal`](https://crates.io/crates/alacritty_terminal) for the terminal
protocol, painted with GPUI. It does one thing: **run a terminal program fully inside your window**. A shell, vim, or a
TUI like Claude Code behaves the same as in the system terminal.

## Usage

```rust
use gpui_term::{Terminal, TerminalOptions, TerminalTheme, TerminalView};

let terminal = Terminal::spawn(
    TerminalOptions {
        program: Some("/bin/zsh".into()),
        args: vec!["-lic".into(), "claude".into()], // interactive login shell: same PATH as the user's terminal
        cwd: Some(repo_path),
        ..Default::default()
    },
    TerminalTheme::dark(),
    cx,
)?;
let view = cx.new(|cx| TerminalView::new(terminal.clone(), window, cx));
// Put the view in your layout like any child element; focus it to type.
cx.subscribe(&terminal, |_, event, cx| { /* TitleChanged / Bell / Exited(code) */ }).detach();
```

Try it in its own window:

```sh
cargo run -p gpui-term --example demo                  # default shell
cargo run -p gpui-term --example demo -- htop          # run a program directly
GPUI_TERM_KEYS="e c h o space h i enter" cargo run -p gpui-term --example demo   # simulated keys (smoke test)
# also wheelup / wheeldown (simulated wheel), GPUI_TERM_DUMP (dump text), GPUI_TERM_FIND (search); see the top of demo.rs
```

## Included

- Any program, the user's shell by default; configurable working directory, environment and scrollback size
- 16 / 256 colors and 24-bit true color; bold, italic, underline, strikethrough, dim, inverse
- Wide CJK characters, emoji, combining characters; cursor shapes (block / bar / underline, hollow when unfocused)
- Keyboard in traditional xterm encoding (arrows, function keys, Ctrl combos, application cursor mode, Shift+Enter)
- Input methods (preedit text shown at the cursor, candidate window follows the cursor)
- Copy (Cmd+C), paste (Cmd+V, with bracketed paste), OSC 52 clipboard; drag files in to type their paths
- Cmd+click links: OSC 8 hyperlinks and URLs in the text (also across hard-wrapped lines); extra patterns with
  `set_link_patterns`, and `TerminalView::set_link_handler` / `set_link_filter` to open or reject them yourself
- Mouse selection: drag, double-click for a word, triple-click for a line (hold Shift when the program wants the mouse)
- Mouse reporting (SGR / X10): clicks, drags, motion, wheel — full-screen programs like Claude Code, vim and htop page
  through their own alternate screen and need it, or the wheel does nothing
- Wheel: reported to the program if it wants the mouse; turned into arrow keys on the alternate screen (less, man);
  otherwise scrolls the scrollback
- Scrollback search: `find(&["word", ...])` searches everything (case-insensitive, any word matches), highlights all
  matches, `select_match(i)` scrolls to the i-th; re-searches automatically after rewrapping on resize
- Display-only mode: `Terminal::display` + `feed(bytes)`, no program — for viewing logs or replaying recordings
- Rows/columns follow the layout; answers terminal queries (colors, size, cursor position) — TUIs pick light/dark themes
  from the background color
- Focus reporting; events: title changed, bell, process exited

## Not included

Tabs, splits, a search box UI (the search capability is there; the input and "match n of m" are up to the app),
config files, the kitty keyboard protocol, image protocols. Build them outside, or add them later as needed.

## Embedding notes

- **Shortcut conflicts**: the terminal view's key context is `"Terminal"`. If your app binds global Ctrl shortcuts
  (e.g. `ctrl-p`), bind them to `NoAction` in this context, otherwise the shell never receives the key.
- **Environment is inherited**: the child inherits the app's environment. If the app was launched from another tool
  (e.g. a Claude Code session), that tool's marker variables pass through and may change the child's behaviour. Clear
  them before spawning if needed.
- `startup_input` is written before the shell is up and gets echoed once. To "run a command and stay in the shell after
  it exits", `zsh -lic 'command; exec zsh -l'` is cleaner.

## Layout

| File | Purpose |
|---|---|
| `terminal.rs` | PTY + terminal state (Entity); event handling, input, paste, size, scrolling, selection |
| `view.rs` | Focus, keyboard, copy/paste, mouse, wheel |
| `element.rs` | Painting: background cells, text runs, selection, cursor, IME; text input handler |
| `keys.rs` | Keys → bytes (pure, tested) |
| `mouse.rs` | Mouse events → bytes (pure, tested) |
| `theme.rs` | Colors and color parsing (pure, tested) |
| `prompt.rs` | Reads what the user typed into Claude Code's prompt box (ignores the dimmed suggestion) |
| `frozen.rs` | Compresses old scrollback of hidden terminals to save memory; restored losslessly |
| `ansi.rs`, `timeline.rs`, `size_owner.rs` | Mirroring a terminal to another emulator: screen snapshots / diffs as ANSI, an append-only log of lines that scrolled off, and who owns the PTY size |

License: MIT OR Apache-2.0
