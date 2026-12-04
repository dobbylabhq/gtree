//! 看不见的终端把回滚区的老行「冻」成紧凑格式,省内存;要看 / 要用时原样「解冻」回网格。
//!
//! 为什么:alacritty 的网格每一格 24 字节(字符 + 前景 + 背景 + 标记 + 附加信息指针),一行不管写了几个字都按整行宽分配。
//! 100 列 × 1 万行回滚 ≈ 24MB,开着远程访问时 Claude Code 走经典渲染、输出都滚进回滚区,几个标签跑上几小时就是一两百 MB
//! (2026-11-07 实测用户的正式版 351MB 里约 65MB 是这个,而且还在涨)。冻起来的行只存「写过的那几格」的字符和样式段,
//! 一行约 200 字节,是原来的十分之一左右。
//!
//! 怎么做(纯函数,不碰 GPUI,能单测):
//! - [`freeze`]:回滚区超过 [`KEEP`] + [`CHUNK`] 行时,把最老的(超出 `KEEP` 的部分)打包进 [`Frozen`],再让 alacritty 把它们从网格里删掉
//!   (`update_history` 收缩再放开,删的是最老的行)。
//! - [`thaw`]:把冻着的行按原顺序推回回滚区最前面:先存下现在的回滚 + 屏幕,清空回滚,逐行写到屏幕顶行再整屏上滚一行
//!   (这一行就进了回滚区),最后把屏幕原样写回。光标、模式、屏幕内容都不变。
//! - 冻着的 + 网格里的回滚加起来不超过回滚上限(和不冻时一样,最老的行被挤掉)。
//!
//! 只在回滚区里动:视图往上翻着、有选区时都不冻(调用方判断)。备用屏(vim、全屏的 Claude Code)时既不冻也不解冻 ——
//! `grid_mut` 那时拿到的是备用屏的网格;期间改了列数的话,回主屏后解冻按新列数补空格 / 截断(那几千行老输出不重新折行)。
//! 回滚区最前面增删了行,「回滚 + 屏幕」里的下标会整体挪动 —— 时间线靠 [`Frozen::head`] 跟着挪(见 `Timeline::sync_head`)。

use std::collections::VecDeque;
use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, CellExtra, Flags};
use alacritty_terminal::vte::ansi::Color;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::Term;

/// 冻的时候网格里留多少行回滚。要不少于手机拿快照时带的历史行数(gtree-ui `remote::HISTORY` = 1000),
/// 链接跨行识别、时间线追新行也都只看最近这些。
pub const KEEP: usize = 1000;
/// 超出 `KEEP` 这么多行才冻一次,免得每多几行就打包一次。
pub const CHUNK: usize = 1000;

/// 一段样式相同的格子。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    len: u16,
    fg: Color,
    bg: Color,
    flags: Flags,
}

/// 冻起来的一行:只存到最后一个不是空白格的位置,后面的都是默认格。
#[derive(Clone, Debug)]
pub(crate) struct PackedRow {
    cols: u16,
    /// 每格一个字符(宽字符后面的占位格也占一个)
    text: Box<str>,
    runs: Box<[Run]>,
    /// 带附加信息(组合字符、下划线颜色、OSC 8 链接)的格子,很少有
    extras: Box<[(u16, Arc<CellExtra>)]>,
}

impl PackedRow {
    fn pack(row: &Row<Cell>) -> Self {
        let cols = row.len();
        let default = Cell::default();
        let end = (0..cols).rev().find(|&c| row[Column(c)] != default).map_or(0, |c| c + 1);
        let mut text = String::with_capacity(end);
        let mut runs: Vec<Run> = Vec::new();
        let mut extras = Vec::new();
        for c in 0..end {
            let cell = &row[Column(c)];
            text.push(cell.c);
            match runs.last_mut() {
                Some(r) if r.fg == cell.fg && r.bg == cell.bg && r.flags == cell.flags && r.len < u16::MAX => r.len += 1,
                _ => runs.push(Run { len: 1, fg: cell.fg, bg: cell.bg, flags: cell.flags }),
            }
            if let Some(e) = &cell.extra {
                extras.push((c as u16, e.clone()));
            }
        }
        PackedRow { cols: cols as u16, text: text.into(), runs: runs.into(), extras: extras.into() }
    }

    /// 解回成 `columns` 列的一行(冻和解冻之间不会改列数 —— 改尺寸前先解冻;万一不一样,多的截掉、少的补空格)。
    fn unpack(&self, columns: usize) -> Row<Cell> {
        let mut row: Row<Cell> = Row::new(columns);
        let mut chars = self.text.chars();
        let mut col = 0usize;
        for r in self.runs.iter() {
            for _ in 0..r.len {
                let c = chars.next().unwrap_or(' ');
                if col < columns {
                    let cell = &mut row[Column(col)];
                    cell.c = c;
                    cell.fg = r.fg;
                    cell.bg = r.bg;
                    cell.flags = r.flags;
                }
                col += 1;
            }
        }
        for (c, e) in self.extras.iter() {
            if (*c as usize) < columns {
                row[Column(*c as usize)].extra = Some(e.clone());
            }
        }
        if columns < self.cols as usize {
            // 截短了:折行标记在原来的最后一格上,丢了也就是不再接到下一行,不会错位
            row[Column(columns - 1)].flags.remove(Flags::WRAPLINE);
        }
        row
    }

