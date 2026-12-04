//! 只读地看 App 的本地数据(数据容器:Documents、Library/Preferences 的 plist、sqlite …),给 MCP 的 `sim_app_data` 用。
//!
//! 容器路径来自 `simctl get_app_container <udid> <bundle> data`。所有路径都限制在容器里([`confine`]:规范化后查前缀,
//! 防 `..` 和符号链接逃出去)。sqlite 以 `SQLITE_OPEN_READ_ONLY` 打开,查询只许单条 SELECT([`is_read_only_sql`] +
//! `sqlite3_stmt_readonly` 双重把关),结果限行数。文字(中英)在 gtree-net 拼。

use anyhow::{anyhow, bail, Context, Result};
use std::path::{Component, Path, PathBuf};

/// 把 agent 给的路径(相对容器,或容器里的绝对路径)解析成容器里的真实路径;逃出容器、不存在的报错。
pub fn confine(root: &Path, given: &str) -> Result<PathBuf> {
    let root = root.canonicalize().with_context(|| format!("container {}", root.display()))?;
    let g = Path::new(given.trim());
    let joined = if g.is_absolute() { g.to_path_buf() } else { root.join(g) };
    // 先按字面去掉 `..`(文件不存在时 canonicalize 会失败,也得先挡住逃出去的写法)
    let lexical = normalize(&joined);
    if !lexical.starts_with(&root) && !normalize(&joined.canonicalize().unwrap_or_default()).starts_with(&root) {
        bail!(OutsideContainer);
    }
    let real = joined.canonicalize().map_err(|_| anyhow!(NotFound(given.to_string())))?;
    if !real.starts_with(&root) {
        bail!(OutsideContainer);
    }
    Ok(real)
}

/// 路径在 App 容器外。
#[derive(Debug)]
pub struct OutsideContainer;
impl std::fmt::Display for OutsideContainer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("path is outside the app's container")
    }
}
impl std::error::Error for OutsideContainer {}

/// 容器里没有这个路径。
#[derive(Debug)]
pub struct NotFound(pub String);
impl std::fmt::Display for NotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "not found: {}", self.0)
    }
}
impl std::error::Error for NotFound {}

/// 按字面处理 `.` / `..`(不碰文件系统)。
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// 文件大致是什么。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Plist,
    Sqlite,
    Text,
    Binary,
}

/// 按扩展名和文件头认。
pub fn kind_of(p: &Path) -> Kind {
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let head = read_head(p, 8192);
    if head.starts_with(b"SQLite format 3\0") {
        return Kind::Sqlite;
    }
    if ext == "plist" || head.starts_with(b"bplist") {
        return Kind::Plist;
    }
    if is_text(&head) { Kind::Text } else { Kind::Binary }
}

fn read_head(p: &Path, n: usize) -> Vec<u8> {
    use std::io::Read;
    let mut buf = vec![0u8; n];
    let Ok(mut f) = std::fs::File::open(p) else { return Vec::new() };
    let got = f.read(&mut buf).unwrap_or(0);
    buf.truncate(got);
    buf
}

/// 没有 NUL、是 UTF-8(结尾被切断的半个字符不算错)。
pub fn is_text(head: &[u8]) -> bool {
    if head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    }
}

/// 一个条目在目录树里怎么标:plist / sqlite / Documents。
pub fn mark(rel: &Path, is_dir: bool) -> Option<&'static str> {
    let s = rel.to_string_lossy();
    let ext = rel.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if is_dir {
        return (s == "Documents").then_some("documents");
    }
    if ext == "plist" && s.starts_with("Library/Preferences/") {
        return Some("prefs");
    }
    if ["sqlite", "sqlite3", "db", "store"].contains(&ext.as_str()) {
        return Some("sqlite");
    }
    None
}

/// 目录树里的一行。
#[derive(Clone, Debug, PartialEq)]
pub struct TreeEntry {
    /// 相对容器的路径
    pub rel: PathBuf,
    pub depth: usize,
    pub is_dir: bool,
    pub size: u64,
    /// 目录:里面有几项(没展开时也知道有多少)
    pub children: usize,
    pub mark: Option<&'static str>,
}

/// 列目录树:最多 `max_depth` 层、`max_entries` 项;目录在前、文件在后,各自按名字排。
/// 返回 (条目, 因为上限没列出来的项数)。系统自己的空目录(SystemData、tmp 这类)照常列,一行而已。
pub fn tree(root: &Path, start: &Path, max_depth: usize, max_entries: usize) -> (Vec<TreeEntry>, usize) {
    let mut out = Vec::new();
    let mut omitted = 0;
    walk(root, start, 0, max_depth, max_entries, &mut out, &mut omitted);
    (out, omitted)
}

