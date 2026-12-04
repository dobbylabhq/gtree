//! 终端核心:一个 PTY 子进程 + alacritty 的终端状态,作为 GPUI Entity。
//!
//! 线程模型:alacritty 的 `EventLoop` 自己起一个线程读 PTY、解析输出、改终端状态,
//! 有事就通过 [`Listener`] 往 channel 里发 [`Event`];这边一个异步任务收事件、
//! 攒一批再处理,`Wakeup`(有新输出)只触发一次重绘。没有输出时这个任务挂在
//! `recv` 上,零开销。

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::index::Boundary;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::search::{Match, RegexSearch};
use alacritty_terminal::term::{Config, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use alacritty_terminal::{tty, Term};
use regex::Regex;
use gpui::{App, AppContext, AsyncApp, ClipboardItem, Context, Entity, EventEmitter, Pixels, Task, WeakEntity};

use crate::theme::TerminalTheme;

/// 多久检查一次要不要冻(见 [`crate::frozen`])。
const FREEZE_CHECK: std::time::Duration = std::time::Duration::from_secs(30);
/// 看不见多久之后冻。
const FREEZE_AFTER: std::time::Duration = std::time::Duration::from_secs(60);

/// 连续改尺寸时,停下多久才把最后的尺寸发给程序(见 [`Terminal::resize`])。
const RESIZE_SETTLE: std::time::Duration = std::time::Duration::from_millis(150);

/// 这次改尺寸能不能马上发给程序:离上次改已经过了 [`RESIZE_SETTLE`]、也没有在等着的那次。
/// 否则就是连续改尺寸的中间一步,先记下来、停下后再发(见 [`Terminal::resize`])。
fn resize_settled(last: Option<std::time::Instant>, waiting: bool, now: std::time::Instant) -> bool {
    !waiting && last.is_none_or(|t| now.duration_since(t) >= RESIZE_SETTLE)
}

#[cfg(test)]
mod resize_tests {
    use super::{resize_settled, RESIZE_SETTLE};
    use std::time::{Duration, Instant};

    #[test]
    fn 拖动中只发第一次_停下后才发最后一次() {
        let t0 = Instant::now();
        // 第一次改(之前没改过):马上发
        assert!(resize_settled(None, false, t0));
        // 拖动中每 16ms 一个新尺寸:都先等着
        let mut last = t0;
        for i in 1..=30 {
            let now = t0 + Duration::from_millis(16 * i);
            assert!(!resize_settled(Some(last), i > 1, now));
            last = now;
        }
        // 计时器还在等:哪怕隔了很久也别抢着发(由计时器发最后那次)
        assert!(!resize_settled(Some(last), true, last + RESIZE_SETTLE * 2));
        // 停下、计时器已经发完:下一次单独的改尺寸马上发
        assert!(resize_settled(Some(last), false, last + RESIZE_SETTLE));
    }
}

/// 怎么起这个终端。
#[derive(Clone, Debug, Default)]
pub struct TerminalOptions {
    /// 要跑的程序;None = 用户的默认 shell(`$SHELL`,macOS 上以登录 shell 起,
    /// 所以 PATH 等由用户的 shell 配置决定 —— 从 Finder 启动的应用也能找到命令)
    pub program: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// 额外的环境变量,覆盖默认值
    pub env: HashMap<String, String>,
    /// 回滚行数;0 用默认值 10000
    pub scrollback: usize,
    /// 起来后立刻写进去的内容,比如 `"claude\r"`:在 shell 里跑一个命令,
    /// 命令退出后还留在 shell 里(而不是直接把程序当终端的主进程,退出就没了)
    pub startup_input: Option<String>,
}

/// 终端发出的事件,订阅方按需处理。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// 程序改了标题(OSC 0/2)
    TitleChanged,
    Bell,
    /// 子进程退出;退出码拿不到时为 None
    Exited(Option<i32>),
}

/// 终端里的一个链接:网址,以及在网格里从哪一格到哪一格(含两端)。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    pub start: Point,
    pub end: Point,
}

/// 文字里认作网址的样子(和 Zed / alacritty 的规则相同):常见协议开头,到空白、引号、尖括号为止。
/// 另外在中文 / 全角标点处停(`（` `，` `。` `「` `“` `…` 这类):中文正文里网址后面常常不空格、直接接「（已更新…」,
/// 不停的话整段括号说明都被当成网址(用户报过)。网址里真要有这些字符会写成 `%E3%80%82` 这种转义。
const URL_REGEX: &str = "(ipfs:|ipns:|magnet:|mailto:|gemini://|gopher://|https://|http://|news:|file://|conversation://|git://|ssh:|ftp://)\
[^\u{0000}-\u{001F}\u{007F}-\u{009F}<>\"\\s{-}\\^⟨⟩`\u{2018}-\u{201F}\u{2026}\u{3000}-\u{303F}\u{FF01}-\u{FF0F}\u{FF1A}-\u{FF20}\u{FF3B}-\u{FF40}\u{FF5B}-\u{FF65}]+";

/// 网址和宿主加的规则合成一个正则(各自是一个分支)。
fn link_pattern(extra: &[String]) -> String {
    std::iter::once(format!("(?:{URL_REGEX})")).chain(extra.iter().map(|p| format!("(?:{p})"))).collect::<Vec<_>>().join("|")
}

/// 网址后面紧跟的句末标点不算网址;右括号只有在网址里没有配对的左括号时才去掉
/// (`(见 https://a.com)` 去掉,`https://en.wikipedia.org/wiki/Rust_(language)` 保留)。
fn trim_url(s: &str) -> &str {
    let mut s = s;
    loop {
        let t = s.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '"']);
        let t = if t.ends_with(')') && t.matches('(').count() < t.matches(')').count() { &t[..t.len() - 1] } else { t };
        if t.len() == s.len() {
            return s;
        }
        s = t;
    }
}

/// [`Terminal::links_at`] 的实现,拆出来好单测。按优先顺序给出这一格可能的链接(去重):
/// OSC 8 超链接;否则「跨行接起来认」的在前、只在本行(含软折行)认的在后 ——
/// 真换行是猜的(见 [`logical_line`]),猜错时宿主的 link_filter 会否掉前者、退回后者。
fn find_links<T>(term: &Term<T>, regex: &Regex, point: Point) -> Vec<Link> {
    if let Some(link) = term.grid()[point].hyperlink() {
        // 同一个超链接可能折成好几行:往两边走到不是它为止
        let same = |p: Point| term.grid()[p].hyperlink().as_ref() == Some(&link);
        let (mut start, mut end) = (point, point);
        for _ in 0..4096 {
            let prev = start.sub(term, Boundary::Grid, 1);
            if prev == start || !same(prev) {
                break;
            }
            start = prev;
        }
        for _ in 0..4096 {
            let next = end.add(term, Boundary::Grid, 1);
            if next == end || !same(next) {
                break;
            }
            end = next;
        }
        return vec![Link { url: link.uri().to_string(), start, end }];
    }
    let mut out: Vec<Link> = Vec::new();
    // 程序自己插了换行折开的网址(Claude Code 按宽度排版,长网址会被真换行切成两行;右边可能留一两格)
    out.extend(hard_wrapped_link(term, point));
    // 文字里的网址 / 宿主规则:先在「软折行 + 写满最后一列的真换行」接起来的逻辑行里找,再只按软折行找
    out.extend(match_in_line(term, regex, point, true));
    out.extend(match_in_line(term, regex, point, false));
    let mut seen: Vec<Link> = Vec::new();
    out.retain(|l| {
        let dup = seen.contains(l);
        seen.push(l.clone());
        !dup
    });
    out
}

/// 包含 `point` 的那一个逻辑行:把折开的几行接成一段文字,每个字符记着它在哪一格。
/// - 软折行(终端自动折的,行末格子带 `WRAPLINE`):下一行从第 0 列原样接上;
/// - `hard` 时再认程序自己插的真换行(Claude Code 按宽度把长路径硬切开,续行还带缩进):
///   上一行**写满到最后一列**、且那一格是网址 / 路径字符,下一行跳过缩进后也以这种字符开头,就接上
///   (iTerm2 / WezTerm 的同一个启发式)。没写满的、或两头是中文 / 空白的,照常算两行。
fn logical_line<T>(term: &Term<T>, point: Point, hard: bool) -> (String, Vec<(usize, Point)>) {
    let cols = term.columns();
    let last = Column(cols.saturating_sub(1));
    let (top, bottom) = (term.topmost_line(), term.bottommost_line());
    let grid = term.grid();
    let soft = |l: Line| grid[l][last].flags.contains(Flags::WRAPLINE);
    // l 的下一行从哪一列接着 l 写;None = 不接
    let cont = |l: Line| -> Option<usize> {
        if l >= bottom {
            return None;
        }
        if soft(l) {
            return Some(0);
        }
        if !hard || !is_url_ascii(grid[l][last].c) {
            return None;
        }
        let next: Line = l + 1;
        let f = (0..cols).find(|&c| grid[next][Column(c)].c != ' ')?;
        is_url_ascii(grid[next][Column(f)].c).then_some(f)
    };
    let mut first = point.line;
    for _ in 0..64 {
        if first <= top || cont(first - 1).is_none() {
            break;
        }
        first = first - 1;
    }
    let (mut text, mut at) = (String::new(), Vec::new());
    let (mut line, mut from) = (first, 0);
    // 第一行若是被上一行接过来的,也从续写的那一列开始
    if first > top {
        if let Some(f) = cont(first - 1) {
            from = f;
        }
    }
    for _ in 0..128 {
        for c in from..cols {
            let cell = &grid[line][Column(c)];
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            at.push((text.len(), Point::new(line, Column(c))));
            text.push(cell.c);
        }
        match cont(line) {
            Some(f) => {
                line = line + 1;
                from = f;
            }
            _ => break,
        }
    }
    (text, at)
}