    /// 大约占多少字节(估算,给日志 / 测试看)。
    fn bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.text.len() + self.runs.len() * std::mem::size_of::<Run>() + self.extras.len() * 16
    }
}

/// 一个终端冻起来的老行(旧的在前)。
#[derive(Debug, Default)]
pub struct Frozen {
    rows: VecDeque<PackedRow>,
    /// 回滚区最前面一共净增了多少行(解冻 +,冻 −;被上限挤掉的不算,它们本来就会被挤掉)。时间线按它对齐下标
    head: i64,
}

impl Frozen {
    /// 冻着几行。
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// 见字段说明。
    pub fn head(&self) -> i64 {
        self.head
    }

    /// 冻着的行大约占多少字节。
    pub fn bytes(&self) -> usize {
        self.rows.iter().map(PackedRow::bytes).sum()
    }
}

/// 回滚区够长就把最老的行冻起来。返回冻了几行。`max_history` = 这个终端的回滚上限。
pub fn freeze<T>(term: &mut Term<T>, f: &mut Frozen, max_history: usize) -> usize {
    // 备用屏时 `grid_mut` 拿到的是备用屏的网格(没有回滚),冻着的行属于主屏
    if term.mode().contains(TermMode::ALT_SCREEN) {
        return 0;
    }
    let grid = term.grid_mut();
    let h = grid.history_size();
    if h <= KEEP + CHUNK {
        return 0;
    }
    // 网格自己的回滚已经到顶:两次冻之间挤掉过行。挤掉的比冻着的都新,不冻时冻着的这些早该被挤掉了
    if h >= max_history {
        f.rows.clear();
    }
    let n = h - KEEP;
    for abs in 0..n {
        let line = Line(abs as i32 - h as i32);
        f.rows.push_back(PackedRow::pack(&grid[line]));
    }
    // 收缩再放开:alacritty 删掉最老的 n 行(并释放它们的内存),上限照旧
    grid.update_history(KEEP);
    grid.update_history(max_history);
    f.head -= n as i64;
    // 和不冻时一样:总数超过上限,最老的被挤掉
    let over = (f.rows.len() + KEEP).saturating_sub(max_history);
    f.rows.drain(..over.min(f.rows.len()));
    n
}

