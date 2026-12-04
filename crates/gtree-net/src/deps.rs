//! 项目依赖自动识别:扫各项目的清单文件,找出指向**其他已登记项目**的依赖。
//!
//! 只关心项目之间的边,不关心第三方库 —— agent 要知道的是「我改的这个 crate,隔壁哪个
//! 项目在用」,不是 serde 的版本。认得这几种:
//! - **Cargo**:`path = "../x"` 指向另一个项目目录;`git = "…"` 与另一个项目的 origin 相同;
//! - **npm**:`file:` / `link:` 指向另一个项目;包名等于另一个项目里某个 package.json 的 `name`;
//! - **Go**:`require` 的模块路径等于另一个项目的 `module`;`replace … => ../x`。
//!
//! 清单里看不出来的依赖(网站调后端的 HTTP 接口)由用户手动声明,存在账本里。

use crate::ledger::{DepEdge, DepKind};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// 往下找清单文件的最大深度(monorepo 的 crates/xxx、packages/xxx 够用)。
const MAX_DEPTH: usize = 4;
/// 不进去找的目录:构建产物、依赖目录、版本库。
const SKIP_DIRS: &[&str] = &["target", "node_modules", ".git", "dist", "build", "vendor", ".next", "out"];

/// 一个项目对外的「身份」:别人可能通过这些名字引用它。
#[derive(Debug, Default)]
struct Identity {
    cargo: BTreeSet<String>,
    npm: BTreeSet<String>,
    go: BTreeSet<String>,
    /// origin 远端,归一化后(host/owner/repo)
    origin: Option<String>,
}