/// 在 `point` 所在的逻辑行里跑正则,取盖住这一格的那个命中(句末标点去掉)。
fn match_in_line<T>(term: &Term<T>, regex: &Regex, point: Point, hard: bool) -> Option<Link> {
    let (text, at) = logical_line(term, point, hard);
    let idx = at.iter().position(|(_, p)| *p == point)?;
    let byte = at[idx].0;
    let point_of = |b: usize| at.binary_search_by_key(&b, |(o, _)| *o).ok().map(|i| at[i].1);
    for m in regex.find_iter(&text) {
        if m.start() > byte {
            break;
        }
        if m.end() <= byte {
            continue;
        }
        let url = trim_url(m.as_str());
        let last = url.chars().last()?;
        let end_byte = m.start() + url.len() - last.len_utf8();
        if byte > end_byte {
            return None;
        }
        return Some(Link { url: url.to_string(), start: point_of(m.start())?, end: point_of(end_byte)? });
    }
    None
}

/// 网址里能出现的 ASCII 字符(RFC 3986 的保留字和非保留字 + `%`)。接续行只认这些 ——
/// 下一行是中文、空格开头的,就不是网址被折下来的那半截。
fn is_url_ascii(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c)
}

/// 程序自己用真换行折开的网址(不是终端的自动折行,所以 `line_search_*` 接不起来):
/// 一行的网址一直写到行尾附近,下一行开头(跳过缩进)紧接着网址字符,就当成同一个网址。
/// 点在任何一截上都认;只处理至少跨了一次真换行的,其余交给普通的查找。
fn hard_wrapped_link<T>(term: &Term<T>, point: Point) -> Option<Link> {
    let cols = term.columns();
    let last = cols.saturating_sub(1);
    // 写到「行尾附近」就算写满:排版的程序常在右边留一两格
    let near_end = |c: usize| c + 2 >= last;
    let ch = |l: Line, c: usize| term.grid()[l][Column(c)].c;
    let top = term.topmost_line();
    let bottom = term.bottommost_line();
    // 这一行里 [s, e] 是一段连续的网址字符,返回包含 c 的那段
    let run = |l: Line, c: usize| -> Option<(usize, usize)> {
        if !is_url_ascii(ch(l, c)) {
            return None;
        }
        let mut s = c;
        while s > 0 && is_url_ascii(ch(l, s - 1)) {
            s -= 1;
        }
        let mut e = c;
        while e < last && is_url_ascii(ch(l, e + 1)) {
            e += 1;
        }
        Some((s, e))
    };
    let first_text = |l: Line| (0..cols).find(|&c| ch(l, c) != ' ');
    // 终端自己折的行(软折行):下一行从第 0 列接着写,不能跳过空格(那是真的空格)
    let soft = |l: Line| term.grid()[l][Column(last)].flags.contains(Flags::WRAPLINE);
    // 下一行接着写的那一截从哪一列开始:软折行是第 0 列,真换行跳过缩进
    let cont_col = |prev: Line| -> Option<usize> {
        let next = prev + 1;
        if soft(prev) {
            (ch(next, 0) != ' ').then_some(0)
        } else {
            first_text(next)
        }
    };

    // 往上走到带协议开头的那一截:当前这截从行首(缩进之后)开始,且上一行的网址写到行尾
    let mut line = point.line;
    let (mut s, mut e) = run(line, point.column.0)?;
    let mut crossed = false;
    for _ in 0..32 {
        let text = term.bounds_to_string(Point::new(line, Column(s)), Point::new(line, Column(e)));
        if text.contains("://") || text.starts_with("mailto:") {
            break;
        }
        if line <= top || cont_col(line - 1) != Some(s) {
            return None;
        }
        let up = line - 1;
        let up_end = (0..cols).rev().find(|&c| ch(up, c) != ' ')?;
        if !near_end(up_end) {
            return None;
        }
        (s, e) = run(up, up_end)?;
        line = up;
        crossed = true;
    }
    // 协议从这一截的哪里开始
    let head = term.bounds_to_string(Point::new(line, Column(s)), Point::new(line, Column(e)));
    let scheme_at = ["https://", "http://", "file://", "conversation://", "ftp://", "ssh:", "git://", "mailto:"]
        .iter()
        .filter_map(|p| head.find(p))
        .min()?;
    let start = Point::new(line, Column(s + head[..scheme_at].chars().count()));
    let mut url = head[scheme_at..].to_string();
    let mut end = Point::new(line, Column(e));
    // 往下接:这截写到行尾附近,下一行(跳过缩进)开头就是网址字符
    for _ in 0..32 {
        if !near_end(end.column.0) || end.line >= bottom {
            break;
        }
        let down = end.line + 1;
        let Some(c0) = cont_col(end.line) else { break };
        let Some((ds, de)) = run(down, c0) else { break };
        url.push_str(&term.bounds_to_string(Point::new(down, Column(ds)), Point::new(down, Column(de))));
        end = Point::new(down, Column(de));
        crossed = true;
    }
    // 没跨真换行的(普通网址、软折行)交给正则那条路,规则一致
    if !crossed || point < start || point > end {
        return None;
    }
    let trimmed = trim_url(&url).to_string();
    let cut = url.chars().count() - trimmed.chars().count();
    let end = end.sub(term, Boundary::Grid, cut);
    (point <= end).then(|| Link { url: trimmed, start, end })
}

/// 拖进终端的文件 → 打进命令行的文字:每个路径按 shell 规则转义,空格隔开,末尾留一个空格
/// (和 Terminal.app / iTerm2 一样,接着就能打下一个参数)。中文等非 ASCII 字符原样保留。
pub fn dropped_paths_text<P: AsRef<std::path::Path>>(paths: &[P]) -> String {
    let mut out = String::new();
    for p in paths {
        push_shell_escaped(&mut out, &p.as_ref().to_string_lossy());
        out.push(' ');
    }
    out
}

/// 一个参数按 shell 规则转义:安全字符原样,其余前面加 `\`。开头的 `~` 也转义(不然会被展开成家目录)。
fn push_shell_escaped(out: &mut String, s: &str) {
    for (i, c) in s.chars().enumerate() {
        let safe = (c.is_ascii_alphanumeric() || "_-./,:@+%=~".contains(c) || !c.is_ascii()) && !(i == 0 && c == '~');
        if !safe {
            out.push('\\');
        }
        out.push(c);
    }
}

/// 从应用里(文件树)拖进终端的路径 → 打进命令行的文字(同 VS Code):在终端当前目录 `cwd` 之下的写成
/// 相对路径(就是 `cwd` 本身写 `.`;`-` 开头的补 `./`,免得被当成选项),其余写绝对路径。转义、分隔同
/// [`dropped_paths_text`]。两边都先解开符号链接再比(`/tmp` 和 `/private/tmp` 是同一处)。
pub fn dropped_paths_text_rel<P: AsRef<std::path::Path>>(paths: &[P], cwd: Option<&std::path::Path>) -> String {
    let real = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let cwd = cwd.map(real);
    let mut out = String::new();
    for p in paths {
        let abs = real(p.as_ref());
        let text = match cwd.as_deref().and_then(|c| abs.strip_prefix(c).ok()) {
            Some(rel) if rel.as_os_str().is_empty() => ".".to_string(),
            Some(rel) => {
                let rel = rel.to_string_lossy();
                if rel.starts_with('-') { format!("./{rel}") } else { rel.into_owned() }
            }
            None => abs.to_string_lossy().into_owned(),
        };
        push_shell_escaped(&mut out, &text);
        out.push(' ');
    }
    out
}

