//! 从终端屏幕上认出 Claude Code 停下来问用户的那块提示(授权、选项提问),给手机远程(B13 第 2 步)用:
//! 手机上显示的选项和终端里**逐字一致**,按的是终端里真实的编号,不再猜「1 / 2 / esc」。
//!
//! Claude Code 2.1.319 实测的授权提示(样本在 `cc_prompt_samples/`,用伪终端 + 终端模拟器抓的整屏):
//! ```text
//! ────────────────────────────────────────────────  ← 顶上一条实线 = 这块提示的开头
//!  Bash command
//!  删除临时构建输出目录
//! ╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌  ← 虚线夹着要执行的命令 / 要写的内容
//!  rm -rf build_output_dir_tmp
//! ╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
//!  Do you want to proceed?
//!  ❯ 1. Yes
//!    2. Yes, and always allow access to /repo from this project
//!    3. Yes, and switch to auto mode · auto mode handles these prompts
//!       for you                                    ← 选项太长折行,续行缩进更深
//!    4. No
//!
//!  Esc to cancel · Tab to amend
//! ```
//! 老版本(1.x)是整圈框线 `╭│╰`,也认。
//!
//! 认法(宁可不给,不给错的 —— 手机上按错一个选项可能就是放行了一条危险命令):
//! - **只在 hook 说「在等用户」时才解析**([`parse`] 要传 hook 状态):正文里常有编号列表,agent 在干活时不该被当成提示;
//! - 取屏幕**最下面一组连续的编号选项**,编号从 1 连续,且**恰好有一项带 `❯` 光标**(真菜单才有光标;
//!   正文里的「1. 先做…」列表没有);
//! - 选项正上方(只隔空行 / 框线)是问句;问句往上直到这块提示的**顶框线**是「要做的事」(工具名、命令、说明)。
//!   命令太长、顶框线已经滚出屏幕时,从屏幕第一行取起并标 `truncated` —— 开头看不到就明说,别悄悄只给后半截。
//!
//! 手机按选项时要过 [`confirm_key`]:带上它看到的那块提示的 [`Fingerprint`],电脑当场重新解析,问句 / 详情 / 选项都对得上
//! 才按 —— 否则画面已经换成下一个授权框时,「按 1」会放行另一条命令。
//!
//! 格式会随 Claude Code 版本变:测试锁住已知样子,变了要按实测补(抓样本的办法见 `cc_prompt_samples/README.md`)。

use sha2::{Digest, Sha256};

use crate::agent::AgentPhase;

/// 一个选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptOption {
    /// 终端里显示的编号(按这个数字键就是选它)
    pub key: String,
    /// 选项原文(去掉编号和光标;折行的续行用一个空格接上)
    pub label: String,
    /// 光标现在停在它上面(回车就是选它)
    pub selected: bool,
}

/// 屏幕上的一块提示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    /// 问的是什么(「Do you want to proceed?」),原文
    pub question: String,
    /// 问题上面那段:工具名、要跑的命令、说明。按行,原文(去掉框线;虚线分隔行不要)
    pub detail: Vec<String>,
    /// 这块提示的顶框线不在屏幕上(命令太长滚出去了):`detail` 只是后半截,开头看不到
    pub truncated: bool,
    pub options: Vec<PromptOption>,
}

/// 一块提示的指纹:问句 / 详情 / 选项各一个(sha256 前 16 字节的十六进制)。手机按选项时原样带回来,
/// 电脑重新解析后比对,对得上才按。光标停在哪一项不算进去(用户在电脑上挪一下光标不该让手机按不了)。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Fingerprint {
    pub question: String,
    pub detail: String,
    pub options: String,
}

/// [`confirm_key`] 不按的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refuse {
    /// hook 说不在等用户、或屏幕上认不出提示(已经被处理掉了)
    NoPrompt,
    /// 屏幕上的提示和手机看到的不是同一个
    Changed,
    /// 这块提示里没有这个编号
    NoSuchOption,
}

/// 框线字符(整圈框的竖边、四角)。ASCII `|` 不算:命令里的管道符号可能就在行首。
fn is_border(c: char) -> bool {
    matches!(c, '│' | '┃' | '╭' | '╮' | '╰' | '╯')
}