fn walk(root: &Path, dir: &Path, depth: usize, max_depth: usize, max: usize, out: &mut Vec<TreeEntry>, omitted: &mut usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut items: Vec<(bool, String, PathBuf)> = rd
        .flatten()
        .map(|e| {
            let p = e.path();
            // 符号链接不跟(可能指到容器外)
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            (is_dir, e.file_name().to_string_lossy().into_owned(), p)
        })
        .collect();
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    for (is_dir, _, p) in items {
        if out.len() >= max {
            *omitted += 1 + if is_dir { count_all(&p) } else { 0 };
            continue;
        }
        let rel = p.strip_prefix(root).unwrap_or(&p).to_path_buf();
        let (size, children) = if is_dir {
            (0, std::fs::read_dir(&p).map(|r| r.count()).unwrap_or(0))
        } else {
            (std::fs::symlink_metadata(&p).map(|m| m.len()).unwrap_or(0), 0)
        };
        let mark = mark(&rel, is_dir);
        out.push(TreeEntry { rel, depth, is_dir, size, children, mark });
        if is_dir && depth + 1 < max_depth {
            walk(root, &p, depth + 1, max_depth, max, out, omitted);
        }
    }
}

fn count_all(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| 1 + if e.file_type().is_ok_and(|t| t.is_dir()) { count_all(&e.path()) } else { 0 }).sum())
        .unwrap_or(0)
}

/// plist 转成 JSON(`plutil -convert json`);里面有 JSON 表示不了的类型(日期、二进制数据)时退回 `plutil -p` 的可读格式。
/// 返回 (文字, 是不是 JSON)。
pub fn plist_text(p: &Path) -> Result<(String, bool)> {
    let out = std::process::Command::new("plutil").args(["-convert", "json", "-r", "-o", "-"]).arg(p).output()?;
    if out.status.success() {
        return Ok((String::from_utf8_lossy(&out.stdout).into_owned(), true));
    }
    let out = std::process::Command::new("plutil").arg("-p").arg(p).output()?;
    if !out.status.success() {
        bail!("plutil: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok((String::from_utf8_lossy(&out.stdout).into_owned(), false))
}

/// `file -b` 的说法(二进制文件给个类型)。
pub fn file_type(p: &Path) -> String {
    std::process::Command::new("file")
        .arg("-b")
        .arg(p)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// 只许单条 SELECT / WITH … SELECT(注释、首尾空白、结尾一个分号可以)。不放心的一律拒绝 —— 真正的把关还有
/// 只读打开和 `sqlite3_stmt_readonly`。
pub fn is_read_only_sql(sql: &str) -> bool {
    let s = strip_sql_comments(sql);
    let s = s.trim().trim_end_matches(';').trim();
    if s.is_empty() || s.contains(';') {
        return false;
    }
    let first = s.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or_default().to_ascii_uppercase();
    if !(first == "SELECT" || first == "WITH") {
        return false;
    }
    // WITH 后面可能接 INSERT / UPDATE / DELETE;ATTACH、PRAGMA 写入也挡住
    let upper = s.to_ascii_uppercase();
    let words: Vec<&str> = upper.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').collect();
    !words.iter().any(|w| ["INSERT", "UPDATE", "DELETE", "REPLACE", "ATTACH", "DETACH", "PRAGMA", "VACUUM", "ALTER", "DROP", "CREATE"].contains(w))
}

/// 去掉 `-- …` 和 `/* … */` 注释(字符串里的不管 —— 宁可误杀)。
fn strip_sql_comments(sql: &str) -> String {
    let mut out = String::new();
    let mut it = sql.chars().peekable();
    while let Some(c) = it.next() {
        if c == '-' && it.peek() == Some(&'-') {
            for c in it.by_ref() {
                if c == '\n' {
                    break;
                }
            }
            out.push(' ');
        } else if c == '/' && it.peek() == Some(&'*') {
            it.next();
            let mut prev = ' ';
            for c in it.by_ref() {
                if prev == '*' && c == '/' {
                    break;
                }
                prev = c;
            }
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

/// 一张表:名字、类型(table / view)、行数(数不出来是 None)、列名。
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub name: String,
    pub kind: String,
    pub rows: Option<i64>,
    pub columns: Vec<String>,
}

fn open_ro(p: &Path) -> Result<rusqlite::Connection> {
    use rusqlite::OpenFlags;
    let c = rusqlite::Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    let _ = c.execute_batch("PRAGMA query_only = ON;");
    c.busy_timeout(std::time::Duration::from_millis(1500))?;
    Ok(c)
}

/// 列出表 / 视图和每张表的行数。
pub fn sqlite_tables(p: &Path) -> Result<Vec<Table>> {
    let c = open_ro(p)?;
    let mut st = c.prepare("SELECT name, type FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY type, name")?;
    let names: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
    let mut out = Vec::new();
    for (name, kind) in names {
        let q = name.replace('"', "\"\"");
        let rows = (kind == "table").then(|| c.query_row(&format!("SELECT count(*) FROM \"{q}\""), [], |r| r.get::<_, i64>(0)).ok()).flatten();
        let columns = c
            .prepare(&format!("PRAGMA table_info(\"{q}\")"))
            .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(1)).map(|m| m.flatten().collect()))
            .unwrap_or_default();
        out.push(Table { name, kind, rows, columns });
    }
    Ok(out)
}

/// 查询结果:列名、行(每格已经转成文字)、是否还有更多行。
#[derive(Clone, Debug, PartialEq)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub more: bool,
}

/// 只读查询。不是单条 SELECT 的返回 [`NotReadOnly`]。
pub fn sqlite_query(p: &Path, sql: &str, max_rows: usize) -> Result<QueryResult> {
    if !is_read_only_sql(sql) {
        bail!(NotReadOnly);
    }
    let c = open_ro(p)?;
    let sql = sql.trim().trim_end_matches(';');
    let mut st = c.prepare(sql)?;
    if !st.readonly() {
        bail!(NotReadOnly);
    }
    let columns: Vec<String> = st.column_names().into_iter().map(String::from).collect();
    let n = columns.len();
    let mut rows = Vec::new();
    let mut more = false;
    let mut q = st.query([])?;
    while let Some(r) = q.next()? {
        if rows.len() >= max_rows {
            more = true;
            break;
        }
        rows.push((0..n).map(|i| cell(r.get_ref(i).ok())).collect());
    }
    Ok(QueryResult { columns, rows, more })
}

/// 查询不是只读的单条 SELECT。
#[derive(Debug)]
pub struct NotReadOnly;
impl std::fmt::Display for NotReadOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("only a single SELECT statement is allowed")
    }
}
impl std::error::Error for NotReadOnly {}

