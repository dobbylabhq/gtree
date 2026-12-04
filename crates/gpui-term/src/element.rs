//! 把终端网格画出来。
//!
//! 每帧在 `prepaint` 里持锁拷一份可见单元格(拷完立刻放锁,PTY 线程不被卡),
//! 合并成两类东西再画:
//! - **背景块**:同一行相邻、同色的单元格合成一个矩形;
//! - **文字段**:同一行相邻、同样式的字符合成一段,一次排版。排版时强制每个字形
//!   占一个单元格宽(`shape_line` 的 `force_width`),字形宽度和网格才对得齐。
//!   宽字符(中文等)占两格,它后面那格是占位,跳过;下一个字符因此另起一段,
//!   从正确的列开始画。

use std::cell::Cell;
use std::rc::Rc;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Point as GridPoint;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use gpui::*;

use crate::terminal::{TermSize, Terminal};
use crate::theme::to_hsla;
use crate::view::{Grid, TerminalFont, TerminalView};

pub(crate) struct TerminalElement {
    view: Entity<TerminalView>,
    terminal: Entity<Terminal>,
    focus: FocusHandle,
    font: TerminalFont,
    marked: Option<String>,
    focused: bool,
    grid: Rc<Cell<Option<Grid>>>,
    /// 手机占着尺寸时顶上留给宿主提示条的高度
    remote_inset: Pixels,
}

impl TerminalElement {
    pub(crate) fn new(
        view: Entity<TerminalView>,
        terminal: Entity<Terminal>,
        focus: FocusHandle,
        font: TerminalFont,
        marked: Option<String>,
        focused: bool,
        grid: Rc<Cell<Option<Grid>>>,
        remote_inset: Pixels,
    ) -> Self {
        Self { view, terminal, focus, font, marked, focused, grid, remote_inset }
    }
}

/// 一段同样式的文字,从第 `col` 列开始。
struct TextBatch {
    line: usize,
    col: usize,
    cells: usize,
    text: String,
    run: TextRun,
    /// 以宽字符结尾:force_width 会把它压成一格宽,后面再接字符就错位,所以不再续
    ends_wide: bool,
    /// 单独一格、字形可能比一格宽的字(见 [`may_overflow_cell`]):自己一段,排版时量一下,宽了就缩小字号
    alone: bool,
}

/// 方块字符(U+2580–259F)按格子要涂的部分:(左, 上, 右, 下, 不透明度),都是占一格的比例。
/// 和 iTerm2 / Ghostty / Alacritty 一样自己画,不用字体的字形 —— 字形不一定铺满整格,拼起来有缝。
fn block_parts(c: char) -> Option<&'static [(f32, f32, f32, f32, f32)]> {
    const UL: (f32, f32, f32, f32, f32) = (0., 0., 0.5, 0.5, 1.);
    const UR: (f32, f32, f32, f32, f32) = (0.5, 0., 1., 0.5, 1.);
    const LL: (f32, f32, f32, f32, f32) = (0., 0.5, 0.5, 1., 1.);
    const LR: (f32, f32, f32, f32, f32) = (0.5, 0.5, 1., 1., 1.);
    // 下面 n/8:▁▂▃▄▅▆▇;左边 n/8:▉▊▋▌▍▎▏
    const LOWER: [[(f32, f32, f32, f32, f32); 1]; 7] = [
        [(0., 7. / 8., 1., 1., 1.)],
        [(0., 6. / 8., 1., 1., 1.)],
        [(0., 5. / 8., 1., 1., 1.)],
        [(0., 4. / 8., 1., 1., 1.)],
        [(0., 3. / 8., 1., 1., 1.)],
        [(0., 2. / 8., 1., 1., 1.)],
        [(0., 1. / 8., 1., 1., 1.)],
    ];
    const LEFT: [[(f32, f32, f32, f32, f32); 1]; 7] = [
        [(0., 0., 7. / 8., 1., 1.)],
        [(0., 0., 6. / 8., 1., 1.)],
        [(0., 0., 5. / 8., 1., 1.)],
        [(0., 0., 4. / 8., 1., 1.)],
        [(0., 0., 3. / 8., 1., 1.)],
        [(0., 0., 2. / 8., 1., 1.)],
        [(0., 0., 1. / 8., 1., 1.)],
    ];
    Some(match c {
        '▀' => &[(0., 0., 1., 0.5, 1.)],
        '▁'..='▇' => &LOWER[c as usize - '▁' as usize],
        '█' => &[(0., 0., 1., 1., 1.)],
        '▉'..='▏' => &LEFT[c as usize - '▉' as usize],
        '▐' => &[(0.5, 0., 1., 1., 1.)],
        '░' => &[(0., 0., 1., 1., 0.25)],
        '▒' => &[(0., 0., 1., 1., 0.5)],
        '▓' => &[(0., 0., 1., 1., 0.75)],
        '▔' => &[(0., 0., 1., 1. / 8., 1.)],
        '▕' => &[(7. / 8., 0., 1., 1., 1.)],
        '▖' => &[LL],
        '▗' => &[LR],
        '▘' => &[UL],
        '▙' => &[UL, LL, LR],
        '▚' => &[UL, LR],
        '▛' => &[UL, UR, LL],
        '▜' => &[UL, UR, LR],
        '▝' => &[UR],
        '▞' => &[UR, LL],
        '▟' => &[UR, LL, LR],
        _ => return None,
    })
}