/// 去掉框线字符和两头空白。
fn clean(line: &str) -> String {
    line.trim_matches(|c: char| c.is_whitespace() || is_border(c)).trim().to_string()
}

/// 实线框线(`╭────╮`、`────────`):一块提示的顶 / 底。
fn is_rule(line: &str) -> bool {
    let t = line.trim();
    // 得真有横线:框里的空行(`│      │`)不是框线
    t.chars().filter(|&c| matches!(c, '─' | '━' | '═')).count() >= 3
        && t.chars().all(|c| matches!(c, '─' | '━' | '═' | ' ') || is_border(c))
}

/// 虚线分隔(`╌╌╌╌`):2.x 用它把要执行的命令夹在中间,是提示**里面**的线。
fn is_dashed(line: &str) -> bool {
    let t = clean(line);
    t.chars().filter(|&c| matches!(c, '╌' | '┄' | '┈' | '╍')).count() >= 3
        && t.chars().all(|c| matches!(c, '╌' | '┄' | '┈' | '╍' | ' '))
}

/// `❯ 1. Yes` / `  2. No` → (编号, 文字, 是否选中, 编号前的缩进列)
fn option_of(line: &str) -> Option<(String, String, bool, usize)> {
    let t = line.trim_start_matches(|c: char| c.is_whitespace() || is_border(c));
    let indent = line.chars().count() - t.chars().count();
    let t = t.trim_end_matches(|c: char| c.is_whitespace() || is_border(c));
    let (selected, rest) = match t.strip_prefix('❯') {
        Some(r) => (true, r.trim_start()),
        None => (false, t),
    };
    let dot = rest.find('.')?;
    let (num, label) = (&rest[..dot], rest[dot + 1..].trim());
    if num.is_empty() || num.len() > 2 || !num.bytes().all(|c| c.is_ascii_digit()) || label.is_empty() {
        return None;
    }
    // 「1.5 秒」这类正文:编号后面要跟空白
    if !rest[dot + 1..].starts_with(char::is_whitespace) {
        return None;
    }
    Some((num.to_string(), label.to_string(), selected, indent))
}

/// 选项文字开始的列(续行要缩进到这儿或更深才算这一项的续行)。
fn label_col(line: &str) -> usize {
    let t = line.trim_start_matches(|c: char| c.is_whitespace() || is_border(c) || c == '❯');
    let lead = line.chars().count() - t.chars().count();
    let dot = t.find('.').map(|d| t[..=d].chars().count()).unwrap_or(0);
    lead + dot + 1
}

/// 缩进列(去掉框线后的前导空白数,按字符算)。
fn indent_of(line: &str) -> usize {
    let t = line.trim_start_matches(|c: char| c.is_whitespace() || is_border(c));
    line.chars().count() - t.chars().count()
}

/// 认出屏幕最底下那块提示。`screen` 是终端当前屏幕的文字(一行一行);`phase` 是这个标签的 hook 状态 ——
/// 不是 [`AgentPhase::Waiting`] 一律返回 None(正文里的编号列表、上一轮残留在屏幕上的提示都不算)。
pub fn parse(screen: &str, phase: AgentPhase) -> Option<Prompt> {
    if phase != AgentPhase::Waiting {
        return None;
    }
    parse_screen(screen)
}

