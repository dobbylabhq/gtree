//! 代码跳转用的符号索引:按名字找「定义在哪」(不接语言服务)。
//!
//! 用 tree-sitter 解析 worktree 里的源文件,每种语言一份只抓定义的查询(函数、类型、常量…),
//! 建成「名字 → 定义位置」的表。查的时候按名字取候选,再按「同文件 / import 里提到的模块 /
//! 同目录」打分排序。按名字找 —— 不懂作用域和类型,同名的会有多个候选,交给界面让人选。
//!
//! 为什么不接 LSP:要用户自己装语言服务,rust-analyzer 一个仓库就是一两 GB 内存,
//! 每个 worktree 还各要一份;gtree 的文件页是用来读代码的,按名字跳够用(见 docs/todo.md B12)。

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;
use std::time::SystemTime;

use tree_sitter::{Language, Parser, Query, QueryCursor, StreamingIterator};

/// 支持跳转的语言。JS / TS 互相引用,算同一族(`family`)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    JavaScript,
    TypeScript,
    Tsx,
    Python,
    Go,
}

impl Lang {
    /// 按扩展名认语言;不支持的返回 None。
    pub fn of(path: &str) -> Option<Lang> {
        let ext = path.rsplit_once('.')?.1;
        Some(match ext {
            "rs" => Lang::Rust,
            "js" | "jsx" | "mjs" | "cjs" => Lang::JavaScript,
            "ts" | "mts" | "cts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "py" => Lang::Python,
            "go" => Lang::Go,
            _ => return None,
        })
    }

    /// 能互相跳的算一族:JS / TS / TSX 一族,其余各自一族。
    fn family(self) -> u8 {
        match self {
            Lang::Rust => 0,
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => 1,
            Lang::Python => 2,
            Lang::Go => 3,
        }
    }

    fn language(self) -> Language {
        match self {
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::Go => tree_sitter_go::LANGUAGE.into(),
        }
    }

    /// 只抓定义的查询:`@name` 是名字,`@def.<种类>` 是整个定义。
    fn query_src(self) -> String {
        const JS_COMMON: &str = r#"
(function_declaration name: (identifier) @name) @def.function
(generator_function_declaration name: (identifier) @name) @def.function
(method_definition name: (property_identifier) @name) @def.method
(variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression)]) @def.function
(program (lexical_declaration (variable_declarator name: (identifier) @name) @def.constant))
(program (export_statement declaration: (lexical_declaration (variable_declarator name: (identifier) @name) @def.constant)))
"#;
        match self {
            Lang::Rust => r#"
(struct_item name: (type_identifier) @name) @def.struct
(enum_item name: (type_identifier) @name) @def.enum
(union_item name: (type_identifier) @name) @def.union
(type_item name: (type_identifier) @name) @def.type
(function_item name: (identifier) @name) @def.function
(function_signature_item name: (identifier) @name) @def.function
(trait_item name: (type_identifier) @name) @def.trait
(mod_item name: (identifier) @name) @def.module
(macro_definition name: (identifier) @name) @def.macro
(const_item name: (identifier) @name) @def.constant
(static_item name: (identifier) @name) @def.constant
(enum_variant name: (identifier) @name) @def.variant
(field_declaration name: (field_identifier) @name) @def.field
"#
            .to_string(),
            Lang::JavaScript => format!("{JS_COMMON}\n(class_declaration name: (identifier) @name) @def.class\n"),
            Lang::TypeScript | Lang::Tsx => format!(
                "{JS_COMMON}{}",
                r#"
(class_declaration name: (type_identifier) @name) @def.class
(abstract_class_declaration name: (type_identifier) @name) @def.class
(interface_declaration name: (type_identifier) @name) @def.interface
(type_alias_declaration name: (type_identifier) @name) @def.type
(enum_declaration name: (identifier) @name) @def.enum
(function_signature name: (identifier) @name) @def.function
(method_signature name: (property_identifier) @name) @def.method
(public_field_definition name: (property_identifier) @name) @def.field
"#
            ),
            Lang::Python => r#"
(function_definition name: (identifier) @name) @def.function
(class_definition name: (identifier) @name) @def.class
(module (expression_statement (assignment left: (identifier) @name) @def.constant))
"#
            .to_string(),
            Lang::Go => r#"
(function_declaration name: (identifier) @name) @def.function
(method_declaration name: (field_identifier) @name) @def.method
(type_spec name: (type_identifier) @name) @def.type
(const_spec name: (identifier) @name) @def.constant
(source_file (var_declaration (var_spec name: (identifier) @name) @def.variable))
(field_declaration name: (field_identifier) @name) @def.field
"#
            .to_string(),
        }
    }

    /// 编译好的查询(每种语言一份,第一次用时编译)。
    fn query(self) -> &'static Query {
        static CACHE: OnceLock<HashMap<Lang, Query>> = OnceLock::new();
        let all = CACHE.get_or_init(|| {
            [Lang::Rust, Lang::JavaScript, Lang::TypeScript, Lang::Tsx, Lang::Python, Lang::Go]
                .into_iter()
                .map(|l| (l, Query::new(&l.language(), &l.query_src()).unwrap_or_else(|e| panic!("{l:?} 的定义查询写错了: {e}"))))
                .collect()
        });
        &all[&self]
    }
}