fn cell(v: Option<rusqlite::types::ValueRef>) -> String {
    use rusqlite::types::ValueRef;
    let s = match v {
        None | Some(ValueRef::Null) => "NULL".into(),
        Some(ValueRef::Integer(i)) => i.to_string(),
        Some(ValueRef::Real(f)) => f.to_string(),
        Some(ValueRef::Text(t)) => String::from_utf8_lossy(t).into_owned(),
        Some(ValueRef::Blob(b)) => format!("<blob {} bytes>", b.len()),
    };
    crate::applog::one_line(&s, 200)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gtree-appdata-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn 路径不能逃出容器() {
        let base = tmp("confine");
        let root = base.join("data");
        std::fs::create_dir_all(root.join("Documents")).unwrap();
        std::fs::write(root.join("Documents/a.txt"), "x").unwrap();
        std::fs::write(base.join("secret.txt"), "s").unwrap();
        let rc = root.canonicalize().unwrap();
        assert_eq!(confine(&root, "Documents/a.txt").unwrap(), rc.join("Documents/a.txt"));
        assert_eq!(confine(&root, "./Documents/../Documents/a.txt").unwrap(), rc.join("Documents/a.txt"));
        assert_eq!(confine(&root, &rc.join("Documents/a.txt").to_string_lossy()).unwrap(), rc.join("Documents/a.txt"));
        assert!(confine(&root, "../secret.txt").unwrap_err().is::<OutsideContainer>());
        assert!(confine(&root, "Documents/../../secret.txt").unwrap_err().is::<OutsideContainer>());
        assert!(confine(&root, "/etc/hosts").unwrap_err().is::<OutsideContainer>());
        assert!(confine(&root, "Documents/nope.txt").unwrap_err().is::<NotFound>());
        // 符号链接指到容器外
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("secret.txt"), root.join("Documents/link")).unwrap();
            assert!(confine(&root, "Documents/link").unwrap_err().is::<OutsideContainer>());
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn 只读sql判断() {
        assert!(is_read_only_sql("SELECT * FROM notes"));
        assert!(is_read_only_sql("  select count(*) from notes; "));
        assert!(is_read_only_sql("-- hi\nWITH x AS (SELECT 1) SELECT * FROM x"));
        assert!(is_read_only_sql("/* c */ SELECT body FROM notes WHERE id = 1"));
        assert!(!is_read_only_sql("DELETE FROM notes"));
        assert!(!is_read_only_sql("SELECT 1; DROP TABLE notes"));
        assert!(!is_read_only_sql("WITH x AS (SELECT 1) DELETE FROM notes"));
        assert!(!is_read_only_sql("PRAGMA writable_schema = 1"));
        assert!(!is_read_only_sql("ATTACH DATABASE '/tmp/x' AS y"));
        assert!(!is_read_only_sql(""));
        assert!(!is_read_only_sql("-- only a comment"));
    }

    #[test]
    fn sqlite只读打开_列表和查询() {
        let d = tmp("sqlite");
        let p = d.join("a.sqlite");
        {
            let c = rusqlite::Connection::open(&p).unwrap();
            c.execute_batch("CREATE TABLE notes(id INTEGER PRIMARY KEY, body TEXT, data BLOB); INSERT INTO notes(body, data) VALUES ('hi', x'0102'), ('yo', NULL), ('z', NULL); CREATE VIEW v AS SELECT body FROM notes;").unwrap();
        }
        assert_eq!(kind_of(&p), Kind::Sqlite);
        let t = sqlite_tables(&p).unwrap();
        assert_eq!(t[0], Table { name: "notes".into(), kind: "table".into(), rows: Some(3), columns: vec!["id".into(), "body".into(), "data".into()] });
        assert_eq!(t[1].kind, "view");
        let r = sqlite_query(&p, "SELECT body, data FROM notes ORDER BY id", 2).unwrap();
        assert_eq!(r.columns, vec!["body", "data"]);
        assert_eq!(r.rows, vec![vec!["hi".to_string(), "<blob 2 bytes>".into()], vec!["yo".into(), "NULL".into()]]);
        assert!(r.more);
        assert!(sqlite_query(&p, "DELETE FROM notes", 10).unwrap_err().is::<NotReadOnly>());
        // 绕过字面检查的写法也被只读打开挡住:数据没变
        assert_eq!(sqlite_tables(&p).unwrap()[0].rows, Some(3));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn 认文件类型和标记() {
        let d = tmp("kind");
        std::fs::write(d.join("a.txt"), "hello\nworld").unwrap();
        std::fs::write(d.join("b.bin"), [0u8, 1, 2, 3]).unwrap();
        std::fs::write(d.join("c.plist"), "<?xml version=\"1.0\"?><plist><dict/></plist>").unwrap();
        assert_eq!(kind_of(&d.join("a.txt")), Kind::Text);
        assert_eq!(kind_of(&d.join("b.bin")), Kind::Binary);
        assert_eq!(kind_of(&d.join("c.plist")), Kind::Plist);
        assert_eq!(mark(Path::new("Library/Preferences/com.x.plist"), false), Some("prefs"));
        assert_eq!(mark(Path::new("Documents/notes.sqlite"), false), Some("sqlite"));
        assert_eq!(mark(Path::new("Documents"), true), Some("documents"));
        assert_eq!(mark(Path::new("Library/Caches/x.plist"), false), None);
        // UTF-8 在边界被切断不算二进制
        assert!(is_text(&"中文".as_bytes()[..4]));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn 目录树有上限() {
        let d = tmp("tree");
        std::fs::create_dir_all(d.join("Documents/sub")).unwrap();
        std::fs::create_dir_all(d.join("Library/Preferences")).unwrap();
        std::fs::write(d.join("Library/Preferences/com.x.plist"), "x").unwrap();
        for i in 0..5 {
            std::fs::write(d.join(format!("Documents/f{i}.txt")), "x").unwrap();
        }
        let (all, omitted) = tree(&d, &d, 4, 100);
        assert_eq!(omitted, 0);
        assert_eq!(all[0].rel, PathBuf::from("Documents"));
        assert_eq!(all[0].children, 6);
        assert_eq!(all[1].rel, PathBuf::from("Documents/sub"));
        assert!(all.iter().any(|e| e.mark == Some("prefs")));
        let (some, omitted) = tree(&d, &d, 4, 3);
        assert_eq!(some.len(), 3);
        assert_eq!(some.len() + omitted, all.len());
        let (shallow, _) = tree(&d, &d, 1, 100);
        assert_eq!(shallow.len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
