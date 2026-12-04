//! 文件页编辑器的几样纯文字运算(不碰 GPUI,方便测):行注释切换、⌘D 找相同的词、`文件:行:列` 解析、
//! ⌘P 的最近打开顺序、面包屑的「光标在哪个定义里」。界面那一侧见 `views/editor_cmds.rs`。

use std::ops::Range;

use gtree_core::symbols::Def;

/// 一种语言怎么注释一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommentStyle {
    /// 行注释前缀(`//`、`#`、`--`)
    Line(&'static str),
    /// 只有块注释的语言(CSS、HTML、Markdown):每行各自包一对
    Block(&'static str, &'static str),
}

/// 按 `syntax::language_of` 给的语言名取注释写法;没有注释的(JSON、纯文本)给 None。
pub(crate) fn comment_style(lang: &str) -> Option<CommentStyle> {
    use CommentStyle::*;
    Some(match lang {
        "rust" | "go" | "javascript" | "typescript" | "tsx" | "c" | "cpp" | "swift" | "java" | "kotlin" | "zig" | "php" => Line("//"),
        "python" | "bash" | "toml" | "yaml" | "ruby" | "make" | "dockerfile" => Line("#"),
        "sql" | "lua" => Line("--"),
        "css" => Block("/*", "*/"),
        "html" | "markdown" => Block("<!--", "-->"),
        _ => return None,
    })
}

/// ⌘/ 用哪种注释:先按语言(`syntax::language_of`,去掉 `.example` 这类模板后缀再认一次),认不出的再按文件名 / 扩展名查表,
/// 都不认识就看文件里已有的注释长什么样(有 `#` 开头的行就用 `#`,有 `//` 就用 `//`)。纯文本、JSON 这类真没有注释的给 None。
/// 以前只按语言认,`.env`、`.dev.vars.example`、`.gitignore`、`*.ini` 按 ⌘/ 没反应(用户报过)。
pub(crate) fn comment_style_for(path: &str, text: &str) -> Option<CommentStyle> {
    let name = path.rsplit('/').next().unwrap_or(path);
    // `config.toml.example`、`.env.local.sample` 这类模板:去掉后缀按原文件认
    let mut base = name;
    while let Some((head, ext)) = base.rsplit_once('.') {
        if head.is_empty() || !matches!(ext, "example" | "sample" | "template" | "tmpl" | "dist" | "default" | "bak" | "orig") {
            break;
        }
        base = head;
    }
    if let Some(s) = crate::syntax::language_of(base).and_then(comment_style) {
        return Some(s);
    }
    use CommentStyle::*;
    let lower = base.to_ascii_lowercase();
    // dotenv 一族、各种点文件配置
    if lower.starts_with(".env") || lower.starts_with(".dev.vars") || lower == ".dev.vars" || lower.ends_with(".env") {
        return Some(Line("#"));
    }
    match lower.as_str() {
        ".gitignore" | ".dockerignore" | ".npmignore" | ".prettierignore" | ".eslintignore" | ".gitattributes" | ".gitmodules"
        | ".editorconfig" | ".npmrc" | ".yarnrc" | ".nvmrc" | ".tool-versions" | ".bashrc" | ".zshrc" | ".profile" | ".bash_profile"
        | ".zprofile" | "procfile" | "gemfile" | "rakefile" | "brewfile" | "podfile" | "vagrantfile" | "justfile" | "cmakelists.txt"
        | "codeowners" | "requirements.txt" | "pipfile" | "caddyfile" => return Some(Line("#")),
        _ => {}
    }
    if let Some((_, ext)) = lower.rsplit_once('.') {
        let s = match ext {
            "ini" | "cfg" | "conf" | "properties" | "env" | "r" | "pl" | "pm" | "rb" | "ex" | "exs" | "nix" | "tf" | "tfvars" | "hcl"
            | "graphql" | "gql" | "ps1" | "fish" | "cmake" | "mk" | "jl" | "cr" | "nim" | "coffee" | "gd" | "awk" | "sed" | "service"
            | "desktop" | "cnf" | "rc" => Some(Line("#")),
            "jsonc" | "json5" | "proto" | "dart" | "cs" | "scala" | "sc" | "groovy" | "gradle" | "m" | "mm" | "fs" | "fsx" | "v"
            | "sol" | "glsl" | "wgsl" | "hlsl" | "frag" | "vert" | "less" | "scss" | "sass" | "styl" | "d" | "hx" | "cu" => Some(Line("//")),
            "hs" | "elm" | "purs" | "ada" | "adb" | "ads" => Some(Line("--")),
            "erl" | "hrl" | "tex" | "sty" | "cls" | "bib" | "mat" => Some(Line("%")),
            "el" | "clj" | "cljs" | "cljc" | "edn" | "lisp" | "scm" | "rkt" | "asm" | "s" => Some(Line(";")),
            "vim" => Some(Line("\"")),
            "bat" | "cmd" => Some(Line("REM")),
            "xml" | "svg" | "vue" | "svelte" | "astro" | "xaml" | "plist" | "csproj" | "xhtml" => Some(Block("<!--", "-->")),
            // 真没有注释的
            "json" | "txt" | "csv" | "tsv" | "log" | "lock" => return None,
            _ => None,
        };
        if s.is_some() {
            return s;
        }
    }
    // 不认识的:看文件里已有的注释
    let mut hash = 0usize;
    let mut slash = 0usize;
    for l in text.lines().take(400) {
        let l = l.trim_start();
        if l.starts_with('#') {
            hash += 1;
        } else if l.starts_with("//") {
            slash += 1;
        }
    }
    match (hash, slash) {
        (0, 0) => None,
        (h, s) if s > h => Some(Line("//")),
        _ => Some(Line("#")),
    }
}