/// 占一格、但字形可能比一格宽的字:Unicode 里「宽度不确定」(East Asian Ambiguous)的符号,`①` `※` `→` `…` 这类。
/// 程序和 alacritty 都按 1 格排,可等宽字体里没有、回退到中文字体(苹方)时字形是全角宽的,画出来压住后面那个字
/// (2026-11-09 用户报过:「—①当前所在」里 ① 和「当」叠在一起)。iTerm2 / Ghostty 会把这种字缩进格子里,这里同样做。
/// 框线、方块、盲文本来就是一格宽,而且常连成一长串(Claude Code 的分隔线),不拆,免得一行拆成上百段。
fn may_overflow_cell(c: char) -> bool {
    let u = c as u32;
    u >= 0x2000 && !(0x2500..=0x259F).contains(&u) && !(0x2800..=0x28FF).contains(&u)
}

/// 光标:在哪一格、多宽(宽字符上是两格)、什么形状、底下是什么字。
struct CursorLayout {
    line: usize,
    col: usize,
    cells: usize,
    shape: CursorShape,
    text: Option<ShapedLine>,
}

pub(crate) struct Layout {
    grid: Grid,
    /// 字画在这里面(手机占着尺寸时去掉顶上的提示条)
    clip: Bounds<Pixels>,
    /// 手机占着尺寸时手机那一块的位置(画细框)
    frame: Option<Bounds<Pixels>>,
    background: Hsla,
    /// 背景块 / 删除线:(屏幕行, 起始列, 格数, 颜色)
    rects: Vec<(usize, usize, usize, Hsla)>,
    /// 方块字符(`█▛▜▐` 这类,见 [`block_parts`])自己画:(屏幕行, 列, 字符, 颜色)
    blocks: Vec<(usize, usize, char, Hsla)>,
    strikes: Vec<(usize, usize, usize, Hsla)>,
    selection: Vec<(usize, usize, usize)>,
    selection_color: Hsla,
    /// 搜索命中:(屏幕行, 起始列, 格数, 颜色),当前那处用更深的色
    matches: Vec<(usize, usize, usize, Hsla)>,
    /// 按住 Cmd 悬停的链接:(屏幕行, 起始列, 格数),画下划线
    link: Vec<(usize, usize, usize)>,
    link_color: Hsla,
    lines: Vec<(usize, usize, ShapedLine)>,
    cursor: Option<CursorLayout>,
    cursor_color: Hsla,
    marked: Option<ShapedLine>,
    hitbox: Hitbox,
}