/// 一处定义。行、列都从 0 起;列按字符算(编辑器的位置也是按字符)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Def {
    pub name: String,
    /// 相对 worktree 根的路径
    pub path: String,
    pub line: u32,
    pub col: u32,
    /// 整个定义(函数体、结构体…)最后一行(0 起)。面包屑按它判断光标在不在这个定义里
    pub end_line: u32,
    /// function / struct / class / constant …(查询里 `@def.` 后面那段)
    pub kind: &'static str,
    /// 定义所在那一行(去掉首尾空白,最多 160 个字符),让人选的时候认得出是哪个
    pub snippet: String,
}

/// 解析一段源码,列出里面的定义(`path` 只是填进结果里)。解析失败返回空。
pub fn defs_in(lang: Lang, path: &str, src: &str) -> Vec<Def> {
    let mut parser = Parser::new();
    if parser.set_language(&lang.language()).is_err() {
        return vec![];
    }
    let Some(tree) = parser.parse(src, None) else { return vec![] };
    let query = lang.query();
    let names = query.capture_names();
    let name_ix = names.iter().position(|n| *n == "name");
    let mut cursor = QueryCursor::new();
    let mut out: Vec<Def> = Vec::new();
    let mut matches = cursor.matches(query, tree.root_node(), src.as_bytes());
    while let Some(m) = matches.next() {
        let mut name_node = None;
        let mut kind = "";
        let mut end_line = 0;
        for c in m.captures {
            let cap = names[c.index as usize];
            if Some(c.index as usize) == name_ix {
                name_node = Some(c.node);
            } else if let Some(k) = cap.strip_prefix("def.") {
                kind = k;
                end_line = c.node.end_position().row as u32;
            }
        }
        let Some(n) = name_node else { continue };
        let Ok(name) = n.utf8_text(src.as_bytes()) else { continue };
        let pos = n.start_position();
        // 列:这一行开头到名字起点之间有几个字符(tree-sitter 给的是字节)
        let line_start = n.start_byte() - pos.column;
        let col = src[line_start..n.start_byte()].chars().count() as u32;
        let line_end = src[line_start..].find('\n').map_or(src.len(), |i| line_start + i);
        let snippet: String = src[line_start..line_end].trim().chars().take(160).collect();
        let def = Def { name: name.to_string(), path: path.to_string(), line: pos.row as u32, col, end_line: end_line.max(pos.row as u32), kind, snippet };
        // 同一个名字同一行只留一条(顶层的箭头函数会被「函数」和「常量」两条规则都抓到)
        if !out.iter().any(|d| d.name == def.name && d.line == def.line) {
            out.push(def);
        }
    }
    out
}

/// 一个 worktree 的符号索引。文件按修改时间增量更新,没变的不重新解析。
#[derive(Default, Clone)]
pub struct Index {
    files: HashMap<String, (SystemTime, Vec<Def>)>,
    by_name: HashMap<String, Vec<(String, usize)>>,
}

/// 超过这么大的文件不解析(多半是打包产物、生成代码)。
const MAX_FILE_BYTES: u64 = 512 * 1024;
/// 最多索引这么多个文件,特别大的仓库只取前面这些。
const MAX_FILES: usize = 30_000;