/// 选区碰到的那几整行:(第一行行首, 最后一行行尾 —— 不含换行)。选区结束在下一行行首时那一行不算(同 ⌘/)。
fn covered_lines(text: &str, sel: &Range<usize>) -> (usize, usize) {
    let sel = sel.start.min(text.len())..sel.end.min(text.len());
    let first = line_start(text, sel.start);
    let mut end_at = sel.end;
    if sel.end > sel.start && text.as_bytes()[sel.end - 1] == b'\n' {
        end_at = sel.end - 1;
    }
    (first, line_end(text, end_at.max(first)))
}

/// ⌥↑ / ⌥↓:选区碰到的行整块和上 / 下一行对调,选区跟着走。已经在最上 / 最下时返回 None。
pub(crate) fn move_lines(text: &str, sel: Range<usize>, up: bool) -> Option<Edit> {
    let (a, b) = covered_lines(text, &sel);
    let block = &text[a..b];
    if up {
        if a == 0 {
            return None;
        }
        let pa = line_start(text, a - 1);
        let prev = &text[pa..a - 1];
        let new = format!("{block}\n{prev}");
        let d = a - pa;
        Some(Edit { range: pa..b, text: new, sel: sel.start - d..sel.end - d })
    } else {
        if b >= text.len() {
            return None;
        }
        let nb = line_end(text, b + 1);
        let next = &text[b + 1..nb];
        let new = format!("{next}\n{block}");
        let d = nb - b;
        Some(Edit { range: a..nb, text: new, sel: sel.start + d..sel.end + d })
    }
}

/// ⇧⌥↑ / ⇧⌥↓:把选区碰到的行复制一份放在上面 / 下面。往下复制时选区跟到新的那份,往上时留在上面那份(同 VS Code)。
pub(crate) fn copy_lines(text: &str, sel: Range<usize>, up: bool) -> Edit {
    let (a, b) = covered_lines(text, &sel);
    let block = &text[a..b];
    let d = b - a + 1;
    if up {
        Edit { range: a..a, text: format!("{block}\n"), sel }
    } else {
        Edit { range: b..b, text: format!("\n{block}"), sel: sel.start + d..sel.end + d }
    }
}

/// ⌘⇧K:删掉选区碰到的整行(连同换行),光标停在原来那一列附近的下一行(没有下一行就是上一行)。
pub(crate) fn delete_lines(text: &str, sel: Range<usize>) -> Edit {
    let (a, b) = covered_lines(text, &sel);
    let col = sel.start.min(text.len()) - a;
    if b < text.len() {
        // 删到下一行行首;光标落在下一行(它现在从 a 开始)的同一列,不超出那一行
        let next_end = line_end(text, b + 1);
        let next_len = next_end - (b + 1);
        let c = floor_char(&text[b + 1..next_end], col.min(next_len));
        Edit { range: a..b + 1, text: String::new(), sel: a + c..a + c }
    } else if a > 0 {
        // 最后一行:连前面那个换行一起删,光标去上一行
        let pa = line_start(text, a - 1);
        let prev_len = a - 1 - pa;
        let c = floor_char(&text[pa..a - 1], col.min(prev_len));
        Edit { range: a - 1..b, text: String::new(), sel: pa + c..pa + c }
    } else {
        Edit { range: 0..b, text: String::new(), sel: 0..0 }
    }
}

/// ⌘L:选中光标所在的整行(含换行);已经是整行选区时再往下多选一行。
pub(crate) fn select_line(text: &str, sel: Range<usize>) -> Range<usize> {
    let sel = sel.start.min(text.len())..sel.end.min(text.len());
    let a = line_start(text, sel.start);
    let whole = sel.end > sel.start && sel.start == a && (sel.end == text.len() || text.as_bytes()[sel.end - 1] == b'\n');
    let from = if whole { sel.end } else { sel.start };
    if whole && from >= text.len() {
        return sel;
    }
    let e = line_end(text, from);
    a..(e + 1).min(text.len())
}