impl IntoElement for TerminalElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Layout;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Layout {
        let base_font = Font {
            // 连字会把 `->`、`!=` 画成一个字形,网格就对不上了
            features: FontFeatures::disable_ligatures(),
            ..font(self.font.family.clone())
        };
        let font_size = self.font.size;
        let font_id = window.text_system().resolve_font(&base_font);
        let cell_width = window
            .text_system()
            .advance(font_id, font_size, 'm')
            .map(|s| s.width)
            .unwrap_or(font_size * 0.6);
        let line_height = px((f32::from(font_size) * self.font.line_height).round());

        // 对齐到设备像素:小数坐标会让字形每帧落在不同的亚像素上,看起来在抖
        let scale = window.scale_factor();
        let snap = |v: Pixels| px((f32::from(v) * scale).floor() / scale);
        let columns = ((f32::from(bounds.size.width) / f32::from(cell_width)) as usize).max(2);
        let lines = ((f32::from(bounds.size.height) / f32::from(line_height)) as usize).max(1);
        let (remote, ts) = self.terminal.update(cx, |t, cx| {
            t.resize(TermSize { columns, lines, cell_width, line_height }, cx);
            (t.remote_active(), t.size())
        });
        // 手机占着尺寸(终端是手机的行列):按手机的行列居中画,顶上给宿主的提示条留出地方;
        // 比可用区域高时贴底(光标、输入框在下面),宽时靠左,超出的裁掉
        let (origin, columns, lines, clip, frame) = if remote {
            let top = bounds.origin.y + self.remote_inset;
            let avail = size(bounds.size.width, (bounds.size.height - self.remote_inset).max(px(0.)));
            let (w, h) = (cell_width * ts.columns as f32, line_height * ts.lines as f32);
            let ox = if w < avail.width { (avail.width - w) / 2. } else { px(0.) };
            let oy = if h < avail.height { (avail.height - h) / 2. } else { avail.height - h };
            let origin = point(snap(bounds.origin.x + ox), snap(top + oy));
            let clip = Bounds::new(point(bounds.origin.x, top), avail);
            (origin, ts.columns, ts.lines, clip, Some(Bounds::new(origin, size(w, h))))
        } else {
            (point(snap(bounds.origin.x), snap(bounds.origin.y)), columns, lines, bounds, None)
        };
        let grid = Grid { origin, cell_width, line_height, columns, lines };
        self.grid.set(Some(grid));

        let term = self.terminal.read(cx);
        let theme = term.theme().clone();
        let background = to_hsla(theme.background);
        let mut rects: Vec<(usize, usize, usize, Hsla)> = Vec::new();
        let mut blocks: Vec<(usize, usize, char, Hsla)> = Vec::new();
        let mut strikes: Vec<(usize, usize, usize, Hsla)> = Vec::new();
        let mut batches: Vec<TextBatch> = Vec::new();
        let mut cursor = None;
        let mut selection = Vec::new();
        let mut matches = Vec::new();

