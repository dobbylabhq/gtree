//! 手机网页的静态文件:从一个目录提供,`.wasm` 用 `application/wasm`,有现成的 `.br` / `.gz` 就按 Accept-Encoding 给。

use std::path::{Component, Path, PathBuf};

pub struct Served {
    pub content_type: &'static str,
    pub encoding: Option<&'static str>,
    pub body: Vec<u8>,
    /// 页面本身不缓存(换了版本立刻生效);名字里带内容哈希的资源内容永远不变,手机可以长期缓存
    pub cacheable: bool,
}

pub fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") | Some("map") => "application/json; charset=utf-8",
        Some("webmanifest") => "application/manifest+json",
        Some("wasm") => "application/wasm",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// URL 路径 → 根目录下的文件。`..`、绝对路径、隐藏文件一律不认。
pub fn resolve(root: &Path, url_path: &str) -> Option<PathBuf> {
    let rel = url_path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    let mut out = root.to_path_buf();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(s) => {
                if s.to_string_lossy().starts_with('.') {
                    return None;
                }
                out.push(s)
            }
            _ => return None,
        }
    }
    Some(out)
}

fn accepts(accept_encoding: &str, enc: &str) -> bool {
    accept_encoding.split(',').any(|p| {
        let mut it = p.trim().split(';');
        it.next().is_some_and(|n| n.trim().eq_ignore_ascii_case(enc)) && !it.any(|q| q.trim().replace(' ', "") == "q=0")
    })
}

/// 路径里有没有内容哈希(nsh 打包的 `app.d8a0c884b4.js`、`browser.bddb1349e4/dom.js`):某一段里
/// 点号隔开的一节是 ≥8 位的十六进制。只有这样的才敢长期缓存 —— `foo.min.js` 这种换版本内容会变。
fn hashed(url_path: &str) -> bool {
    url_path.split('/').any(|seg| seg.split('.').skip(1).any(|p| p.len() >= 8 && p.bytes().all(|b| b.is_ascii_hexdigit())))
}

/// 读文件。先看有没有 `.br`(浏览器认 br 时)/ `.gz`,没有就给原文件。
pub fn serve(root: &Path, url_path: &str, accept_encoding: &str) -> Option<Served> {
    let path = resolve(root, url_path)?;
    let ct = content_type(&path);
    let cacheable = !ct.starts_with("text/html") && hashed(url_path);
    for (ext, enc) in [("br", "br"), ("gz", "gzip")] {
        if accepts(accept_encoding, enc) {
            let mut p = path.clone().into_os_string();
            p.push(".");
            p.push(ext);
            if let Ok(body) = std::fs::read(&p) {
                return Some(Served { content_type: ct, encoding: Some(enc), body, cacheable });
            }
        }
    }
    // 目录、读不了的当没有
    let md = std::fs::metadata(&path).ok()?;
    if !md.is_file() || md.len() > 64 * 1024 * 1024 {
        return None;
    }
    let body = std::fs::read(&path).ok()?;
    Some(Served { content_type: ct, encoding: None, body, cacheable })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 路径不能逃出根目录() {
        let root = Path::new("/srv/web");
        assert_eq!(resolve(root, "/").unwrap(), root.join("index.html"));
        assert_eq!(resolve(root, "/a/b.js").unwrap(), root.join("a/b.js"));
        assert!(resolve(root, "/../etc/passwd").is_none());
        assert!(resolve(root, "/a/../../x").is_none());
        assert!(resolve(root, "//etc/passwd").is_some_and(|p| p.starts_with(root)));
        assert!(resolve(root, "/.env").is_none());
        assert!(resolve(root, "/a/.git/config").is_none());
    }

    #[test]
    fn 类型() {
        assert_eq!(content_type(Path::new("x.wasm")), "application/wasm");
        assert!(content_type(Path::new("x.js")).starts_with("text/javascript"));
        assert_eq!(content_type(Path::new("x.bin")), "application/octet-stream");
    }

    #[test]
    fn 带哈希才长期缓存() {
        assert!(hashed("/app.d8a0c884b4.js"));
        assert!(hashed("/browser.bddb1349e4/dom.js"));
        assert!(hashed("/nsh.0bf0c5a3b4.wasm"));
        assert!(!hashed("/foo.min.js"));
        assert!(!hashed("/manifest.webmanifest"));
        assert!(!hashed("/assets/logo.png"));
    }

    #[test]
    fn 编码协商() {
        assert!(accepts("gzip, deflate, br", "br"));
        assert!(accepts("gzip;q=1.0, br;q=0.5", "br"));
        assert!(!accepts("gzip", "br"));
        assert!(!accepts("br;q=0, gzip", "br"));
    }
}