/// ⌘↩ / ⌘⇧↩:在光标所在行的下 / 上方插入一个空行(带上这一行的缩进),光标移过去。
pub(crate) fn insert_line(text: &str, sel: Range<usize>, above: bool) -> Edit {
    let at = sel.start.min(text.len());
    let a = line_start(text, at);
    let b = line_end(text, at);
    let line = &text[a..b];
    let indent = &line[..line.len() - line.trim_start().len()];
    if above {
        let c = a + indent.len();
        Edit { range: a..a, text: format!("{indent}\n"), sel: c..c }
    } else {
        let c = b + 1 + indent.len();
        Edit { range: b..b, text: format!("\n{indent}"), sel: c..c }
    }
}

/// ⇧⌥A 用的块注释符号;没有块注释的语言(Python、Shell、YAML……)给 None,调用方退回行注释。
pub(crate) fn block_comment_for(path: &str) -> Option<(&'static str, &'static str)> {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let lang = crate::syntax::language_of(&name).unwrap_or("");
    match lang {
        "rust" | "go" | "javascript" | "typescript" | "tsx" | "c" | "cpp" | "swift" | "java" | "kotlin" | "zig" | "php" | "css" | "sql" => {
            return Some(("/*", "*/"))
        }
        "html" | "markdown" => return Some(("<!--", "-->")),
        "lua" => return Some(("--[[", "]]")),
        _ => {}
    }
    match ext {
        "jsonc" | "json5" | "scss" | "less" | "sass" | "dart" | "cs" | "scala" | "groovy" | "gradle" | "proto" | "m" | "mm" | "sol" | "glsl"
        | "wgsl" | "hlsl" | "d" | "hx" | "cu" | "styl" => Some(("/*", "*/")),
        "xml" | "svg" | "vue" | "svelte" | "astro" | "xaml" | "plist" | "xhtml" => Some(("<!--", "-->")),
        "hs" | "elm" | "purs" => Some(("{-", "-}")),
        _ => None,
    }
}

/// ⇧⌥A:选中的一段包上 / 去掉块注释(同 VS Code:`/* 选中的 */`,两侧各一个空格)。
/// 选中的(去掉首尾空白后)本身就是一段块注释,或者选区两边紧挨着注释符号时去掉;没选中时插入一对空注释、光标放中间。
pub(crate) fn toggle_block_comment(text: &str, sel: Range<usize>, open: &str, close: &str) -> Edit {
    let sel = sel.start.min(text.len())..sel.end.min(text.len());
    if sel.is_empty() {
        let c = sel.start + open.len() + 1;
        return Edit { range: sel.clone(), text: format!("{open}  {close}"), sel: c..c };
    }
    let body = &text[sel.clone()];
    let lead = body.len() - body.trim_start().len();
    let trail = body.len() - body.trim_end().len();
    let core = body.trim();
    // 选中的就是 `/* … */`
    if core.len() >= open.len() + close.len() && core.starts_with(open) && core.ends_with(close) {
        let mut inner = &core[open.len()..core.len() - close.len()];
        inner = inner.strip_prefix(' ').unwrap_or(inner);
        inner = inner.strip_suffix(' ').unwrap_or(inner);
        let new = format!("{}{inner}{}", &body[..lead], &body[body.len() - trail..]);
        let end = sel.start + new.len();
        return Edit { range: sel.clone(), text: new, sel: sel.start..end };
    }
    // 选区外面紧挨着 `/* ` 和 ` */`
    let before = &text[..sel.start];
    let after = &text[sel.end..];
    let o = [format!("{open} "), open.to_string()].into_iter().find(|o| before.ends_with(o.as_str()));
    let c = [format!(" {close}"), close.to_string()].into_iter().find(|c| after.starts_with(c.as_str()));
    if let (Some(o), Some(c)) = (o, c) {
        let start = sel.start - o.len();
        let new_start = start;
        return Edit { range: start..sel.end + c.len(), text: body.to_string(), sel: new_start..new_start + body.len() };
    }
    let new = format!("{open} {body} {close}");
    let start = sel.start + open.len() + 1;
    Edit { range: sel.clone(), text: new, sel: start..start + body.len() }
}

/// ⌥⌘[ 折叠:光标所在行在哪些可折叠的块里,挑最里面那个还没折起来的(块的首行算在里面)。给出块的首行。
pub(crate) fn fold_target(candidates: &[(usize, usize)], folded: &[(usize, usize)], line: usize) -> Option<usize> {
    candidates
        .iter()
        .filter(|(s, e)| *s <= line && line <= *e && *e > *s)
        .filter(|(s, _)| !folded.iter().any(|(fs, _)| fs == s))
        .min_by_key(|(s, e)| e - s)
        .map(|(s, _)| *s)
}

/// ⌥⌘] 展开:光标所在行(折起来后光标停在块的首行)所在的、最里面那个已经折起来的块。
pub(crate) fn unfold_target(folded: &[(usize, usize)], line: usize) -> Option<usize> {
    folded.iter().filter(|(s, e)| *s <= line && line <= *e).min_by_key(|(s, e)| e - s).map(|(s, _)| *s)
}

