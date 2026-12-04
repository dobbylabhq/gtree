//! 快速打开(⌘P)与全局查找(⌘⇧F)。

pub struct Find {
    pub searching: &'static str,
    /// 全局查找的统计:(命中处数, 处数是否没数完, 文件数, 文件数是否没数完)
    pub summary: fn(usize, bool, usize, bool) -> String,
    /// 搜的是哪个 worktree
    pub scope: fn(&str) -> String,
    /// 命中太多、只列出前几百处时的提示
    pub truncated: fn(usize) -> String,
    pub no_match: &'static str,
    pub type_to_search: &'static str,
    pub failed: fn(&str) -> String,
    pub opt_case: &'static str,
    pub opt_word: &'static str,
    pub opt_regex: &'static str,
    /// 正则写错时搜索框下的提示(参数是 git 给的原因)
    pub bad_regex: fn(&str) -> String,
    pub opt_changed: &'static str,
    pub opt_changed_tip: &'static str,
    pub ph_files: &'static str,
    pub files_tip: &'static str,
    pub key_select: &'static str,
    pub key_open: &'static str,
    pub key_close: &'static str,
    pub no_matching_files: &'static str,
    /// 终端里的查找条(⌘F)
    pub ph_terminal: &'static str,
    pub term_prev: &'static str,
    pub term_next: &'static str,
}

pub const EN: Find = Find {
    searching: "Searching…",
    summary: |n, more, files, files_more| {
        let p = |b: bool| if b { "+" } else { "" };
        let hits = if n == 1 && !more { "1 match".to_string() } else { format!("{n}{} matches", p(more)) };
        let files = if files == 1 && !files_more { "1 file".to_string() } else { format!("{files}{} files", p(files_more)) };
        format!("{hits} · {files}")
    },
    scope: |wt| format!("in {wt}"),
    truncated: |n| format!("Showing the first {n} — narrow the search to see the rest"),
    no_match: "No matches",
    type_to_search: "Type to search all files",
    failed: |e| format!("Search failed: {e}"),
    opt_case: "Match case",
    opt_word: "Match whole word",
    opt_regex: "Use regular expression",
    bad_regex: |why| format!("Invalid regular expression: {why}"),
    opt_changed: "Changed",
    opt_changed_tip: "Only search files with uncommitted changes",
    ph_files: "Files: *.rs  !tests",
    files_tip: "Which files to search. Separate with spaces; ! excludes. E.g. *.rs  src  !tests",
    key_select: "↑↓ select",
    key_open: "↩ open",
    key_close: "esc close",
    no_matching_files: "No matching files",
    ph_terminal: "Find in terminal",
    term_prev: "Previous (↩)",
    term_next: "Next (⇧↩)",
};

pub const JA: Find = Find {
    searching: "検索中…",
    summary: |n, more, files, files_more| {
        let p = |b: bool| if b { "+" } else { "" };
        format!("{n}{} 件 · {files}{} ファイル", p(more), p(files_more))
    },
    scope: |wt| format!("{wt} 内"),
    truncated: |n| format!("先頭の {n} 件のみ表示 — 条件を絞ると残りも見られます"),
    no_match: "一致なし",
    type_to_search: "入力するとすべてのファイルを検索します",
    failed: |e| format!("検索に失敗しました:{e}"),
    opt_case: "大文字と小文字を区別",
    opt_word: "単語単位で検索",
    opt_regex: "正規表現を使用",
    bad_regex: |why| format!("正規表現が正しくありません:{why}"),
    opt_changed: "変更あり",
    opt_changed_tip: "未コミットの変更があるファイルだけを検索",
    ph_files: "ファイル:*.rs  !tests",
    files_tip: "検索するファイル。スペース区切り、! で除外。例:*.rs  src  !tests",
    key_select: "↑↓ 選択",
    key_open: "↩ 開く",
    key_close: "esc 閉じる",
    no_matching_files: "一致するファイルはありません",
    ph_terminal: "ターミナル内を検索",
    term_prev: "前へ(↩)",
    term_next: "次へ(⇧↩)",
};

pub const ZH: Find = Find {
    searching: "搜索中…",
    summary: |n, more, files, files_more| {
        let p = |b: bool| if b { "+" } else { "" };
        format!("{n}{} 处 · {files}{} 个文件", p(more), p(files_more))
    },
    scope: |wt| format!("在 {wt}"),
    truncated: |n| format!("只列出前 {n} 处 —— 缩小范围可看到其余的"),
    no_match: "没有匹配",
    type_to_search: "输入即可在所有文件中搜索",
    failed: |e| format!("搜索失败:{e}"),
    opt_case: "区分大小写",
    opt_word: "全词匹配",
    opt_regex: "使用正则表达式",
    bad_regex: |why| format!("正则写得不对:{why}"),
    opt_changed: "已改动",
    opt_changed_tip: "只搜有未提交改动的文件",
    ph_files: "文件:*.rs  !tests",
    files_tip: "搜哪些文件。空格隔开,! 开头是排除。例:*.rs  src  !tests",
    key_select: "↑↓ 选择",
    key_open: "↩ 打开",
    key_close: "esc 关闭",
    no_matching_files: "没有匹配的文件",
    ph_terminal: "在终端里查找",
    term_prev: "上一处(↩)",
    term_next: "下一处(⇧↩)",
};