fn parse_screen(screen: &str) -> Option<Prompt> {
    let lines: Vec<&str> = screen.lines().collect();
    // 最后一个选项行:跳过屏幕底的空行;选项下面还可以有提示行(「Esc to cancel」、框线),但隔太远就不是同一块了
    let mut end = lines.len();
    while end > 0 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    let mut below = 0;
    while end > 0 && option_of(lines[end - 1]).is_none() {
        if !lines[end - 1].trim().is_empty() {
            below += 1;
        }
        // 最后一项折行的续行也在这里被跳过,所以给 6 行余量
        if below > 6 {
            return None;
        }
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    // 最后一项的续行:紧跟着、缩进到选项文字那列或更深、不是空行
    let mut last_tail: Vec<String> = Vec::new();
    {
        let col = label_col(lines[end - 1]);
        let mut k = end;
        while k < lines.len() && !lines[k].trim().is_empty() && option_of(lines[k]).is_none() && indent_of(lines[k]) >= col {
            last_tail.push(clean(lines[k]));
            k += 1;
        }
    }
    // 往上收选项;两项之间的行如果缩进到上一项的文字列,就是上一项折行的续行
    let mut options: Vec<PromptOption> = Vec::new();
    let mut pending: Vec<String> = last_tail; // 当前这一项后面的续行(自上而下)
    let mut i = end;
    let mut start = end;
    while i > 0 {
        let l = lines[i - 1];
        if let Some((key, label, selected, _)) = option_of(l) {
            let mut label = label;
            for p in pending.drain(..) {
                label.push(' ');
                label.push_str(&p);
            }
            options.insert(0, PromptOption { key, label, selected });
            start = i - 1;
            i -= 1;
            continue;
        }
        // 续行:非空、缩进比上面那个选项的文字列深(上面得真是选项)
        if !l.trim().is_empty() && !options.is_empty() && pending.len() < 4 {
            let above = (1..=4).map(|d| i.checked_sub(1 + d)).find_map(|ix| ix.filter(|&ix| option_of(lines[ix]).is_some()));
            if let Some(ax) = above {
                let between_ok = (ax + 1..i).all(|k| {
                    let c = lines[k];
                    !c.trim().is_empty() && option_of(c).is_none() && indent_of(c) >= label_col(lines[ax])
                });
                if between_ok {
                    pending.insert(0, clean(l));
                    i -= 1;
                    continue;
                }
            }
        }
        break;
    }
    if !pending.is_empty() {
        return None;
    }
    // 编号从 1 连续(防把正文里的「3. foo」列表当成选项);恰好一项带光标 —— 真菜单才有
    if options.len() < 2
        || options.iter().enumerate().any(|(n, o)| o.key != (n + 1).to_string())
        || options.iter().filter(|o| o.selected).count() != 1
    {
        return None;
    }
    // 往上找问句:和选项之间只隔空行 / 框线
    let mut q = start;
    while q > 0 {
        let c = clean(lines[q - 1]);
        if c.ends_with('?') || c.ends_with('?') {
            break;
        }
        if !c.is_empty() && !is_rule(lines[q - 1]) && !is_dashed(lines[q - 1]) {
            return None;
        }
        q -= 1;
    }
    if q == 0 {
        return None;
    }
    let question = clean(lines[q - 1]);
    // 问句往上直到顶框线;一直到屏幕第一行都没碰到 = 开头滚出去了
    let mut detail: Vec<String> = Vec::new();
    let mut j = q - 1;
    let mut truncated = true;
    while j > 0 {
        let l = lines[j - 1];
        if is_rule(l) {
            truncated = false;
            break;
        }
        if !is_dashed(l) {
            detail.insert(0, clean(l));
        }
        j -= 1;
    }
    while detail.first().is_some_and(|d| d.is_empty()) {
        detail.remove(0);
    }
    while detail.last().is_some_and(|d| d.is_empty()) {
        detail.pop();
    }
    Some(Prompt { question, detail, truncated, options })
}

fn digest(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        // 带长度前缀,免得 ["ab","c"] 和 ["a","bc"] 撞上
        h.update((p.len() as u64).to_le_bytes());
        h.update(p.as_bytes());
    }
    h.finalize()[..16].iter().map(|b| format!("{b:02x}")).collect()
}

impl Prompt {
    pub fn fingerprint(&self) -> Fingerprint {
        let detail: Vec<&str> = self.detail.iter().map(String::as_str).collect();
        let mut opts: Vec<&str> = Vec::new();
        for o in &self.options {
            opts.push(&o.key);
            opts.push(&o.label);
        }
        let trunc = if self.truncated { "truncated" } else { "whole" };
        let mut d = vec![trunc];
        d.extend(detail);
        Fingerprint { question: digest(&[&self.question]), detail: digest(&d), options: digest(&opts) }
    }
}

