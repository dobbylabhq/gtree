//! 文件查看用哪种语法高亮:按扩展名 / 文件名认语言。名字用 gpui-component 高亮器认的
//! 写法,交给代码编辑器(`InputState::set_highlighter`)。

/// 按扩展名/文件名判断语言。名字要用高亮器认识的写法(见 `Language::from_name`)。
pub(crate) fn language_of(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    // 没有扩展名的常见文件按名字认
    match name {
        "Dockerfile" => return Some("dockerfile"),
        "Makefile" => return Some("make"),
        _ => {}
    }
    let ext = name.rsplit_once('.')?.1;
    Some(match ext {
        "rs" => "rust",
        "go" => "go",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        // TSX 单独一种:typescript 语法解析不了 JSX,标签部分会全乱
        "tsx" => "tsx",
        "json" | "jsonc" => "json",
        "md" | "markdown" | "mdx" => "markdown",
        "html" | "htm" => "html",
        "css" | "scss" => "css",
        "py" => "python",
        "sh" | "bash" | "zsh" => "bash",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "sql" => "sql",
        "lua" => "lua",
        "php" => "php",
        "kt" | "kts" => "kotlin",
        "zig" => "zig",
        "c" | "h" => "c",
        "cpp" | "cc" | "hpp" => "cpp",
        "rb" => "ruby",
        "swift" => "swift",
        "java" => "java",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 按扩展名与文件名认语言() {
        assert_eq!(language_of("crates/a/src/main.rs"), Some("rust"));
        assert_eq!(language_of("a/b/Dockerfile"), Some("dockerfile"));
        assert_eq!(language_of("x.ts"), Some("typescript"));
        assert_eq!(language_of("x.tsx"), Some("tsx"), "JSX 要 tsx 语法");
        assert_eq!(language_of("noext"), None);
        assert_eq!(language_of("a/b.unknownext"), None);
    }
}
