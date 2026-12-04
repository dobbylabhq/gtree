//! 终端时间线:把「滚出屏幕、不会再变的行」收成一份只追加的日志,给手机按块拉取、按指纹缓存(docs/mobile.md 第八节)。
//!
//! 为什么不直接读 alacritty 的回滚区:它没有「一共滚出去多少行」的计数,回滚到顶(默认 1 万行)后最老的行被挤掉,
//! 按下标数的行号就整体挪了;改列数时还会把软折行重新排一遍。所以这里另存一份:
//! - 每次 [`Timeline::sync`] 找出「上次收到的最后一行现在在哪」,把它之后进了回滚区的行收进来。
//!   回滚没到顶时位置不变(下标从最老的一行数),一次比对就中;到顶后往前挪了 k 行,用最近几行的指纹找 k。
//! - 软折行接回一行(手机按自己的宽度重新折);程序自己硬换行的保持原样。
//! - 收进来的行不再变:回滚区被清(`clear`)、改列数重排,都不影响已收的行;序号从会话开始一直往上数。
//! - 每 [`BLOCK`] 行一块,块满了才有指纹(内容的 128 位哈希),手机按指纹永久缓存。
//!
//! 只在普通屏收:备用屏(vim、全屏模式的 Claude Code)没有回滚区,这时时间线停着,手机只看实时画面。
//! 纯函数,不碰 GPUI,能单测(见本文件的测试)。

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor};

/// 一块多少行。
pub const BLOCK: usize = 256;
/// 回滚到顶后找「挪了几行」最多找这么远(两拍之间滚出去的行数远小于它;不设上限的话,一次 `clear` 之后对不上时
/// 要在主线程上把整个回滚区哈希好几遍)。
const MAX_SHIFT: usize = 4096;
/// 比对位置用最近几行的指纹。够长才不会被连续空行、重复的框线认错位置(回滚到顶后才用得上)。
const SIG: usize = 24;

/// 时间线里的一行(软折行已接回):文字 + 样式段。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TlLine {
    pub text: String,
    /// 不是默认样式的段:`[起点, 长度, 前景, 背景, 标记]`,起点和长度按 **UTF-16** 计(手机是 JS)。
    /// 颜色:-1 默认;0–255 调色板;`0x1000000 | rgb` 真彩。标记见 [`FL_BOLD`] 等。
    pub spans: Vec<[i32; 5]>,
}

pub const FL_BOLD: i32 = 1;
pub const FL_DIM: i32 = 2;
pub const FL_ITALIC: i32 = 4;
pub const FL_UNDERLINE: i32 = 8;
pub const FL_INVERSE: i32 = 16;
pub const FL_HIDDEN: i32 = 32;
pub const FL_STRIKE: i32 = 64;
/// 宽字符(占两格):手机画历史时按两格宽排,框线才对得齐
pub const FL_WIDE: i32 = 128;

fn color_code(c: Color) -> i32 {
    match c {
        Color::Named(n) => {
            let i = n as usize;
            match i {
                0..=15 => i as i32,
                i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => (i - NamedColor::DimBlack as usize) as i32,
                _ => -1,
            }
        }
        Color::Indexed(i) => i as i32,
        Color::Spec(c) => 0x100_0000 | ((c.r as i32) << 16) | ((c.g as i32) << 8) | c.b as i32,
    }
}

fn flag_code(f: Flags) -> i32 {
    let mut v = 0;
    for (bit, code) in [
        (Flags::BOLD, FL_BOLD),
        (Flags::DIM, FL_DIM),
        (Flags::ITALIC, FL_ITALIC),
        (Flags::ALL_UNDERLINES, FL_UNDERLINE),
        (Flags::INVERSE, FL_INVERSE),
        (Flags::HIDDEN, FL_HIDDEN),
        (Flags::STRIKEOUT, FL_STRIKE),
        (Flags::WIDE_CHAR, FL_WIDE),
    ] {
        if f.intersects(bit) {
            v |= code;
        }
    }
    v
}

fn blank(c: &Cell) -> bool {
    (c.c == ' ' || c.c == '\0') && color_code(c.bg) == -1 && !c.flags.intersects(Flags::INVERSE | Flags::ALL_UNDERLINES | Flags::STRIKEOUT)
}