/// 进程 `pid` 的当前目录(拿不到返回 None)。macOS 用 `proc_pidinfo`,Linux 读 `/proc/<pid>/cwd`。
pub fn process_cwd(pid: u32) -> Option<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
        // SAFETY:缓冲区是按结构体大小清零分配的,内核最多写这么多
        let n = unsafe {
            libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDVNODEPATHINFO, 0, &mut info as *mut _ as *mut libc::c_void, size)
        };
        if n != size {
            return None;
        }
        // vip_path 是 MAXPATHLEN 个 c_char(libc 拆成了 32×32),以 0 结尾
        let raw = &info.pvi_cdir.vip_path;
        let bytes: &[u8] = unsafe { std::slice::from_raw_parts(raw.as_ptr() as *const u8, 32 * 32) };
        let len = bytes.iter().position(|&b| b == 0)?;
        (len > 0).then(|| std::path::PathBuf::from(std::ffi::OsStr::from_bytes(&bytes[..len])))
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
    }
}

/// 终端的行列与单元格尺寸,由视图在布局时算出来设进来。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TermSize {
    pub columns: usize,
    pub lines: usize,
    pub cell_width: Pixels,
    pub line_height: Pixels,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

impl TermSize {
    fn window_size(&self) -> WindowSize {
        WindowSize {
            num_lines: self.lines as u16,
            num_cols: self.columns as u16,
            cell_width: f32::from(self.cell_width) as u16,
            cell_height: f32::from(self.line_height) as u16,
        }
    }
}

/// alacritty → 这边的事件通道。
#[derive(Clone)]
pub struct Listener(async_channel::Sender<Event>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        // 接收端没了(终端已关)就丢掉
        let _ = self.0.try_send(event);
    }
}

pub struct Terminal {
    term: Arc<FairMutex<Term<Listener>>>,
    /// 有子进程时是它的 PTY;只显示模式([`Terminal::display`])没有
    pty: Option<EventLoopSender>,
    /// PTY 里起的那个进程(通常是 shell)的进程号;关终端时从它往下结束整棵进程树
    child_pid: Option<u32>,
    /// 只显示模式下自己解析喂进来的字节(有 PTY 时由 alacritty 的事件循环解析)
    processor: Option<Processor>,
    search: Option<Search>,
    /// 搜索开着时输出变了:攒 250ms 重找一次(见 [`Terminal::search_output_changed`])
    search_refresh: Option<Task<()>>,
    /// 认网址用的正则,第一次用到时编译(连同宿主加的规则一起,见 [`Terminal::set_link_patterns`])
    url_regex: Option<Regex>,
    /// 宿主额外认作链接的文字(正则,比如图片路径);和网址合成一个正则
    extra_link_patterns: Vec<String>,
    size: TermSize,
    /// 正在拖分隔条之类的连续改尺寸:先不发给程序(见 [`Terminal::hold_resize`]),最后一次的尺寸记在这里
    held: Option<Option<TermSize>>,
    /// 尺寸归电脑还是手机(谁最后在用按谁,见 [`crate::size_owner`])
    owner: crate::size_owner::SizeOwner,
    /// 防抖等着的那次改尺寸(到点再按当时的主人算一次)
    owner_timer: Option<Task<()>>,
    /// 桌面连续改尺寸(拖窗口边缘、侧栏开合动画)的防抖:最近一次改的时间、等着发的尺寸、到点发的计时器
    /// (见 [`Terminal::resize`])
    last_resize: Option<std::time::Instant>,
    pending_size: Option<TermSize>,
    resize_timer: Option<Task<()>>,
    /// 每次有新输出 / 标题变了 / 尺寸变了就 +1:给「只在变了时才取快照」的旁观者(手机同步)用
    generation: u64,
    theme: TerminalTheme,
    title: String,
    exited: Option<Option<i32>>,
    /// 回滚上限(行)
    scrollback: usize,
    /// 看不见时冻起来的老回滚行(见 [`crate::frozen`])
    frozen: crate::frozen::Frozen,
    /// 视图最近一次布局它的时间(看不见的标签不布局)
    viewed: std::time::Instant,
    /// 用户最近几次按回车(提交)的时间(unix 毫秒,旧的在前,最多 [`SUBMITS_KEPT`] 个)。宿主拿它和 agent 自己的
    /// 提问记录(带时间戳)对时间,认出「这个标签里聊的是哪段对话」(会话恢复用,见 gtree 的 `session_restore`)
    submits: std::collections::VecDeque<i64>,
    _events: Task<()>,
    _freezer: Task<()>,
}

/// [`Terminal::submit_times`] 留几个
const SUBMITS_KEPT: usize = 16;

impl EventEmitter<TerminalEvent> for Terminal {}

