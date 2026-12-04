//! 终端网格 → ANSI:把 alacritty 的终端状态变成一段能在另一个终端模拟器(手机上的 xterm.js)里复原画面的转义序列。
//!
//! 不转发 PTY 原始字节:桌面的 alacritty 是唯一的终端状态,手机只负责画。好处 —— 任何时候接上、断线重连都只要再发一整屏
//! ([`Snapshot::full`]);之后只发变了的行([`Snapshot::diff`]);中间漏帧无所谓。
//!
//! 纯函数,不碰 GPUI:`snapshot` 读一个 `Term`,`full` / `diff` 只处理字符串,所以能单测(见本文件的测试:
//! 生成的 ANSI 喂给另一个终端,逐格对比颜色 / 宽字符 / 光标 / 模式)。

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor};

/// 手机端要跟着开关的终端模式(用对应的 DECSET 序列,让 xterm.js 自己按模式编码输入)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modes {
    /// 1049:备用屏(Claude Code 这类全屏程序)
    pub alt_screen: bool,
    /// 1:应用光标键(方向键发 `ESC O A` 而不是 `ESC [ A`)
    pub app_cursor: bool,
    /// 鼠标上报:0 无,1 点击(1000),2 拖动(1002),3 任意移动(1003)
    pub mouse: u8,
    /// 1006:SGR 鼠标编码
    pub sgr_mouse: bool,
    /// 2004:括号粘贴
    pub bracketed_paste: bool,
    /// 1007:备用屏里滚轮转方向键
    pub alt_scroll: bool,
    /// 25:光标可见
    pub show_cursor: bool,
}

impl Modes {
    pub fn from_term(m: TermMode) -> Self {
        Self {
            alt_screen: m.contains(TermMode::ALT_SCREEN),
            app_cursor: m.contains(TermMode::APP_CURSOR),
            mouse: if m.contains(TermMode::MOUSE_MOTION) {
                3
            } else if m.contains(TermMode::MOUSE_DRAG) {
                2
            } else if m.contains(TermMode::MOUSE_REPORT_CLICK) {
                1
            } else {
                0
            },
            sgr_mouse: m.contains(TermMode::SGR_MOUSE),
            bracketed_paste: m.contains(TermMode::BRACKETED_PASTE),
            alt_scroll: m.contains(TermMode::ALTERNATE_SCROLL),
            show_cursor: m.contains(TermMode::SHOW_CURSOR),
        }
    }

    /// 全部模式的设置序列(不含备用屏:切屏另有顺序,见 [`Snapshot::full`])。
    fn set_all(&self, out: &mut String) {
        self.set_mouse(out);
        flag(out, 1, self.app_cursor);
        flag(out, 1006, self.sgr_mouse);
        flag(out, 2004, self.bracketed_paste);
        flag(out, 1007, self.alt_scroll);
    }

    /// 只发和 `prev` 不一样的。
    fn set_changed(&self, prev: &Modes, out: &mut String) {
        if self.mouse != prev.mouse {
            self.set_mouse(out);
        }
        if self.app_cursor != prev.app_cursor {
            flag(out, 1, self.app_cursor);
        }
        if self.sgr_mouse != prev.sgr_mouse {
            flag(out, 1006, self.sgr_mouse);
        }
        if self.bracketed_paste != prev.bracketed_paste {
            flag(out, 2004, self.bracketed_paste);
        }
        if self.alt_scroll != prev.alt_scroll {
            flag(out, 1007, self.alt_scroll);
        }
    }

    /// 1000 / 1002 / 1003 在模拟器里互相顶替,先全关再开要的那个。
    fn set_mouse(&self, out: &mut String) {
        out.push_str("\x1b[?1000l\x1b[?1002l\x1b[?1003l");
        match self.mouse {
            1 => out.push_str("\x1b[?1000h"),
            2 => out.push_str("\x1b[?1002h"),
            3 => out.push_str("\x1b[?1003h"),
            _ => {}
        }
    }
}

fn flag(out: &mut String, n: u16, on: bool) {
    out.push_str(&format!("\x1b[?{n}{}", if on { 'h' } else { 'l' }));
}