        let search = term.search_matches();
        let hovered_link = self.view.read(cx).hovered_link.clone();
        let mut link = Vec::new();
        term.with_term(|t| {
            let content = t.renderable_content();
            let offset = content.display_offset as i32;
            let colors = content.colors;
            let row = |line: i32| -> Option<usize> { usize::try_from(line + offset).ok().filter(|&r| r < lines) };

            let mut last_contrast: Option<(crate::theme::Rgb, crate::theme::Rgb, crate::theme::Rgb)> = None;
            for indexed in content.display_iter {
                let Some(line) = row(indexed.point.line.0) else { continue };
                let col = indexed.point.column.0;
                let cell = &indexed.cell;
                let flags = cell.flags;
                if flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let (mut fg, mut bg) = (cell.fg, cell.bg);
                if flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let cells = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };

                if bg != Color::Named(NamedColor::Background) {
                    let color = to_hsla(theme.resolve(bg, colors));
                    match rects.last_mut() {
                        Some(r) if r.0 == line && r.1 + r.2 == col && r.3 == color => r.2 += cells,
                        _ => rects.push((line, col, cells, color)),
                    }
                }

                let c = cell.c;
                if c == ' ' || c == '\t' || flags.contains(Flags::HIDDEN) {
                    continue;
                }
                // 这一格实际的底色(没设底色就是终端背景);字色和它对比度不够时调亮度(`min_contrast`)
                let bg_rgb = if bg == Color::Named(NamedColor::Background) { theme.background } else { theme.resolve(bg, colors) };
                let raw_fg = theme.resolve(fg, colors);
                // 相邻的格子多半是同一对颜色:同一对就复用上次的结果,省得每格都算亮度
                let fg_rgb = match last_contrast {
                    Some((f, b, out)) if f == raw_fg && b == bg_rgb => out,
                    _ => {
                        let out = crate::theme::ensure_contrast(raw_fg, bg_rgb, theme.min_contrast);
                        last_contrast = Some((raw_fg, bg_rgb, out));
                        out
                    }
                };
                let mut color = to_hsla(fg_rgb);
                if flags.contains(Flags::DIM) {
                    color.a *= 0.7;
                }
                // 方块字符不交给字体:字形不一定正好铺满一格,相邻的拼在一起露出细缝(Claude Code 的吉祥物中间断线,用户报过)
                if cells == 1 && block_parts(c).is_some() {
                    blocks.push((line, col, c, color));
                    continue;
                }
                let run = TextRun {
                    len: 0,
                    font: Font {
                        weight: if flags.contains(Flags::BOLD) { FontWeight::BOLD } else { FontWeight::NORMAL },
                        style: if flags.contains(Flags::ITALIC) { FontStyle::Italic } else { FontStyle::Normal },
                        ..base_font.clone()
                    },
                    color,
                    background_color: None,
                    underline: flags.intersects(Flags::ALL_UNDERLINES).then(|| UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: flags.contains(Flags::UNDERCURL),
                    }),
                    // 删除线自己按单元格画(见 paint):GPUI 按字形上沿推算的位置偏上,
                    // 会和中文笔画重叠,看不出来
                    strikethrough: None,
                };
                if flags.contains(Flags::STRIKEOUT) {
                    match strikes.last_mut() {
                        Some(r) if r.0 == line && r.1 + r.2 == col && r.3 == color => r.2 += cells,
                        _ => strikes.push((line, col, cells, color)),
                    }
                }
                let alone = cells == 1 && may_overflow_cell(c);
                let continues = !alone && batches.last().is_some_and(|b| {
                    b.line == line
                        && b.col + b.cells == col
                        && !b.ends_wide
                        && !b.alone
                        && b.run.font == run.font
                        && b.run.color == run.color
                        && b.run.underline == run.underline
                });
                let b = if continues {
                    batches.last_mut().unwrap()
                } else {
                    batches.push(TextBatch { line, col, cells: 0, text: String::new(), run, ends_wide: false, alone });
                    batches.last_mut().unwrap()
                };
                b.text.push(c);
                // 组合字符(重音、emoji 变体选择符)跟在主字符后面,不占格
                if let Some(extra) = cell.zerowidth() {
                    b.text.extend(extra);
                }
                b.cells += cells;
                b.ends_wide = cells == 2;
            }

            let cur = content.cursor;
            if cur.shape != CursorShape::Hidden {
                if let Some(line) = row(cur.point.line.0) {
                    let cell = &t.grid()[cur.point];
                    let wide = cell.flags.contains(Flags::WIDE_CHAR);
                    cursor = Some((line, cur.point.column.0, if wide { 2 } else { 1 }, cur.shape, cell.c));
                }
            }