impl Terminal {
    /// 起子进程,返回终端 Entity。起不来(找不到程序、开不了 PTY)返回错误,
    /// 调用方自己决定怎么显示。
    pub fn spawn(options: TerminalOptions, theme: TerminalTheme, cx: &mut App) -> std::io::Result<Entity<Self>> {
        // 布局前不知道真实尺寸,先按 80×24 起,第一次绘制时会 resize
        let size = TermSize { columns: 80, lines: 24, cell_width: gpui::px(8.), line_height: gpui::px(16.) };

        let mut env = HashMap::new();
        // alacritty_terminal 不设 TERM;不设的话 TUI 程序会按最弱的终端能力输出
        env.insert("TERM".into(), "xterm-256color".into());
        env.insert("COLORTERM".into(), "truecolor".into());
        // 从 Finder / Dock 启动的应用没有 LANG,子进程会按 C locale 处理中文,一片乱码
        if std::env::var_os("LANG").is_none() {
            env.insert("LANG".into(), "en_US.UTF-8".into());
        }
        env.extend(options.env);

        let pty_options = tty::Options {
            shell: options.program.map(|p| tty::Shell::new(p, options.args)),
            working_directory: options.cwd,
            drain_on_exit: true,
            env,
        };
        let pty = tty::new(&pty_options, size.window_size(), 0)?;
        let child_pid = pty.child().id();

        let (tx, rx) = async_channel::unbounded();
        let scrollback = if options.scrollback == 0 { 10_000 } else { options.scrollback };
        let config = Config { scrolling_history: scrollback, ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, Listener(tx.clone()))));
        let event_loop = EventLoop::new(term.clone(), Listener(tx), pty, true, false)?;
        let pty_tx = event_loop.channel();
        event_loop.spawn();

        Ok(cx.new(|cx| {
            let events = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                while let Ok(first) = rx.recv().await {
                    // 一次把排队的都取走:大量输出时几百个 Wakeup 合成一次重绘
                    let mut batch = vec![first];
                    while let Ok(e) = rx.try_recv() {
                        batch.push(e);
                    }
                    let alive = this.update(cx, |this, cx| {
                        for e in batch {
                            this.handle_event(e, cx);
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            });
            let this = Self {
                term,
                pty: Some(pty_tx),
                child_pid: Some(child_pid),
                processor: None,
                search: None,
                search_refresh: None,
                url_regex: None,
                extra_link_patterns: Vec::new(),
                size,
                held: None,
                owner: Default::default(),
                owner_timer: None,
                last_resize: None,
                pending_size: None,
                resize_timer: None,
                generation: 0,
                theme,
                title: String::new(),
                exited: None,
                scrollback,
                frozen: Default::default(),
                viewed: std::time::Instant::now(),
                submits: Default::default(),
                _events: events,
                _freezer: cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| loop {
                    cx.background_executor().timer(FREEZE_CHECK).await;
                    if this.update(cx, |t, _| t.maybe_freeze()).is_err() {
                        break;
                    }
                }),
            };
            if let Some(input) = options.startup_input {
                this.write(input.into_bytes());
            }
            this
        }))
    }

    fn handle_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Wakeup => {
                self.search_output_changed(cx);
                self.generation += 1;
                cx.notify()
            }
            // 程序问终端的问题(光标位置、设备属性…),alacritty 已经替我们答好,照写回去
            Event::PtyWrite(s) => self.write(s.into_bytes()),
            // 程序查询颜色(OSC 10/11/4)。Claude Code 之类靠背景色判断用深色还是浅色主题,
            // 不回答的话它会猜错
            Event::ColorRequest(index, format) => {
                let rgb = self.theme.slot(index, self.term.lock().colors());
                self.write(format(rgb).into_bytes());
            }
            Event::TextAreaSizeRequest(format) => self.write(format(self.size.window_size()).into_bytes()),
            Event::Title(t) => {
                self.title = t;
                self.generation += 1;
                cx.emit(TerminalEvent::TitleChanged);
            }
            Event::ResetTitle => {
                self.title.clear();
                self.generation += 1;
                cx.emit(TerminalEvent::TitleChanged);
            }
            // OSC 52:程序要写剪贴板(比如 vim 的 "+y)
            Event::ClipboardStore(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Event::ClipboardLoad(_, format) => {
                let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                self.write(format(&text).into_bytes());
            }
            Event::Bell => cx.emit(TerminalEvent::Bell),
            Event::ChildExit(status) => self.mark_exited(status.code(), cx),
            Event::Exit => self.mark_exited(None, cx),
            Event::MouseCursorDirty | Event::CursorBlinkingChange => {}
        }
    }

    fn mark_exited(&mut self, code: Option<i32>, cx: &mut Context<Self>) {
        // ChildExit 与 Exit 都会来,只认第一次
        if self.exited.is_none() {
            self.exited = Some(code);
            cx.emit(TerminalEvent::Exited(code));
            cx.notify();
        }
    }

    /// 原样写给程序(不改滚动、不动选区)。
    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        // 写 0 字节会让 alacritty 的事件循环卡住
        if let (Some(pty), false) = (&self.pty, bytes.is_empty()) {
            let _ = pty.send(Msg::Input(bytes));
        }
    }

    /// 用户输入:先回到底部、清掉选区 —— 和所有终端一样,打字时看的是最新内容。
    pub fn input(&mut self, bytes: impl Into<Cow<'static, [u8]>>, cx: &mut Context<Self>) {
        // 只显示的终端没有程序可输入;也别因为按了个键就把看到一半的内容滚回底部
        if self.pty.is_none() {
            return;
        }
        {
            let mut term = self.term.lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
        }
        let bytes: Cow<'static, [u8]> = bytes.into();
        // 括号粘贴里的换行不是「提交」
        if !bytes.starts_with(b"\x1b[200~") && bytes.contains(&b'\r') {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
            if self.submits.len() >= SUBMITS_KEPT {
                self.submits.pop_front();
            }
            self.submits.push_back(now);
        }
        self.write(bytes);
        cx.notify();
    }

    /// 用户最近几次按回车的时间(unix 毫秒,旧的在前)。
    pub fn submit_times(&self) -> Vec<i64> {
        self.submits.iter().copied().collect()
    }

    /// 粘贴。程序开了括号粘贴模式时包上 `ESC[200~ … ESC[201~`,它就知道这是粘贴的
    /// 一整段而不是一个个按键(多行粘贴进 shell 不会逐行执行);否则换行按回车发。
    pub fn paste(&mut self, text: &str, cx: &mut Context<Self>) {
        let bracketed = self.mode().contains(TermMode::BRACKETED_PASTE);
        let bytes = if bracketed {
            // 内容里不能有 ESC:混进结束标记(哪怕拆开写、去掉一次后又拼回来)程序就会提前结束粘贴、
            // 把后面当按键 —— 所有 ESC 一律去掉,粘贴的是文字,不该带控制序列
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).into_bytes()
        } else {
            text.replace('\x1b', "").replace("\r\n", "\r").replace('\n', "\r").into_bytes()
        };
        self.input(bytes, cx);
    }

    /// 由视图在布局时调用。尺寸没变就什么都不做。按住期间([`Terminal::hold_resize`])只记下来。
    ///
    /// 连续改尺寸(拖窗口边缘、侧栏开合动画:每一帧一个新尺寸)时防抖:离上次改不到 [`RESIZE_SETTLE`] 就只记下来,
    /// 停下 [`RESIZE_SETTLE`] 后按最后的尺寸发一次。不防抖的话每帧一次 SIGWINCH,Claude Code 的全屏界面一帧帧重画,
    /// 它按旧宽度排的输出落到已经换了宽度的网格上,画面错位、内容成段重复(2026-11-09 用户报过:拖窗口后终端内容翻倍)。
    /// 等的时候网格保持原尺寸,多出 / 不够的部分由视图裁掉或留空。
    pub fn resize(&mut self, size: TermSize, cx: &mut Context<Self>) {
        // 视图每次布局都调这里:就当「看得见」
        self.viewed = std::time::Instant::now();
        self.thaw();
        self.owner.set_desktop((size.columns, size.lines));
        // 手机在用:终端保持手机的行列,桌面这边居中画、四周留空(见 element.rs)。
        // 防抖等着换回电脑时也先不改:到点按那时的主人算(见 `owner_sync`)
        if self.owner.owner() == crate::size_owner::Owner::Phone || self.owner_timer.is_some() {
            return;
        }
        if let Some(pending) = &mut self.held {
            *pending = (size != self.size).then_some(size);
            return;
        }
        if size == self.size {
            // 拖回了原来的尺寸:等着的那次不用发了
            self.pending_size = None;
            self.resize_timer = None;
            return;
        }
        let now = std::time::Instant::now();
        let apply_now = resize_settled(self.last_resize, self.resize_timer.is_some(), now);
        self.last_resize = Some(now);
        if apply_now {
            self.apply_size(size);
            return;
        }
        // 正在连续改:记下最后的尺寸,重新计时(换掉旧的 Task 就是取消它)
        self.pending_size = Some(size);
        self.resize_timer = Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor().timer(RESIZE_SETTLE).await;
            let _ = this.update(cx, |t, cx| {
                t.resize_timer = None;
                let Some(size) = t.pending_size.take() else { return };
                // 等的时候手机接管了 / 开始拖分隔条了:按那边的规矩来
                if t.owner.owner() == crate::size_owner::Owner::Phone || t.owner_timer.is_some() {
                    return;
                }
                if let Some(pending) = &mut t.held {
                    *pending = (size != t.size).then_some(size);
                    return;
                }
                t.last_resize = Some(std::time::Instant::now());
                t.apply_size(size);
                cx.notify();
            });
        }));
    }

    fn apply_size(&mut self, size: TermSize) {
        if size == self.size {
            return;
        }
        self.generation += 1;
        self.size = size;
        // 冻着的行是按旧列数存的,先放回去再让 alacritty 一起重新折行(手机接管尺寸时视图不一定在画)
        self.thaw();
        self.term.lock().resize(size);
        if let Some(pty) = &self.pty {
            let _ = pty.send(Msg::Resize(size.window_size()));
        }
        // 行宽变了内容会重新折行,命中的坐标跟着变:重搜,并把当前那处重新摆到视野里
        if let Some(s) = self.search.take() {
            let active = s.active;
            let n = self.run_search(s.regex);
            if n > 0 {
                self.reveal_match(active.min(n - 1));
            }
        }
    }

    pub fn size(&self) -> TermSize {
        self.size
    }

    /// 手机要用自己的尺寸(打开了「用手机尺寸」/ 开着时量出新尺寸):按手机的行列(一个 PTY 只能有一个尺寸,
    /// 见 [`crate::size_owner`])。期间桌面视图的 `resize` 只记下来。
    pub fn remote_resize(&mut self, columns: usize, lines: usize, cx: &mut Context<Self>) {
        let (columns, lines) = (columns.clamp(2, 1000), lines.clamp(1, 500));
        // 桌面视图还没画过(后台窗口 / 标签没显示)时:把当前尺寸记作「桌面的」,放手时才有得恢复
        self.owner.default_desktop((self.size.columns, self.size.lines));
        self.owner.phone_use((columns, lines));
        self.owner_sync(cx);
    }

    /// 电脑上在用这个终端(点了、按键了、切到前台了):手机占着尺寸的话立刻换回电脑的。
    /// 手机还连着,那边改回按宽度缩放看电脑尺寸的画面(「用手机尺寸」开关跟着关掉)。
    pub fn desktop_claim(&mut self, cx: &mut Context<Self>) {
        if self.owner.desktop_use() {
            tracing::info!(pid = ?self.child_pid, "terminal: desktop took the size back from the phone");
            self.owner_sync(cx);
        }
    }

    /// 手机放手(关掉开关、离开终端页、锁屏 / 切后台、断开):恢复桌面自己的尺寸。
    pub fn remote_release(&mut self, cx: &mut Context<Self>) {
        if !self.owner.phone_attached() {
            return;
        }
        self.owner.phone_leave();
        self.owner_sync(cx);
    }

    /// 主人变了 / 手机改了尺寸:按规则改(防抖:离上次换太近就等到点再算,见 [`crate::size_owner`])。
    fn owner_sync(&mut self, cx: &mut Context<Self>) {
        use crate::size_owner::{Decision, Owner};
        // 已经有一次在等:到点会按那时的主人算,这里只刷新界面(提示条跟着变)
        if self.owner_timer.is_some() {
            cx.notify();
            return;
        }
        match self.owner.decide((self.size.columns, self.size.lines), std::time::Instant::now()) {
            Decision::Keep => {}
            Decision::Apply((columns, lines)) => {
                let size = TermSize { columns, lines, ..self.size };
                match (&mut self.held, self.owner.owner()) {
                    // 换回电脑时正按住尺寸(拖分隔条):松手时再发
                    (Some(pending), Owner::Desktop) => *pending = Some(size),
                    _ => self.apply_size(size),
                }
            }
            Decision::Wait(at) => {
                let wait = at.saturating_duration_since(std::time::Instant::now());
                self.owner_timer = Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |t, cx| {
                        t.owner_timer = None;
                        t.owner_sync(cx);
                    });
                }));
            }
        }
        cx.notify();
    }

    /// 尺寸归手机(手机打开了「用手机尺寸」、电脑还没收回)。防抖期间终端可能还没换过去,
    /// 告诉手机「是你的」看这个(按实际尺寸算的话,手机连着改几次尺寸时会短暂变成「不是你的」,手机以为被收回)。
    pub fn phone_owner(&self) -> bool {
        self.owner.owner() == crate::size_owner::Owner::Phone
    }

    /// 手机正占着尺寸(终端此刻就是手机的行列):桌面居中画、顶上提示「手机正在用」,手机那头正常显示。
    pub fn remote_active(&self) -> bool {
        self.owner.owner() == crate::size_owner::Owner::Phone
            && self.owner.phone() == Some((self.size.columns, self.size.lines))
    }

    /// 变化计数(见字段说明)。
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 当前画面的 ANSI 快照(给手机同步,见 [`crate::ansi`])。`history` = 最多带多少行回滚。
    pub fn ansi_snapshot(&self, history: usize) -> crate::ansi::Snapshot {
        crate::ansi::snapshot(&self.term.lock(), history)
    }

    /// 把新滚进回滚区的行收进时间线(见 [`crate::timeline`])。只读新增的那几行,持锁很短;返回有没有新行。
    pub fn timeline_sync(&mut self, tl: &mut crate::timeline::Timeline) -> bool {
        // 第一次同步要收下回滚区里已有的全部:冻着的先放回去(看不见了会再冻)
        if !tl.started() {
            self.thaw();
        }
        tl.sync_head(self.frozen.head());
        tl.sync(&self.term.lock())
    }

    /// 看不见超过 [`FREEZE_AFTER`] 了就把老回滚行冻起来(定时调)。往上翻着、有选区、在搜索、备用屏时不冻。
    fn maybe_freeze(&mut self) {
        if self.viewed.elapsed() < FREEZE_AFTER || self.search.is_some() {
            return;
        }
        let mut term = self.term.lock();
        if term.mode().contains(TermMode::ALT_SCREEN) || term.grid().display_offset() != 0 || term.selection.is_some() {
            return;
        }
        let at = std::time::Instant::now();
        let n = crate::frozen::freeze(&mut term, &mut self.frozen, self.scrollback);
        if n > 0 {
            tracing::info!(pid = ?self.child_pid, took = ?at.elapsed(), "terminal: froze {n} scrollback rows ({} kept frozen, ~{}KB)", self.frozen.len(), self.frozen.bytes() / 1024);
        }
    }

    /// 冻着的老回滚行放回网格(要看、要搜、要改尺寸之前)。没冻着时几乎零开销。
    fn thaw(&mut self) {
        if self.frozen.is_empty() {
            return;
        }
        let at = std::time::Instant::now();
        let n = crate::frozen::thaw(&mut self.term.lock(), &mut self.frozen);
        tracing::info!(pid = ?self.child_pid, took = ?at.elapsed(), "terminal: thawed {n} scrollback rows");
    }

    /// 冻着几行(调试 / 测试看)。
    pub fn frozen_rows(&self) -> usize {
        self.frozen.len()
    }

    /// 连续改尺寸期间(拖分隔条)按住:网格和程序都先保持原来的尺寸,画的时候超出的部分裁掉;
    /// 松开(`false`)时按最后一次的尺寸发一次。不按住的话每一帧都发一次 SIGWINCH,
    /// Claude Code 这类全屏程序跟着整屏重画,拖动时一直在刷屏。
    pub fn hold_resize(&mut self, hold: bool) {
        if hold {
            if self.held.is_none() {
                self.held = Some(None);
            }
        } else if let Some(pending) = self.held.take() {
            // 松手:最后的尺寸直接发(拖动已经停了,不用再防抖)
            if let Some(size) = pending {
                self.pending_size = None;
                self.resize_timer = None;
                if self.owner.owner() != crate::size_owner::Owner::Phone && self.owner_timer.is_none() {
                    self.apply_size(size);
                }
            }
        }
    }

    /// 是不是正按住尺寸(见 [`Terminal::hold_resize`])。
    pub fn resize_held(&self) -> bool {
        self.held.is_some()
    }

    /// 在回滚历史里上下翻,正数往上(看更早的)。
    pub fn scroll(&mut self, lines: i32, cx: &mut Context<Self>) {
        self.thaw();
        self.term.lock().scroll_display(Scroll::Delta(lines));
        cx.notify();
    }

    /// 程序开了括号粘贴模式没有:开着时粘贴的多行是一整段,没开时每个换行都会被当成回车提交。
    pub fn bracketed_paste(&self) -> bool {
        self.mode().contains(TermMode::BRACKETED_PASTE)
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// 焦点进出。程序开了焦点上报(vim 等)时告诉它。
    pub fn set_focused(&mut self, focused: bool) {
        let report = {
            let mut term = self.term.lock();
            term.is_focused = focused;
            term.mode().contains(TermMode::FOCUS_IN_OUT)
        };
        if report {
            self.write(if focused { &b"\x1b[I"[..] } else { &b"\x1b[O"[..] });
        }
    }

    /// 开始选区。`viewport_line` 是屏幕上的第几行(0 = 顶行),换算成带回滚偏移的行号。
    pub fn start_selection(&mut self, viewport_line: usize, column: usize, side: Side, ty: SelectionType, cx: &mut Context<Self>) {
        self.thaw();
        let mut term = self.term.lock();
        let point = viewport_point(&term, viewport_line, column);
        term.selection = Some(Selection::new(ty, point, side));
        drop(term);
        cx.notify();
    }

    pub fn update_selection(&mut self, viewport_line: usize, column: usize, side: Side, cx: &mut Context<Self>) {
        let mut term = self.term.lock();
        let point = viewport_point(&term, viewport_line, column);
        if let Some(sel) = term.selection.as_mut() {
            sel.update(point, side);
        }
        drop(term);
        cx.notify();
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.term.lock().selection.take().is_some() {
            cx.notify();
        }
    }

    pub fn selection_text(&self) -> Option<String> {
        self.term.lock().selection_to_string().filter(|s| !s.is_empty())
    }

    /// 全部内容(回滚历史 + 屏幕)的纯文本,一行一行。软换行(一行写满自动折下去的)
    /// 会接回成一行。终端看不见一阵后冻起来的老回滚行(见 [`crate::frozen`])不在里面 —— 要整段历史的话先让它显示出来。
    pub fn text(&self) -> String {
        let term = self.term.lock();
        let top = Point::new(term.topmost_line(), Column(0));
        let bottom = Point::new(term.bottommost_line(), term.last_column());
        term.bounds_to_string(top, bottom)
    }

    /// 只取当前屏幕(不含回滚)的纯文本,一行一行;不管用户把视图滚到了哪儿。认授权提示这类「此刻屏幕上是什么」用,
    /// 比 [`Terminal::text`] 便宜(不走一万行回滚)。
    pub fn screen_text(&self) -> String {
        let term = self.term.lock();
        let top = Point::new(Line(0), Column(0));
        let bottom = Point::new(term.bottommost_line(), term.last_column());
        term.bounds_to_string(top, bottom)
    }

    /// Claude Code 输入框里用户自己打的字(暗淡的「建议下一句」不算,见 [`crate::prompt`])。找不到输入框为 None。
    pub fn prompt_input(&self) -> Option<String> {
        crate::prompt::prompt_input(&self.term.lock())
    }

    /// 屏幕上这一格的链接:程序用 OSC 8 标出来的超链接优先,否则认文字里的网址。
    /// 返回网址和它占的范围(带回滚偏移的行号,给 hover 画下划线用)。
    pub fn link_at(&mut self, viewport_line: usize, column: usize) -> Option<Link> {
        self.links_at(viewport_line, column).into_iter().next()
    }

    /// 同 [`Terminal::link_at`],但给出所有候选(优先的在前):折成几行的长路径会先给「接起来」的那个,
    /// 再给只在本行认的 —— 换行是不是程序硬切的只能猜,让宿主按自己的过滤规则挑第一个说得通的。
    pub fn links_at(&mut self, viewport_line: usize, column: usize) -> Vec<Link> {
        let term = self.term.lock();
        let point = viewport_point(&term, viewport_line, column);
        let pattern = link_pattern(&self.extra_link_patterns);
        let regex = self
            .url_regex
            .get_or_insert_with(|| Regex::new(&pattern).unwrap_or_else(|_| Regex::new(URL_REGEX).expect("网址正则")));
        find_links(&term, regex, point)
    }

    /// 除了网址,这些文字也算链接(按住 Cmd 出下划线、点了交给 [`crate::TerminalView::set_link_handler`])。
    /// 比如图片文件的路径。规则写错了(编不过)就只认网址。
    pub fn set_link_patterns(&mut self, patterns: &[&str]) {
        self.extra_link_patterns = patterns.iter().map(|p| p.to_string()).collect();
        self.url_regex = None;
    }

    /// 只显示、不跑程序的终端:用 [`Terminal::feed`] 把带转义序列的文本喂进去。
    /// 适合看日志、回放记录 —— 显示、选区、复制、回滚、搜索都和普通终端一样。
    pub fn display(theme: TerminalTheme, scrollback: usize, cx: &mut App) -> Entity<Self> {
        let size = TermSize { columns: 80, lines: 24, cell_width: gpui::px(8.), line_height: gpui::px(16.) };
        let (tx, _rx) = async_channel::unbounded();
        let scrollback = if scrollback == 0 { 10_000 } else { scrollback };
        let config = Config { scrolling_history: scrollback, ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, Listener(tx))));
        cx.new(|_| Self {
            term,
            pty: None,
            child_pid: None,
            processor: Some(Processor::new()),
            search: None,
            search_refresh: None,
            url_regex: None,
            extra_link_patterns: Vec::new(),
            size,
            held: None,
            owner: Default::default(),
            owner_timer: None,
            last_resize: None,
            pending_size: None,
            resize_timer: None,
            generation: 0,
            theme,
            title: String::new(),
            exited: None,
            scrollback,
            frozen: Default::default(),
            viewed: std::time::Instant::now(),
            submits: Default::default(),
            _events: Task::ready(()),
            // 只显示的终端(看记录)不冻:开着的时间短,而且一直在看
            _freezer: Task::ready(()),
        })
    }

    /// 只显示模式:把内容喂进去(和程序输出到终端的字节一样:换行要 `\r\n`,颜色用 SGR)。
    /// 一行超出宽度会自动折行,窗口变宽变窄时重新折。
    pub fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if let Some(p) = self.processor.as_mut() {
            p.advance(&mut *self.term.lock(), bytes);
            cx.notify();
        }
    }

    /// 往回翻了多少行(0 = 在最底部)。
    pub fn display_offset(&self) -> usize {
        self.term.lock().grid().display_offset()
    }

    pub fn is_display_only(&self) -> bool {
        self.pty.is_none()
    }

    /// 终端里那个 shell(或直接起的程序)的进程号;没起来 / 远端终端为 None。
    pub fn shell_pid(&self) -> Option<u32> {
        self.child_pid
    }

    /// 终端里那个 shell 现在所在的目录(用户 `cd` 过就是新的);只显示模式 / 拿不到时 None。
    pub fn current_dir(&self) -> Option<std::path::PathBuf> {
        process_cwd(self.child_pid?)
    }

    /// 在全部内容(含回滚)里找这些词,任意一个出现都算(不分大小写),返回命中数。
    /// 空列表 = 清除搜索。命中会高亮;用 [`Terminal::select_match`] 定位到某一处。
    pub fn find(&mut self, terms: &[&str], cx: &mut Context<Self>) -> usize {
        self.thaw();
        let alts: Vec<String> = terms.iter().filter(|t| !t.is_empty()).map(|t| escape_regex(t)).collect();
        self.search = None;
        let n = if alts.is_empty() {
            0
        } else {
            match RegexSearch::new(&format!("(?i){}", alts.join("|"))) {
                Ok(regex) => self.run_search(regex),
                Err(_) => 0,
            }
        };
        cx.notify();
        n
    }

    fn run_search(&mut self, mut regex: RegexSearch) -> usize {
        let matches = {
            let term = self.term.lock();
            let end = Point::new(term.bottommost_line(), term.last_column());
            let mut at = Point::new(term.topmost_line(), Column(0));
            let mut out = Vec::new();
            while let Some(m) = term.regex_search_right(&mut regex, at, end) {
                let next = m.end().add(&*term, Boundary::None, 1);
                out.push(m);
                // 走到最后一格就停,否则会从头绕回来
                if next <= at || *out.last().unwrap().end() >= end {
                    break;
                }
                at = next;
            }
            out
        };
        let n = matches.len();
        self.search = Some(Search { regex, matches, active: 0 });
        n
    }

    /// 搜索开着时有新输出:命中的位置是按网格记的,内容一滚就错位,所以重找一次。
    /// 程序一直在输出时最多 250ms 找一次(全回滚跑正则不便宜),最后一批输出之后也会补一次。
    fn search_output_changed(&mut self, cx: &mut Context<Self>) {
        if self.search.is_none() || self.search_refresh.is_some() {
            return;
        }
        self.search_refresh = Some(cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
            let _ = this.update(cx, |t, cx| {
                t.search_refresh = None;
                t.refresh_search();
                cx.notify();
            });
        }));
    }

    /// 用同一个词重找,保留「当前第几处」,不滚动。
    fn refresh_search(&mut self) {
        let Some(s) = self.search.take() else { return };
        let active = s.active;
        self.run_search(s.regex);
        if let Some(s) = self.search.as_mut() {
            s.active = active.min(s.matches.len().saturating_sub(1));
        }
    }

    pub fn match_count(&self) -> usize {
        self.search.as_ref().map_or(0, |s| s.matches.len())
    }

    /// 当前定位到第几处(0 起);没在搜索时为 None。
    pub fn active_match(&self) -> Option<usize> {
        self.search.as_ref().filter(|s| !s.matches.is_empty()).map(|s| s.active)
    }

    /// 定位到第 `i` 处:滚到视野里(放在上三分之一,上下文看得到)。越界的按首尾循环。
    pub fn select_match(&mut self, i: isize, cx: &mut Context<Self>) {
        let n = self.match_count() as isize;
        if n == 0 {
            return;
        }
        self.reveal_match(i.rem_euclid(n) as usize);
        cx.notify();
    }

    fn reveal_match(&mut self, i: usize) {
        let Some(s) = self.search.as_mut() else { return };
        s.active = i;
        let line = s.matches[i].start().line.0;
        let mut term = self.term.lock();
        // 视野里第 r 行 = line + display_offset;想让它落在 1/3 处
        let want = (term.screen_lines() / 3) as i32 - line;
        let delta = want - term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(delta));
    }

    /// 给绘制用:命中(以及哪一处是当前的)。
    pub(crate) fn search_matches(&self) -> Option<(&[Match], usize)> {
        self.search.as_ref().map(|s| (s.matches.as_slice(), s.active))
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// 子进程是否已退出;`Some(code)`。
    pub fn exited(&self) -> Option<Option<i32>> {
        self.exited
    }

    pub fn theme(&self) -> &TerminalTheme {
        &self.theme
    }

    /// 换配色(比如应用切了深浅色)。
    pub fn set_theme(&mut self, theme: TerminalTheme, cx: &mut Context<Self>) {
        if theme != self.theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// 给绘制用:持锁访问终端状态。锁住期间 PTY 线程写不进来,所以只在这里面拷数据、别做慢事。
    pub(crate) fn with_term<R>(&self, f: impl FnOnce(&Term<Listener>) -> R) -> R {
        f(&self.term.lock())
    }
}

fn viewport_point(term: &Term<Listener>, viewport_line: usize, column: usize) -> Point {
    let offset = term.grid().display_offset() as i32;
    let line = (viewport_line as i32).min(term.screen_lines() as i32 - 1) - offset;
    Point::new(Line(line), Column(column.min(term.columns().saturating_sub(1))))
}

impl Drop for Terminal {
    /// 关掉 PTY,并结束里面的整棵进程树。
    ///
    /// 只关 PTY 会留下孤儿(实测 Claude Code 每关一个 tab 留一个),两处互等:
    /// - alacritty 关 PTY 时给 shell 发 SIGHUP 后就 `wait()` 它,主端要等这之后才关;shell 在等前台的
    ///   claude,claude 收不到真正的挂断就不退 —— 三方互等。
    /// - 就算再发 SIGTERM / SIGKILL,claude 退出前往终端写的东西没人读,写满缓冲就卡住;连被 SIGKILL 的
    ///   进程也卡在内核里清空终端(状态 `E`),直到主端关掉为止。
    /// 所以顺序是:先记下进程树(shell 一退子进程就被过继走,再找不到了),**事件循环照常读输出**的同时
    /// SIGTERM、还在的 SIGKILL,等它们真的没了再关 PTY。退出整个应用没这问题(主端随进程关闭)。
    fn drop(&mut self) {
        let pty = self.pty.take();
        let Some(root) = self.child_pid else {
            if let Some(pty) = pty {
                let _ = pty.send(Msg::Shutdown);
            }
            return;
        };
        std::thread::spawn(move || {
            terminate_tree(root, || {
                if let Some(pty) = pty {
                    let _ = pty.send(Msg::Shutdown);
                }
            })
        });
    }
}

/// 结束 `root` 和它的整棵进程树(阻塞,最多约 4 秒),**之后**才调 `close_pty`。
/// 期间 PTY 必须还有人在读,否则进程退出前的输出写不出去,连 SIGKILL 都收不掉(见 `Terminal` 的 Drop)。
fn terminate_tree(root: u32, close_pty: impl FnOnce()) {
    let mut pids = descendants(root);
    pids.push(root);
    signal_all(&pids, libc::SIGTERM);
    if !wait_gone(&pids, 30) {
        signal_all(&pids, libc::SIGKILL);
        wait_gone(&pids, 10);
    }
    close_pty();
}

/// 每 100ms 查一次,`rounds` 轮内全没了返回 true。
fn wait_gone(pids: &[u32], rounds: u32) -> bool {
    for _ in 0..rounds {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if living(pids).is_empty() {
            return true;
        }
    }
    false
}

/// `root` 的所有后代进程(不含它自己),子在父后。读 `ps` 的 pid/ppid 表,macOS 和 Linux 都有。
fn descendants(root: u32) -> Vec<u32> {
    let Ok(out) = std::process::Command::new("ps").args(["-axo", "pid=,ppid="]).output() else {
        return Vec::new();
    };
    let table: Vec<(u32, u32)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
        })
        .collect();
    let mut found = Vec::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for &(pid, ppid) in &table {
            if ppid == parent && pid != root && !found.contains(&pid) {
                found.push(pid);
                frontier.push(pid);
            }
        }
    }
    found
}