/// 把字节偏移往前退到字符边界(列号按字节算,中文行里可能落在字中间)。
fn floor_char(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// 一次文字改动:把 `range` 换成 `text`,之后选中 `sel`(都是改完之后的字节偏移,`range` 是改之前的)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub sel: Range<usize>,
}

/// ⌘/:选区碰到的每一行加 / 去行注释(同 VS Code):
/// - 碰到的非空行**都**已经注释了就去掉(连同前缀后面那一个空格),否则全部加上;
/// - 加在这些行最浅的缩进处(一列对齐),空行不动;全是空行时也加;
/// - 选区结束在下一行行首(整行选中常见)时,那一行不算。
///
/// 整段换掉、一步撤销;选区跟着文字挪。语言没有注释写法时返回 None。
pub(crate) fn toggle_comment(text: &str, sel: Range<usize>, style: CommentStyle) -> Option<Edit> {
    let sel = sel.start.min(text.len())..sel.end.min(text.len());
    let first = line_start(text, sel.start);
    let mut end_at = sel.end;
    // 选到下一行行首:那一行不算(还没选到它的字)
    if sel.end > sel.start && sel.end > 0 && text.as_bytes()[sel.end - 1] == b'\n' {
        end_at = sel.end - 1;
    }
    let last_end = line_end(text, end_at.max(first));
    let block = &text[first..last_end];
    let lines: Vec<&str> = block.split('\n').collect();
    let blank = |l: &str| l.trim().is_empty();
    let all_blank = lines.iter().all(|l| blank(l));
    let counts = |l: &str| all_blank || !blank(l);
    let commented = |l: &str| {
        let t = l.trim_start();
        match style {
            CommentStyle::Line(p) => t.starts_with(p),
            CommentStyle::Block(o, c) => t.starts_with(o) && t.trim_end().ends_with(c),
        }
    };
    let remove = !all_blank && lines.iter().filter(|l| !blank(l)).all(|l| commented(l));
    let indent = |l: &str| l.len() - l.trim_start().len();
    let min_indent = lines.iter().filter(|l| counts(l)).map(|l| indent(l)).min().unwrap_or(0);

    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    // 每行的改动:(行内位置, 原来的长度, 新的长度, 光标正好在插入处时要不要跟着往后挪) —— 选区按它挪
    let mut changes: Vec<Vec<(usize, usize, usize, bool)>> = Vec::with_capacity(lines.len());
    for l in &lines {
        if !counts(l) {
            out.push(l.to_string());
            changes.push(vec![]);
            continue;
        }
        if remove {
            let at = indent(l);
            let rest = &l[at..];
            match style {
                CommentStyle::Line(p) => {
                    let n = p.len() + usize::from(rest[p.len()..].starts_with(' '));
                    out.push(format!("{}{}", &l[..at], &rest[n..]));
                    changes.push(vec![(at, n, 0, false)]);
                }
                CommentStyle::Block(o, c) => {
                    let trimmed_end = rest.trim_end();
                    let tail = &rest[trimmed_end.len()..];
                    let open_n = o.len() + usize::from(trimmed_end[o.len()..].starts_with(' '));
                    let inner_end = trimmed_end.len() - c.len();
                    let close_n = c.len() + usize::from(inner_end > open_n && trimmed_end[..inner_end].ends_with(' '));
                    let inner = &trimmed_end[open_n..trimmed_end.len() - close_n];
                    out.push(format!("{}{}{}", &l[..at], inner, tail));
                    changes.push(vec![(at, open_n, 0, false), (at + trimmed_end.len() - close_n, close_n, 0, false)]);
                }
            }
        } else {
            let at = min_indent.min(l.len());
            match style {
                CommentStyle::Line(p) => {
                    let ins = format!("{p} ");
                    out.push(format!("{}{}{}", &l[..at], ins, &l[at..]));
                    changes.push(vec![(at, 0, ins.len(), true)]);
                }
                CommentStyle::Block(o, c) => {
                    // 块注释各行按自己的缩进包(包在缩进外面会把缩进也括进注释里)
                    let at = indent(l);
                    let body = l[at..].trim_end();
                    let tail = &l[at + body.len()..];
                    let (open, close) = (format!("{o} "), format!(" {c}"));
                    out.push(format!("{}{}{}{}{}", &l[..at], open, body, close, tail));
                    changes.push(vec![(at, 0, open.len(), true), (at + body.len(), 0, close.len(), false)]);
                }
            }
        }
    }
    let new_block = out.join("\n");
    if new_block == block {
        return None;
    }
    // 选区里的一个位置(原文字节偏移)改完之后在哪
    let map = |off: usize| -> usize {
        if off < first {
            return off;
        }
        if off > last_end {
            return off + new_block.len() - block.len();
        }
        let mut line_old = first;
        let mut shift: isize = 0;
        for (i, l) in lines.iter().enumerate() {
            let line_end = line_old + l.len();
            if off <= line_end {
                let col = off - line_old;
                let mut d: isize = 0;
                for &(at, old, new, push) in &changes[i] {
                    if col > at {
                        // 落在被删的那段里:挪到删除处
                        let gone = old.min(col - at);
                        d += new as isize - gone as isize;
                    } else if col == at && push {
                        // 光标正好在注释插入处(缩进后、正文前):跟着往后挪,停在注释后面
                        d += new as isize;
                    }
                }
                return (off as isize + shift + d) as usize;
            }
            for &(_, old, new, _) in &changes[i] {
                shift += new as isize - old as isize;
            }
            line_old = line_end + 1;
        }
        off
    };
    let new_sel = map(sel.start)..map(sel.end);
    Some(Edit { range: first..last_end, text: new_block, sel: new_sel })
}