            // 一处命中可能跨行(软折行):按行拆成矩形,和选区一样
            let spans = |start: GridPoint, end: GridPoint, out: &mut Vec<(usize, usize, usize)>| {
                let last_col = t.columns() - 1;
                for l in start.line.0..=end.line.0 {
                    let Some(r) = row(l) else { continue };
                    let from = if l == start.line.0 { start.column.0 } else { 0 };
                    let to = if l == end.line.0 { end.column.0 } else { last_col };
                    if to >= from {
                        out.push((r, from, to - from + 1));
                    }
                }
            };
            if let Some((found, active)) = search {
                for (i, m) in found.iter().enumerate() {
                    let color = if i == active { theme.search_active } else { theme.search_match };
                    let mut v = Vec::new();
                    spans(*m.start(), *m.end(), &mut v);
                    matches.extend(v.into_iter().map(|(r, c, n)| (r, c, n, color)));
                }
            }
            if let Some(l) = &hovered_link {
                spans(l.start, l.end, &mut link);
                // 程序用真换行折开的网址:中间行头尾有缩进 / 留白,下划线只画在字上
                let first = l.start.line.0;
                link.retain_mut(|(r, from, n)| {
                    let Some(line) = (first..=l.end.line.0).find(|&ln| row(ln) == Some(*r)) else { return true };
                    let blank = |c: usize| t.grid()[GridPoint::new(alacritty_terminal::index::Line(line), alacritty_terminal::index::Column(c))].c == ' ';
                    while *n > 0 && blank(*from) {
                        *from += 1;
                        *n -= 1;
                    }
                    while *n > 0 && blank(*from + *n - 1) {
                        *n -= 1;
                    }
                    *n > 0
                });
            }
            if let Some(sel) = content.selection {
                let last_col = t.columns() - 1;
                for l in sel.start.line.0..=sel.end.line.0 {
                    let Some(r) = row(l) else { continue };
                    let from = if l == sel.start.line.0 || sel.is_block { sel.start.column.0 } else { 0 };
                    let to = if l == sel.end.line.0 || sel.is_block { sel.end.column.0 } else { last_col };
                    if to >= from {
                        selection.push((r, from, to - from + 1));
                    }
                }
            }
        });

        // 放锁之后再排版
        let text_system = window.text_system().clone();
        let lines_shaped = batches
            .into_iter()
            .map(|mut b| {
                b.run.len = b.text.len();
                if b.alone {
                    // 量自然宽度(GPUI 按帧缓存排版结果,同一个字一帧里只真正排一次);比一格宽就按比例缩小字号
                    let text: SharedString = b.text.into();
                    let natural = text_system.shape_line(text.clone(), font_size, std::slice::from_ref(&b.run), None).width;
                    let size = if natural > cell_width * 1.05 { font_size * (f32::from(cell_width) / f32::from(natural)) } else { font_size };
                    return (b.line, b.col, text_system.shape_line(text, size, &[b.run], Some(cell_width)));
                }
                let shaped = text_system.shape_line(b.text.into(), font_size, &[b.run], Some(cell_width));
                (b.line, b.col, shaped)
            })
            .collect();

        let cursor_color = to_hsla(theme.cursor);
        let cursor = cursor.map(|(line, col, cells, shape, c)| {
            // 实心光标盖住了字,要把那个字用背景色重画在光标上
            let text = (shape == CursorShape::Block && self.focused && c != ' ').then(|| {
                let s: SharedString = c.to_string().into();
                text_system.shape_line(
                    s.clone(),
                    font_size,
                    &[TextRun { len: s.len(), font: base_font.clone(), color: background, background_color: None, underline: None, strikethrough: None }],
                    None,
                )
            });
            CursorLayout { line, col, cells, shape, text }
        });

        let marked = self.marked.as_ref().filter(|m| !m.is_empty()).map(|m| {
            let fg = to_hsla(theme.foreground);
            text_system.shape_line(
                m.clone().into(),
                font_size,
                &[TextRun {
                    len: m.len(),
                    font: base_font.clone(),
                    color: fg,
                    background_color: None,
                    underline: Some(UnderlineStyle { color: Some(fg), thickness: px(1.), wavy: false }),
                    strikethrough: None,
                }],
                None,
            )
        });

        Layout {
            grid,
            clip,
            frame,
            background,
            rects,
            blocks,
            strikes,
            selection,
            selection_color: theme.selection,
            matches,
            link,
            link_color: to_hsla(theme.foreground),
            lines: lines_shaped,
            cursor,
            cursor_color,
            marked,
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        layout: &mut Layout,
        window: &mut Window,
        cx: &mut App,
    ) {
        let g = layout.grid;
        let cell = |line: usize, col: usize, cells: usize| -> Bounds<Pixels> {
            Bounds::new(
                point(g.origin.x + g.cell_width * col as f32, g.origin.y + g.line_height * line as f32),
                size(g.cell_width * cells as f32, g.line_height),
            )
        };
        let cursor_bounds = layout.cursor.as_ref().map(|c| cell(c.line, c.col, c.cells));

        let cursor_style = if layout.link.is_empty() { CursorStyle::IBeam } else { CursorStyle::PointingHand };
        window.set_cursor_style(cursor_style, &layout.hitbox);
        window.handle_input(
            &self.focus,
            TermInput { view: self.view.clone(), cursor_bounds, cell_width: g.cell_width },
            cx,
        );

        window.paint_quad(fill(bounds, layout.background));
        // 手机占着尺寸:画一圈细框,看得出「这一块是手机的大小」
        if let Some(f) = layout.frame {
            let mut c = layout.link_color;
            c.a *= 0.18;
            window.paint_quad(outline(f.dilate(px(1.)).intersect(&layout.clip), c, BorderStyle::Solid));
        }
        window.with_content_mask(Some(ContentMask { bounds: layout.clip }), |window| {
            for &(line, col, cells, color) in &layout.rects {
                window.paint_quad(fill(cell(line, col, cells), color));
            }
            for &(line, col, cells, color) in &layout.matches {
                window.paint_quad(fill(cell(line, col, cells), color));
            }
            for &(line, col, cells) in &layout.selection {
                window.paint_quad(fill(cell(line, col, cells), layout.selection_color));
            }
            // 方块字符:按格子画矩形,边对齐到设备像素 —— 相邻两格共用同一条边,中间没有缝
            let scale = window.scale_factor();
            let snap = |v: Pixels| px((f32::from(v) * scale).round() / scale);
            for &(line, col, c, color) in &layout.blocks {
                let b = cell(line, col, 1);
                for &(x0, y0, x1, y1, alpha) in block_parts(c).unwrap_or(&[]) {
                    let p0 = point(snap(b.origin.x + b.size.width * x0), snap(b.origin.y + b.size.height * y0));
                    let p1 = point(snap(b.origin.x + b.size.width * x1), snap(b.origin.y + b.size.height * y1));
                    let mut c = color;
                    c.a *= alpha;
                    window.paint_quad(fill(Bounds::from_corners(p0, p1), c));
                }
            }
            for (line, col, shaped) in &layout.lines {
                let o = cell(*line, *col, 1).origin;
                let _ = shaped.paint(o, g.line_height, TextAlign::Left, None, window, cx);
            }
            for &(line, col, cells) in &layout.link {
                let b = cell(line, col, cells);
                let y = b.bottom() - px(2.);
                window.paint_quad(fill(Bounds::new(point(b.origin.x, y), size(b.size.width, px(1.))), layout.link_color));
            }
            for &(line, col, cells, color) in &layout.strikes {
                let b = cell(line, col, cells);
                let y = b.origin.y + (g.line_height * 0.5).floor();
                window.paint_quad(fill(Bounds::new(point(b.origin.x, y), size(b.size.width, px(1.))), color));
            }

            // 输入法拼写中:在光标处盖一块背景、画带下划线的拼写文字,光标不画
            if let (Some(m), Some(cb)) = (&layout.marked, cursor_bounds) {
                window.paint_quad(fill(Bounds::new(cb.origin, size(m.width, g.line_height)), layout.background));
                let _ = m.paint(cb.origin, g.line_height, TextAlign::Left, None, window, cx);
                return;
            }
            if let (Some(c), Some(cb)) = (&layout.cursor, cursor_bounds) {
                let color = layout.cursor_color;
                // 没焦点一律画空心框:一眼看出键盘不在这里
                let shape = if self.focused { c.shape } else { CursorShape::HollowBlock };
                match shape {
                    CursorShape::Block => {
                        window.paint_quad(fill(cb, color));
                        if let Some(t) = &c.text {
                            let _ = t.paint(cb.origin, g.line_height, TextAlign::Left, None, window, cx);
                        }
                    }
                    CursorShape::Beam => {
                        window.paint_quad(fill(Bounds::new(cb.origin, size(px(2.), g.line_height)), color))
                    }
                    CursorShape::Underline => window.paint_quad(fill(
                        Bounds::new(point(cb.origin.x, cb.bottom() - px(2.)), size(cb.size.width, px(2.))),
                        color,
                    )),
                    CursorShape::HollowBlock => window.paint_quad(outline(cb, color, BorderStyle::Solid)),
                    CursorShape::Hidden => {}
                }
            }
        });
    }
}