impl Index {
    /// 按 `git ls-files`(已跟踪 + 没被忽略的新文件)刷新:新的、改过的重新解析,删掉的移除。
    /// 在后台线程里调;返回这次重新解析了几个文件。
    pub fn refresh(&mut self, root: &Path) -> usize {
        let files = source_files(root);
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut parsed = 0;
        for rel in &files {
            seen.insert(rel.as_str());
            let Some(lang) = Lang::of(rel) else { continue };
            let abs = root.join(rel);
            let Ok(meta) = std::fs::metadata(&abs) else { continue };
            if meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if self.files.get(rel).is_some_and(|(t, _)| *t == mtime) {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&abs) else { continue };
            self.files.insert(rel.clone(), (mtime, defs_in(lang, rel, &src)));
            parsed += 1;
        }
        self.files.retain(|k, _| seen.contains(k.as_str()));
        self.rebuild_names();
        parsed
    }

    fn rebuild_names(&mut self) {
        self.by_name.clear();
        for (path, (_, defs)) in &self.files {
            for (i, d) in defs.iter().enumerate() {
                self.by_name.entry(d.name.clone()).or_default().push((path.clone(), i));
            }
        }
    }

    /// 测试用:直接放进一个文件的内容。
    pub fn insert_src(&mut self, path: &str, src: &str) {
        if let Some(lang) = Lang::of(path) {
            self.files.insert(path.to_string(), (SystemTime::UNIX_EPOCH, defs_in(lang, path, src)));
            self.rebuild_names();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// 所有定义(「在工作区里找符号」用),顺序不定。
    pub fn all_defs(&self) -> impl Iterator<Item = &Def> {
        self.files.values().flat_map(|(_, d)| d.iter())
    }

    fn named(&self, name: &str) -> Vec<Def> {
        self.by_name
            .get(name)
            .map(|v| v.iter().filter_map(|(p, i)| self.files.get(p).and_then(|(_, d)| d.get(*i)).cloned()).collect())
            .unwrap_or_default()
    }
}

/// worktree 里要索引的源文件(相对路径):已跟踪的 + 没被忽略的新文件。
fn source_files(root: &Path) -> Vec<String> {
    let out = std::process::Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(root)
        .output();
    let Ok(out) = out else { return vec![] };
    let mut v: Vec<String> = out
        .stdout
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|s| std::str::from_utf8(s).ok())
        .filter(|p| Lang::of(p).is_some())
        .map(str::to_string)
        .collect();
    v.dedup();
    v.truncate(MAX_FILES);
    v
}

/// 光标处的标识符:(名字, 起点字节, 终点字节)。不在标识符上返回 None。
pub fn ident_at(src: &str, offset: usize) -> Option<(String, usize, usize)> {
    let is_id = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let offset = offset.min(src.len());
    if !src.is_char_boundary(offset) {
        return None;
    }
    let start = src[..offset].char_indices().rev().take_while(|(_, c)| is_id(*c)).last().map_or(offset, |(i, _)| i);
    let end = src[offset..].char_indices().find(|(_, c)| !is_id(*c)).map_or(src.len(), |(i, _)| offset + i);
    let name = &src[start..end];
    // 数字开头的不是标识符(行号、字面量)
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some((name.to_string(), start, end))
}

/// 查一个名字的结果。
#[derive(Debug, Clone)]
pub struct Found {
    /// 名字在当前文件里的字节范围
    pub range: (usize, usize),
    /// 候选,按可能性从高到低
    pub defs: Vec<Def>,
    /// 第一个明显胜出(只有一个,或分数比第二个高)—— 否则让人选
    pub clear: bool,
}

/// 找 `cur_path`(内容 `src`)里 `offset` 处那个名字的定义。光标就在某个定义的名字上时不算(那是它自己)。
pub fn find_definitions(index: &Index, cur_path: &str, src: &str, offset: usize) -> Option<Found> {
    let lang = Lang::of(cur_path)?;
    let (name, start, end) = ident_at(src, offset)?;
    // 当前文件按编辑器里的内容现解析(可能还没存盘),别的文件用索引
    let here = defs_in(lang, cur_path, src);
    let cursor_line = src[..start].matches('\n').count() as u32;
    let mut cands: Vec<Def> = here.into_iter().filter(|d| d.name == name).collect();
    if cands.iter().any(|d| d.line == cursor_line) {
        // 光标在定义本身上
        return None;
    }
    cands.extend(index.named(&name).into_iter().filter(|d| d.path != cur_path && Lang::of(&d.path).is_some_and(|l| l.family() == lang.family())));
    if cands.is_empty() {
        return None;
    }
    let hints = import_hints(src, &name, start);
    let mut scored: Vec<(i32, Def)> = cands.into_iter().map(|d| (score(&d, cur_path, &hints), d)).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)).then(a.1.line.cmp(&b.1.line)));
    let clear = scored.len() == 1 || scored[0].0 > scored[1].0;
    Some(Found { range: (start, end), defs: scored.into_iter().map(|(_, d)| d).collect(), clear })
}