/// 某一刻终端画面的 ANSI 表示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub cols: usize,
    /// 屏幕每一行(带 SGR,不含行首的定位,行尾已处理)
    pub rows: Vec<String>,
    /// 回滚里的行(只在要整屏时取:旧到新;备用屏没有)。diff 用的快照里为空
    pub history: Vec<String>,
    /// 回滚区一共多少行(判断「滚了几行」用)
    pub history_len: usize,
    /// 光标(行, 列),从 0 起
    pub cursor: (usize, usize),
    pub modes: Modes,
}

/// 这些属性要带到手机上;其余(WRAPLINE、宽字符标记等)是网格内部记账。
fn visual(f: Flags) -> Flags {
    f & (Flags::INVERSE | Flags::BOLD | Flags::ITALIC | Flags::DIM | Flags::HIDDEN | Flags::STRIKEOUT | Flags::ALL_UNDERLINES)
}

/// 取快照。`history` = 最多带多少行回滚(普通屏才带;0 = 不带,每帧增量用)。
pub fn snapshot<T>(term: &Term<T>, history: usize) -> Snapshot {
    let cols = term.columns();
    let screen = term.screen_lines();
    let modes = Modes::from_term(*term.mode());
    let history_len = term.grid().history_size();
    let rows = (0..screen).map(|i| row_ansi(term, Line(i as i32), cols)).collect();
    let n = if modes.alt_screen { 0 } else { history.min(history_len) };
    let history = (0..n).map(|i| row_ansi(term, Line(i as i32 - n as i32), cols)).collect();
    let p = term.grid().cursor.point;
    let cursor = (p.line.0.max(0) as usize, p.column.0);
    Snapshot { cols, rows, history, history_len, cursor, modes }
}

/// SGR 的颜色参数。默认前景 / 背景不发(每次变属性都先 `0` 复位)。
fn color(c: Color, fg: bool, out: &mut Vec<String>) {
    let (base, bright, ext) = if fg { (30, 90, 38) } else { (40, 100, 48) };
    match c {
        Color::Named(n) => {
            let i = n as usize;
            match i {
                0..=7 => out.push((base + i).to_string()),
                8..=15 => out.push((bright + i - 8).to_string()),
                // DimBlack..DimWhite:变暗由 DIM 标记表达,颜色取原色
                i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => {
                    out.push((base + i - NamedColor::DimBlack as usize).to_string())
                }
                _ => {}
            }
        }
        Color::Indexed(i) => out.push(format!("{ext};5;{i}")),
        Color::Spec(c) => out.push(format!("{ext};2;{};{};{}", c.r, c.g, c.b)),
    }
}

fn sgr(fg: Color, bg: Color, f: Flags) -> String {
    let mut p: Vec<String> = vec!["0".into()];
    if f.contains(Flags::BOLD) {
        p.push("1".into());
    }
    if f.contains(Flags::DIM) {
        p.push("2".into());
    }
    if f.contains(Flags::ITALIC) {
        p.push("3".into());
    }
    if f.contains(Flags::UNDERLINE) {
        p.push("4".into());
    }
    if f.contains(Flags::DOUBLE_UNDERLINE) {
        p.push("21".into());
    }
    if f.contains(Flags::UNDERCURL) {
        p.push("4:3".into());
    }
    if f.contains(Flags::DOTTED_UNDERLINE) {
        p.push("4:4".into());
    }
    if f.contains(Flags::DASHED_UNDERLINE) {
        p.push("4:5".into());
    }
    if f.contains(Flags::INVERSE) {
        p.push("7".into());
    }
    if f.contains(Flags::HIDDEN) {
        p.push("8".into());
    }
    if f.contains(Flags::STRIKEOUT) {
        p.push("9".into());
    }
    color(fg, true, &mut p);
    color(bg, false, &mut p);
    format!("\x1b[{}m", p.join(";"))
}

const DEFAULT_FG: Color = Color::Named(NamedColor::Foreground);
const DEFAULT_BG: Color = Color::Named(NamedColor::Background);

