//! 设置面板的搜索:按设置项名字 + 关键词 + 所属分类名找,三种语言都认。
//!
//! 纯函数、不碰 GPUI,方便单测。结果:名字里含查询的分类在前(跳过去不定位到某一项),
//! 然后是设置项(按 `Item::ALL` 的顺序,和界面上的顺序一致)。

use super::{Item, Section};
use crate::i18n::settings_nav::{SettingsNav, EN, JA, ZH};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Hit {
    Cat(Section),
    Item(Item),
}

impl Hit {
    pub fn section(self) -> Section {
        match self {
            Hit::Cat(s) => s,
            Hit::Item(i) => i.section(),
        }
    }
}

const ALL_LANGS: [&SettingsNav; 3] = [&EN, &JA, &ZH];

/// 查询按空白切成几个词,每个词都要在某一项的「三语名字 + 三语关键词 + 三语分类名」里出现(不分大小写)。
pub(crate) fn search(query: &str) -> Vec<Hit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return vec![];
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut out: Vec<Hit> = Section::ALL
        .into_iter()
        .filter(|s| ALL_LANGS.iter().any(|l| l.cats[*s as usize].to_lowercase().contains(&q)))
        .map(Hit::Cat)
        .collect();
    for item in Item::ALL {
        let hay = haystack(item);
        if words.iter().all(|w| hay.contains(w)) {
            out.push(Hit::Item(item));
        }
    }
    out
}

fn haystack(item: Item) -> String {
    let mut s = String::new();
    for l in ALL_LANGS {
        let (title, kw) = l.items[item as usize];
        s.push_str(title);
        s.push(' ');
        s.push_str(kw);
        s.push(' ');
        s.push_str(l.cats[item.section() as usize]);
        s.push(' ');
    }
    s.to_lowercase()
}

/// 名字里第一处匹配(查询整串,不分大小写)的字节范围,给结果高亮用。
/// 大小写转换改变了字节长度(少数非 ASCII 字符)时不高亮,免得切到字符中间。
pub(crate) fn highlight(title: &str, query: &str) -> Option<std::ops::Range<usize>> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let lower = title.to_lowercase();
    if lower.len() != title.len() {
        return None;
    }
    let start = lower.find(&q)?;
    let end = start + q.len();
    (title.is_char_boundary(start) && title.is_char_boundary(end)).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::{highlight, search, Hit};
    use crate::views::settings::{Item, Section};

    #[test]
    fn empty_query_finds_nothing() {
        assert!(search("").is_empty());
        assert!(search("   ").is_empty());
    }

    #[test]
    fn finds_by_title_and_keyword_in_any_language() {
        // 名字
        assert!(search("语言").contains(&Hit::Item(Item::Language)));
        // 关键词
        assert!(search("tailscale").contains(&Hit::Item(Item::RemoteMethod)));
        // 不是当前语言的名字也认
        assert!(search("uninstall").contains(&Hit::Item(Item::Uninstall)));
        assert!(search("アンインストール").contains(&Hit::Item(Item::Uninstall)));
        assert!(search("卸载").contains(&Hit::Item(Item::Uninstall)));
        // 不分大小写
        assert!(search("CLAUDE").contains(&Hit::Item(Item::Claude)));
    }

    #[test]
    fn every_word_must_match() {
        let hits = search("hook 高级");
        assert!(hits.contains(&Hit::Item(Item::Hooks)));
        assert!(!hits.contains(&Hit::Item(Item::Language)));
        assert!(search("语言 废纸篓").is_empty());
    }

    #[test]
    fn categories_come_first() {
        let hits = search("远程");
        assert_eq!(hits.first(), Some(&Hit::Cat(Section::Remote)));
        // 分类名也算进每一项的关键词:「远程控制」下的项都能搜到
        assert!(hits.contains(&Hit::Item(Item::Devices)));
    }

    #[test]
    fn advanced_items_point_at_agent_page() {
        let hit = search("mcp").into_iter().find(|h| *h == Hit::Item(Item::Mcp)).unwrap();
        assert_eq!(hit.section(), Section::Agent);
        assert!(Item::Mcp.advanced());
        assert!(!Item::AgentArgs.advanced());
    }

    #[test]
    fn every_item_findable_by_its_own_title() {
        for lang in [&crate::i18n::settings_nav::EN, &crate::i18n::settings_nav::JA, &crate::i18n::settings_nav::ZH] {
            for item in Item::ALL {
                let title = lang.items[item as usize].0;
                assert!(search(title).contains(&Hit::Item(item)), "{title}");
            }
        }
    }

    /// 分类直达(`GTREE_OPEN_SETTINGS=<分类>`、记住的上次分类)靠 key 来回转;Item 的顺序要和文案表对得上
    #[test]
    fn section_keys_round_trip_and_item_order() {
        for s in Section::ALL {
            assert_eq!(Section::from_key(s.key()), Some(s));
        }
        assert_eq!(Section::from_key("nope"), None);
        for (i, s) in Section::ALL.into_iter().enumerate() {
            assert_eq!(s as usize, i);
        }
        for (i, item) in Item::ALL.into_iter().enumerate() {
            assert_eq!(item as usize, i, "{item:?}");
        }
        // 每一类至少有一项能搜到
        for s in Section::ALL {
            assert!(Item::ALL.iter().any(|i| i.section() == s), "{s:?}");
        }
    }

    #[test]
    fn highlight_range() {
        assert_eq!(highlight("Claude Code 连接", "code"), Some(7..11));
        assert_eq!(highlight("删除 gtree", "gtree"), Some(7..12));
        assert_eq!(highlight("语言", "x"), None);
    }
}