/// 一个物理行:(文字和样式, 是否软折到下一行)。行尾空白去掉。
fn read_row<T>(term: &Term<T>, line: Line) -> (TlLine, bool) {
    let cols = term.columns();
    let row = &term.grid()[line];
    let wrapped = row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);
    let end = (0..cols).rev().find(|&c| !blank(&row[Column(c)]));
    let mut out = TlLine::default();
    let Some(end) = end else { return (out, wrapped) };
    let mut u16pos = 0i32;
    let mut cur: Option<[i32; 5]> = None;
    for c in 0..=end {
        let cell = &row[Column(c)];
        if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let ch = if cell.c < ' ' || cell.c == '\x7f' { ' ' } else { cell.c };
        let mut n = ch.len_utf16() as i32;
        out.text.push(ch);
        if let Some(z) = cell.zerowidth() {
            for &zc in z {
                out.text.push(zc);
                n += zc.len_utf16() as i32;
            }
        }
        let style = [color_code(cell.fg), color_code(cell.bg), flag_code(cell.flags)];
        match &mut cur {
            Some(s) if s[2..] == style && s[0] + s[1] == u16pos => s[1] += n,
            _ => {
                if let Some(s) = cur.take() {
                    out.spans.push(s);
                }
                cur = Some([u16pos, n, style[0], style[1], style[2]]);
            }
        }
        u16pos += n;
    }
    if let Some(s) = cur {
        out.spans.push(s);
    }
    // 默认样式的段不用记
    out.spans.retain(|s| s[2] != -1 || s[3] != -1 || s[4] != 0);
    (out, wrapped)
}

/// 行的身份(比对位置用):文字 + 样式 + 折没折。不跨进程,用标准库的哈希即可。
fn row_hash<T>(term: &Term<T>, line: Line) -> u64 {
    use std::hash::{Hash, Hasher};
    let cols = term.columns();
    let row = &term.grid()[line];
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for c in 0..cols {
        let cell = &row[Column(c)];
        cell.c.hash(&mut h);
        color_code(cell.fg).hash(&mut h);
        color_code(cell.bg).hash(&mut h);
        cell.flags.bits().hash(&mut h);
    }
    h.finish()
}

