//! 终端配色:16 色调色板 + 前景 / 背景 / 光标 / 选区,以及把终端里的颜色(具名、
//! 256 色索引、24 位真彩、程序用 OSC 改过的)解析成实际颜色。

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
/// 终端里的 RGB 颜色(来自 alacritty_terminal),配色用它
pub use alacritty_terminal::vte::ansi::Rgb;
use gpui::{Hsla, Rgba};

/// 一套终端配色。默认值见 [`TerminalTheme::dark`] / [`TerminalTheme::light`];
/// 嵌进应用时通常把 `background` / `foreground` 换成应用自己的,与周围融为一体。
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalTheme {
    pub background: Rgb,
    pub foreground: Rgb,
    pub cursor: Rgb,
    /// 选区底色(半透明叠在文字下面)
    pub selection: Hsla,
    /// 搜索命中的底色 / 当前定位到的那处的底色
    pub search_match: Hsla,
    pub search_active: Hsla,
    /// ANSI 0–15:黑 红 绿 黄 蓝 品红 青 白,然后是它们的亮色版
    pub ansi: [Rgb; 16],
    /// 最低对比度(WCAG 对比度,1–21;0 = 不管)。文字和它的底色对比度低于这个值时,
    /// 保持色相、调亮度直到够 —— 同 iTerm2 / Ghostty 的 minimum contrast。
    /// 为什么要:程序按自己以为的深浅主题写死颜色(比如 Claude Code 设成深色主题时用纯白写字),
    /// 放在浅色终端里就是白字白底,整行看不见。
    pub min_contrast: f32,
}

const fn rgb(hex: u32) -> Rgb {
    Rgb { r: (hex >> 16) as u8, g: (hex >> 8) as u8, b: hex as u8 }
}

impl TerminalTheme {
    /// 深色。ANSI 色取自 VS Code 的终端默认配色 —— 大多数 CLI 工具按这类配色调过对比度。
    pub fn dark() -> Self {
        Self {
            background: rgb(0x1e1e1e),
            foreground: rgb(0xd4d4d4),
            cursor: rgb(0xd4d4d4),
            min_contrast: 0.,
            selection: Hsla { h: 0.58, s: 0.6, l: 0.55, a: 0.35 },
            search_match: Hsla { h: 0.14, s: 0.9, l: 0.5, a: 0.3 },
            search_active: Hsla { h: 0.08, s: 0.95, l: 0.55, a: 0.7 },
            ansi: [
                rgb(0x000000), rgb(0xcd3131), rgb(0x0dbc79), rgb(0xe5e510),
                rgb(0x2472c8), rgb(0xbc3fbc), rgb(0x11a8cd), rgb(0xe5e5e5),
                rgb(0x666666), rgb(0xf14c4c), rgb(0x23d18b), rgb(0xf5f543),
                rgb(0x3b8eea), rgb(0xd670d6), rgb(0x29b8db), rgb(0xe5e5e5),
            ],
        }
    }

    /// 浅色。同样取自 VS Code(浅色主题下的终端默认配色)。
    pub fn light() -> Self {
        Self {
            background: rgb(0xffffff),
            foreground: rgb(0x333333),
            cursor: rgb(0x333333),
            min_contrast: 0.,
            selection: Hsla { h: 0.58, s: 0.7, l: 0.6, a: 0.3 },
            search_match: Hsla { h: 0.14, s: 0.95, l: 0.55, a: 0.35 },
            search_active: Hsla { h: 0.08, s: 0.95, l: 0.55, a: 0.6 },
            ansi: [
                rgb(0x000000), rgb(0xcd3131), rgb(0x00bc00), rgb(0x949800),
                rgb(0x0451a5), rgb(0xbc05bc), rgb(0x0598bc), rgb(0x555555),
                rgb(0x666666), rgb(0xcd3131), rgb(0x14ce14), rgb(0xb5ba00),
                rgb(0x0451a5), rgb(0xbc05bc), rgb(0x0598bc), rgb(0xa5a5a5),
            ],
        }
    }

    /// 解析一个颜色。`overrides` 是程序运行时用 OSC 4/10/11 改过的颜色,优先。
    pub fn resolve(&self, color: Color, overrides: &Colors) -> Rgb {
        match color {
            Color::Spec(c) => c,
            Color::Named(n) => overrides[n].unwrap_or_else(|| self.named(n)),
            Color::Indexed(i) => overrides[i as usize].unwrap_or_else(|| self.indexed(i)),
        }
    }

    /// 程序查询某个颜色槽(OSC 4/10/11/12)时的回答:改过的以改过的为准。
    pub fn slot(&self, index: usize, overrides: &Colors) -> Rgb {
        if let Some(c) = overrides[index] {
            return c;
        }
        match index {
            0..=255 => self.indexed(index as u8),
            i if i == NamedColor::Foreground as usize => self.foreground,
            i if i == NamedColor::Background as usize => self.background,
            i if i == NamedColor::Cursor as usize => self.cursor,
            _ => self.foreground,
        }
    }