/// 从当前文件里找和这个名字有关的模块路径线索:提到这个名字的 import / use / from / require 行,
/// 以及光标前紧挨着的 `模块.` / `模块::` 限定。返回小写的路径段(`views`、`common`、`i18n`…)。
fn import_hints(src: &str, name: &str, ident_start: usize) -> Vec<String> {
    let mut segs: Vec<String> = Vec::new();
    let mut push_path = |p: &str| {
        for s in p.split(|c: char| matches!(c, '/' | '.' | ':' | '\\')) {
            let s = s.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'));
            if !s.is_empty() && !matches!(s, "crate" | "self" | "super" | "src" | "lib" | "index" | "mod" | "js" | "ts" | "tsx" | "jsx") {
                segs.push(s.to_lowercase());
            }
        }
    };
    for line in src.lines() {
        let t = line.trim_start();
        let is_import = t.starts_with("import ")
            || t.starts_with("use ")
            || t.starts_with("pub use ")
            || t.starts_with("from ")
            || t.contains("require(");
        if !is_import || !contains_word(t, name) {
            continue;
        }
        // 引号里的模块路径(JS / TS / require)
        if let Some(q) = t.split(['\'', '"']).nth(1) {
            push_path(q);
        } else if let Some(rest) = t.strip_prefix("from ") {
            // Python:from a.b import X
            push_path(rest.split_whitespace().next().unwrap_or(""));
        } else {
            // Rust:use crate::a::b::{X, Y};
            let body = t.trim_start_matches("pub ").trim_start_matches("use ");
            let body = body.split('{').next().unwrap_or(body);
            let body = body.trim_end_matches(';').trim_end_matches(name).trim_end_matches("::");
            push_path(body);
        }
    }
    // 光标前紧挨着的限定:common::licon / pkg.Func / i18n.t
    let before = &src[..ident_start.min(src.len())];
    let qual = before.strip_suffix("::").or_else(|| before.strip_suffix('.'));
    if let Some(q) = qual {
        let seg: String = q.chars().rev().take_while(|c| c.is_alphanumeric() || *c == '_').collect::<Vec<_>>().into_iter().rev().collect();
        if !seg.is_empty() && !matches!(seg.as_str(), "self" | "this" | "Self") {
            segs.push(seg.to_lowercase());
        }
    }
    segs
}

fn contains_word(hay: &str, word: &str) -> bool {
    hay.match_indices(word).any(|(i, _)| {
        let ok = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        ok(hay[..i].chars().last()) && ok(hay[i + word.len()..].chars().next())
    })
}