/// 块指纹:FNV-1a 两路(不同初值)拼成 128 位。要跨进程稳定(手机缓存的键),不能用标准库的哈希。
fn block_fp(lines: &[TlLine]) -> String {
    let mut a: u64 = 0xcbf2_9ce4_8422_2325;
    let mut b: u64 = 0x6c62_272e_07bb_0142;
    let mut feed = |bytes: &[u8]| {
        for &x in bytes {
            a = (a ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3);
            b = (b ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(5);
        }
    };
    for l in lines {
        feed(l.text.as_bytes());
        feed(&[0]);
        for s in &l.spans {
            for v in s {
                feed(&v.to_le_bytes());
            }
        }
        feed(&[0xff]);
    }
    format!("{a:016x}{b:016x}")
}

/// 「你的每次提问」所在的行(手机上按它跳):Claude Code 把提问画成 `❯ …`。不认 `> `:Markdown 引用也长这样。
fn is_anchor(l: &TlLine) -> bool {
    l.text.trim_start().starts_with("❯ ")
}

/// 一个终端的时间线。见模块说明。
#[derive(Debug)]
pub struct Timeline {
    /// `lines[0]` 的序号(总是 [`BLOCK`] 的整数倍:丢老的行一次丢一整块)
    base: u64,
    lines: Vec<TlLine>,
    /// 软折行还没接完的那一行(下一行接着它)
    partial: Option<TlLine>,
    /// 上次收到的最后一个物理行,在「回滚 + 屏幕」里的下标(0 = 回滚区最老的一行)
    last_abs: Option<usize>,
    /// 最近收到的几个物理行的身份,新的在后
    sig: Vec<u64>,
    cols: usize,
    /// 已满的块的指纹(按块号)
    fps: std::collections::HashMap<u64, String>,
    anchors: Vec<u64>,
    /// 最多留多少行(超了丢最老的整块)
    max: usize,
    started: bool,
    /// 上次同步时回滚区的行数和屏幕行数(屏幕没变高、回滚却变少 = 被清过)
    last_h: usize,
    last_rows: usize,
    /// 最近收的行各自的最后一个物理行在「回滚 + 屏幕」里的下标(新的在后):屏幕变高时收过的行会被拉回屏幕,
    /// 靠它算出哪些行此刻也在实时区里([`Timeline::shown_from`]),手机上历史区先藏起来,不然同一行出现两次
    recent: std::collections::VecDeque<(u64, usize)>,
    shown_from: u64,
    /// 回滚被清过之后按文字去重(给「程序清回滚再整段重印」兜底)。只有 shell 的标签关掉:shell 里 `clear` 后再跑一遍
    /// 同样的命令(`git status`),输出和上次一模一样,按文字会被认成「已收过」,整段新输出就丢了
    text_dedupe: bool,
    /// 上次同步时终端回滚区最前面的净增行数(见 [`crate::frozen::Frozen::head`])
    head: i64,
}

impl Default for Timeline {
    /// 每个终端最多留 3 万行(一行平均百来字节,约 3–5 MB)
    fn default() -> Self {
        Self::new(30_000)
    }
}

impl Timeline {
    pub fn new(max_lines: usize) -> Self {
        Self {
            base: 0,
            lines: Vec::new(),
            partial: None,
            last_abs: None,
            sig: Vec::new(),
            cols: 0,
            fps: Default::default(),
            anchors: Vec::new(),
            max: max_lines.max(BLOCK * 2),
            started: false,
            last_h: 0,
            last_rows: 0,
            recent: Default::default(),
            shown_from: 0,
            text_dedupe: true,
            head: 0,
        }
    }

    /// 只有 shell 的标签:清过回滚之后不按文字去重(见 [`Timeline::text_dedupe`])。
    pub fn for_shell(max_lines: usize) -> Self {
        Self { text_dedupe: false, ..Self::new(max_lines) }
    }

    /// 还没收过任何东西(第一次同步会把回滚区里已有的全部收下)。
    pub fn started(&self) -> bool {
        self.started
    }

    /// 终端在回滚区最前面增删了行(看不见的终端把老行冻起来 / 解冻,见 [`crate::frozen`]):已收的行在
    /// 「回滚 + 屏幕」里的下标整体挪了,跟着挪,不然会被当成「回滚被清过」或者把老行再收一遍。
    /// `head` 是终端那边的累计值,这里按和上次的差挪。
    pub fn sync_head(&mut self, head: i64) {
        let delta = head - self.head;
        self.head = head;
        if delta == 0 || !self.started {
            return;
        }
        self.last_h = (self.last_h as i64 + delta).max(0) as usize;
        self.move_recent(delta as isize);
        self.last_abs = match self.last_abs {
            // 上次收到的最后一行也被冻走了(收得太慢):剩下的都没收过,从头收
            Some(p) if (p as i64) + delta < 0 => {
                self.sig.clear();
                None
            }
            Some(p) => Some((p as i64 + delta) as usize),
            None => None,
        };
    }

    /// 下一行的序号 = 一共收了多少行(含已经丢掉的老行)。
    pub fn total(&self) -> u64 {
        self.base + self.lines.len() as u64
    }

    /// 还留着的最老一块的块号。
    pub fn first_block(&self) -> u64 {
        self.base / BLOCK as u64
    }

    /// 已满的块:`first_block()..end`。
    pub fn full_blocks_end(&self) -> u64 {
        self.total() / BLOCK as u64
    }

    /// 一块的指纹和内容;没满 / 已经丢掉返回 None。
    pub fn block(&mut self, i: u64) -> Option<(String, &[TlLine])> {
        if i < self.first_block() || i >= self.full_blocks_end() {
            return None;
        }
        let from = (i * BLOCK as u64 - self.base) as usize;
        let lines = &self.lines[from..from + BLOCK];
        let fp = self.fps.entry(i).or_insert_with(|| block_fp(lines)).clone();
        Some((fp, lines))
    }

    /// 从序号 `from` 起到最新的行(`from` 比留着的还老时从最老的开始)。返回实际起点。
    pub fn lines_from(&self, from: u64) -> (u64, &[TlLine]) {
        let from = from.clamp(self.base, self.total());
        (from, &self.lines[(from - self.base) as usize..])
    }

    /// 从这一行起(到最新)的行此刻也显示在屏幕上(屏幕变高时被拉回去的):手机的历史区要把它们藏起来。
    pub fn shown_from(&self) -> u64 {
        self.shown_from
    }

    /// 已收的行在「回滚 + 屏幕」里的位置整体挪了 `delta`(回滚到顶挤掉老行 / 改尺寸重排)。
    fn move_recent(&mut self, delta: isize) {
        for r in &mut self.recent {
            r.1 = (r.1 as isize + delta).max(0) as usize;
        }
    }

    /// 提问所在的行号(旧到新)。
    pub fn anchors(&self) -> &[u64] {
        &self.anchors
    }

    fn push_line(&mut self, l: TlLine) {
        if is_anchor(&l) {
            self.anchors.push(self.total());
        }
        self.lines.push(l);
        if self.lines.len() > self.max {
            self.lines.drain(..BLOCK);
            self.fps.remove(&self.first_block());
            self.base += BLOCK as u64;
            let base = self.base;
            self.anchors.retain(|&a| a >= base);
        }
    }

    /// 收一个物理行:软折的接到 `partial` 上,折完了才算一行。
    fn take_row<T>(&mut self, term: &Term<T>, line: Line, abs: usize) {
        let (row, wrapped) = read_row(term, line);
        let row = match self.partial.take() {
            Some(mut p) => {
                let off = p.text.encode_utf16().count() as i32;
                // 折行处前半截的行尾空白被去掉了,但它确实占着格子:补回来,不然两半粘在一起
                let pad = self.cols.saturating_sub(display_width(&p.text));
                if pad > 0 && !row.text.is_empty() {
                    p.text.extend(std::iter::repeat_n(' ', pad));
                }
                let off = off + if row.text.is_empty() { 0 } else { pad as i32 };
                p.text.push_str(&row.text);
                p.spans.extend(row.spans.into_iter().map(|mut s| {
                    s[0] += off;
                    s
                }));
                p
            }
            None => row,
        };
        if wrapped {
            self.partial = Some(row);
        } else {
            self.recent.push_back((self.total(), abs));
            if self.recent.len() > 1024 {
                self.recent.pop_front();
            }
            self.push_line(row);
        }
    }

    fn remember<T>(&mut self, term: &Term<T>, line: Line) {
        self.sig.push(row_hash(term, line));
        if self.sig.len() > SIG {
            self.sig.remove(0);
        }
    }

    /// 回滚到顶后挪了几行:在 `p` 往前 MAX_SHIFT 行里找以哪一行结尾正好是 `sig`。每行只哈希一次。
    fn find_shift<T>(&self, term: &Term<T>, p: usize, h: usize) -> Option<usize> {
        let n = self.sig.len();
        if n == 0 {
            return None;
        }
        let lo = p.saturating_sub(MAX_SHIFT + n);
        let rows = h + term.screen_lines();
        let hashes: Vec<u64> = (lo..=p.min(rows.saturating_sub(1))).map(|abs| row_hash(term, Line(abs as i32 - h as i32))).collect();
        (1..=p.min(MAX_SHIFT)).find(|&k| {
            let end = p - k;
            end + 1 >= n && end + 1 - n >= lo && end - lo < hashes.len() && hashes[end + 1 - n - lo..=end - lo] == self.sig[..]
        })
    }

    /// 以 `abs` 为结尾的几行是不是正好是 `sig`。
    fn sig_at<T>(&self, term: &Term<T>, abs: usize, h: usize) -> bool {
        let rows = h + term.screen_lines();
        if self.sig.is_empty() || abs >= rows || abs + 1 < self.sig.len() {
            return false;
        }
        let start = abs + 1 - self.sig.len();
        self.sig.iter().enumerate().all(|(i, &s)| row_hash(term, Line((start + i) as i32 - h as i32)) == s)
    }

    /// 换基准:只记位置不收行(改列数后回滚被重排时用)。按文字找已收的最后几行现在在哪 —— 改尺寸常常同时让屏幕变高,
    /// 收过的几行被拉回屏幕里,不能当成「回滚区里的都收过了」,否则它们再滚出去时会重复收。找不到才按回滚区末尾算。
    fn rebase<T>(&mut self, term: &Term<T>, h: usize) {
        if let Some(p) = self.partial.take() {
            self.push_line(p);
        }
        self.sig.clear();
        self.cols = term.columns();
        let found = self.find_by_text(term, h, h + term.screen_lines());
        let next = found.unwrap_or(h);
        match (found, self.last_abs) {
            (Some(n), Some(old)) => self.move_recent(n as isize - 1 - old as isize),
            _ => self.recent.clear(),
        }
        if next == 0 {
            self.last_abs = None;
            return;
        }
        for abs in next.saturating_sub(SIG)..next {
            self.remember(term, Line(abs as i32 - h as i32));
        }
        self.last_abs = Some(next - 1);
    }

    /// 把新进回滚区的行收进来。返回有没有收到新行。
    pub fn sync<T>(&mut self, term: &Term<T>) -> bool {
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return false;
        }
        let before = self.total();
        let h = term.grid().history_size();
        if !self.started {
            // 第一次:回滚区里已有的全部收下(接上手机前的历史)
            self.started = true;
            self.cols = term.columns();
        } else if term.columns() != self.cols {
            // 改了列数:alacritty 把软折行重新排过,回滚里的行都变了样 —— 已收的不动,从现在起接着收
            self.rebase(term, h);
            self.last_h = h;
            self.last_rows = term.screen_lines();
            self.update_shown(h);
            return self.total() != before;
        }
        // 屏幕没变高、回滚却变少了 = 被 `clear` 清过。要先判:清完再输出一模一样的内容(shell 里再跑一遍 `git status`)时,
        // 「位置没变」的指纹比对也会对上,被当成什么都没发生
        let cleared = self.last_abs.is_some() && h < self.last_h && term.screen_lines() == self.last_rows;
        let from = match self.last_abs {
            None => 0,
            Some(p) if !cleared && self.sig_at(term, p, h) => p + 1,
            Some(p) => {
                // 回滚到顶后最老的行被挤掉,整体往前挪了 k 行(只在没被清过时找,而且最多找 MAX_SHIFT 行);
                // 都对不上就从头收现在回滚里的
                let shift = if cleared { None } else { self.find_shift(term, p, h) };
                match shift {
                    Some(k) => {
                        self.move_recent(-(k as isize));
                        p - k + 1
                    }
                    None => {
                        if let Some(part) = self.partial.take() {
                            self.push_line(part);
                        }
                        self.sig.clear();
                        // 保险:按文字找上次收的最后几行还在不在(程序清了回滚又整段重印时),在就只收它之后的,不重复收
                        let found = if self.text_dedupe { self.find_by_text(term, h, h) } else { None };
                        match found {
                            Some(n) => self.move_recent(n as isize - 1 - p as isize),
                            None => self.recent.clear(),
                        }
                        found.unwrap_or(0)
                    }
                }
            }
        };
        if from < h {
            for abs in from..h {
                let line = Line(abs as i32 - h as i32);
                self.take_row(term, line, abs);
                self.remember(term, line);
            }
            self.last_abs = Some(h - 1);
        } else if let Some(p) = self.last_abs {
            // 屏幕变高,收过的行被拉回屏幕里了:位置照记,等它们再滚出去时不会重复收
            self.last_abs = Some(p.min(from.saturating_sub(1)));
        }
        self.last_h = h;
        self.last_rows = term.screen_lines();
        self.update_shown(h);
        self.total() != before
    }

    fn update_shown(&mut self, h: usize) {
        let total = self.total();
        self.shown_from = self.recent.iter().find(|r| r.1 >= h).map_or(total, |r| r.0).max(self.base);
    }
}