/// 这一格要不要写出来:空格且没有底色 / 反显 / 下划线 / 删除线的,行尾那串可以省,交给 `ESC[K` 清。
fn significant(c: &Cell) -> bool {
    let blank = c.c == ' ' || c.c == '\0';
    !blank || c.bg != DEFAULT_BG || c.flags.intersects(Flags::INVERSE | Flags::ALL_UNDERLINES | Flags::STRIKEOUT)
}

fn row_ansi<T>(term: &Term<T>, line: Line, cols: usize) -> String {
    let row = &term.grid()[line];
    let end = (0..cols).rev().find(|&c| significant(&row[Column(c)]));
    let mut out = String::new();
    let mut cur = (DEFAULT_FG, DEFAULT_BG, Flags::empty());
    let Some(end) = end else { return out };
    for c in 0..=end {
        let cell = &row[Column(c)];
        // 宽字符的第二格(和行尾放不下时留的占位)不写,字符本身已占两格
        if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let attr = (cell.fg, cell.bg, visual(cell.flags));
        if attr != cur {
            out.push_str(&sgr(attr.0, attr.1, attr.2));
            cur = attr;
        }
        out.push(if cell.c < ' ' || cell.c == '\x7f' { ' ' } else { cell.c });
        if let Some(z) = cell.zerowidth() {
            out.extend(z.iter());
        }
    }
    if cur != (DEFAULT_FG, DEFAULT_BG, Flags::empty()) {
        out.push_str("\x1b[0m");
    }
    // 写满整行时不要 EL:有的模拟器光标停在「待折行」的最后一格,EL 会把最后一个字擦掉
    if end + 1 < cols {
        out.push_str("\x1b[K");
    }
    out
}

fn goto(out: &mut String, row: usize, col: usize) {
    out.push_str(&format!("\x1b[{};{}H", row + 1, col + 1));
}

impl Snapshot {
    fn paint_row(&self, out: &mut String, i: usize) {
        goto(out, i, 0);
        // 先复位再写:上一行留下的属性不能带进来
        out.push_str("\x1b[0m");
        if self.rows[i].is_empty() {
            out.push_str("\x1b[K");
        } else {
            out.push_str(&self.rows[i]);
        }
    }

    fn cursor_tail(&self, out: &mut String) {
        goto(out, self.cursor.0, self.cursor.1);
        out.push_str(if self.modes.show_cursor { "\x1b[?25h" } else { "\x1b[?25l" });
    }

    /// 整屏:清屏 → 回滚(普通屏)→ 每行 → 模式 → 光标。接上 / 重连 / 换尺寸时发。
    pub fn full(&self) -> String {
        let rows = self.rows.len();
        let mut out = String::new();
        // 复位会被程序改过的状态(滚动区、原点模式、插入模式),开自动折行
        out.push_str("\x1b[?25l\x1b[0m\x1b[r\x1b[?6l\x1b[?7h\x1b[4l");
        if self.modes.alt_screen {
            out.push_str("\x1b[?1049h\x1b[0m\x1b[H\x1b[2J");
        } else {
            out.push_str("\x1b[?1049l\x1b[0m\x1b[H\x1b[2J\x1b[3J");
            if !self.history.is_empty() {
                // 回滚的行从上往下写、一路滚出去,再补 rows-1 个换行把最后一批也推进回滚区,留下空白的一屏给下面画
                for h in &self.history {
                    out.push_str(h);
                    out.push_str("\x1b[0m\r\n");
                }
                for _ in 1..rows {
                    out.push_str("\r\n");
                }
                out.push_str("\x1b[H");
            }
        }
        self.modes.set_all(&mut out);
        for i in 0..rows {
            self.paint_row(&mut out, i);
        }
        self.cursor_tail(&mut out);
        out
    }