/// 还活着的那些。僵尸不算 —— shell 退出后要等 alacritty 关 PTY 时才回收,在那之前一直是僵尸。
fn living(pids: &[u32]) -> Vec<u32> {
    let list = pids.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(",");
    let Ok(out) = std::process::Command::new("ps").args(["-o", "pid=,stat=", "-p", &list]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid: u32 = it.next()?.parse().ok()?;
            (!it.next()?.starts_with('Z')).then_some(pid)
        })
        .collect()
}

fn signal_all(pids: &[u32], sig: libc::c_int) {
    for &p in pids {
        // SAFETY: 只发信号,不涉及内存
        unsafe { libc::kill(p as libc::pid_t, sig) };
    }
}

/// 回滚搜索的状态。
struct Search {
    regex: RegexSearch,
    matches: Vec<Match>,
    /// 当前定位到的那处(`matches` 的下标)
    active: usize,
}

/// 把普通文本转成正则里的字面量。
fn escape_regex(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod kill_tests {
    use super::{descendants, living, terminate_tree, TermSize};
    use alacritty_terminal::event::EventListener;
    use alacritty_terminal::event_loop::{EventLoop, Msg};
    use alacritty_terminal::sync::FairMutex;
    use alacritty_terminal::term::{Config, Term};
    use alacritty_terminal::tty;
    use std::sync::Arc;
    use std::time::Duration;

    #[derive(Clone)]
    struct Nop;
    impl EventListener for Nop {}

    /// 真实 PTY 里复现关 tab 的现场:里面的程序不理 SIGHUP,收到 SIGTERM 时往终端写一大段再退
    /// (Claude Code 退出前会恢复屏幕)。PTY 关早了,这段写不出去,进程连 SIGKILL 都收不掉。
    #[test]
    fn 关终端时整棵进程树都被结束() {
        let script = "trap '' HUP; trap 'yes x | head -c 2000000; exit 0' TERM; sleep 300 & wait; wait";
        let opts = tty::Options {
            shell: Some(tty::Shell::new("/bin/sh".into(), vec!["-c".into(), script.into()])),
            working_directory: None,
            drain_on_exit: true,
            env: Default::default(),
        };
        let size = TermSize { columns: 80, lines: 24, cell_width: gpui::px(8.), line_height: gpui::px(16.) };
        let pty = tty::new(&opts, size.window_size(), 0).unwrap();
        let root = pty.child().id();
        let term = Arc::new(FairMutex::new(Term::new(Config::default(), &size, Nop)));
        let event_loop = EventLoop::new(term, Nop, pty, true, false).unwrap();
        let tx = event_loop.channel();
        let handle = event_loop.spawn();

        let mut all = Vec::new();
        for _ in 0..50 {
            all = descendants(root);
            if !all.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!all.is_empty(), "子进程没起来");
        all.push(root);

        terminate_tree(root, || {
            let _ = tx.send(Msg::Shutdown);
        });
        let _ = handle.join();
        assert!(living(&all).is_empty(), "还有进程活着: {:?}", living(&all));
    }
}

#[cfg(test)]
mod link_tests {
    use super::{dropped_paths_text, dropped_paths_text_rel, process_cwd, find_links, trim_url, Link, TermSize, URL_REGEX};
    use alacritty_terminal::event::EventListener;
    use alacritty_terminal::index::{Column, Line, Point};
    use regex::Regex as RegexSearch;
    use alacritty_terminal::term::{Config, Term};
    use alacritty_terminal::vte::ansi::Processor;

    #[derive(Clone)]
    struct Nop;
    impl EventListener for Nop {}

    fn term(columns: usize, bytes: &str) -> Term<Nop> {
        let size = TermSize { columns, lines: 5, cell_width: gpui::px(8.), line_height: gpui::px(16.) };
        let mut t = Term::new(Config::default(), &size, Nop);
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new().advance(&mut t, bytes.as_bytes());
        t
    }
    fn find_link(t: &Term<Nop>, re: &RegexSearch, p: Point) -> Option<Link> {
        find_links(t, re, p).into_iter().next()
    }
    fn at(t: &Term<Nop>, line: i32, col: usize) -> Option<Link> {
        let re = RegexSearch::new(URL_REGEX).unwrap();
        find_link(t, &re, Point::new(Line(line), Column(col)))
    }

    #[test]
    fn 宿主加的规则也算链接_和网址并存() {
        // gtree 加的两条:图片路径、Claude Code 的「[Image #N]」(写法同 gtree 里那份)
        let extra = vec![
            r#"(?:~|\.{1,2})?/?[^\s"'<>()\[\]{}|,;`]+\.(?i:png|jpe?g|gif|webp|bmp|svg|tiff?|ico|heic)"#.to_string(),
            r"\[Image #[0-9]+\]".to_string(),
        ];
        let re = RegexSearch::new(&super::link_pattern(&extra)).expect("合成的正则编得过");
        let t = term(80, "Read(/tmp/shots/x.png) and [Image #3] see https://a.com/ a.txt");
        let p = |c| find_link(&t, &re, Point::new(Line(0), Column(c))).map(|l| l.url);
        assert_eq!(p(10), Some("/tmp/shots/x.png".into()), "括号不算进路径");
        assert_eq!(p(30), Some("[Image #3]".into()));
        assert_eq!(p(45), Some("https://a.com/".into()), "网址照常");
        assert_eq!(p(58), None, "不是图片的文件不算");
        let t = term(80, "saved to ~/Desktop/截图.PNG.");
        let re2 = RegexSearch::new(&super::link_pattern(&extra)).unwrap();
        assert_eq!(find_link(&t, &re2, Point::new(Line(0), Column(12))).map(|l| l.url), Some("~/Desktop/截图.PNG".into()), "句末的点不算、大小写不敏感");
    }

    #[test]
    fn 宿主加的文件行号规则() {
        // gtree 加的「文件:行:列」(写法同 gtree 里 image_preview.rs 那份);存不存在由宿主的 link_filter 判断
        let extra = vec![
            r#"(?:~|\.{1,2})?/?(?:[^\s"'<>()\[\]{}|,;`:]+/)*[^\s"'<>()\[\]{}|,;`:/]+\.[A-Za-z0-9_]+(?::[0-9]+){0,2}"#.to_string(),
        ];
        let t = term(80, "  --> crates/app/src/main.rs:20:5 and Cargo.toml: see https://a.com/x.rs:3 word");
        let re = RegexSearch::new(&super::link_pattern(&extra)).expect("合成的正则编得过");
        let p = |c| find_link(&t, &re, Point::new(Line(0), Column(c))).map(|l| l.url);
        assert_eq!(p(10), Some("crates/app/src/main.rs:20:5".into()));
        assert_eq!(p(42), Some("Cargo.toml".into()), "句末冒号不算");
        assert_eq!(p(56), Some("https://a.com/x.rs:3".into()), "网址照常整段");
        assert_eq!(p(76), None, "没扩展名的单词不算");
    }

    #[test]
    fn 认出文字里的网址() {
        let t = term(80, "  Local   http://localhost:4321/  ");
        let l = at(&t, 0, 15).unwrap();
        assert_eq!(l.url, "http://localhost:4321/");
        assert_eq!((l.start.column.0, l.end.column.0), (10, 31));
        assert!(at(&t, 0, 3).is_none(), "不在网址上");
    }

    #[test]
    fn 折行的网址接起来认() {
        let t = term(20, "see https://example.com/a/very/long/path ok");
        let l = at(&t, 1, 3).unwrap();
        assert_eq!(l.url, "https://example.com/a/very/long/path");
        assert_eq!(l.start, Point::new(Line(0), Column(4)));
    }

    #[test]
    fn 程序用真换行折开的网址也接起来认() {
        // Claude Code 按宽度排版:网址写到行尾就插真换行,下一行有缩进
        let t = term(30, "  see https://gitlab.example.c\r\n  om/a/b/-/mr/4301\r\n  next line");
        let want = "https://gitlab.example.com/a/b/-/mr/4301";
        assert_eq!(at(&t, 0, 12).unwrap().url, want, "点上半截");
        let l = at(&t, 1, 8).unwrap();
        assert_eq!(l.url, want, "点下半截");
        assert_eq!(l.start, Point::new(Line(0), Column(6)));
        assert!(at(&t, 2, 4).is_none(), "下一段文字不算");
        // 没写到行尾的网址后面换行,不接
        let t = term(40, "https://a.com/x\r\nhello");
        assert_eq!(at(&t, 0, 3).unwrap().url, "https://a.com/x");
        assert!(at(&t, 1, 2).is_none());
    }

    /// gtree 加的规则(写法同 gtree 里 image_preview.rs 那份)
    fn gtree_re() -> RegexSearch {
        let extra = vec![
            r#"(?:~|\.{1,2})?/?[^\s"'<>()\[\]{}|,;`]+\.(?i:png|jpe?g|gif|webp|bmp|svg|tiff?|ico|heic)"#.to_string(),
            r"\[Image #[0-9]+\]".to_string(),
            r#"(?:~|\.{1,2})?/?(?:[^\s"'<>()\[\]{}|,;`:]+/)*[^\s"'<>()\[\]{}|,;`:/]+\.[A-Za-z0-9_]+(?::[0-9]+){0,2}"#.to_string(),
        ];
        RegexSearch::new(&super::link_pattern(&extra)).unwrap()
    }

    #[test]
    fn 软折行的长路径接起来认_范围跨两行() {
        // 终端自己折的:行末格子带 WRAPLINE。前面有中文(宽字符占两格)
        let t = term(30, "截图在 /private/tmp/abc-123/scratchpad/shots/outline.png。");
        let re = gtree_re();
        let want = "/private/tmp/abc-123/scratchpad/shots/outline.png";
        for (l, c) in [(0, 12), (1, 5)] {
            let link = find_link(&t, &re, Point::new(Line(l), Column(c))).unwrap();
            assert_eq!(link.url, want, "点在第 {l} 行");
            assert_eq!(link.start, Point::new(Line(0), Column(7)));
            assert_eq!(link.end.line, Line(1), "下划线画到第二行");
        }
    }

    #[test]
    fn 程序硬切的长路径_写满最后一列再续行_接起来认() {
        // 截图里的样子:Claude Code 把路径按宽度硬切开,续行带两格缩进
        let t = term(30, "  see /private/tmp/claude-501/\r\n  -b2bcfa/shots/outline.png.\r\n  next");
        let re = gtree_re();
        let want = "/private/tmp/claude-501/-b2bcfa/shots/outline.png";
        let up = find_link(&t, &re, Point::new(Line(0), Column(10))).unwrap();
        assert_eq!(up.url, want, "点上半截");
        let down = find_link(&t, &re, Point::new(Line(1), Column(5))).unwrap();
        assert_eq!(down.url, want, "点下半截(以前只认出「-b2bcfa/…」这半截)");
        assert_eq!((down.start, down.end), (Point::new(Line(0), Column(6)), Point::new(Line(1), Column(26))));
        assert!(find_link(&t, &re, Point::new(Line(2), Column(3))).is_none());
        // 「接起来」那个排在前,只在本行认的半截作为候选排在后(宿主过滤掉前者时退回)
        let all: Vec<_> = find_links(&t, &re, Point::new(Line(1), Column(5))).into_iter().map(|l| l.url).collect();
        assert_eq!(all, vec![want.to_string(), "-b2bcfa/shots/outline.png".to_string()]);
    }

    #[test]
    fn 没写满最后一列的两行不接() {
        let re = gtree_re();
        // 上一行差一格才到行尾
        let t = term(30, "  see /private/tmp/claude-50\r\n  src/main.rs:3");
        assert_eq!(find_link(&t, &re, Point::new(Line(1), Column(4))).unwrap().url, "src/main.rs:3");
        assert_eq!(find_link(&t, &re, Point::new(Line(0), Column(10))).map(|l| l.url), None, "上一行的半截不是带扩展名的文件");
        // 写满了,但行尾 / 续行开头是中文:正常的两行文字
        let t = term(20, "看一下这个文件是不是\r\n  main.rs 有问题");
        assert_eq!(find_link(&t, &re, Point::new(Line(1), Column(4))).unwrap().url, "main.rs");
        // 写满了,但下一行是空格开头后接中文
        let t = term(16, "open src/main.rs\r\n  好的");
        assert_eq!(find_link(&t, &re, Point::new(Line(0), Column(8))).unwrap().url, "src/main.rs");
    }

    #[test]
    fn 网址在中文标点处停() {
        let t = term(80, "MR: https://a.com/merge_requests/4827（已更新，推送后）");
        assert_eq!(at(&t, 0, 8).unwrap().url, "https://a.com/merge_requests/4827");
        assert!(at(&t, 0, 40).is_none(), "点在括号说明上不算");
        let t = term(80, "见 https://a.com/x。下一句");
        assert_eq!(at(&t, 0, 6).unwrap().url, "https://a.com/x");
        let t = term(80, "https://zh.wikipedia.org/wiki/中文 ok");
        assert_eq!(at(&t, 0, 3).unwrap().url, "https://zh.wikipedia.org/wiki/中文", "路径里的汉字照常算");
    }

    #[test]
    fn 句末标点不算() {
        let t = term(80, "open https://a.com/x. now");
        assert_eq!(at(&t, 0, 8).unwrap().url, "https://a.com/x");
        assert!(at(&t, 0, 20).is_none(), "点在句号上不算");
        assert_eq!(trim_url("https://a.com)"), "https://a.com");
        assert_eq!(trim_url("https://w.org/Rust_(language)"), "https://w.org/Rust_(language)");
    }

    #[test]
    fn osc8_超链接优先() {
        let t = term(80, "\x1b]8;;file:///tmp/a.js\x1b\\/tmp/a.js:1:2\x1b]8;;\x1b\\ rest");
        let l = at(&t, 0, 3).unwrap();
        assert_eq!(l.url, "file:///tmp/a.js");
        assert_eq!((l.start.column.0, l.end.column.0), (0, 12));
        assert!(at(&t, 0, 15).is_none());
    }

    #[test]
    fn conversation_链接可识别() {
        let t = term(80, "查看 conversation://39e6820b-2197-49f8-8882-8360296a71bd）：仍在运行");
        let l = at(&t, 0, 10).unwrap();
        assert_eq!(l.url, "conversation://39e6820b-2197-49f8-8882-8360296a71bd");
    }

    #[test]
    fn 拖进来的路径按_shell_转义() {
        assert_eq!(dropped_paths_text(&["/tmp/a.png"]), "/tmp/a.png ");
        assert_eq!(dropped_paths_text(&["/tmp/My File (1).png", "/tmp/截图.png"]), "/tmp/My\\ File\\ \\(1\\).png /tmp/截图.png ");
        assert_eq!(dropped_paths_text(&["/tmp/it's&$x"]), "/tmp/it\\'s\\&\\$x ");
        assert_eq!(dropped_paths_text(&["~x/a"]), "\\~x/a ");
    }

    #[test]
    fn 应用里拖进来的路径_能相对就相对() {
        let dir = std::env::temp_dir().join(format!("gpui-term-rel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/my dir")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "").unwrap();
        std::fs::write(dir.join("-x.md"), "").unwrap();
        let cwd = Some(dir.as_path());
        // 在 cwd 之下:相对路径;多个空格隔开,末尾一个空格;特殊字符转义
        assert_eq!(dropped_paths_text_rel(&[dir.join("src/a.rs"), dir.join("src/my dir")], cwd), "src/a.rs src/my\\ dir ");
        // cwd 本身是「.」;「-」开头补 ./
        assert_eq!(dropped_paths_text_rel(&[dir.clone()], cwd), ". ");
        assert_eq!(dropped_paths_text_rel(&[dir.join("-x.md")], cwd), "./-x.md ");
        // cwd 在子目录里:上一层的文件写绝对路径(解开符号链接后的)
        let sub = dir.join("src");
        let abs = dir.join("-x.md").canonicalize().unwrap();
        assert_eq!(dropped_paths_text_rel(&[dir.join("-x.md")], Some(sub.as_path())), dropped_paths_text(&[abs.clone()]));
        // 不知道 cwd:绝对路径
        assert_eq!(dropped_paths_text_rel(&[dir.join("-x.md")], None), dropped_paths_text(&[abs]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 读得到进程的当前目录() {
        let cwd = process_cwd(std::process::id()).unwrap();
        assert_eq!(cwd.canonicalize().unwrap(), std::env::current_dir().unwrap().canonicalize().unwrap());
    }
}
