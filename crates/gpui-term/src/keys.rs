//! 按键 → 发给终端程序的字节(xterm 的传统编码)。
//!
//! 只处理「打不出字符」的键:方向键、功能键、回车退格、Ctrl 组合等。普通字符(含
//! 中文输入法上屏的)走 GPUI 的文字输入通道,由 [`crate::TerminalView`] 原样写入 ——
//! 那条路才能和输入法正确配合。所以这里对普通字符返回 `None`。

use gpui::Keystroke;

/// 编码时要参考的终端状态。
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyMode {
    /// 程序开了「应用光标键」模式(DECCKM,vim / less 常开):方向键发 `ESC O x` 而不是 `ESC [ x`
    pub app_cursor: bool,
    /// 把 Option 当 Meta 用:Option+字母发 `ESC 字母`。macOS 上默认关 —— Option 是用来
    /// 打特殊字符的(Option+e 是 ´)
    pub option_as_meta: bool,
}

/// 把一次按键编码成要写给终端的字节;`None` = 这个键不归这里管(普通字符,或带
/// Cmd 的快捷键,交给应用自己处理)。
pub fn encode(ks: &Keystroke, mode: KeyMode) -> Option<Vec<u8>> {
    let m = &ks.modifiers;
    // Cmd 组合是应用的快捷键(复制、粘贴…),终端程序收不到;只有 macOS 终端的通行
    // 习惯(Terminal.app / iTerm2 / Ghostty 都这样)例外:Cmd+←/→ 到行首行尾、Cmd+⌫ 删到行首,
    // 发的是 shell 和 Claude Code 都认的 Ctrl+A / Ctrl+E / Ctrl+U
    if m.platform {
        if m.shift || m.alt || m.control {
            return None;
        }
        return match ks.key.as_str() {
            "left" => Some(vec![0x01]),
            "right" => Some(vec![0x05]),
            "backspace" => Some(vec![0x15]),
            _ => None,
        };
    }
    // Option+←/→ 按词移动,发 `ESC b` / `ESC f`(同上,macOS 终端的习惯)。xterm 的
    // `CSI 1;3 D` zsh 默认不认,会把末尾的字母当字打进去
    if m.alt && !m.shift && !m.control {
        match ks.key.as_str() {
            "left" => return Some(b"\x1bb".to_vec()),
            "right" => return Some(b"\x1bf".to_vec()),
            _ => {}
        }
    }
    // xterm 的修饰键参数:1 + Shift(1) + Alt(2) + Ctrl(4);没有修饰时不带参数
    let modifier_param = 1 + m.shift as u8 + 2 * (m.alt as u8) + 4 * (m.control as u8);
    let modified = modifier_param > 1;

    // 光标类键:无修饰时 `CSI x`(应用光标模式下 `SS3 x`),有修饰时 `CSI 1;m x`
    let cursor = |final_byte: char| -> Vec<u8> {
        if modified {
            format!("\x1b[1;{modifier_param}{final_byte}").into_bytes()
        } else if mode.app_cursor {
            format!("\x1bO{final_byte}").into_bytes()
        } else {
            format!("\x1b[{final_byte}").into_bytes()
        }
    };
    // `CSI n ~` 类键:有修饰时 `CSI n;m ~`
    let tilde = |n: u8| -> Vec<u8> {
        if modified {
            format!("\x1b[{n};{modifier_param}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        }
    };
    // F1–F4 是 `SS3 P..S`,有修饰时 `CSI 1;m P..S`
    let ss3 = |final_byte: char| -> Vec<u8> {
        if modified {
            format!("\x1b[1;{modifier_param}{final_byte}").into_bytes()
        } else {
            format!("\x1bO{final_byte}").into_bytes()
        }
    };

    let bytes = match ks.key.as_str() {
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => ss3('P'),
        "f2" => ss3('Q'),
        "f3" => ss3('R'),
        "f4" => ss3('S'),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        // Shift / Alt + 回车发 `ESC CR`:传统编码区分不了 Shift+回车,这是各终端的通行做法,
        // Claude Code 这类 TUI 把它当「换行不发送」
        "enter" if m.shift || m.alt => b"\x1b\r".to_vec(),
        "enter" => b"\r".to_vec(),
        "tab" if m.shift => b"\x1b[Z".to_vec(),
        "tab" => b"\t".to_vec(),
        "escape" => b"\x1b".to_vec(),
        "backspace" if m.control => b"\x08".to_vec(),
        "backspace" if m.alt => b"\x1b\x7f".to_vec(),
        "backspace" => b"\x7f".to_vec(),
        "space" if m.control => vec![0],
        _ => return control_or_meta(ks, mode),
    };
    Some(bytes)
}

/// Ctrl+字符 → C0 控制字符;Option 当 Meta 时 Alt+字符 → `ESC 字符`。其余返回 None。
fn control_or_meta(ks: &Keystroke, mode: KeyMode) -> Option<Vec<u8>> {
    let m = &ks.modifiers;
    let mut chars = ks.key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return None };
    if m.control {
        let code = match c.to_ascii_lowercase() {
            c @ 'a'..='z' => c as u8 - b'a' + 1,
            '@' | '2' => 0,
            '[' | '3' => 0x1b,
            '\\' | '4' => 0x1c,
            ']' | '5' => 0x1d,
            '^' | '6' => 0x1e,
            '_' | '-' | '/' | '7' => 0x1f,
            _ => return None,
        };
        // Ctrl+Alt+x:先 ESC 再控制字符
        return Some(if m.alt && mode.option_as_meta { vec![0x1b, code] } else { vec![code] });
    }
    if m.alt && mode.option_as_meta {
        let mut out = vec![0x1b];
        let typed = if m.shift { c.to_ascii_uppercase() } else { c };
        out.extend(typed.to_string().as_bytes());
        return Some(out);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }
    fn enc(s: &str) -> Option<Vec<u8>> {
        encode(&key(s), KeyMode::default())
    }

    #[test]
    fn 方向键随应用光标模式切换() {
        assert_eq!(enc("up").unwrap(), b"\x1b[A");
        let app = KeyMode { app_cursor: true, ..Default::default() };
        assert_eq!(encode(&key("up"), app).unwrap(), b"\x1bOA");
        // 带修饰键时不管模式,一律 CSI 1;m
        assert_eq!(encode(&key("shift-up"), app).unwrap(), b"\x1b[1;2A");
        assert_eq!(enc("ctrl-left").unwrap(), b"\x1b[1;5D");
        assert_eq!(enc("ctrl-alt-right").unwrap(), b"\x1b[1;7C");
    }

    #[test]
    fn 波浪号类与功能键() {
        assert_eq!(enc("pageup").unwrap(), b"\x1b[5~");
        assert_eq!(enc("ctrl-delete").unwrap(), b"\x1b[3;5~");
        assert_eq!(enc("f1").unwrap(), b"\x1bOP");
        assert_eq!(enc("shift-f1").unwrap(), b"\x1b[1;2P");
        assert_eq!(enc("f12").unwrap(), b"\x1b[24~");
    }

    #[test]
    fn 回车退格与_tab() {
        assert_eq!(enc("enter").unwrap(), b"\r");
        assert_eq!(enc("shift-enter").unwrap(), b"\x1b\r", "TUI 里的换行不发送");
        assert_eq!(enc("backspace").unwrap(), b"\x7f");
        assert_eq!(enc("alt-backspace").unwrap(), b"\x1b\x7f", "删一个词");
        assert_eq!(enc("shift-tab").unwrap(), b"\x1b[Z");
        assert_eq!(enc("escape").unwrap(), b"\x1b");
    }

    #[test]
    fn ctrl_组合发控制字符() {
        assert_eq!(enc("ctrl-c").unwrap(), [3]);
        assert_eq!(enc("ctrl-a").unwrap(), [1]);
        assert_eq!(enc("ctrl-space").unwrap(), [0]);
        assert_eq!(enc("ctrl-[").unwrap(), [0x1b]);
    }

    #[test]
    fn macos_终端的行内移动习惯() {
        assert_eq!(enc("cmd-left").unwrap(), [0x01], "行首");
        assert_eq!(enc("cmd-right").unwrap(), [0x05], "行尾");
        assert_eq!(enc("cmd-backspace").unwrap(), [0x15], "删到行首");
        assert_eq!(enc("alt-left").unwrap(), b"\x1bb", "按词后退");
        assert_eq!(enc("alt-right").unwrap(), b"\x1bf", "按词前进");
    }

    #[test]
    fn 普通字符和_cmd_组合不归这里() {
        assert_eq!(enc("a"), None, "普通字符走文字输入通道");
        assert_eq!(enc("shift-a"), None);
        assert_eq!(enc("cmd-c"), None, "复制是应用的事");
        assert_eq!(enc("cmd-shift-left"), None);
        assert_eq!(enc("alt-e"), None, "Option 默认用来打特殊字符");
        let meta = KeyMode { option_as_meta: true, ..Default::default() };
        assert_eq!(encode(&key("alt-b"), meta).unwrap(), b"\x1bb", "Option 当 Meta:按词后退");
    }
}