/// 文字输入通道(macOS 的 NSTextInputClient)。普通字符、输入法上屏都从这里进来。
struct TermInput {
    view: Entity<TerminalView>,
    /// 光标所在格:输入法候选框贴着它弹出
    cursor_bounds: Option<Bounds<Pixels>>,
    cell_width: Pixels,
}

impl InputHandler for TermInput {
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut App) -> Option<UTF16Selection> {
        // 终端没有可编辑的文本:告诉系统光标在 0、没有选中
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&mut self, _: &mut Window, cx: &mut App) -> Option<std::ops::Range<usize>> {
        self.view.read(cx).marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn text_for_range(&mut self, _: std::ops::Range<usize>, _: &mut Option<std::ops::Range<usize>>, _: &mut Window, _: &mut App) -> Option<String> {
        None
    }

    fn replace_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, text: &str, _: &mut Window, cx: &mut App) {
        self.view.update(cx, |v, cx| v.commit_text(text, cx));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut App,
    ) {
        self.view.update(cx, |v, cx| {
            v.marked = (!text.is_empty()).then(|| text.to_string());
            cx.notify();
        });
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut App) {
        self.view.update(cx, |v, cx| {
            v.marked = None;
            cx.notify();
        });
    }

    fn bounds_for_range(&mut self, range: std::ops::Range<usize>, _: &mut Window, _: &mut App) -> Option<Bounds<Pixels>> {
        let mut b = self.cursor_bounds?;
        b.origin.x += self.cell_width * range.start as f32;
        Some(b)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut App) -> Option<usize> {
        None
    }

    /// 关掉 macOS 的「长按出变音字符」:终端里长按要的是连发
    fn apple_press_and_hold_enabled(&mut self) -> bool {
        false
    }
}