/// 识别 `roots` 之间的依赖边。每个 root 是一个项目的 workspace 根。
pub fn detect(roots: &[PathBuf]) -> Vec<DepEdge> {
    let roots: Vec<PathBuf> = roots.iter().map(|r| canon(r)).collect();
    let manifests: Vec<Vec<PathBuf>> = roots.iter().map(|r| find_manifests(r)).collect();
    let ids: Vec<Identity> = roots
        .iter()
        .zip(&manifests)
        .map(|(r, ms)| identity(r, ms))
        .collect();

    let mut edges: Vec<DepEdge> = Vec::new();
    let mut push = |from: &Path, to: &Path, via: String| {
        if from == to {
            return;
        }
        let e = DepEdge { from: from.to_path_buf(), to: to.to_path_buf(), kind: DepKind::Auto, via };
        if !edges.contains(&e) {
            edges.push(e);
        }
    };
    // 某个路径落在哪个项目里
    let owner = |p: &Path| -> Option<&PathBuf> {
        let p = canon(p);
        roots.iter().filter(|r| p.starts_with(r)).max_by_key(|r| r.as_os_str().len())
    };

    for (i, root) in roots.iter().enumerate() {
        for m in &manifests[i] {
            let dir = m.parent().unwrap_or(root);
            let file = m.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let Ok(text) = std::fs::read_to_string(m) else { continue };
            match file {
                "Cargo.toml" => {
                    for d in cargo_deps(&text) {
                        if let Some(p) = &d.path {
                            if let Some(to) = owner(&dir.join(p)) {
                                push(root, to, format!("Cargo path 依赖 {}", d.name));
                            }
                        }
                        if let Some(url) = &d.git {
                            let u = normalize_url(url);
                            for (j, id) in ids.iter().enumerate() {
                                if j != i && id.origin.as_deref() == Some(u.as_str()) {
                                    push(root, &roots[j], format!("Cargo git 依赖 {}", d.name));
                                }
                            }
                        }
                    }
                }
                "package.json" => {
                    for (name, spec) in npm_deps(&text) {
                        let local = spec
                            .strip_prefix("file:")
                            .or_else(|| spec.strip_prefix("link:"))
                            .or_else(|| spec.strip_prefix("portal:"));
                        if let Some(p) = local {
                            if let Some(to) = owner(&dir.join(p)) {
                                push(root, to, format!("npm 本地依赖 {name}"));
                            }
                            continue;
                        }
                        // git 地址形式:git+https://… / git@… / github:owner/repo
                        if let Some(url) = npm_git_url(&spec) {
                            let u = normalize_url(&url);
                            for (j, id) in ids.iter().enumerate() {
                                if j != i && id.origin.as_deref() == Some(u.as_str()) {
                                    push(root, &roots[j], format!("npm git 依赖 {name}"));
                                }
                            }
                            continue;
                        }
                        // 按包名匹配只认带 scope 的(@公司/包)。不带 scope 的名字太容易撞上
                        // 公共包 —— 实测有仓库的根 package.json 就叫 "typescript",
                        // 于是所有用 TypeScript 的项目都被连了过去
                        if !name.starts_with('@') {
                            continue;
                        }
                        for (j, id) in ids.iter().enumerate() {
                            if j != i && id.npm.contains(&name) {
                                push(root, &roots[j], format!("npm 依赖 {name}"));
                            }
                        }
                    }
                }
                "go.mod" => {
                    let (requires, replaces) = go_deps(&text);
                    for (module, target) in &replaces {
                        if let Some(to) = owner(&dir.join(target)) {
                            push(root, to, format!("Go replace {module}"));
                        }
                    }
                    for module in requires {
                        for (j, id) in ids.iter().enumerate() {
                            if j != i && id.go.contains(&module) {
                                push(root, &roots[j], format!("Go 依赖 {module}"));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    edges
}

fn canon(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// 在项目里找清单文件(限深度、跳过构建产物与依赖目录)。
fn find_manifests(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth < MAX_DEPTH && !SKIP_DIRS.contains(&name.as_ref()) && !name.starts_with('.') {
                    stack.push((path, depth + 1));
                }
            } else if matches!(name.as_ref(), "Cargo.toml" | "package.json" | "go.mod") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn identity(root: &Path, manifests: &[PathBuf]) -> Identity {
    let mut id = Identity { origin: origin_url(root).map(|u| normalize_url(&u)), ..Default::default() };
    for m in manifests {
        let Ok(text) = std::fs::read_to_string(m) else { continue };
        match m.file_name().and_then(|n| n.to_str()) {
            Some("Cargo.toml") => {
                if let Ok(t) = toml::from_str::<toml::Table>(&text) {
                    if let Some(n) = t.get("package").and_then(|p| p.get("name")).and_then(|n| n.as_str()) {
                        id.cargo.insert(n.to_string());
                    }
                }
            }
            Some("package.json") => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(n) = v.get("name").and_then(|n| n.as_str()) {
                        id.npm.insert(n.to_string());
                    }
                }
            }
            Some("go.mod") => {
                if let Some(line) = text.lines().find(|l| l.trim_start().starts_with("module ")) {
                    id.go.insert(line.trim_start()["module ".len()..].trim().trim_matches('"').to_string());
                }
            }
            _ => {}
        }
    }
    id
}

/// 读 `.git/config` 里 origin 的 url(worktree 根的 `.git` 可能是文件,走 gix 更稳)。
fn origin_url(root: &Path) -> Option<String> {
    let repo = gix::open(root).ok()?;
    let remote = repo.find_remote("origin").ok()?;
    let url = remote.url(gix::remote::Direction::Fetch)?;
    Some(url.to_bstring().to_string())
}

/// 远端地址归一化成 `host/owner/repo`,https / ssh / scp 写法得到同一个结果。
pub fn normalize_url(url: &str) -> String {
    let mut u = url.trim().to_lowercase();
    for p in ["https://", "http://", "ssh://", "git://", "git+ssh://", "git+https://"] {
        if let Some(rest) = u.strip_prefix(p) {
            u = rest.to_string();
            break;
        }
    }
    if let Some(at) = u.find('@') {
        if !u[..at].contains('/') {
            u = u[at + 1..].to_string();
        }
    }
    // scp 写法 host:owner/repo → host/owner/repo(端口号 host:22/… 也一并去掉)
    if let Some(colon) = u.find(':') {
        let (host, rest) = u.split_at(colon);
        let rest = rest[1..].trim_start_matches(|c: char| c.is_ascii_digit());
        u = format!("{host}/{}", rest.trim_start_matches('/'));
    }
    u.trim_end_matches('/').trim_end_matches(".git").to_string()
}

/// npm 依赖写成 git 地址时取出地址;普通版本号返回 None。
fn npm_git_url(spec: &str) -> Option<String> {
    let s = spec.split('#').next().unwrap_or(spec);
    if let Some(rest) = s.strip_prefix("github:") {
        return Some(format!("github.com/{rest}"));
    }
    if let Some(rest) = s.strip_prefix("git+") {
        return Some(rest.to_string());
    }
    if s.starts_with("git@") || s.starts_with("git://") || (s.starts_with("https://") && s.ends_with(".git")) {
        return Some(s.to_string());
    }
    None
}

struct CargoDep {
    name: String,
    path: Option<String>,
    git: Option<String>,
}

fn cargo_deps(text: &str) -> Vec<CargoDep> {
    let Ok(t) = toml::from_str::<toml::Table>(text) else { return vec![] };
    let mut tables: Vec<&toml::Table> = Vec::new();
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(d) = t.get(key).and_then(|v| v.as_table()) {
            tables.push(d);
        }
    }
    if let Some(d) = t.get("workspace").and_then(|w| w.get("dependencies")).and_then(|v| v.as_table()) {
        tables.push(d);
    }
    if let Some(targets) = t.get("target").and_then(|v| v.as_table()) {
        for (_, tv) in targets {
            for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
                if let Some(d) = tv.get(key).and_then(|v| v.as_table()) {
                    tables.push(d);
                }
            }
        }
    }
    let mut out = Vec::new();
    for table in tables {
        for (name, spec) in table {
            let Some(spec) = spec.as_table() else { continue };
            let s = |k: &str| spec.get(k).and_then(|v| v.as_str()).map(str::to_string);
            let (path, git) = (s("path"), s("git"));
            if path.is_some() || git.is_some() {
                // `foo = { package = "real-name", … }`:展示真实包名
                let shown = s("package").unwrap_or_else(|| name.clone());
                out.push(CargoDep { name: shown, path, git });
            }
        }
    }
    out
}

fn npm_deps(text: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else { return vec![] };
    let mut out = Vec::new();
    for key in ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"] {
        if let Some(obj) = v.get(key).and_then(|d| d.as_object()) {
            for (name, spec) in obj {
                out.push((name.clone(), spec.as_str().unwrap_or_default().to_string()));
            }
        }
    }
    out
}

/// (require 的模块, replace 的 (模块, 本地路径))
fn go_deps(text: &str) -> (Vec<String>, Vec<(String, String)>) {
    let mut requires = Vec::new();
    let mut replaces = Vec::new();
    let mut block: Option<&str> = None;
    for raw in text.lines() {
        let line = raw.split("//").next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        if line == ")" {
            block = None;
            continue;
        }
        let (kind, body) = if let Some(b) = block {
            (b, line)
        } else if let Some(rest) = line.strip_prefix("require") {
            let rest = rest.trim();
            if rest == "(" {
                block = Some("require");
                continue;
            }
            ("require", rest)
        } else if let Some(rest) = line.strip_prefix("replace") {
            let rest = rest.trim();
            if rest == "(" {
                block = Some("replace");
                continue;
            }
            ("replace", rest)
        } else {
            continue;
        };
        match kind {
            "require" => {
                if let Some(m) = body.split_whitespace().next() {
                    requires.push(m.to_string());
                }
            }
            "replace" => {
                if let Some((left, right)) = body.split_once("=>") {
                    let module = left.split_whitespace().next().unwrap_or_default().to_string();
                    let target = right.split_whitespace().next().unwrap_or_default();
                    if target.starts_with('.') || target.starts_with('/') {
                        replaces.push((module, target.to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    (requires, replaces)
}

/// 依赖图上的邻居:谁依赖 `root`(上游改动会影响它们)、`root` 依赖谁。
pub fn neighbors<'a>(edges: &'a [DepEdge], root: &Path) -> (Vec<&'a DepEdge>, Vec<&'a DepEdge>) {
    let dependents = edges.iter().filter(|e| e.to == root).collect();
    let dependencies = edges.iter().filter(|e| e.from == root).collect();
    (dependents, dependencies)
}

/// 按项目把边分组(给 CLI / 视图用)。
pub fn by_project(edges: &[DepEdge]) -> HashMap<PathBuf, Vec<&DepEdge>> {
    let mut m: HashMap<PathBuf, Vec<&DepEdge>> = HashMap::new();
    for e in edges {
        m.entry(e.from.clone()).or_default().push(e);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    #[test]
    fn url_forms_normalize_equal() {
        let want = "github.com/tzyito/gtree";
        for u in [
            "https://github.com/Tzyito/gtree.git",
            "git@github.com:Tzyito/gtree.git",
            "ssh://git@github.com:22/Tzyito/gtree",
            "https://user@github.com/Tzyito/gtree/",
        ] {
            assert_eq!(normalize_url(u), want, "{u}");
        }
    }

    #[test]
    fn go_mod_parsing() {
        let (req, rep) = go_deps(
            "module example.com/app\n\nrequire (\n\texample.com/lib v1.2.0 // indirect\n\tgithub.com/x/y v0.1.0\n)\nrequire example.com/one v1.0.0\nreplace example.com/lib => ../lib\n",
        );
        assert_eq!(req, ["example.com/lib", "github.com/x/y", "example.com/one"]);
        assert_eq!(rep, [("example.com/lib".to_string(), "../lib".to_string())]);
    }

    #[test]
    fn detects_cross_project_edges() {
        let base = std::env::temp_dir().join(format!("gtree-deps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (core, app, web, api) = (base.join("core"), base.join("app"), base.join("web"), base.join("api"));
        // Rust:app 的子 crate 用 path 依赖 core 里的 crate
        write(&core.join("crates/core-lib/Cargo.toml"), "[package]\nname = \"core-lib\"\nversion = \"0.1.0\"\n");
        write(
            &app.join("crates/ui/Cargo.toml"),
            "[package]\nname = \"ui\"\n[dependencies]\nserde = \"1\"\ncore-lib = { path = \"../../../core/crates/core-lib\" }\n",
        );
        // npm:web 按包名依赖 api 的 sdk 包
        write(&api.join("packages/sdk/package.json"), r#"{"name":"@acme/sdk"}"#);
        write(&web.join("package.json"), r#"{"name":"web","dependencies":{"@acme/sdk":"^1.0.0","react":"18"}}"#);
        // 不带 scope 的包名撞上公共包(根 package.json 叫 typescript)不算
        write(&core.join("package.json"), r#"{"name":"typescript"}"#);
        write(&app.join("package.json"), r#"{"name":"app","devDependencies":{"typescript":"^5"}}"#);
        // node_modules 里的清单不算
        write(&web.join("node_modules/@acme/sdk/package.json"), r#"{"name":"@acme/sdk"}"#);

        let edges = detect(&[core.clone(), app.clone(), web.clone(), api.clone()]);
        let has = |f: &Path, t: &Path, via: &str| {
            edges.iter().any(|e| e.from == canon(f) && e.to == canon(t) && e.via == via)
        };
        assert!(has(&app, &core, "Cargo path 依赖 core-lib"), "{edges:#?}");
        assert!(has(&web, &api, "npm 依赖 @acme/sdk"), "{edges:#?}");
        assert_eq!(edges.len(), 2, "{edges:#?}");
        let _ = std::fs::remove_dir_all(base);
    }
}
