//! 插件:可以在设置里单独开关的功能(Markdown 预览、PDF 预览…)。
//!
//! 现在的插件都是**内置**的,而且不增加包体积:Markdown 用 gpui-component 自带的渲染,
//! PDF 用系统的 CoreGraphics。所以默认全开(用户心智最低:不用先去设置里装才能看 `.md`),
//! 设置里能关掉 —— 关了就不出现在文件页和 ⌘⇧P 里。
//!
//! 以后要是有带大型库的插件,做法是**独立的小程序**按需下载(签名校验)、gtree 通过标准输入输出
//! 跟它说话 —— Rust 没有稳定 ABI,不能在运行时往自己进程里加载代码。到那时插件页那一项从
//! 开关变成「安装」,其余不变。

pub mod pdf;

use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Plugin {
    MarkdownPreview,
    PdfPreview,
}

impl Plugin {
    pub const ALL: [Plugin; 2] = [Plugin::MarkdownPreview, Plugin::PdfPreview];

    /// 存在 `~/.gtree/settings.json` 里的键。值是 0(关)/ 1(开),没有 = 默认开
    fn key(self) -> &'static str {
        match self {
            Plugin::MarkdownPreview => "plugin.markdown-preview",
            Plugin::PdfPreview => "plugin.pdf-preview",
        }
    }

    pub fn name(self) -> &'static str {
        let p = &crate::i18n::t().plugins;
        match self {
            Plugin::MarkdownPreview => p.markdown_name,
            Plugin::PdfPreview => p.pdf_name,
        }
    }

    pub fn desc(self) -> &'static str {
        let p = &crate::i18n::t().plugins;
        match self {
            Plugin::MarkdownPreview => p.markdown_desc,
            Plugin::PdfPreview => p.pdf_desc,
        }
    }

    /// 这台机器上能不能用(PDF 渲染目前只接了 macOS 的)
    pub fn supported(self) -> bool {
        match self {
            Plugin::MarkdownPreview => true,
            Plugin::PdfPreview => pdf::supported(),
        }
    }

    /// 开着且能用。渲染时每帧都会问,所以读一次就缓存(设置面板改的时候顺手更新)
    pub fn enabled(self) -> bool {
        self.supported() && cache()[self as usize]
    }

    pub fn set_enabled(self, on: bool) {
        crate::prefs::set_i64(self.key(), on as i64);
        if let Ok(mut c) = CACHE.lock() {
            if let Some(c) = c.as_mut() {
                c[self as usize] = on;
            }
        }
    }
}

static CACHE: Mutex<Option<[bool; 2]>> = Mutex::new(None);

fn cache() -> [bool; 2] {
    let Ok(mut c) = CACHE.lock() else { return [true; 2] };
    *c.get_or_insert_with(|| Plugin::ALL.map(|p| crate::prefs::get_i64(p.key()).is_none_or(|v| v != 0)))
}

/// 这个文件由哪个插件来预览(没有、或那个插件关着,就按普通文本 / 图片打开)。
pub fn viewer_for(path: &str) -> Option<Plugin> {
    kind_of(path).filter(|p| p.enabled())
}

/// 按扩展名归给哪个插件(不管开没开)。
fn kind_of(path: &str) -> Option<Plugin> {
    let lower = path.to_lowercase();
    Some(if lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".mdx") {
        Plugin::MarkdownPreview
    } else if lower.ends_with(".pdf") {
        Plugin::PdfPreview
    } else {
        return None;
    })
}

#[cfg(test)]
mod tests {
    use super::{kind_of, Plugin};

    #[test]
    fn 按扩展名找预览插件() {
        assert_eq!(kind_of("docs/README.md"), Some(Plugin::MarkdownPreview));
        assert_eq!(kind_of("a/B.MARKDOWN"), Some(Plugin::MarkdownPreview));
        assert_eq!(kind_of("x/manual.PDF"), Some(Plugin::PdfPreview));
        assert_eq!(kind_of("src/main.rs"), None);
        assert_eq!(kind_of("notes.md.bak"), None);
    }
}