#[cfg(test)]
mod overflow_tests {
    use super::may_overflow_cell;

    #[test]
    fn 宽度不确定的符号单独排_框线和普通字符不拆() {
        for c in ['①', '②', '※', '→', '…', '✳', '❯', '⏵'] {
            assert!(may_overflow_cell(c), "{c} 应单独排");
        }
        for c in ['a', '·', 'é', '─', '│', '█', '⣿'] {
            assert!(!may_overflow_cell(c), "{c} 不该拆");
        }
    }

    #[test]
    fn 方块字符都自己画_吉祥物用到的几个形状对() {
        use super::block_parts;
        for u in 0x2580u32..=0x259F {
            assert!(block_parts(char::from_u32(u).unwrap()).is_some(), "U+{u:04X} 应自己画");
        }
        assert!(block_parts('a').is_none() && block_parts('─').is_none());
        // ▛ = 左上 + 右上 + 左下(右下空着,是吉祥物的眼睛)
        assert_eq!(block_parts('▛').unwrap().len(), 3);
        assert_eq!(block_parts('▐').unwrap(), &[(0.5, 0., 1., 1., 1.)]);
        assert_eq!(block_parts('▂').unwrap(), &[(0., 6. / 8., 1., 1., 1.)]);
        assert_eq!(block_parts('▊').unwrap(), &[(0., 0., 6. / 8., 1., 1.)]);
    }
}
