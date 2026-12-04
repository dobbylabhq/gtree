//! 鼠标事件 → 发给终端程序的字节(xterm 鼠标上报)。
//!
//! 全屏 TUI(vim、htop、Claude Code…)打开鼠标上报后,滚轮、点击、拖动都要编码给它 ——
//! 它们在备用屏里自己维护内容、自己翻页,终端的回滚区是空的;不上报的话滚轮就没反应。
//! 两种编码:SGR(`ESC[<b;x;yM`,现代程序都开这个)和老式的 X10(`ESC[M` + 三个字节)。

/// 上报的是哪种事件。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    /// 按下(左 0 / 中 1 / 右 2)
    Press(u8),
    /// 松开
    Release(u8),
    /// 按住拖动
    Drag(u8),
    /// 没按键时移动(程序开了 MOUSE_MOTION 才报)
    Move,
    WheelUp,
    WheelDown,
}

/// 修饰键:Shift 4 / Alt 8 / Ctrl 16,加在按钮码上。
#[derive(Clone, Copy, Debug, Default)]
pub struct MouseMods {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
}

/// 编码一个鼠标事件。`line` / `column` 是屏幕上的行列(0 起)。
/// X10 编码坐标超过 222 就表示不了(一个字节),这时不发。
pub fn encode(action: MouseAction, line: usize, column: usize, mods: MouseMods, sgr: bool) -> Option<Vec<u8>> {
    let base = match action {
        MouseAction::Press(b) | MouseAction::Release(b) => b,
        MouseAction::Drag(b) => 32 + b,
        MouseAction::Move => 35,
        MouseAction::WheelUp => 64,
        MouseAction::WheelDown => 65,
    };
    let code = base + 4 * mods.shift as u8 + 8 * mods.alt as u8 + 16 * mods.control as u8;
    let (x, y) = (column + 1, line + 1);
    if sgr {
        // SGR 用结尾字母区分按下(M)与松开(m),松开也带原来的按钮号
        let end = if matches!(action, MouseAction::Release(_)) { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes());
    }
    // X10:松开不带按钮号,统一报 3
    let code = if matches!(action, MouseAction::Release(_)) { 3 + (code & !3) } else { code };
    if x > 222 || y > 222 {
        return None;
    }
    Some(vec![0x1b, b'[', b'M', 32 + code, 32 + x as u8, 32 + y as u8])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sgr(a: MouseAction, line: usize, col: usize) -> String {
        String::from_utf8(encode(a, line, col, MouseMods::default(), true).unwrap()).unwrap()
    }

    #[test]
    fn sgr_编码坐标从一开始() {
        assert_eq!(sgr(MouseAction::WheelUp, 0, 0), "\x1b[<64;1;1M");
        assert_eq!(sgr(MouseAction::WheelDown, 9, 4), "\x1b[<65;5;10M");
        assert_eq!(sgr(MouseAction::Press(0), 2, 3), "\x1b[<0;4;3M");
        assert_eq!(sgr(MouseAction::Release(0), 2, 3), "\x1b[<0;4;3m", "松开用小写 m");
        assert_eq!(sgr(MouseAction::Drag(0), 2, 3), "\x1b[<32;4;3M");
        assert_eq!(sgr(MouseAction::Move, 2, 3), "\x1b[<35;4;3M");
    }

    #[test]
    fn 修饰键加在按钮码上() {
        let m = MouseMods { shift: false, alt: true, control: true };
        assert_eq!(encode(MouseAction::Press(0), 0, 0, m, true).unwrap(), b"\x1b[<24;1;1M");
    }

    #[test]
    fn x10_编码与坐标上限() {
        assert_eq!(encode(MouseAction::Press(0), 0, 0, MouseMods::default(), false).unwrap(), [0x1b, b'[', b'M', 32, 33, 33]);
        // 松开统一报 3
        assert_eq!(encode(MouseAction::Release(0), 0, 0, MouseMods::default(), false).unwrap()[3], 32 + 3);
        assert!(encode(MouseAction::Press(0), 0, 300, MouseMods::default(), false).is_none(), "X10 表示不了这么大的坐标");
    }
}