fn score(d: &Def, cur_path: &str, hints: &[String]) -> i32 {
    let mut s = 0;
    if d.path == cur_path {
        s += 100;
    }
    // 路径段(去掉扩展名):import 线索里提到的模块,最后一段对上分最高
    let no_ext = d.path.rsplit_once('.').map_or(d.path.as_str(), |(a, _)| a);
    let dsegs: Vec<String> = no_ext.split('/').map(|s| s.to_lowercase()).collect();
    if let Some(last) = hints.last() {
        let stem = dsegs.last().map(String::as_str).unwrap_or("");
        let parent = dsegs.iter().rev().nth(1).map(String::as_str).unwrap_or("");
        if stem == last || (matches!(stem, "mod" | "index" | "__init__") && parent == last) {
            s += 60;
        }
    }
    s += hints.iter().filter(|h| dsegs.iter().any(|d| d == *h)).count() as i32 * 5;
    // 目录离得近的优先
    let cdirs: Vec<&str> = cur_path.split('/').collect();
    let ddirs: Vec<&str> = d.path.split('/').collect();
    let common = cdirs.iter().zip(&ddirs).take_while(|(a, b)| a == b).count() as i32;
    if cdirs.len() == ddirs.len() && common == cdirs.len() as i32 - 1 {
        s += 20;
    }
    s += common * 2;
    // 测试文件里的定义往后放
    if d.path.contains("test") || d.path.contains("spec") {
        s -= 3;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 每种语言的查询都编译得过() {
        for l in [Lang::Rust, Lang::JavaScript, Lang::TypeScript, Lang::Tsx, Lang::Python, Lang::Go] {
            let _ = l.query();
        }
    }

    fn names(defs: &[Def]) -> Vec<(&str, &str, u32)> {
        defs.iter().map(|d| (d.name.as_str(), d.kind, d.line)).collect()
    }

    #[test]
    fn rust_的定义() {
        let src = "struct A { f: u8 }\nenum E { X }\nconst N: u8 = 1;\nfn go() {}\nimpl A { fn m(&self) {} }\ntrait T { fn t(&self); }\n";
        let d = defs_in(Lang::Rust, "a.rs", src);
        let n = names(&d);
        for want in [("A", "struct", 0), ("f", "field", 0), ("E", "enum", 1), ("X", "variant", 1), ("N", "constant", 2), ("go", "function", 3), ("m", "function", 4), ("T", "trait", 5), ("t", "function", 5)] {
            assert!(n.contains(&want), "缺 {want:?}:{n:?}");
        }
    }

    #[test]
    fn ts_与_tsx_的定义() {
        let src = "export const Foo = () => 1\nexport function bar() {}\ninterface I { x: number }\ntype T = string\nclass C { m() {} }\nenum E { A }\nconst N = 3\n";
        let d = defs_in(Lang::TypeScript, "a.ts", src);
        let n: Vec<&str> = d.iter().map(|d| d.name.as_str()).collect();
        for want in ["Foo", "bar", "I", "T", "C", "m", "E", "N"] {
            assert!(n.contains(&want), "缺 {want}:{n:?}");
        }
        assert_eq!(n.iter().filter(|x| **x == "Foo").count(), 1, "同一行同名只留一条");
        let d = defs_in(Lang::Tsx, "a.tsx", "export default function App() { return <div /> }\n");
        assert_eq!(d[0].name, "App");
    }

    #[test]
    fn python_和_go_的定义() {
        let d = defs_in(Lang::Python, "a.py", "X = 1\nclass K:\n    def m(self): pass\ndef f(): pass\n");
        let n: Vec<&str> = d.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(n, ["X", "K", "m", "f"]);
        let d = defs_in(Lang::Go, "a.go", "package p\ntype S struct { F int }\nfunc (s S) M() {}\nfunc G() {}\nconst C = 1\n");
        let n: Vec<&str> = d.iter().map(|d| d.name.as_str()).collect();
        for want in ["S", "F", "M", "G", "C"] {
            assert!(n.contains(&want), "缺 {want}:{n:?}");
        }
    }

    #[test]
    fn 列按字符算() {
        let d = defs_in(Lang::Rust, "a.rs", "// 中文注释\n/*中*/ fn go() {}\n");
        assert_eq!((d[0].line, d[0].col), (1, 9));
    }

    #[test]
    fn 光标下的标识符() {
        let s = "let x = foo_bar(1);";
        assert_eq!(ident_at(s, 10).map(|t| t.0), Some("foo_bar".into()));
        assert_eq!(ident_at(s, 8).map(|t| t.0), Some("foo_bar".into()), "在名字开头");
        assert_eq!(ident_at(s, 16), None, "数字不是");
        assert_eq!(ident_at(s, 7).map(|t| t.0), None, "「=」和空格之间");
    }

    #[test]
    fn 同文件优先_光标在定义上不算() {
        let mut ix = Index::default();
        ix.insert_src("b.rs", "fn helper() {}\n");
        let src = "fn helper() {}\nfn main() { helper(); }\n";
        let at = src.rfind("helper").unwrap() + 1;
        let f = find_definitions(&ix, "a.rs", src, at).unwrap();
        assert_eq!(f.defs[0].path, "a.rs");
        assert!(f.clear);
        assert!(find_definitions(&ix, "a.rs", src, 4).is_none(), "光标就在定义上");
    }

    #[test]
    fn import_里提到的模块优先() {
        let mut ix = Index::default();
        ix.insert_src("src/lib/i18n/index.js", "export function t() {}\n");
        ix.insert_src("src/other/t.js", "export function t() {}\n");
        let src = "import { t } from '../lib/i18n'\nexport default () => t()\n";
        let at = src.rfind("t()").unwrap();
        let f = find_definitions(&ix, "src/components/A.jsx", src, at).unwrap();
        assert_eq!(f.defs[0].path, "src/lib/i18n/index.js");
        assert!(f.clear);
    }

    #[test]
    fn rust_的_use_和限定路径() {
        let mut ix = Index::default();
        ix.insert_src("crates/ui/src/views/common.rs", "pub fn licon() {}\n");
        ix.insert_src("crates/ui/src/icons.rs", "pub fn licon() {}\n");
        let src = "use super::common::licon;\nfn a() { licon(); }\n";
        let at = src.rfind("licon").unwrap();
        let f = find_definitions(&ix, "crates/ui/src/views/file.rs", src, at).unwrap();
        assert_eq!(f.defs[0].path, "crates/ui/src/views/common.rs");
        assert!(f.clear);
        let src = "fn a() { common::licon(); }\n";
        let f = find_definitions(&ix, "crates/ui/src/views/file.rs", src, src.find("licon").unwrap()).unwrap();
        assert_eq!(f.defs[0].path, "crates/ui/src/views/common.rs");
        assert!(f.clear);
    }

    #[test]
    fn 不跨语言族() {
        let mut ix = Index::default();
        ix.insert_src("a.py", "def go(): pass\n");
        let src = "fn x() { go(); }\n";
        assert!(find_definitions(&ix, "m.rs", src, src.find("go").unwrap()).is_none());
    }

    /// 在 `src` 里第 `nth` 个 `word` 的中间,查定义。
    fn find_at(ix: &Index, path: &str, src: &str, word: &str, nth: usize) -> Option<Found> {
        let at = src.match_indices(word).nth(nth).map(|(i, _)| i + word.len() / 2).expect("片段里有这个词");
        find_definitions(ix, path, src, at)
    }

    #[test]
    fn ts_类型位置上的引用跳到同文件的声明() {
        let src = "export interface OpenOptions { flow?: Flow }\ntype Flow = 'a' | 'b'\nenum Mode { A }\nclass Store {}\nabstract class Base {}\n\
class El extends Base {\n  #cb: OpenOptions = {}\n  open(options: OpenOptions = {}): Store { const m: Mode = Mode.A; return new Store() }\n}\n\
export const f = (o?: OpenOptions) => o as Flow\nlet x: Array<Mode> = []\n";
        let ix = Index::default();
        for (word, nth, line) in [("OpenOptions", 1, 0), ("OpenOptions", 2, 0), ("OpenOptions", 3, 0), ("Flow", 0, 1), ("Flow", 2, 1), ("Mode", 1, 2), ("Mode", 2, 2), ("Mode", 3, 2), ("Store", 1, 3), ("Store", 2, 3), ("Base", 1, 4)] {
            let f = find_at(&ix, "a.ts", src, word, nth).unwrap_or_else(|| panic!("{word}#{nth} 没找到"));
            assert_eq!((f.defs[0].name.as_str(), f.defs[0].line), (word, line), "{word}#{nth}");
            assert!(f.clear);
        }
        // 光标在声明自己的名字上不算
        assert!(find_at(&ix, "a.ts", src, "OpenOptions", 0).is_none());
    }

    #[test]
    fn ts_跨文件_import_进来的类型() {
        let mut ix = Index::default();
        ix.insert_src("packages/session/src/types.ts", "export interface SessionConfig {}\nexport type FlowId = string\nexport enum Mode { A }\nexport class Store {}\n");
        // 别处同名的干扰项:import 线索要把对的那个排第一
        ix.insert_src("packages/other/src/model.ts", "export interface SessionConfig {}\n");
        let src = "import type { SessionConfig, FlowId } from './types'\nimport { Mode, Store } from './types'\n\
export function make(c: SessionConfig, f: FlowId): Store { const m: Mode = Mode.A; return new Store() }\n";
        for word in ["SessionConfig", "FlowId", "Mode", "Store"] {
            let f = find_at(&ix, "packages/session/src/use.ts", src, word, 1).unwrap_or_else(|| panic!("{word} 没找到"));
            assert_eq!(f.defs[0].path, "packages/session/src/types.ts", "{word}");
            assert!(f.clear, "{word}");
        }
    }

    #[test]
    fn tsx_里的组件名() {
        let mut ix = Index::default();
        ix.insert_src("src/Button.tsx", "export interface ButtonProps { label: string }\nexport const Button = (p: ButtonProps) => <button>{p.label}</button>\n");
        ix.insert_src("src/Card.tsx", "export function Card() { return <div /> }\n");
        let src = "import { Button } from './Button'\nimport { Card } from './Card'\nexport default function App() { return <Card><Button label=\"x\" /></Card> }\n";
        let f = find_at(&ix, "src/App.tsx", src, "Button", 1).unwrap();
        assert_eq!((f.defs[0].path.as_str(), f.defs[0].line), ("src/Button.tsx", 1));
        let f = find_at(&ix, "src/App.tsx", src, "Card", 2).unwrap();
        assert_eq!(f.defs[0].path, "src/Card.tsx");
        // 同文件里的组件 / props 类型
        let src = "interface P { a: number }\nfunction Item(p: P) { return <li /> }\nexport const List = () => <ul><Item a={1} /></ul>\n";
        let f = find_at(&ix, "src/List.tsx", src, "Item", 1).unwrap();
        assert_eq!(f.defs[0].line, 1);
        let f = find_at(&ix, "src/List.tsx", src, "P", 1).unwrap();
        assert_eq!(f.defs[0].line, 0);
    }

    #[test]
    fn rust_类型位置上的引用() {
        let mut ix = Index::default();
        ix.insert_src("src/geo.rs", "pub struct Point { pub x: i32 }\n");
        let src = "use crate::geo::Point;\npub enum Shape { Dot(Point) }\npub trait Draw { fn draw(&self); }\npub type Pt = Point;\n\
impl Draw for Shape { fn draw(&self) {} }\npub fn area(p: &Pt, s: Shape) -> Box<dyn Draw> { let _q: Point = Point { x: p.x }; Box::new(s) }\n";
        for (word, nth, path, line) in [("Point", 1, "src/geo.rs", 0), ("Point", 3, "src/geo.rs", 0), ("Shape", 1, "src/lib.rs", 1), ("Shape", 2, "src/lib.rs", 1), ("Draw", 1, "src/lib.rs", 2), ("Draw", 2, "src/lib.rs", 2), ("Pt", 1, "src/lib.rs", 3)] {
            let f = find_at(&ix, "src/lib.rs", src, word, nth).unwrap_or_else(|| panic!("{word}#{nth} 没找到"));
            assert_eq!((f.defs[0].path.as_str(), f.defs[0].line), (path, line), "{word}#{nth}");
        }
    }

    #[test]
    fn 分不出谁更像就让人选() {
        let mut ix = Index::default();
        ix.insert_src("x/a.rs", "pub fn run() {}\n");
        ix.insert_src("y/b.rs", "pub fn run() {}\n");
        let src = "fn main() { run(); }\n";
        let f = find_definitions(&ix, "z/main.rs", src, src.find("run").unwrap()).unwrap();
        assert_eq!(f.defs.len(), 2);
        assert!(!f.clear);
    }
}

/// 手动量真实仓库的索引耗时:`GTREE_SYMBOLS_REPO=<仓库> cargo test -p gtree-core --release symbols_bench -- --ignored --nocapture`
#[cfg(test)]
#[test]
#[ignore]
fn symbols_bench() {
    let Ok(repo) = std::env::var("GTREE_SYMBOLS_REPO") else { return };
    let t = std::time::Instant::now();
    let mut ix = Index::default();
    let n = ix.refresh(Path::new(&repo));
    let defs: usize = ix.files.values().map(|(_, d)| d.len()).sum();
    println!("首次:{n} 个文件、{defs} 个定义,{:?}", t.elapsed());
    let t = std::time::Instant::now();
    let n = ix.refresh(Path::new(&repo));
    println!("再刷新:重新解析 {n} 个文件,{:?}", t.elapsed());

    #[test]
    fn 定义带结束行_工作区能列出全部() {
        let src = "pub fn a() {\n    1;\n}\n\npub struct S {\n    x: i32,\n}\n";
        let defs = defs_in(Lang::Rust, "a.rs", src);
        let a = defs.iter().find(|d| d.name == "a").unwrap();
        assert_eq!((a.line, a.end_line), (0, 2));
        let s = defs.iter().find(|d| d.name == "S").unwrap();
        assert_eq!((s.line, s.end_line), (4, 6));
        let mut ix = Index::default();
        ix.insert_src("a.rs", src);
        ix.insert_src("b.py", "def f():\n    pass\n");
        let mut names: Vec<&str> = ix.all_defs().map(|d| d.name.as_str()).collect();
        names.sort();
        assert_eq!(names, vec!["S", "a", "f", "x"]);
    }

}

