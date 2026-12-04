//! 文件路径的模糊匹配(Cmd+P 快速跳转用)。
//!
//! 规则是子序列匹配:query 的字符按顺序出现在路径里即算命中,不要求连续。
//! 打分偏向「像在找文件名」的直觉:
//!   - 命中**文件名**部分比命中中间目录更值钱(输 `main` 想要的是 `main.rs`,
//!     不是 `src/main/foo.txt`)
//!   - **连续**命中比散落命中值钱
//!   - 命中**词首**(路径分隔符、`_`、`-`、`.` 之后,或驼峰拐点)额外加分,
//!     这让 `ass` 能优先匹配到 `agent_session.rs` 而不是 `class.rs`
//!
//! 大小写不敏感;query 全小写时也能匹配大写字母(常见输入习惯)。

/// 一次匹配的结果。分数越大越靠前。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub score: i32,
    /// 命中位置在**原字符串的字节偏移**,用于高亮
    pub first: usize,
}

/// 匹配单条路径。返回 `None` 表示没命中。
///
/// **先只拿文件名匹配,不成再退回全路径**。原因是这里用的是贪心匹配(一遍扫过去,
/// 每个 query 字符吃掉最早遇到的那个),在全路径上会被前面的目录名抢走字符 ——
/// 比如 `ass` 匹配 `crates/gtree-core/src/agent_session.rs` 时,第一个 `a` 会被
/// `cr(a)tes` 吃掉,根本走不到 `agent_session`,分数反而输给 `class.rs`。
/// 真正的解法是 DP(fzf 那样),但对「按文件名找文件」这个主场景,先试文件名
/// 就足够了,而且更快。
pub fn match_path(query: &str, path: &str) -> Option<Match> {
    if query.is_empty() {
        return Some(Match { score: 0, first: 0 });
    }
    let name_start = path.rfind('/').map_or(0, |i| i + 1);
    // 无论有没有目录前缀都先试文件名 —— 顶层文件(main.rs)的文件名就是整条路径,
    // 少给这笔加成的话它会输给深层的同名文件
    if let Some(m) = greedy(query, &path[name_start..]) {
        return Some(Match {
            // 命中文件名比命中路径更值钱,给一笔固定加成
            score: m.score + 30 - (path.len() / 16) as i32,
            first: name_start + m.first,
        });
    }
    if name_start == 0 {
        return None; // 全路径即文件名,上面已经试过
    }
    greedy(query, path).map(|m| Match {
        score: m.score - (path.len() / 16) as i32,
        first: m.first,
    })
}

/// 一遍扫过去的贪心匹配。`text` 可以是整条路径,也可以只是文件名。
fn greedy(query: &str, text: &str) -> Option<Match> {
    let q: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let path = text;
    // 只匹配文件名时 name_start 为 0,「落在文件名里」的加分自然对每个字符都成立
    let name_start = path.rfind('/').map_or(0, |i| i + 1);

    let mut qi = 0;
    let mut score = 0i32;
    let mut first = None;
    let mut prev_hit: Option<usize> = None;

    for (idx, (byte_off, ch)) in chars.iter().enumerate() {
        if qi >= q.len() {
            break;
        }
        let lower = ch.to_lowercase().next().unwrap_or(*ch);
        if lower != q[qi] {
            continue;
        }
        // 命中
        if first.is_none() {
            first = Some(*byte_off);
        }
        score += 1;
        if *byte_off >= name_start {
            score += 8; // 落在文件名里
        }
        // 注意 idx > 0:`Some(idx - 1)` 会在比较前求值,首字符命中时会下溢
        if idx > 0 && prev_hit == Some(idx - 1) {
            score += 8; // 与上一次命中连续
        }
        if is_boundary(&chars, idx) {
            score += 8; // 词首
            if prev_hit.is_none() {
                // 首字符就落在词首:`ass` 找 `agent_session.rs` 这类缩写用法的关键信号
                score += 8;
            }
        }
        prev_hit = Some(idx);
        qi += 1;
    }

    if qi < q.len() {
        return None; // 没把 query 走完
    }
    Some(Match {
        score,
        first: first.unwrap_or(0),
    })
}

