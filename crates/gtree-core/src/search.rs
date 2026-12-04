//! 跨文件内容搜索(编辑器里的 Cmd+Shift+F)。
//!
//! 走 `git grep` 而不是自己遍历目录,也不依赖用户装了 ripgrep:
//!   - 仓库里必然有 git,零额外依赖;
//!   - 天然只搜「git 认识的文件」——`.gitignore` 自动生效,不用手工维护
//!     `node_modules` / `target` 黑名单,与文件树(`filetree`)看到的是同一批东西;
//!   - 二进制文件 git 自己就会跳过。

use anyhow::Result;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

/// 一条命中。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// 相对仓库根的路径
    pub path: String,
    /// 1 起的行号
    pub line: usize,
    /// 给界面显示的那一段:去掉了行首缩进;长行截成以第一处命中为中心的窗口,两头加「…」
    pub text: String,
    /// `text` 里每一处命中的字节区间,用于高亮
    pub ranges: Vec<(usize, usize)>,
}

/// 搜索选项。默认 = 编辑器搜索框的默认:不分大小写、不限全词、所有文件。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchOpts {
    /// 区分大小写
    pub case_sensitive: bool,
    /// 全词匹配(前后不能紧挨字母、数字、下划线)
    pub whole_word: bool,
    /// 按正则搜(`git grep -P`,git 没带 PCRE 时退回 `-E`);关着时按字面量(`-F`)
    pub regex: bool,
    /// 文件范围,空格或逗号隔开:`*.rs`、`src`、`!tests`(`!` 开头是排除)。见 [`pathspecs`]
    pub files: String,
    /// 只搜这些文件(「只搜改动过的」);None = 不限
    pub only: Option<HashSet<String>>,
}

/// 一次搜索的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResult {
    /// 最多 [`MAX_HITS`] 条,按文件聚在一起(git grep 本来就按路径顺序输出)
    pub hits: Vec<SearchHit>,
    /// 实际命中了多少行;数到 [`MAX_COUNT`] 就不数了
    pub total: usize,
}

impl SearchResult {
    /// 命中太多、只列出了一部分
    pub fn truncated(&self) -> bool {
        self.total > self.hits.len()
    }
}

/// 给界面的那段文字最多多少字节。压缩过的 js/css 能有几百 KB 一行,
/// 整行塞进渲染树会把界面拖死。
const MAX_LINE: usize = 300;

/// 命中离行首超过这么多「格」(中文算两格)才把开头截掉 —— 一行大约放得下 90 格,
/// 命中在这之内就整行从头显示,不必截
const SHIFT_AFTER: usize = 60;
/// 截掉开头时,命中前面留多少格的上下文
const LEAD: usize = 24;