/// 冻着的行全部推回回滚区最前面。返回推回了几行(被上限挤掉的不算)。
pub fn thaw<T>(term: &mut Term<T>, f: &mut Frozen) -> usize {
    // 备用屏时先不放回去(会推进备用屏的网格);回到主屏后下次要用时再解冻
    if f.rows.is_empty() || term.mode().contains(TermMode::ALT_SCREEN) {
        return 0;
    }
    let grid = term.grid_mut();
    let (h, screen, columns) = (grid.history_size(), grid.screen_lines(), grid.columns());
    // 现在的回滚 + 屏幕先存下来
    let saved: Vec<Row<Cell>> = (-(h as i32)..screen as i32).map(|l| grid[Line(l)].clone()).collect();
    grid.clear_history();
    let region = Line(0)..Line(screen as i32);
    let frozen = std::mem::take(&mut f.rows);
    let rows = frozen.iter().map(|p| p.unpack(columns)).chain(saved[..h].iter().cloned());
    for row in rows {
        grid[Line(0)] = row;
        grid.scroll_up::<Color>(&region, 1);
    }
    for (i, row) in saved.into_iter().skip(h).enumerate() {
        grid[Line(i as i32)] = row;
    }
    let added = grid.history_size() as i64 - h as i64;
    f.head += added;
    added.max(0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::EventListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    struct Nop;
    impl EventListener for Nop {}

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

    fn term(cols: usize, rows: usize, history: usize) -> (Term<Nop>, Processor) {
        (Term::new(Config { scrolling_history: history, ..Config::default() }, &Size(cols, rows), Nop), Processor::new())
    }

    /// 整个网格(回滚 + 屏幕)每一格的全部内容
    fn dump(t: &Term<Nop>) -> Vec<Vec<Cell>> {
        let g = t.grid();
        let h = g.history_size() as i32;
        (-h..g.screen_lines() as i32).map(|l| (0..g.columns()).map(|c| g[Line(l)][Column(c)].clone()).collect()).collect()
    }

    fn feed(t: &mut Term<Nop>, p: &mut Processor, n: usize) {
        for i in 0..n {
            // 颜色、粗体、中文宽字符、一行写满折下去、OSC 8 链接
            let long = if i % 7 == 0 { "x".repeat(50) } else { String::new() };
            let link = if i % 11 == 0 { "\x1b]8;id=k;https://a.b/c\x1b\\link\x1b]8;;\x1b\\" } else { "" };
            p.advance(t, format!("\x1b[38;5;{}m⏺\x1b[0m \x1b[1m{i}\x1b[0m 中文{long}{link} \x1b[48;2;1;2;3mbg\x1b[0m\r\n", i % 200).as_bytes());
        }
        p.advance(t, b"prompt> half");
    }

    #[test]
    fn 冻了再解冻_网格一格不差() {
        let (mut t, mut p) = term(40, 10, 10_000);
        feed(&mut t, &mut p, 5000);
        let before = dump(&t);
        let cursor = t.grid().cursor.point;
        let h = t.grid().history_size();
        let mut f = Frozen::default();
        let n = freeze(&mut t, &mut f, 10_000);
        assert_eq!(n, h - KEEP);
        assert_eq!(t.grid().history_size(), KEEP);
        assert_eq!(f.head(), -(n as i64));
        // 屏幕和留下的回滚没动
        assert_eq!(dump(&t)[..], before[n..]);
        assert_eq!(thaw(&mut t, &mut f), n);
        assert_eq!(f.head(), 0);
        assert!(f.is_empty());
        assert_eq!(t.grid().cursor.point, cursor);
        assert_eq!(dump(&t), before);
        // 解冻后接着输出照常
        p.advance(&mut t, b"\r\nnext\r\n");
        assert_eq!(t.grid().history_size(), h + 2);
    }

    #[test]
    fn 冻着时接着输出_解冻后顺序对_总数不超上限() {
        let (mut t, mut p) = term(30, 5, 3000);
        feed(&mut t, &mut p, 2500);
        let mut f = Frozen::default();
        freeze(&mut t, &mut f, 3000);
        feed(&mut t, &mut p, 2500); // 网格回滚又涨回来、超过上限的部分被挤掉
        freeze(&mut t, &mut f, 3000);
        assert!(f.len() + t.grid().history_size() <= 3000);
        thaw(&mut t, &mut f);
        // 和一直不冻的终端完全一样
        let (mut u, mut q) = term(30, 5, 3000);
        feed(&mut u, &mut q, 2500);
        feed(&mut u, &mut q, 2500);
        let (a, b) = (dump(&t), dump(&u));
        assert_eq!(a.len(), b.len());
        let first_bad = a.iter().zip(&b).position(|(x, y)| x != y);
        if let Some(i) = first_bad {
            let c = a[i].iter().zip(&b[i]).position(|(x, y)| x != y).unwrap();
            panic!("行 {i} 列 {c}: {:?} vs {:?}", a[i][c], b[i][c]);
        }
    }

    #[test]
    fn 备用屏时不放回去_回主屏后照常解冻() {
        let (mut t, mut p) = term(40, 10, 10_000);
        feed(&mut t, &mut p, 3000);
        let mut f = Frozen::default();
        let n = freeze(&mut t, &mut f, 10_000);
        assert!(n > 0);
        p.advance(&mut t, b"\x1b[?1049h");
        let alt_before = dump(&t);
        assert_eq!(thaw(&mut t, &mut f), 0);
        assert_eq!(freeze(&mut t, &mut f, 10_000), 0);
        assert_eq!(dump(&t), alt_before);
        p.advance(&mut t, b"\x1b[?1049l");
        let main = dump(&t);
        assert_eq!(thaw(&mut t, &mut f), n);
        assert_eq!(dump(&t)[n..], main[..]);
    }

    #[test]
    fn 回滚不够长不冻() {
        let (mut t, mut p) = term(40, 10, 10_000);
        feed(&mut t, &mut p, 1200);
        assert!(t.grid().history_size() <= KEEP + CHUNK);
        let mut f = Frozen::default();
        assert_eq!(freeze(&mut t, &mut f, 10_000), 0);
        assert_eq!(thaw(&mut t, &mut f), 0);
    }

    #[test]
    fn 冻起来的行小得多() {
        let (mut t, mut p) = term(120, 10, 10_000);
        feed(&mut t, &mut p, 6000);
        let h = t.grid().history_size();
        let mut f = Frozen::default();
        let n = freeze(&mut t, &mut f, 10_000);
        let grid_bytes = n * 120 * std::mem::size_of::<Cell>();
        assert!(f.bytes() * 5 < grid_bytes, "冻后 {} 字节,网格 {} 字节(h={h})", f.bytes(), grid_bytes);
    }

    /// 量冻 / 解冻 9000 行 × 120 列要多久(`cargo test --release -p gpui-term --lib 冻解冻耗时 -- --ignored --nocapture`)
    #[test]
    #[ignore]
    fn 冻解冻耗时() {
        let (mut t, mut p) = term(120, 40, 10_000);
        feed(&mut t, &mut p, 12_000);
        let mut f = Frozen::default();
        let at = std::time::Instant::now();
        let n = freeze(&mut t, &mut f, 10_000);
        let fz = at.elapsed();
        let at = std::time::Instant::now();
        thaw(&mut t, &mut f);
        println!("冻 {n} 行 {fz:?},解冻 {:?},冻着约 {}KB", at.elapsed(), f.bytes() / 1024);
    }
}