fn line_start(text: &str, off: usize) -> usize {
    text[..off].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(text: &str, off: usize) -> usize {
    text[off..].find('\n').map_or(text.len(), |i| off + i)
}

/// 「词」里的字:字母数字、下划线、`$`(JS)。中文按字母算(`is_alphanumeric`)。
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// ⌘D 没选中东西时:光标处(或紧挨在左边)的词。不在词上返回 None。
pub(crate) fn word_range_at(text: &str, offset: usize) -> Option<Range<usize>> {
    let mut off = offset.min(text.len());
    while !text.is_char_boundary(off) {
        off -= 1;
    }
    let start = text[..off].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(off, |(i, _)| i);
    let end = text[off..].char_indices().find(|(_, c)| !is_word(*c)).map_or(text.len(), |(i, _)| off + i);
    (start < end).then_some(start..end)
}

/// `needle` 在 `text` 里出现的所有位置(不重叠)。`whole_word`:两边不能紧挨着词里的字
/// (⌘D 从光标处的词开始时这样找,`foo` 不会选中 `foobar` 里的那段;从手动选中的一段开始时不限)。
pub(crate) fn find_all(text: &str, needle: &str, whole_word: bool) -> Vec<Range<usize>> {
    if needle.is_empty() {
        return vec![];
    }
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find(needle) {
        let (s, e) = (from + i, from + i + needle.len());
        let ok = !whole_word
            || (text[..s].chars().next_back().is_none_or(|c| !is_word(c)) && text[e..].chars().next().is_none_or(|c| !is_word(c)));
        if ok {
            out.push(s..e);
            from = e;
        } else {
            from = s + text[s..].chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

/// ⌘D 再按一次:已经选了 `taken` 里这些,下一个要加的是哪处 —— 从最后加的那处往后找,到底了绕回开头,
/// 已经选了的跳过。都选了返回 None。
pub(crate) fn next_occurrence(all: &[Range<usize>], taken: &[Range<usize>]) -> Option<Range<usize>> {
    let last = taken.last()?;
    let free = |r: &&Range<usize>| !taken.contains(r);
    all.iter().filter(|r| r.start >= last.end).find(free).or_else(|| all.iter().find(free)).cloned()
}

/// `42`、`42:5`、`42,5`(行、列都从 1 起)。列可省;不是这种格式返回 None。
pub(crate) fn parse_line_col(s: &str) -> Option<(usize, Option<usize>)> {
    let s = s.trim();
    let (l, c) = match s.split_once([':', ',']) {
        Some((l, c)) => (l, Some(c)),
        None => (s, None),
    };
    let line: usize = l.trim().parse().ok().filter(|n| *n > 0)?;
    let col = match c {
        Some(c) if c.trim().is_empty() => None,
        Some(c) => Some(c.trim().parse::<usize>().ok().filter(|n| *n > 0)?),
        None => None,
    };
    Some((line, col))
}

/// ⌘P 里的 `foo.rs:42`、`foo.rs:42:5`:拆成要找的文件和位置(行、列从 1 起)。后面没跟数字就原样返回。
pub(crate) fn split_file_line(q: &str) -> (&str, Option<(usize, Option<usize>)>) {
    let q = q.trim();
    // 从后往前:最多两段纯数字
    let mut cut = q.len();
    let mut nums = 0;
    let mut rest = q;
    while nums < 2 {
        match rest.rsplit_once(':') {
            Some((head, tail)) if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) => {
                cut = head.len();
                rest = head;
                nums += 1;
            }
            _ => break,
        }
    }
    if nums == 0 || cut == 0 {
        return (q, None);
    }
    match parse_line_col(&q[cut + 1..]) {
        Some(at) => (&q[..cut], Some(at)),
        None => (q, None),
    }
}

/// 最近打开的文件最多记这么多个(每个 worktree 一份)
pub(crate) const MRU_MAX: usize = 30;

/// 记一次「打开了 `rel`」:挪到最前,超出的去掉。
pub(crate) fn mru_touch(list: &mut Vec<String>, rel: &str) {
    if list.first().map(String::as_str) == Some(rel) {
        return;
    }
    list.retain(|p| p != rel);
    list.insert(0, rel.to_string());
    list.truncate(MRU_MAX);
}

/// ⌘P 没输入时的顺序:最近打开的(还在清单里的)排最前,其余照原来的顺序。
pub(crate) fn mru_first<'a>(paths: &[&'a str], mru: &[String]) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = mru.iter().filter_map(|m| paths.iter().find(|p| **p == m.as_str()).copied()).collect();
    out.extend(paths.iter().copied().filter(|p| !mru.iter().any(|m| m == p)));
    out
}

