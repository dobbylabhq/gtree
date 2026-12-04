//! 认 Claude Code 输入框里用户自己打的字(往终端里替用户打字之前,先确认不会把他的草稿一起发出去)。
//!
//! 输入框那一行以 `❯` 开头。空闲时 Claude Code 会在里面用**暗淡**(SGR 2)的字显示「建议下一句」,
//! 光标停在建议开头 —— 只看文字的话会被当成草稿(2.1.322 实测,原始输出是 `❯\u{a0}\x1b[2m帮我把 README 补全\x1b[22m`)。
//! 所以这里只收**不暗淡**的字。

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::Term;

/// 只往屏幕底部找这么多行(输入框总在底部;再往上是对话内容,里面也可能出现 `❯`)。
const SCAN_LINES: usize = 40;

/// 屏幕底部最后一个输入框(`❯` 开头的行)里用户打的字(去掉暗淡的建议、首尾空白)。
/// 找不到输入框返回 None —— 调用方应当当作「不能打字」。
pub fn prompt_input<T>(term: &Term<T>) -> Option<String> {
    let grid = term.grid();
    let rows = grid.screen_lines();
    let cols = grid.columns();
    for r in (rows.saturating_sub(SCAN_LINES)..rows).rev() {
        let row = &grid[Line(r as i32)];
        // 行首的空白跳过,第一个字是 ❯ 才算
        let mut c = 0;
        while c < cols && row[Column(c)].c == ' ' {
            c += 1;
        }
        if c >= cols || row[Column(c)].c != '❯' {
            continue;
        }
        let mut typed = String::new();
        for cell in (c + 1..cols).map(|i| &row[Column(i)]) {
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) || cell.flags.contains(Flags::DIM) {
                continue;
            }
            typed.push(cell.c);
        }
        // 输入多行时下面几行是续行(没有 ❯),一并算上:续行里有不暗淡的字就是草稿
        for rr in r + 1..rows {
            let row = &grid[Line(rr as i32)];
            let first = (0..cols).map(|i| &row[Column(i)]).find(|x| x.c != ' ');
            // 碰到输入框下沿(─)或空行就停
            match first {
                None => break,
                Some(x) if x.c == '─' || x.c == '╌' => break,
                _ => {}
            }
            let mut line = String::new();
            for cell in (0..cols).map(|i| &row[Column(i)]) {
                if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) && !cell.flags.contains(Flags::DIM) {
                    line.push(cell.c);
                }
            }
            typed.truncate(typed.trim_end().len());
            typed.push('\n');
            typed.push_str(line.trim_end());
        }
        return Some(typed.trim_matches(|ch: char| ch.is_whitespace()).to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::prompt_input;
    use alacritty_terminal::event::{Event, EventListener};
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;
    use alacritty_terminal::Term;

    #[derive(Clone, Copy)]
    struct Nop;
    impl EventListener for Nop {
        fn send_event(&self, _: Event) {}
    }
    struct Size(usize, usize);
    impl Dimensions for Size {
        fn total_lines(&self) -> usize {
            self.1
        }
        fn screen_lines(&self) -> usize {
            self.1
        }
        fn columns(&self) -> usize {
            self.0
        }
    }

    fn screen(bytes: &str) -> Option<String> {
        let mut t = Term::new(Config::default(), &Size(60, 10), Nop);
        let mut p: Processor = Processor::new();
        p.advance(&mut t, bytes.as_bytes());
        prompt_input(&t)
    }

    const TOP: &str = "回答完了\r\n\x1b[38;2;136;136;136m────────────\x1b[39m\r\n";
    const BOTTOM: &str = "\r\n\x1b[38;2;136;136;136m────────────\x1b[39m\r\n  ⏵⏵ auto mode on";

    #[test]
    fn empty_box() {
        assert_eq!(screen(&format!("{TOP}❯\u{a0}{BOTTOM}")).as_deref(), Some(""));
    }

    #[test]
    fn dim_suggestion_is_not_a_draft() {
        // 2.1.322 实测的样子
        assert_eq!(screen(&format!("{TOP}❯\u{a0}\x1b[2m帮我把 README 补全\x1b[22m{BOTTOM}")).as_deref(), Some(""));
    }

    #[test]
    fn typed_draft() {
        assert_eq!(screen(&format!("{TOP}❯\u{a0}我还没写完{BOTTOM}")).as_deref(), Some("我还没写完"));
        // 草稿写到第二行
        assert_eq!(screen(&format!("{TOP}❯\u{a0}第一行\r\n  第二行{BOTTOM}")).as_deref(), Some("第一行\n  第二行"));
    }

    #[test]
    fn no_box() {
        assert_eq!(screen("没有输入框的屏幕"), None);
    }
}