/// 该位置是否是一个「词」的开头:分隔符之后,或驼峰拐点。
fn is_boundary(chars: &[(usize, char)], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = chars[idx - 1].1;
    if matches!(prev, '/' | '_' | '-' | '.' | ' ') {
        return true;
    }
    prev.is_lowercase() && chars[idx].1.is_uppercase()
}

/// 在候选里筛出命中项,按分数降序;分数相同按路径字典序,保证结果稳定。
pub fn rank<'a, I: IntoIterator<Item = &'a str>>(query: &str, items: I) -> Vec<(&'a str, Match)> {
    let mut hits: Vec<(&str, Match)> = items
        .into_iter()
        .filter_map(|p| match_path(query, p).map(|m| (p, m)))
        .collect();
    hits.sort_by(|a, b| b.1.score.cmp(&a.1.score).then_with(|| a.0.cmp(b.0)));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best(query: &str, items: &[&str]) -> String {
        rank(query, items.iter().copied())
            .first()
            .map(|(p, _)| p.to_string())
            .unwrap_or_default()
    }

    #[test]
    fn 文件名命中优先于目录命中() {
        let items = ["src/main/foo.txt", "src/main.rs"];
        assert_eq!(best("main", &items), "src/main.rs");
    }

    #[test]
    fn 连续命中优先于散落命中() {
        // 刻意避开词首:两者的命中都不在词首,只比「连不连续」
        let items = ["xaxbxcx.rs", "xabcx.rs"];
        assert_eq!(best("abc", &items), "xabcx.rs");
    }

    #[test]
    fn 词首权重高于连续_这是取舍不是疏漏() {
        // `ass` 找 `agent_session.rs`(词首缩写)比找 `class.rs`(连续的 a-s-s)更符合直觉。
        // 代价是全由词首组成的散落串(如 `c_h_a_t.rs` 对 `chat`)会排在连续串之前 ——
        // 那种文件名现实中罕见,不值得为它牺牲缩写匹配。
        assert!(
            match_path("ass", "src/agent_session.rs").unwrap().score
                > match_path("ass", "src/class.rs").unwrap().score
        );
    }

    #[test]
    fn 词首缩写能匹配到() {
        // 输 ass 想找 agent_session.rs
        let items = ["crates/gtree-core/src/agent_session.rs", "src/class.rs"];
        assert_eq!(best("ass", &items), "crates/gtree-core/src/agent_session.rs");
    }

    #[test]
    fn 大小写不敏感且能匹配驼峰() {
        assert!(match_path("rv", "src/RootView.rs").is_some());
        assert!(match_path("ROOT", "src/root.rs").is_some());
    }

    #[test]
    fn 没走完_query_就是没命中() {
        assert!(match_path("xyz", "src/main.rs").is_none());
        // 顺序不对也不算命中
        assert!(match_path("niam", "src/main.rs").is_none());
    }

    #[test]
    fn 空_query_全部保留() {
        let items = ["a.rs", "b.rs"];
        assert_eq!(rank("", items.iter().copied()).len(), 2);
    }

    #[test]
    fn 同分时按路径排序保证稳定() {
        let items = ["b/x.rs", "a/x.rs"];
        let r = rank("x", items.iter().copied());
        assert_eq!(r[0].0, "a/x.rs", "同分要有确定顺序,否则列表会跳");
    }

    #[test]
    fn 浅层路径略优于深层() {
        let items = ["a/b/c/d/e/main.rs", "main.rs"];
        assert_eq!(best("main", &items), "main.rs");
    }

    #[test]
    fn 命中位置用于高亮() {
        let m = match_path("main", "src/main.rs").unwrap();
        assert_eq!(&"src/main.rs"[m.first..m.first + 4], "main");
    }
}