/// 面包屑里算「容器」的定义种类(字段、枚举成员、常量不算:光标停在它们后面不该显示成「在它里面」)。
fn is_container(kind: &str) -> bool {
    matches!(kind, "function" | "method" | "struct" | "enum" | "union" | "trait" | "module" | "class" | "interface" | "type" | "macro")
}

/// 光标在第 `line` 行(0 起)时,它外面套着的定义,从外到内。
pub(crate) fn enclosing_defs(defs: &[Def], line: u32) -> Vec<&Def> {
    let mut v: Vec<&Def> = defs.iter().filter(|d| is_container(d.kind) && d.line <= line && line <= d.end_line).collect();
    v.sort_by_key(|d| (d.line, std::cmp::Reverse(d.end_line)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, e: &Edit) -> String {
        format!("{}{}{}", &text[..e.range.start], e.text, &text[e.range.end..])
    }

    #[test]
    fn 注释_加上与去掉() {
        let s = CommentStyle::Line("//");
        let t = "fn a() {\n    let x = 1;\n\n    let y = 2;\n}\n";
        // 选中中间三行(含空行):按最浅缩进对齐加,空行不动
        let a = t.find("    let x").unwrap();
        let b = t.find("    let y").unwrap() + 5;
        let e = toggle_comment(t, a..b, s).unwrap();
        let after = apply(t, &e);
        assert_eq!(after, "fn a() {\n    // let x = 1;\n\n    // let y = 2;\n}\n");
        // 再按一次还原(同一段)
        let e2 = toggle_comment(&after, e.sel.clone(), s).unwrap();
        assert_eq!(apply(&after, &e2), t);
    }

    #[test]
    fn 注释_有一行没注释就全部加() {
        let s = CommentStyle::Line("#");
        let t = "# a\nb\n";
        let e = toggle_comment(t, 0..t.len() - 1, s).unwrap();
        assert_eq!(apply(t, &e), "# # a\n# b\n");
    }

    #[test]
    fn 注释_去掉时不要求后面有空格() {
        let s = CommentStyle::Line("//");
        let t = "  //x\n  // y\n";
        let e = toggle_comment(t, 0..t.len(), s).unwrap();
        assert_eq!(apply(t, &e), "  x\n  y\n");
    }

    #[test]
    fn 注释_选到下一行行首时那一行不算() {
        let s = CommentStyle::Line("//");
        let t = "a\nb\nc\n";
        let e = toggle_comment(t, 0..4, s).unwrap();
        assert_eq!(apply(t, &e), "// a\n// b\nc\n");
    }

    #[test]
    fn 注释_光标跟着挪() {
        let s = CommentStyle::Line("//");
        let t = "    foo();\n";
        let at = t.find("foo").unwrap() + 1; // fo|o
        let e = toggle_comment(t, at..at, s).unwrap();
        let after = apply(t, &e);
        assert_eq!(after, "    // foo();\n");
        assert_eq!(&after[e.sel.start..], "oo();\n");
        // 去掉后光标回到原处
        let e2 = toggle_comment(&after, e.sel.clone(), s).unwrap();
        assert_eq!(e2.sel, at..at);
    }

    #[test]
    fn 注释_块注释每行包一对() {
        let s = CommentStyle::Block("<!--", "-->");
        let t = "a\n  b\n";
        let e = toggle_comment(t, 0..t.len(), s).unwrap();
        let after = apply(t, &e);
        assert_eq!(after, "<!-- a -->\n  <!-- b -->\n");
        let e2 = toggle_comment(&after, 0..after.len(), s).unwrap();
        assert_eq!(apply(&after, &e2), t);
    }

    #[test]
    fn 注释_空行也能加() {
        let s = CommentStyle::Line("//");
        let e = toggle_comment("", 0..0, s).unwrap();
        assert_eq!(e.text, "// ");
        assert_eq!(e.sel, 3..3);
    }

    #[test]
    fn 语言的注释写法() {
        assert_eq!(comment_style("rust"), Some(CommentStyle::Line("//")));
        assert_eq!(comment_style("python"), Some(CommentStyle::Line("#")));
        assert_eq!(comment_style("sql"), Some(CommentStyle::Line("--")));
        assert_eq!(comment_style("json"), None);
        assert_eq!(comment_style("text"), None);
    }

    #[test]
    fn 光标处的词() {
        let t = "let foo_bar = baz;";
        let at = t.find("bar").unwrap();
        assert_eq!(&t[word_range_at(t, at).unwrap()], "foo_bar");
        // 紧挨在词尾也算
        let end = t.find(" =").unwrap();
        assert_eq!(&t[word_range_at(t, end).unwrap()], "foo_bar");
        assert_eq!(word_range_at(t, t.find('=').unwrap() + 1), None);
        let z = "变量名 = 1";
        assert_eq!(&z[word_range_at(z, 3).unwrap()], "变量名");
    }

    #[test]
    fn 整词匹配_词边界() {
        let t = "foo foobar barfoo foo_x (foo) foo";
        let all = find_all(t, "foo", true);
        let starts: Vec<&str> = all.iter().map(|r| &t[r.start..]).collect();
        assert_eq!(all.len(), 3, "{starts:?}");
        assert!(all.iter().all(|r| &t[r.clone()] == "foo"));
        // 不限整词:子串都算
        assert_eq!(find_all(t, "foo", false).len(), 6);
        assert_eq!(find_all("aaaa", "aa", false), vec![0..2, 2..4]);
        // 中文也算词里的字:紧挨着中文的不算整词
        assert_eq!(find_all("中foo中 foo", "foo", true), vec![10..13]);
    }

    #[test]
    fn 下一处_往后找到底绕回() {
        let all = vec![0..3, 10..13, 20..23];
        assert_eq!(next_occurrence(&all, &[10..13]), Some(20..23));
        assert_eq!(next_occurrence(&all, &[10..13, 20..23]), Some(0..3));
        assert_eq!(next_occurrence(&all, &[10..13, 20..23, 0..3]), None);
    }

    #[test]
    fn 行列解析() {
        assert_eq!(parse_line_col("42"), Some((42, None)));
        assert_eq!(parse_line_col(" 42:5 "), Some((42, Some(5))));
        assert_eq!(parse_line_col("42,5"), Some((42, Some(5))));
        assert_eq!(parse_line_col("42:"), Some((42, None)));
        assert_eq!(parse_line_col("0"), None);
        assert_eq!(parse_line_col("x"), None);
        assert_eq!(parse_line_col(""), None);
    }

    #[test]
    fn 文件加行号() {
        assert_eq!(split_file_line("foo.rs:42"), ("foo.rs", Some((42, None))));
        assert_eq!(split_file_line("src/foo.rs:42:5"), ("src/foo.rs", Some((42, Some(5)))));
        assert_eq!(split_file_line("foo.rs"), ("foo.rs", None));
        assert_eq!(split_file_line("foo.rs:"), ("foo.rs:", None));
        assert_eq!(split_file_line("foo:bar"), ("foo:bar", None));
        // 只有数字不当成文件名 + 行
        assert_eq!(split_file_line(":42"), (":42", None));
    }

    #[test]
    fn 最近打开的排最前() {
        let mut mru = vec![];
        mru_touch(&mut mru, "a.rs");
        mru_touch(&mut mru, "b.rs");
        mru_touch(&mut mru, "a.rs");
        assert_eq!(mru, vec!["a.rs".to_string(), "b.rs".to_string()]);
        let paths = ["x.rs", "b.rs", "y.rs", "a.rs"];
        // 已经不在清单里的(删掉了)不出现
        mru_touch(&mut mru, "gone.rs");
        assert_eq!(mru_first(&paths, &mru), vec!["a.rs", "b.rs", "x.rs", "y.rs"]);
        for _ in 0..40 {
            let n = mru.len();
            mru_touch(&mut mru, &format!("f{n}.rs"));
        }
        assert_eq!(mru.len(), MRU_MAX);
    }

    #[test]
    fn 光标外面套着的定义() {
        let d = |name: &str, kind: &'static str, line: u32, end_line: u32| Def {
            name: name.into(),
            path: "a.rs".into(),
            line,
            col: 0,
            end_line,
            kind,
            snippet: String::new(),
        };
        let defs = vec![d("m", "module", 0, 50), d("f", "function", 10, 20), d("C", "constant", 5, 5), d("g", "function", 30, 40)];
        let names = |line| enclosing_defs(&defs, line).iter().map(|d| d.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(15), vec!["m", "f"]);
        assert_eq!(names(5), vec!["m"]);
        assert_eq!(names(60), Vec::<String>::new());
    }

    #[test]
    fn 注释写法_按文件名兜底() {
        let l = |s| Some(CommentStyle::Line(s));
        assert_eq!(comment_style_for(".dev.vars.example", "A=1\n"), l("#"));
        assert_eq!(comment_style_for("worker/.env.local", ""), l("#"));
        assert_eq!(comment_style_for(".gitignore", ""), l("#"));
        assert_eq!(comment_style_for("app.ini", ""), l("#"));
        assert_eq!(comment_style_for("config.toml.example", ""), l("#"));
        assert_eq!(comment_style_for("a.rs.orig", ""), l("//"));
        assert_eq!(comment_style_for("tsconfig.jsonc", ""), l("//"));
        assert_eq!(comment_style_for("App.vue", ""), Some(CommentStyle::Block("<!--", "-->")));
        assert_eq!(comment_style_for("package.json", ""), None);
        assert_eq!(comment_style_for("notes.txt", "# 标题\n"), None);
        // 不认识的:看已有注释
        assert_eq!(comment_style_for("weird.xyz", "// a\nb\n"), l("//"));
        assert_eq!(comment_style_for("weird.xyz", "# a\nb\n"), l("#"));
        assert_eq!(comment_style_for("weird.xyz", "plain\n"), None);
    }

    #[test]
    fn 行操作_移动复制删除选行() {
        let t = "a\nbb\nccc";
        // ⌥↓:光标在 a 上
        let e = move_lines(t, 0..0, false).unwrap();
        assert_eq!(apply(t, &e), "bb\na\nccc");
        assert_eq!(e.sel, 3..3);
        // ⌥↑:光标在 ccc 中间,和 bb 对调
        let e = move_lines(t, 6..6, true).unwrap();
        assert_eq!(apply(t, &e), "a\nccc\nbb");
        assert_eq!(e.sel, 3..3);
        // 到头了
        assert!(move_lines(t, 0..0, true).is_none());
        assert!(move_lines(t, 7..7, false).is_none());
        assert_eq!(t.len(), 8);
        // 选两行往下挪(选区结束在下一行行首,那一行不算)
        let t2 = "1\n2\n3\n4";
        let e = move_lines(t2, 0..4, false).unwrap();
        assert_eq!(apply(t2, &e), "3\n1\n2\n4");
        assert_eq!(e.sel, 2..6);
        // ⇧⌥↓ / ⇧⌥↑
        let e = copy_lines(t, 2..4, false);
        assert_eq!(apply(t, &e), "a\nbb\nbb\nccc");
        assert_eq!(e.sel, 5..7);
        let e = copy_lines(t, 2..4, true);
        assert_eq!(apply(t, &e), "a\nbb\nbb\nccc");
        assert_eq!(e.sel, 2..4);
        // ⌘⇧K:中间一行,光标落到下一行同一列
        let e = delete_lines(t, 3..3);
        assert_eq!(apply(t, &e), "a\nccc");
        assert_eq!(e.sel, 3..3);
        // 最后一行:连前面的换行删,光标去上一行
        let e = delete_lines(t, 7..7);
        assert_eq!(apply(t, &e), "a\nbb");
        assert_eq!(e.sel, 4..4);
        // 只有一行
        let e = delete_lines("中文", 3..3);
        assert_eq!(apply("中文", &e), "");
        // 中文列号落在字中间时退到字边界
        let t3 = "abcd\n中文";
        let e = delete_lines(t3, 2..2);
        assert_eq!(e.sel, 0..0);
        // ⌘L
        assert_eq!(select_line(t, 3..3), 2..5);
        assert_eq!(select_line(t, 2..5), 2..8);
        assert_eq!(select_line(t, 2..8), 2..8);
    }


    #[test]
    fn 插入新行_块注释_折叠目标() {
        let t = "fn a() {\n    let x = 1;\n}";
        // 光标在第二行中间:⌘↩ 在下面插入带缩进的空行
        let e = insert_line(t, 15..15, false);
        assert_eq!(apply(t, &e), "fn a() {\n    let x = 1;\n    \n}");
        assert_eq!(e.sel, 28..28);
        let e = insert_line(t, 15..15, true);
        assert_eq!(apply(t, &e), "fn a() {\n    \n    let x = 1;\n}");
        assert_eq!(e.sel, 13..13);
        // 块注释:包上、去掉(选中整段注释)、去掉(选区在注释里面)、空选区
        let t = "let x = 1;";
        let e = toggle_block_comment(t, 8..9, "/*", "*/");
        let w = apply(t, &e);
        assert_eq!(w, "let x = /* 1 */;");
        assert_eq!(&w[e.sel.clone()], "1");
        let e2 = toggle_block_comment(&w, 8..15, "/*", "*/");
        assert_eq!(apply(&w, &e2), t);
        let e3 = toggle_block_comment(&w, 11..12, "/*", "*/");
        assert_eq!(apply(&w, &e3), t);
        assert_eq!(e3.sel, 8..9);
        let e4 = toggle_block_comment(t, 3..3, "/*", "*/");
        assert_eq!(apply(t, &e4), "let/*  */ x = 1;");
        assert_eq!(e4.sel, 6..6);
        assert_eq!(block_comment_for("a.rs"), Some(("/*", "*/")));
        assert_eq!(block_comment_for("App.vue"), Some(("<!--", "-->")));
        assert_eq!(block_comment_for("a.py"), None);
        // 折叠:最里面没折的;已折的跳过往外找;展开找最里面已折的
        let c = [(0, 20), (2, 8), (4, 6)];
        assert_eq!(fold_target(&c, &[], 5), Some(4));
        assert_eq!(fold_target(&c, &[(4, 6)], 4), Some(2));
        assert_eq!(fold_target(&c, &[], 10), Some(0));
        assert_eq!(fold_target(&c, &[], 30), None);
        assert_eq!(unfold_target(&[(0, 20), (2, 8)], 2), Some(2));
        assert_eq!(unfold_target(&[(0, 20)], 2), Some(0));
        assert_eq!(unfold_target(&[], 2), None);
    }

}