    /// 相对上一次发出去的画面,只发变了的部分;什么都没变返回 None。
    /// 行数 / 列数变了要整屏(手机那边行列也该变了,由调用方在 resize 后补发 [`Snapshot::full`])。
    pub fn diff(&self, prev: &Snapshot) -> Option<String> {
        if self == prev {
            return None;
        }
        if self.cols != prev.cols || self.rows.len() != prev.rows.len() {
            return Some(self.full());
        }
        let n = self.rows.len();
        let mut out = String::from("\x1b[?25l");
        let screen_switched = self.modes.alt_screen != prev.modes.alt_screen;
        // 上一屏每行现在「应该」是什么,和新的一行行比
        let mut old: Vec<&str> = prev.rows.iter().map(String::as_str).collect();
        if screen_switched {
            // 备用屏进出:程序自己干的是「存光标 + 切屏 + 清」,照做,然后整屏重画
            out.push_str(if self.modes.alt_screen { "\x1b[?1049h\x1b[0m\x1b[2J" } else { "\x1b[?1049l" });
            old.iter_mut().for_each(|r| *r = "\u{0}");
        } else if !self.modes.alt_screen && self.history_len > prev.history_len {
            // 普通屏滚出去了 k 行:在最底下换 k 个行,手机那边顶上的 k 行也就进了它的回滚区;已有的行跟着上移,只重画真正不同的
            let k = (self.history_len - prev.history_len).min(n);
            goto(&mut out, n - 1, 0);
            out.push_str(&"\n".repeat(k));
            let mut shifted: Vec<&str> = old[k..].to_vec();
            shifted.extend(std::iter::repeat_n("", k));
            old = shifted;
        }
        self.modes.set_changed(&prev.modes, &mut out);
        for (i, o) in old.iter().enumerate().take(n) {
            if self.rows[i] != *o {
                self.paint_row(&mut out, i);
            }
        }
        self.cursor_tail(&mut out);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TermSize;
    use alacritty_terminal::event::EventListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    #[derive(Clone)]
    struct Nop;
    impl EventListener for Nop {}

    struct T {
        term: Term<Nop>,
        proc: Processor,
    }

    impl T {
        fn new(cols: usize, lines: usize) -> Self {
            let size = TermSize { columns: cols, lines, cell_width: gpui::px(8.), line_height: gpui::px(16.) };
            T { term: Term::new(Config { scrolling_history: 1000, ..Config::default() }, &size, Nop), proc: Processor::new() }
        }
        fn feed(&mut self, s: &str) {
            self.proc.advance(&mut self.term, s.as_bytes());
        }
        fn snap(&self, history: usize) -> Snapshot {
            snapshot(&self.term, history)
        }
    }

    type CellKey = (char, Color, Color, Flags);

    fn cells(t: &T) -> Vec<Vec<CellKey>> {
        (0..t.term.screen_lines())
            .map(|l| (0..t.term.columns()).map(|c| {
                let cell = &t.term.grid()[Line(l as i32)][Column(c)];
                // 空白格的前景无所谓(看不见),比的时候忽略
                let blank = cell.c == ' ' && !cell.flags.intersects(Flags::INVERSE | Flags::ALL_UNDERLINES | Flags::STRIKEOUT);
                (cell.c, if blank { DEFAULT_FG } else { cell.fg }, cell.bg, visual(cell.flags))
            }).collect())
            .collect()
    }

    fn history_text(t: &T) -> Vec<String> {
        let h = t.term.grid().history_size();
        (0..h)
            .map(|i| {
                let l = Line(i as i32 - h as i32);
                (0..t.term.columns()).map(|c| t.term.grid()[l][Column(c)].c).collect::<String>().trim_end().to_string()
            })
            .collect()
    }

    /// 把 A 的整屏灌进全新的 B,B 的画面必须和 A 一模一样
    fn replay(a: &T, history: usize) -> T {
        let mut b = T::new(a.term.columns(), a.term.screen_lines());
        b.feed(&a.snap(history).full());
        b
    }

    fn assert_same_screen(a: &T, b: &T) {
        assert_eq!(cells(a), cells(b), "画面不一致");
        assert_eq!(a.term.grid().cursor.point, b.term.grid().cursor.point, "光标不一致");
        assert_eq!(Modes::from_term(*a.term.mode()), Modes::from_term(*b.term.mode()), "模式不一致");
    }

    #[test]
    fn 颜色属性整屏复原() {
        let mut a = T::new(40, 6);
        a.feed("plain \x1b[1;31mbold red\x1b[0m \x1b[3;4;32mit-ul green\x1b[0m\r\n");
        a.feed("\x1b[38;5;208mindexed\x1b[0m \x1b[38;2;10;200;30mtrue\x1b[48;2;1;2;3m bg \x1b[0m\r\n");
        a.feed("\x1b[7minverse\x1b[27m \x1b[9mstrike\x1b[0m \x1b[2mdim\x1b[0m \x1b[91;102mbright\x1b[0m\r\n");
        a.feed("\x1b[44m          \x1b[0m|\r\n");
        a.feed("\x1b[4:3mcurly\x1b[0m \x1b[21mdbl\x1b[0m \x1b[8mhidden\x1b[0m");
        let b = replay(&a, 0);
        assert_same_screen(&a, &b);
    }

    #[test]
    fn 宽字符与组合字符() {
        let mut a = T::new(20, 4);
        a.feed("中文abc字\r\n");
        a.feed("e\u{301} 👍 ok\r\n");
        // 宽字符一直写到行尾(放不下时留占位)
        a.feed("123456789012345678\u{4e2d}\u{6587}");
        let b = replay(&a, 0);
        assert_same_screen(&a, &b);
    }

    #[test]
    fn 写满整行不会被擦掉最后一个字() {
        let mut a = T::new(10, 3);
        a.feed("0123456789");
        let b = replay(&a, 0);
        assert_same_screen(&a, &b);
        assert!(!a.snap(0).rows[0].contains("\x1b[K"));
    }

    #[test]
    fn 光标位置与显隐() {
        let mut a = T::new(30, 5);
        a.feed("abc\r\ndef\x1b[2;2H");
        assert_eq!(a.snap(0).cursor, (1, 1));
        assert_same_screen(&a, &replay(&a, 0));
        a.feed("\x1b[?25l");
        let s = a.snap(0);
        assert!(!s.modes.show_cursor);
        assert!(s.full().ends_with("\x1b[?25l"));
        let b = replay(&a, 0);
        assert_eq!(*b.term.mode() & TermMode::SHOW_CURSOR, TermMode::empty());
    }

    #[test]
    fn 模式_备用屏鼠标括号粘贴应用光标键() {
        let mut a = T::new(30, 5);
        a.feed("shell prompt$ ls\r\n");
        a.feed("\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?2004h\x1b[?1h\x1b[?1007h");
        a.feed("\x1b[HTUI line");
        let s = a.snap(0);
        assert_eq!(s.modes, Modes { alt_screen: true, app_cursor: true, mouse: 2, sgr_mouse: true, bracketed_paste: true, alt_scroll: true, show_cursor: true });
        let b = replay(&a, 0);
        assert_same_screen(&a, &b);
        assert!(b.term.mode().contains(TermMode::ALT_SCREEN | TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE | TermMode::BRACKETED_PASTE | TermMode::APP_CURSOR));
        // 备用屏不带回滚
        assert!(a.snap(100).history.is_empty());
    }

    #[test]
    fn 鼠标模式互相顶替() {
        let mut a = T::new(20, 3);
        a.feed("\x1b[?1000h\x1b[?1003h");
        assert_eq!(a.snap(0).modes.mouse, 3);
        let b = replay(&a, 0);
        assert!(b.term.mode().contains(TermMode::MOUSE_MOTION));
        assert!(!b.term.mode().contains(TermMode::MOUSE_REPORT_CLICK));
    }

    #[test]
    fn 普通屏带回滚() {
        let mut a = T::new(30, 5);
        for i in 0..40 {
            a.feed(&format!("line {i}\r\n"));
        }
        a.feed("prompt$ ");
        let b = replay(&a, 1000);
        assert_same_screen(&a, &b);
        assert_eq!(history_text(&a), history_text(&b), "回滚不一致");
        assert!(history_text(&b).len() >= 30);
        // 只要最近 10 行回滚
        let c = replay(&a, 10);
        assert_same_screen(&a, &c);
        assert_eq!(history_text(&c).len(), 10);
        assert_eq!(history_text(&c), history_text(&a)[history_text(&a).len() - 10..]);
    }

    #[test]
    fn 回滚少于一屏也对() {
        let mut a = T::new(30, 10);
        a.feed("a\r\nb\r\nc");
        let b = replay(&a, 1000);
        assert_same_screen(&a, &b);
        assert!(history_text(&b).is_empty());
    }

    #[test]
    fn 行级diff_只发变了的行() {
        let mut a = T::new(30, 6);
        a.feed("one\r\ntwo\r\nthree\r\n\x1b[31mfour\x1b[0m");
        let mut b = replay(&a, 0);
        let s1 = a.snap(0);
        assert_eq!(s1.diff(&s1), None, "没变就不发");

        a.feed("\x1b[2;1H\x1b[Kchanged");
        let s2 = a.snap(0);
        let d = s2.diff(&s1).unwrap();
        assert!(d.contains("changed"));
        for same in ["one", "three", "four"] {
            assert!(!d.contains(same), "没变的行 {same} 不该重发: {d:?}");
        }
        b.feed(&d);
        assert_same_screen(&a, &b);

        // 只动了光标
        a.feed("\x1b[5;3H");
        let s3 = a.snap(0);
        let d = s3.diff(&s2).unwrap();
        assert!(!d.contains("changed") && d.contains("\x1b[5;3H"));
        b.feed(&d);
        assert_same_screen(&a, &b);
    }

    #[test]
    fn diff_模式变化补发() {
        let mut a = T::new(30, 5);
        a.feed("hi");
        let mut b = replay(&a, 0);
        let s1 = a.snap(0);
        a.feed("\x1b[?2004h\x1b[?1000h\x1b[?1006h");
        let d = a.snap(0).diff(&s1).unwrap();
        assert!(d.contains("\x1b[?2004h") && d.contains("\x1b[?1000h") && d.contains("\x1b[?1006h"));
        assert!(!d.contains("hi"));
        b.feed(&d);
        assert_same_screen(&a, &b);
    }

    #[test]
    fn diff_进出备用屏() {
        let mut a = T::new(30, 5);
        for i in 0..12 {
            a.feed(&format!("hist {i}\r\n"));
        }
        let mut b = replay(&a, 1000);
        let hist_before = history_text(&b);
        let s1 = a.snap(0);
        a.feed("\x1b[?1049h\x1b[Hfull screen app\r\nrow2");
        let s2 = a.snap(0);
        b.feed(&s2.diff(&s1).unwrap());
        assert_same_screen(&a, &b);
        a.feed("\x1b[?1049l");
        let s3 = a.snap(0);
        b.feed(&s3.diff(&s2).unwrap());
        assert_same_screen(&a, &b);
        // 回到普通屏后手机那边的回滚还在
        assert_eq!(history_text(&b), hist_before);
    }

    #[test]
    fn diff_普通屏滚动时手机回滚同步增长() {
        let mut a = T::new(30, 5);
        for i in 0..8 {
            a.feed(&format!("old {i}\r\n"));
        }
        a.feed("$ ");
        let mut b = replay(&a, 1000);
        let mut prev = a.snap(0);
        // 一下子输出好几行(shell 里 ls)
        for round in 0..4 {
            a.feed(&format!("out {round}a\r\nout {round}b\r\n$ "));
            let s = a.snap(0);
            let d = s.diff(&prev).unwrap();
            b.feed(&d);
            assert_same_screen(&a, &b);
            assert_eq!(history_text(&a), history_text(&b), "第 {round} 轮回滚不一致");
            prev = s;
        }
        assert!(history_text(&b).len() > 8);
    }

    #[test]
    fn diff_尺寸变了就整屏() {
        let mut a = T::new(30, 5);
        a.feed("x");
        let s1 = a.snap(0);
        let mut c = T::new(40, 8);
        c.feed("y");
        let s2 = c.snap(0);
        assert_eq!(s2.diff(&s1).unwrap(), s2.full());
    }

    #[test]
    fn 空屏和只有光标移动() {
        let a = T::new(10, 3);
        let s = a.snap(0);
        assert!(s.rows.iter().all(|r| r.is_empty()));
        let b = replay(&a, 0);
        assert_same_screen(&a, &b);
    }
}