/// 显示宽度(格):ASCII 一格,其余(中文等)两格。
fn cells(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// 最多列出多少条。够翻就行 —— 真要几千条命中,该做的是把查询写得更准。
pub const MAX_HITS: usize = 500;

/// 总数最多数到多少。再多就停掉 git grep,别为了一个数字把整个大仓库扫完。
pub const MAX_COUNT: usize = 10_000;

/// 正则写错了(git grep 拒绝了这个模式)。界面拿它在搜索框下面提示一句,不清空上一次的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadPattern(pub String);

impl std::fmt::Display for BadPattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for BadPattern {}

/// 系统的 git 没编进 PCRE(`-P` 报「USE_LIBPCRE」)—— 记下来,之后都用 `-E`。
static NO_PCRE: AtomicBool = AtomicBool::new(false);

/// 拼 `git grep` 的参数。`pcre`:正则模式下用 `-P`(Perl 风格,`\d` `\w` 环视都能用),否则 `-E`。
pub fn grep_args(query: &str, opts: &SearchOpts, pcre: bool) -> Vec<String> {
    let mode = match (opts.regex, pcre) {
        (false, _) => "-F", // 字面量
        (true, true) => "-P",
        (true, false) => "-E",
    };
    let mut args: Vec<String> = [
        "-c",
        "core.quotePath=false",
        "grep",
        "--no-color",
        "-I", // 跳过二进制
        "-n", // 行号
        "-z", // 路径、行号后面用 \0 分隔:路径里有冒号、中文都不会拆错
        mode,
        "--untracked", // 新建还没 add 的文件也要能搜到
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if !opts.case_sensitive {
        args.push("-i".into());
    }
    if opts.whole_word {
        args.push("-w".into());
    }
    args.push("-e".into());
    args.push(query.into());
    let specs = pathspecs(&opts.files);
    if !specs.is_empty() {
        args.push("--".into());
        args.extend(specs);
    }
    args
}

/// git grep 的报错里认出「模式写错了」,取出给人看的那半句。
/// git 的格式是 `fatal: -e option, 'foo(': missing closing parenthesis`(-P)/
/// `…: parentheses not balanced`(-E)。
pub fn bad_pattern(stderr: &str) -> Option<String> {
    let line = stderr.lines().find(|l| l.starts_with("fatal: -e option"))?;
    let rest = line.trim_start_matches("fatal: -e option").trim_start_matches([',', ':', ' ']);
    // 去掉开头重复的那段模式('foo(': ),只留原因
    let reason = match rest.strip_prefix('\'') {
        Some(r) => r.split_once("': ").map(|(_, why)| why).unwrap_or(rest),
        None => rest,
    };
    Some(reason.trim().to_string())
}

/// 在 `workdir` 里搜 `query`。
///
/// 默认按**字面量**处理(`-F`)—— 搜 `foo(bar)` 或 `a.b` 时不该被当成正则解释,
/// 那是搜索框最常见的挫败来源;`opts.regex` 打开才按正则搜。
/// 正则写错时返回的错误是 [`BadPattern`](`err.downcast_ref::<BadPattern>()`)。
pub fn search(workdir: &Path, query: &str, opts: &SearchOpts) -> Result<SearchResult> {
    if query.trim().is_empty() {
        return Ok(SearchResult::default());
    }
    if opts.regex && !NO_PCRE.load(Ordering::Relaxed) {
        match search_with(workdir, query, opts, true) {
            Err(e) if e.to_string().contains("PCRE") || e.to_string().contains("Perl-compatible") => {
                tracing::info!("git 没带 PCRE,正则搜索改用 -E");
                NO_PCRE.store(true, Ordering::Relaxed);
            }
            r => return r,
        }
    }
    search_with(workdir, query, opts, false)
}

fn search_with(workdir: &Path, query: &str, opts: &SearchOpts, pcre: bool) -> Result<SearchResult> {
    let args = grep_args(query, opts, pcre);
    // 正则模式下高亮用 Rust 的 regex 再找一遍区间;它不支持环视 / 反向引用,编不过就只列行、不高亮
    let re = opts.regex.then(|| highlight_regex(query, opts)).flatten();

    let mut child = Command::new("git")
        .args(&args)
        .current_dir(workdir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout = BufReader::new(child.stdout.take().expect("piped"));

    // 边读边解析:命中几十万行时不必等 git 跑完、也不把全部输出攒在内存里
    let mut result = SearchResult::default();
    let mut buf = Vec::new();
    let mut stopped = false;
    loop {
        buf.clear();
        if stdout.read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        let Some((path, line, text)) = split_record(&buf) else { continue };
        if opts.only.as_ref().is_some_and(|only| !only.contains(path.as_str())) {
            continue;
        }
        result.total += 1;
        if result.hits.len() < MAX_HITS {
            let ranges = match &re {
                Some(re) => regex_ranges(&text, re, opts.whole_word),
                None if opts.regex => vec![],
                None => match_ranges(&text, query, opts),
            };
            let (text, ranges) = window(&text, ranges);
            result.hits.push(SearchHit { path, line, text, ranges });
        }
        if result.total >= MAX_COUNT {
            stopped = true;
            let _ = child.kill();
            break;
        }
    }
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    let status = child.wait()?;
    // git grep 没有命中时退出码为 1,这不是错误;被我们停掉的也不算
    if !stopped && !status.success() && status.code() != Some(1) {
        if opts.regex {
            if let Some(why) = bad_pattern(&err) {
                return Err(BadPattern(why).into());
            }
        }
        anyhow::bail!("git grep: {}", err.trim());
    }
    Ok(result)
}

/// 用户写的文件范围 → git pathspec。
/// - 空格或逗号隔开,`!` 开头是排除;
/// - 带通配符的原样用(git 的 `*` 能跨目录,`*.rs` 就是所有 .rs);
/// - 不带通配符的是「路径里含这段」(`tests` 排除所有 tests 目录,和 VS Code 的「包含 / 排除」一个意思)。
pub fn pathspecs(files: &str) -> Vec<String> {
    files
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
        .filter_map(|t| {
            let (exclude, t) = match t.strip_prefix('!') {
                Some(rest) => (true, rest),
                None => (false, t),
            };
            if t.is_empty() {
                return None;
            }
            let t = t.trim_start_matches("./");
            let pat = if t.contains(['*', '?', '[']) { t.to_string() } else { format!("*{t}*") };
            Some(if exclude { format!(":(exclude){pat}") } else { pat })
        })
        .collect()
}

/// 拆一条 `-z` 输出:`path\0line\0text\n`。
fn split_record(buf: &[u8]) -> Option<(String, usize, String)> {
    let buf = buf.strip_suffix(b"\n").unwrap_or(buf);
    let mut parts = buf.splitn(3, |&b| b == 0);
    let path = String::from_utf8_lossy(parts.next()?).into_owned();
    let line = std::str::from_utf8(parts.next()?).ok()?.parse().ok()?;
    let text = String::from_utf8_lossy(parts.next()?);
    Some((path, line, text.trim_end_matches('\r').to_string()))
}

/// `text` 里每一处命中的字节区间。规则与 git grep 一致:`-i` 只忽略 ASCII 大小写,
/// `-w` 要求前后不是「字母、数字、下划线」。
fn match_ranges(text: &str, query: &str, opts: &SearchOpts) -> Vec<(usize, usize)> {
    let (t, q) = (text.as_bytes(), query.as_bytes());
    if q.is_empty() || q.len() > t.len() {
        return vec![];
    }
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut out = Vec::new();
    let mut i = 0;
    while i + q.len() <= t.len() {
        let hay = &t[i..i + q.len()];
        let hit = if opts.case_sensitive { hay == q } else { hay.eq_ignore_ascii_case(q) };
        let bounded = !opts.whole_word
            || ((i == 0 || !word(t[i - 1])) && (i + q.len() == t.len() || !word(t[i + q.len()])));
        if hit && bounded && text.is_char_boundary(i) && text.is_char_boundary(i + q.len()) {
            out.push((i, i + q.len()));
            i += q.len();
        } else {
            i += 1;
        }
    }
    out
}

/// 正则模式下用来标高亮区间的 Rust 正则(大小写规则跟着选项走)。编不过(环视、反向引用这类
/// PCRE 才有的写法)返回 None。
fn highlight_regex(query: &str, opts: &SearchOpts) -> Option<regex::Regex> {
    regex::RegexBuilder::new(query).case_insensitive(!opts.case_sensitive).build().ok()
}

/// 正则在 `text` 里的每一处命中(跳过空匹配);`whole_word` 时两头不能紧挨「字母、数字、下划线」。
fn regex_ranges(text: &str, re: &regex::Regex, whole_word: bool) -> Vec<(usize, usize)> {
    let t = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    re.find_iter(text)
        .filter(|m| !m.is_empty())
        .filter(|m| {
            !whole_word
                || ((m.start() == 0 || !word(t[m.start() - 1])) && (m.end() == t.len() || !word(t[m.end()])))
        })
        .map(|m| (m.start(), m.end()))
        .collect()
}

/// 截出给界面显示的那段:去掉行首缩进;第一处命中离行首太远时从它前面一点开始,
/// 总长超过 [`MAX_LINE`] 截掉尾巴 —— 保证命中的词一定在显示出来的那段里。
/// 区间跟着平移,落在外面的丢掉。
fn window(text: &str, ranges: Vec<(usize, usize)>) -> (String, Vec<(usize, usize)>) {
    let floor = |mut i: usize| {
        while !text.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let indent = text.len() - text.trim_start().len();
    let mut start = indent;
    let mut prefix = "";
    if let Some(&(first, _)) = ranges.first() {
        if cells(&text[indent..first]) > SHIFT_AFTER {
            // 从命中往前数 LEAD 格
            let mut w = 0;
            start = first;
            for (i, c) in text[indent..first].char_indices().rev() {
                w += if c.is_ascii() { 1 } else { 2 };
                if w > LEAD {
                    break;
                }
                start = indent + i;
            }
            prefix = "…";
        }
    }
    let mut end = text.len();
    let mut suffix = "";
    if end - start > MAX_LINE {
        end = floor(start + MAX_LINE);
        suffix = "…";
    }
    let shift = prefix.len() as isize - start as isize;
    let ranges = ranges
        .into_iter()
        .filter(|&(s, e)| s >= start && e <= end)
        .map(|(s, e)| ((s as isize + shift) as usize, (e as isize + shift) as usize))
        .collect();
    (format!("{prefix}{}{suffix}", &text[start..end]), ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> SearchOpts {
        SearchOpts::default()
    }

    #[test]
    fn 拆_z_输出_路径里有冒号和中文也对() {
        let (p, l, t) = split_record("weird:name 中文.ts\x0012\x00a: b\n".as_bytes()).unwrap();
        assert_eq!((p.as_str(), l, t.as_str()), ("weird:name 中文.ts", 12, "a: b"));
    }

    #[test]
    fn 找出一行里的每一处命中() {
        assert_eq!(match_ranges("Foo foo FOO", "foo", &opts()), vec![(0, 3), (4, 7), (8, 11)]);
        let cs = SearchOpts { case_sensitive: true, ..opts() };
        assert_eq!(match_ranges("Foo foo FOO", "foo", &cs), vec![(4, 7)]);
        let w = SearchOpts { whole_word: true, ..opts() };
        assert_eq!(match_ranges("foo foobar _foo foo.", "foo", &w), vec![(0, 3), (16, 19)]);
        assert_eq!(match_ranges("说中文中文", "中文", &opts()), vec![(3, 9), (9, 15)]);
    }

    #[test]
    fn 去掉缩进_区间跟着平移() {
        let text = "    let x = foo();";
        let (t, r) = window(text, match_ranges(text, "foo", &opts()));
        assert_eq!(t, "let x = foo();");
        assert_eq!(&t[r[0].0..r[0].1], "foo");
    }

    #[test]
    fn 命中在一行能放下的范围内就不截开头() {
        let text = "// hook 脚本 → claude → zsh → login → iTerm2";
        let (t, _) = window(text, match_ranges(text, "iterm2", &opts()));
        assert_eq!(t, text);
    }

    #[test]
    fn 长行里命中靠后时窗口挪到命中附近() {
        let text = format!("{}needle{}", "中".repeat(200), "x".repeat(1000));
        let (t, r) = window(&text, match_ranges(&text, "needle", &opts()));
        assert!(t.starts_with('…') && t.ends_with('…'));
        assert!(t.len() <= MAX_LINE + 6);
        assert_eq!(&t[r[0].0..r[0].1], "needle", "命中的词一定在显示的那段里");
    }

    #[test]
    fn 参数拼装_字面量_正则_PCRE() {
        let has = |a: &[String], x: &str| a.iter().any(|s| s == x);
        let a = grep_args("a.b", &opts(), true);
        assert!(has(&a, "-F") && !has(&a, "-P") && !has(&a, "-E") && has(&a, "-i"));
        let re = SearchOpts { regex: true, case_sensitive: true, whole_word: true, files: "*.rs".into(), ..opts() };
        let a = grep_args("fo+", &re, true);
        assert!(has(&a, "-P") && !has(&a, "-F") && !has(&a, "-i") && has(&a, "-w"));
        let a = grep_args("fo+", &re, false);
        assert!(has(&a, "-E") && !has(&a, "-P"));
        // 模式紧跟在 -e 后面,路径范围在 -- 之后
        let e = a.iter().position(|s| s == "-e").unwrap();
        assert_eq!(a[e + 1], "fo+");
        assert_eq!(&a[a.len() - 2..], ["--", "*.rs"]);
    }

    #[test]
    fn 认出正则写错的报错() {
        assert_eq!(
            bad_pattern("fatal: -e option, 'foo(': missing closing parenthesis\n").as_deref(),
            Some("missing closing parenthesis")
        );
        assert_eq!(
            bad_pattern("fatal: -e option, '[a': brackets ([ ]) not balanced").as_deref(),
            Some("brackets ([ ]) not balanced")
        );
        assert_eq!(bad_pattern("fatal: not a git repository"), None);
    }

    #[test]
    fn 正则命中区间() {
        let re = highlight_regex(r"fo+\d", &opts()).unwrap();
        assert_eq!(regex_ranges("x FOO1 fo2 foo", &re, false), vec![(2, 6), (7, 10)]);
        assert_eq!(regex_ranges("afo1 fo2_ fo3", &re, true), vec![(10, 13)]);
        // 空匹配不算
        let re = highlight_regex("x*", &opts()).unwrap();
        assert_eq!(regex_ranges("abx", &re, false), vec![(2, 3)]);
        // PCRE 才有的环视:Rust 编不过,只是不高亮
        assert!(highlight_regex(r"(?<=fn )foo", &opts()).is_none());
    }

    #[test]
    fn 文件范围翻译成_pathspec() {
        assert_eq!(pathspecs("*.rs, !tests  src/"), vec!["*.rs", ":(exclude)*tests*", "*src/*"]);
        assert!(pathspecs("  ! ,").is_empty());
    }

    /// 真跑一次 git grep:中文路径(git 默认会转义成 "\344\270\255…")、文件范围、只搜某些文件。
    #[test]
    fn 真实仓库里搜() {
        let dir = std::env::temp_dir().join(format!("gtree-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        let git = |args: &[&str]| {
            assert!(Command::new("git").args(args).current_dir(&dir).output().unwrap().status.success());
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("中文 a.md"), "hello world\nHello again\n").unwrap();
        std::fs::write(dir.join("b.rs"), "fn hello() {}\n").unwrap();
        std::fs::write(dir.join("tests/c.rs"), "hello\n").unwrap();

        let r = search(&dir, "hello", &opts()).unwrap();
        assert_eq!(r.total, 4);
        assert!(r.hits.iter().any(|h| h.path == "中文 a.md" && h.line == 2), "{:?}", r.hits);

        let cs = SearchOpts { case_sensitive: true, ..opts() };
        assert_eq!(search(&dir, "hello", &cs).unwrap().total, 3);

        let rs = SearchOpts { files: "*.rs !tests".into(), ..opts() };
        let r = search(&dir, "hello", &rs).unwrap();
        assert_eq!(r.hits.iter().map(|h| h.path.as_str()).collect::<Vec<_>>(), vec!["b.rs"]);

        let only = SearchOpts { only: Some(["tests/c.rs".to_string()].into()), ..opts() };
        assert_eq!(search(&dir, "hello", &only).unwrap().total, 1);

        // 正则:`h.llo` 当正则命中 4 行,当字面量一行都没有;高亮按正则的命中范围
        let re = SearchOpts { regex: true, ..opts() };
        let r = search(&dir, "h.l+o", &re).unwrap();
        assert_eq!(r.total, 4);
        let h = r.hits.iter().find(|h| h.path == "b.rs").unwrap();
        assert_eq!(&h.text[h.ranges[0].0..h.ranges[0].1], "hello");
        assert_eq!(search(&dir, "h.l+o", &opts()).unwrap().total, 0);
        // 写错的正则:BadPattern,不是一般的失败
        let e = search(&dir, "hel(", &re).unwrap_err();
        assert!(e.downcast_ref::<BadPattern>().is_some(), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