/// 手机要按 `key`(它看到的那块提示的编号)、带着那块提示的指纹 `seen`:电脑这边当场重新解析屏幕,
/// 同一块提示、有这个编号才返回要往终端里按的键(编号本身,Claude Code 按数字即选,不用回车)。纯函数,不碰终端。
pub fn confirm_key(screen: &str, phase: AgentPhase, seen: &Fingerprint, key: &str) -> Result<String, Refuse> {
    let now = parse(screen, phase).ok_or(Refuse::NoPrompt)?;
    if &now.fingerprint() != seen {
        return Err(Refuse::Changed);
    }
    let opt = now.options.iter().find(|o| o.key == key).ok_or(Refuse::NoSuchOption)?;
    Ok(opt.key.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: AgentPhase = AgentPhase::Waiting;

    // ── 真实样本(Claude Code 2.1.319,pyte 渲染的整屏)──
    const REAL_BASH: &str = include_str!("cc_prompt_samples/bash_2_1_319.txt");
    const REAL_LONG: &str = include_str!("cc_prompt_samples/long_heredoc_2_1_319.txt");
    const REAL_WRITE: &str = include_str!("cc_prompt_samples/write_2_1_319.txt");

    #[test]
    fn real_bash_prompt() {
        let p = parse(REAL_BASH, W).expect("认得出");
        assert_eq!(p.question, "Do you want to proceed?");
        assert!(!p.truncated);
        assert_eq!(p.detail.first().map(String::as_str), Some("Bash command"));
        assert_eq!(p.detail.last().map(String::as_str), Some("rm -rf build_output_dir_tmp"));
        // 虚线分隔不进详情、上面的对话(「⏺ Bash(…)」)也不进
        assert!(p.detail.iter().all(|d| !d.contains('╌') && !d.contains('⏺')));
        let labels: Vec<&str> = p.options.iter().map(|o| o.label.as_str()).collect();
        assert_eq!(labels.len(), 4);
        assert_eq!(labels[0], "Yes");
        assert_eq!(labels[3], "No");
        assert!(p.options[0].selected && p.options.iter().filter(|o| o.selected).count() == 1);
    }

    #[test]
    fn real_long_command_is_marked_truncated() {
        let p = parse(REAL_LONG, W).expect("认得出");
        assert!(p.truncated, "顶框线滚出屏幕了,要明说");
        // 屏幕上看得到的那段一行不少:从第一行取起,而不是只留最后 12 行
        assert_eq!(p.detail.first().map(String::as_str), Some("this is line 49 of the generated file"));
        assert_eq!(p.detail.last().map(String::as_str), Some("EOF"));
        assert_eq!(p.detail.len(), 13);
        // 折行的选项接起来
        assert_eq!(p.options[1].label, "Yes, and always allow access to /private/tmp/ccsample/repo from this project");
        assert_eq!(p.options[2].label, "Yes, and switch to auto mode · auto mode handles these prompts for you");
        assert_eq!(p.options.len(), 4);
    }

    #[test]
    fn real_write_prompt() {
        let p = parse(REAL_WRITE, W).expect("认得出");
        assert_eq!(p.question, "Do you want to create hello.txt?");
        assert_eq!(p.detail, vec!["Create file", "hello.txt", "1 hi there"]);
        assert_eq!(p.options.len(), 3);
        assert_eq!(
            p.options[1].label,
            "Yes, and switch to accept edits (auto-approve file edits and common file commands) for this session (shift+tab)"
        );
    }

    #[test]
    fn only_when_hook_says_waiting() {
        for ph in [AgentPhase::Idle, AgentPhase::Working, AgentPhase::Tool, AgentPhase::Error] {
            assert!(parse(REAL_BASH, ph).is_none(), "{ph:?}");
        }
    }

    const BOXED: &str = "\
⏺ I'll clean the build directory first.

╭──────────────────────────────────────────────────────────╮
│ Bash command                                             │
│                                                          │
│   rm -rf build                                           │
│   Remove the build directory                             │
│                                                          │
│ Do you want to proceed?                                  │
│ ❯ 1. Yes                                                 │
│   2. Yes, and don't ask again for rm commands in /repo   │
│   3. No, and tell Claude what to do differently (esc)    │
╰──────────────────────────────────────────────────────────╯
";

    #[test]
    fn old_boxed_prompt() {
        let p = parse(BOXED, W).expect("认得出");
        assert_eq!(p.detail, vec!["Bash command", "", "rm -rf build", "Remove the build directory"]);
        assert!(!p.truncated);
        assert_eq!(p.options.len(), 3);
        assert_eq!(p.options[2].label, "No, and tell Claude what to do differently (esc)");
    }

    #[test]
    fn numbered_lists_in_text_are_not_menus() {
        // 正文里的编号列表 + 问句:没有 ❯ 光标,不认(实测 Claude 常这样收尾「你想怎么处理?」后列 1. 2.)
        assert!(parse("你想怎么处理？\n1. 发完整命令\n2. 只跑后半段\n", W).is_none());
        assert!(parse("Which one?\n1. foo\n2. bar\n", W).is_none());
        assert!(parse("Plan:\n1. Read the code\n2. Fix the bug\n3. Run tests\n", W).is_none());
        // 两项都带光标 / 编号不从 1 开始
        assert!(parse("Pick?\n❯ 1. a\n❯ 2. b\n", W).is_none());
        assert!(parse("What next?\n❯ 3. foo\n  4. bar\n", W).is_none());
        // `>` 不是光标
        assert!(parse("Pick?\n> 1. a\n  2. b\n", W).is_none());
        assert!(parse("✳ Claude Code\n> ", W).is_none());
        assert!(parse("", W).is_none());
    }

    #[test]
    fn question_must_sit_right_above_options() {
        assert!(parse("Do you want to proceed?\nsome other output\n❯ 1. Yes\n  2. No\n", W).is_none());
    }

    #[test]
    fn no_rule_on_screen_means_truncated() {
        let s = " Edit file\n   src/main.rs\n\n Do you want to make this edit to main.rs?\n   1. Yes\n ❯ 2. Yes, allow all edits\n   3. No\n\n";
        let p = parse(s, W).unwrap();
        assert!(p.truncated);
        assert_eq!(p.detail, vec!["Edit file", "src/main.rs"]);
        assert!(p.options[1].selected);
    }

    #[test]
    fn pipe_at_line_start_is_kept() {
        let s = "────────\n Bash command\n cat a\n | grep b\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n";
        let p = parse(s, W).unwrap();
        assert_eq!(p.detail, vec!["Bash command", "cat a", "| grep b"]);
    }

    #[test]
    fn confirm_key_checks_fingerprint() {
        let seen = parse(REAL_BASH, W).unwrap().fingerprint();
        assert_eq!(confirm_key(REAL_BASH, W, &seen, "1"), Ok("1".into()));
        assert_eq!(confirm_key(REAL_BASH, W, &seen, "4"), Ok("4".into()));
        assert_eq!(confirm_key(REAL_BASH, W, &seen, "9"), Err(Refuse::NoSuchOption));
        // 已经处理掉了 / hook 说不在等
        assert_eq!(confirm_key("⏺ done\n", W, &seen, "1"), Err(Refuse::NoPrompt));
        assert_eq!(confirm_key(REAL_BASH, AgentPhase::Working, &seen, "1"), Err(Refuse::NoPrompt));
        // 画面换成下一个授权框(问句、选项一样,命令不同):不按
        let next = REAL_BASH.replace("rm -rf build_output_dir_tmp", "rm -rf ~");
        assert_eq!(confirm_key(&next, W, &seen, "1"), Err(Refuse::Changed));
        // 换成别的提示
        assert_eq!(confirm_key(REAL_WRITE, W, &seen, "1"), Err(Refuse::Changed));
        // 光标挪了一下不算变
        let moved = REAL_BASH.replace(" ❯ 1. Yes", "   1. Yes").replacen("   2. Yes", " ❯ 2. Yes", 1);
        assert_eq!(confirm_key(&moved, W, &seen, "1"), Ok("1".into()));
    }

    #[test]
    fn fingerprint_parts_are_independent() {
        let a = parse(REAL_BASH, W).unwrap();
        let mut b = a.clone();
        b.detail.push("x".into());
        let (fa, fb) = (a.fingerprint(), b.fingerprint());
        assert_eq!(fa.question, fb.question);
        assert_eq!(fa.options, fb.options);
        assert_ne!(fa.detail, fb.detail);
        let mut c = a.clone();
        c.truncated = true;
        assert_ne!(fa.detail, c.fingerprint().detail);
    }
}