impl Timeline {
    /// 在「回滚 + 屏幕」的前 `upto` 行里按文字找「已收的最后几行」,返回它们后面那一行的下标(0 = 回滚区最老的一行)。
    /// 最后几行没什么字(多是空行)时不认,免得认错。
    fn find_by_text<T>(&self, term: &Term<T>, h: usize, upto: usize) -> Option<usize> {
        const N: usize = 8;
        if self.lines.len() < N {
            return None;
        }
        let want: Vec<&str> = self.lines[self.lines.len() - N..].iter().map(|l| l.text.as_str()).collect();
        if want.iter().filter(|t| !t.trim().is_empty()).count() < 3 {
            return None;
        }
        // 回滚区接成逻辑行:(文字, 最后一个物理行的下标)
        let mut logical: Vec<(String, usize)> = Vec::new();
        let mut cur = String::new();
        for abs in 0..upto {
            let (row, wrapped) = read_row(term, Line(abs as i32 - h as i32));
            cur.push_str(&row.text);
            if !wrapped {
                logical.push((std::mem::take(&mut cur), abs));
            }
        }
        (N..=logical.len()).rev().find(|&end| logical[end - N..end].iter().zip(&want).all(|((a, _), b)| a.trim_end() == b.trim_end())).map(|end| logical[end - 1].1 + 1)
    }
}