    fn named(&self, n: NamedColor) -> Rgb {
        use NamedColor::*;
        match n {
            Foreground | BrightForeground => self.foreground,
            Background => self.background,
            Cursor => self.cursor,
            DimForeground => dim(self.foreground),
            DimBlack => dim(self.ansi[0]),
            DimRed => dim(self.ansi[1]),
            DimGreen => dim(self.ansi[2]),
            DimYellow => dim(self.ansi[3]),
            DimBlue => dim(self.ansi[4]),
            DimMagenta => dim(self.ansi[5]),
            DimCyan => dim(self.ansi[6]),
            DimWhite => dim(self.ansi[7]),
            // 0–15 的具名色
            other => self.ansi[(other as usize).min(15)],
        }
    }

    /// 256 色:0–15 调色板,16–231 是 6×6×6 立方,232–255 是 24 级灰。
    fn indexed(&self, i: u8) -> Rgb {
        match i {
            0..=15 => self.ansi[i as usize],
            16..=231 => {
                const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
                let i = i - 16;
                Rgb { r: LEVELS[(i / 36) as usize], g: LEVELS[(i / 6 % 6) as usize], b: LEVELS[(i % 6) as usize] }
            }
            232..=255 => {
                let v = 8 + 10 * (i - 232);
                Rgb { r: v, g: v, b: v }
            }
        }
    }
}

fn dim(c: Rgb) -> Rgb {
    let f = |v: u8| (v as f32 * 0.66) as u8;
    Rgb { r: f(c.r), g: f(c.g), b: f(c.b) }
}

/// WCAG 相对亮度
fn luminance(c: Rgb) -> f32 {
    let ch = |v: u8| {
        let v = v as f32 / 255.;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
}

/// WCAG 对比度(1–21)
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// 文字色和底色对比度不够 `min` 时,保持色相和饱和度、把亮度往远离底色的方向调到刚好够;
/// 调到头也不够就用调到头的那个(纯黑 / 纯白附近)。够的原样返回。
pub fn ensure_contrast(fg: Rgb, bg: Rgb, min: f32) -> Rgb {
    if min <= 1. || contrast(fg, bg) >= min {
        return fg;
    }
    let h = to_hsla(fg);
    let darken = luminance(bg) > 0.18;
    let at = |l: f32| -> Rgb {
        let c: Rgba = Hsla { l, ..h }.into();
        Rgb { r: (c.r * 255.).round() as u8, g: (c.g * 255.).round() as u8, b: (c.b * 255.).round() as u8 }
    };
    // 二分:在 [0, l] 里找最亮、但对比度够的(浅底变暗);深底反过来在 [l, 1] 里找最暗、但够的
    let (mut lo, mut hi) = if darken { (0., h.l) } else { (h.l, 1.) };
    for _ in 0..20 {
        let mid = (lo + hi) / 2.;
        let ok = contrast(at(mid), bg) >= min;
        if darken == ok { lo = mid } else { hi = mid }
    }
    at(if darken { lo } else { hi })
}

/// 终端颜色 → GPUI 颜色。
pub fn to_hsla(c: Rgb) -> Hsla {
    Rgba { r: c.r as f32 / 255., g: c.g as f32 / 255., b: c.b as f32 / 255., a: 1. }.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 对比度不够就调亮度_够的不动() {
        let white = rgb(0xffffff);
        let black = rgb(0x1e1e1e);
        // 白字白底(Claude Code 深色主题放进浅色终端)
        let fixed = ensure_contrast(white, white, 3.);
        assert!(contrast(fixed, white) >= 3., "调完够 3:1:{fixed:?}");
        // 正常的深灰字不动
        assert_eq!(ensure_contrast(rgb(0x333333), white, 3.), rgb(0x333333));
        // 深底上的深色字调亮
        let fixed = ensure_contrast(rgb(0x202040), black, 3.);
        assert!(contrast(fixed, black) >= 3. && luminance(fixed) > luminance(rgb(0x202040)));
        // 0 = 不管
        assert_eq!(ensure_contrast(white, white, 0.), white);
        // 浅底上的浅色有色字:保持偏蓝,只是变暗
        let blue = ensure_contrast(rgb(0xb0c8ff), white, 3.);
        assert!(contrast(blue, white) >= 3. && blue.b > blue.r);
    }

    #[test]
    fn 二百五十六色的立方和灰阶() {
        let t = TerminalTheme::dark();
        let none = Colors::default();
        assert_eq!(t.resolve(Color::Indexed(1), &none), t.ansi[1]);
        assert_eq!(t.resolve(Color::Indexed(16), &none), Rgb { r: 0, g: 0, b: 0 });
        assert_eq!(t.resolve(Color::Indexed(196), &none), Rgb { r: 255, g: 0, b: 0 });
        assert_eq!(t.resolve(Color::Indexed(232), &none), Rgb { r: 8, g: 8, b: 8 });
        assert_eq!(t.resolve(Color::Indexed(255), &none), Rgb { r: 238, g: 238, b: 238 });
    }

    #[test]
    fn 程序改过的颜色优先() {
        let t = TerminalTheme::light();
        let mut over = Colors::default();
        over[NamedColor::Background] = Some(rgb(0x123456));
        assert_eq!(t.resolve(Color::Named(NamedColor::Background), &over), rgb(0x123456));
        assert_eq!(t.slot(NamedColor::Background as usize, &over), rgb(0x123456));
        // 没改过的背景槽回答主题背景(TUI 靠它判断深浅色)
        assert_eq!(t.slot(NamedColor::Background as usize, &Colors::default()), t.background);
    }
}