/// 显示宽度(宽字符两格)。只在补折行处的空白时用,粗算即可。
fn display_width(s: &str) -> usize {
    s.chars().map(|c| if is_wide(c) { 2 } else { 1 }).sum()
}

fn is_wide(c: char) -> bool {
    let c = c as u32;
    matches!(c,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD)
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
        fn new(cols: usize, lines: usize, history: usize) -> Self {
            let size = TermSize { columns: cols, lines, cell_width: gpui::px(8.), line_height: gpui::px(16.) };
            T { term: Term::new(Config { scrolling_history: history, ..Config::default() }, &size, Nop), proc: Processor::new() }
        }
        fn feed(&mut self, s: &str) {
            self.proc.advance(&mut self.term, s.as_bytes());
        }
        fn resize(&mut self, cols: usize, lines: usize) {
            let size = TermSize { columns: cols, lines, cell_width: gpui::px(8.), line_height: gpui::px(16.) };
            self.term.resize(size);
        }
    }

    fn texts(tl: &Timeline) -> Vec<String> {
        tl.lines_from(0).1.iter().map(|l| l.text.clone()).collect()
    }

    fn nums(from: usize, to: usize) -> Vec<String> {
        (from..to).map(|i| format!("line {i}")).collect()
    }

    #[test]
    fn 滚出去的行按顺序收进来_屏幕上的不收() {
        let mut t = T::new(30, 5, 1000);
        let mut tl = Timeline::default();
        for i in 0..12 {
            t.feed(&format!("line {i}\r\n"));
        }
        assert!(tl.sync(&t.term));
        // 12 行 + 光标所在的空行,屏幕 5 行:滚出去 8 行
        assert_eq!(texts(&tl), nums(0, 8));
        assert!(!tl.sync(&t.term), "没新行就不报变化");
        for i in 12..20 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        assert_eq!(texts(&tl), nums(0, 16));
    }

    #[test]
    fn 终端冻起老回滚_解冻_时间线不丢不重() {
        use crate::frozen::{freeze, thaw, Frozen, KEEP};
        let mut t = T::new(30, 5, 10_000);
        let mut tl = Timeline::default();
        let mut f = Frozen::default();
        let mut n = 0;
        let mut feed = |t: &mut T, k: usize| {
            for _ in 0..k {
                t.feed(&format!("line {n}\r\n"));
                n += 1;
            }
        };
        feed(&mut t, 3000);
        tl.sync_head(f.head());
        tl.sync(&t.term);
        // 同步过再冻:下标整体前移
        assert!(freeze(&mut t.term, &mut f, 10_000) > 0);
        feed(&mut t, 50);
        tl.sync_head(f.head());
        tl.sync(&t.term);
        // 冻了还没同步就又来了输出、再解冻:下标整体后移
        feed(&mut t, 2500);
        tl.sync_head(f.head());
        tl.sync(&t.term);
        freeze(&mut t.term, &mut f, 10_000);
        feed(&mut t, 30);
        thaw(&mut t.term, &mut f);
        tl.sync_head(f.head());
        tl.sync(&t.term);
        assert_eq!(t.term.grid().history_size() > KEEP, true);
        // 滚出去的 = 总行数 - 屏幕上的 4 行(第 5 行是光标所在的空行)
        assert_eq!(texts(&tl), nums(0, n - 4));
    }

    #[test]
    fn 回滚到顶后行号照样往上数() {
        let mut t = T::new(20, 4, 50);
        let mut tl = Timeline::default();
        for i in 0..40 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        // 分几次输出,中间同步:回滚上限 50 行,一共滚出去几百行
        for round in 0..20 {
            for i in 0..23 {
                t.feed(&format!("line {}\r\n", 40 + round * 23 + i));
            }
            tl.sync(&t.term);
        }
        let n = 40 + 20 * 23;
        assert_eq!(texts(&tl), nums(0, n - 3), "到顶后一行不丢、不重复");
        assert_eq!(tl.total(), (n - 3) as u64);
    }

    #[test]
    fn 好久没同步_回滚到顶挤掉一些_接上后从还在的接着收() {
        let mut t = T::new(20, 4, 50);
        let mut tl = Timeline::default();
        for i in 0..30 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        assert_eq!(texts(&tl), nums(0, 27));
        // 手机断开期间又输出了 40 行(还在回滚上限之内能找到上次的位置)
        for i in 30..70 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        assert_eq!(texts(&tl), nums(0, 67));
    }

    #[test]
    fn 软折行接回一行_硬换行不接() {
        let mut t = T::new(10, 3, 100);
        let mut tl = Timeline::default();
        t.feed("abcdefghijKLMNO\r\nshort\r\n0123456789\r\nx\r\n\r\n\r\n\r\n");
        tl.sync(&t.term);
        let v = texts(&tl);
        assert_eq!(v[0], "abcdefghijKLMNO");
        assert_eq!(v[1], "short");
        // 正好写满一行没有折到下一行
        assert_eq!(v[2], "0123456789");
        assert_eq!(v[3], "x");
    }

    #[test]
    fn 样式段按utf16计_宽字符有标记() {
        let mut t = T::new(30, 2, 100);
        let mut tl = Timeline::default();
        t.feed("ok \x1b[1;31m红色\x1b[0m 👍\x1b[38;2;1;2;3mz\x1b[0m\r\n\r\n\r\n");
        tl.sync(&t.term);
        let l = &tl.lines_from(0).1[0];
        assert_eq!(l.text, "ok 红色 👍z");
        // 「红色」:起点 3,两个字,粗体 + 红,宽字符
        assert!(l.spans.contains(&[3, 2, 1, -1, FL_BOLD | FL_WIDE]), "{:?}", l.spans);
        // 👍 是两个 UTF-16 单元:z 从 3+2+1+2 = 8 开始
        assert!(l.spans.iter().any(|s| s[0] == 8 && s[1] == 1 && s[2] == 0x100_0000 | 0x010203), "{:?}", l.spans);
    }

    #[test]
    fn 改列数后已收的不变_新行接着收() {
        let mut t = T::new(20, 4, 1000);
        let mut tl = Timeline::default();
        for i in 0..10 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let before = texts(&tl);
        t.resize(12, 4);
        tl.sync(&t.term);
        assert_eq!(texts(&tl), before, "改列数不重复收、不改已收的");
        for i in 10..16 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let v = texts(&tl);
        assert_eq!(&v[..before.len()], &before[..]);
        assert!(v.ends_with(&nums(10, 13)) || v.contains(&"line 12".to_string()), "{v:?}");
        // 序号连续、没重复
        let mut seen = std::collections::HashSet::new();
        assert!(v.iter().all(|x| seen.insert(x.clone())), "{v:?}");
    }

    #[test]
    fn 屏幕变高把行拉回来_再滚出去时不重复() {
        let mut t = T::new(20, 4, 1000);
        let mut tl = Timeline::default();
        for i in 0..10 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let n0 = tl.total();
        t.resize(20, 8);
        tl.sync(&t.term);
        assert_eq!(tl.total(), n0);
        t.resize(20, 4);
        tl.sync(&t.term);
        for i in 10..14 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let v = texts(&tl);
        let mut seen = std::collections::HashSet::new();
        assert!(v.iter().all(|x| seen.insert(x.clone())), "重复了: {v:?}");
        assert_eq!(v, nums(0, v.len()));
    }

    #[test]
    fn clear_之后接着收新的() {
        let mut t = T::new(20, 3, 1000);
        let mut tl = Timeline::default();
        for i in 0..8 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let n0 = tl.total();
        t.feed("\x1b[H\x1b[2J\x1b[3J");
        for i in 100..106 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let v = texts(&tl);
        assert_eq!(&v[..n0 as usize], &nums(0, n0 as usize)[..], "清回滚不影响已收的");
        assert!(v[n0 as usize..].iter().all(|x| x.starts_with("line 10") || x.is_empty()), "{v:?}");
        assert!(v.contains(&"line 100".to_string()));
    }

    #[test]
    fn 备用屏时不收_出来后接着收() {
        let mut t = T::new(20, 3, 1000);
        let mut tl = Timeline::default();
        for i in 0..6 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let n0 = tl.total();
        t.feed("\x1b[?1049h");
        for i in 0..20 {
            t.feed(&format!("tui {i}\r\n"));
        }
        assert!(!tl.sync(&t.term));
        assert_eq!(tl.total(), n0);
        t.feed("\x1b[?1049l");
        for i in 6..10 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        assert_eq!(texts(&tl), nums(0, tl.total() as usize));
    }

    #[test]
    fn 块满了才有指纹_内容一样指纹一样() {
        let mut t = T::new(20, 4, 10_000);
        let mut tl = Timeline::default();
        for i in 0..(BLOCK * 2 + 10) {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        assert_eq!(tl.full_blocks_end(), 2);
        let (fp0, lines0) = tl.block(0).unwrap();
        assert_eq!(lines0.len(), BLOCK);
        assert_eq!(fp0.len(), 32);
        assert!(tl.block(2).is_none(), "没满的块没有指纹");
        // 另一个终端输出同样的内容:同一块的指纹一样(手机缓存跨会话命中)
        let mut t2 = T::new(30, 6, 10_000);
        let mut tl2 = Timeline::default();
        for i in 0..(BLOCK + 50) {
            t2.feed(&format!("line {i}\r\n"));
        }
        tl2.sync(&t2.term);
        assert_eq!(tl2.block(0).unwrap().0, fp0);
        assert_ne!(tl.block(1).unwrap().0, fp0);
    }

    #[test]
    fn 超过上限丢最老的整块_序号不变() {
        let mut t = T::new(20, 4, 100_000);
        let mut tl = Timeline::new(BLOCK * 2);
        for i in 0..(BLOCK * 2 + 50) {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        assert_eq!(tl.first_block(), 1);
        let (from, lines) = tl.lines_from(0);
        assert_eq!(from, BLOCK as u64);
        assert_eq!(lines[0].text, format!("line {BLOCK}"));
        assert!(tl.block(0).is_none());
        assert!(tl.block(1).is_some());
    }

    #[test]
    fn 提问行记成锚点() {
        let mut t = T::new(40, 3, 1000);
        let mut tl = Timeline::default();
        t.feed("banner\r\n❯ 帮我修一下 bug\r\n⏺ 好的\r\n> old style\r\nx\r\n\r\n\r\n\r\n");
        tl.sync(&t.term);
        assert_eq!(tl.anchors(), &[1], "「> 」是 Markdown 引用,不当提问");
    }

    #[test]
    fn 清了回滚又整段重印_不重复收() {
        let mut t = T::new(30, 4, 1000);
        let mut tl = Timeline::default();
        for i in 0..20 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let n0 = tl.total() as usize;
        assert_eq!(texts(&tl), nums(0, n0));
        // 程序清掉回滚和屏幕,从头重印一遍,再接着输出新的
        t.feed("\x1b[H\x1b[2J\x1b[3J");
        for i in 0..20 {
            t.feed(&format!("line {i}\r\n"));
        }
        for i in 20..30 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        assert_eq!(texts(&tl), nums(0, tl.total() as usize), "重印的部分不该再收一遍");
        assert!(tl.total() as usize > n0);
    }

    #[test]
    fn 手机接管尺寸_列变窄行变多_不重复收() {
        let mut t = T::new(80, 24, 1000);
        let mut tl = Timeline::default();
        for i in 0..100 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        t.resize(48, 30);
        tl.sync(&t.term);
        for i in 100..140 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let v = texts(&tl);
        assert_eq!(v, nums(0, v.len()), "不重复、不丢");
        // 放手:尺寸改回来,再输出
        t.resize(80, 24);
        tl.sync(&t.term);
        for i in 140..170 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let v = texts(&tl);
        assert_eq!(v, nums(0, v.len()));
        assert!(v.len() > 140);
    }

    #[test]
    fn 屏幕变高拉回来的行_标成也在屏幕上() {
        let mut t = T::new(40, 4, 1000);
        let mut tl = Timeline::default();
        for i in 0..20 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        let n = tl.total();
        assert_eq!(tl.shown_from(), n, "都不在屏幕上");
        // 屏幕从 4 行变 10 行:最后 6 行收过的被拉回屏幕
        t.resize(40, 10);
        tl.sync(&t.term);
        assert_eq!(tl.total(), n);
        assert_eq!(tl.shown_from(), n - 6);
        // 再输出,它们滚出去后就不算在屏幕上了
        for i in 20..40 {
            t.feed(&format!("line {i}\r\n"));
        }
        tl.sync(&t.term);
        assert_eq!(tl.shown_from(), tl.total());
        let v = texts(&tl);
        assert_eq!(v, nums(0, v.len()));
        // 同时改列数(手机接管)也对
        t.resize(30, 20);
        tl.sync(&t.term);
        assert_eq!(tl.shown_from(), tl.total() - 10);
    }

    #[test]
    fn shell_清屏后再跑一样的命令_新输出照收() {
        let out = |t: &mut T| {
            for i in 0..12 {
                t.feed(&format!("status line {i}\r\n"));
            }
        };
        // shell 标签:清过之后一样的输出也要收
        let mut t = T::new(30, 4, 1000);
        let mut tl = Timeline::for_shell(5000);
        out(&mut t);
        tl.sync(&t.term);
        let n0 = tl.total();
        // 真实情况:`clear` 和下一条命令的输出之间至少隔着一拍同步(33–100ms)。同一拍里「清屏 + 一模一样的输出」仍可能漏,
        // 要精确得在 alacritty 解析之前截字节认 ESC[3J,这轮没做(见 docs/mobile.md 第八节)
        t.feed("\x1b[H\x1b[2J\x1b[3J");
        tl.sync(&t.term);
        out(&mut t);
        t.feed("\r\n\r\n\r\n\r\n");
        tl.sync(&t.term);
        assert!(tl.total() >= n0 + 12, "shell 清屏后同样的输出被当成收过了: {} -> {}", n0, tl.total());
        // agent 标签:保留兜底(清回滚又整段重印时不重复收)
        let mut t = T::new(30, 4, 1000);
        let mut tl = Timeline::default();
        out(&mut t);
        tl.sync(&t.term);
        let n0 = tl.total();
        t.feed("\x1b[H\x1b[2J\x1b[3J");
        tl.sync(&t.term);
        out(&mut t);
        tl.sync(&t.term);
        assert_eq!(tl.total(), n0, "agent 标签按文字去重");
    }
}
