//! 协作视图:agent 卡片、项目关系图、往来(看 / 问 / 托)。

pub struct Network {
    pub you: &'static str,
    pub summary: fn(usize, usize) -> String,
    pub summary_busy: fn(usize) -> String,

    // agent 卡片
    // ── 待处理(协作页第一屏):只回答「现在有没有要我处理的事」──
    pub inbox_title: &'static str,
    pub n_waiting: fn(usize) -> String,
    pub maybe_watch: &'static str,
    pub waiting_line: fn(&str, &str) -> String,
    /// 被迫停下的一行:(会话名, 那一句)
    pub error_line: fn(&str, &str) -> String,
    pub quiet_line: fn(&str, i64) -> String,
    /// 两条线改了同一批文件:(谁, 第一个文件, 文件数, 情况)
    pub overlap_line: fn(&str, &str, usize, &str) -> String,
    /// 队友(别的电脑上)和我改到了同一处:(名字, 文件, 对方改的行)
    pub team_same_line: fn(&str, &str, &str) -> String,
    /// 队友也在改这个文件,但不是同一处:(名字, 文件)
    pub team_file_line: fn(&str, &str) -> String,
    /// 行段:「第 40–52 行」/ 新文件
    pub team_lines: fn(&[(u32, u32)]) -> String,
    /// 按钮:看队友正在改的
    pub view_theirs: &'static str,
    /// 队友的留言:(名字, 内容);系统通知标题:(名字);按钮「交给我的 AI」
    pub msg_line: fn(&str, &str) -> String,
    pub msg_notify_title: fn(&str) -> String,
    pub hand_to_ai: &'static str,
    /// 交给了谁:(worktree 名)—— 打进了停着的 AI / 排进在干活的 AI(下一步看到)/ 新开了一个
    /// 取留言原文前的确认框:(名字, 邮箱, 字数, 开头几个字)
    pub msg_preview: fn(&str, &str, usize, &str) -> String,
    pub msg_typed: fn(&str) -> String,
    pub msg_queued: fn(&str) -> String,
    pub msg_new: fn(&str) -> String,
    pub more_overlaps: fn(usize) -> String,
    /// 系统通知:「gtree / main 在等你」+ 它在等什么
    pub notify_title: fn(&str) -> String,
    pub notify_body: &'static str,
    pub compare: &'static str,
    pub dismiss: &'static str,
    pub working_now: &'static str,
    pub all_good: &'static str,
    pub all_good_busy: fn(usize) -> String,
    pub all_good_idle: &'static str,
    pub all_good_note: &'static str,
    pub go_ai: &'static str,
    pub not_connected_title: &'static str,
    pub not_connected_hint: &'static str,
    pub show_graph: &'static str,
    pub hide_graph: &'static str,

    // 项目卡片
    pub n_worktrees: fn(usize) -> String,
    pub no_worktrees: &'static str,
    pub n_changes: fn(usize) -> String,
    pub go_look: &'static str,
    pub start_here: &'static str,
    pub collapse: &'static str,
    pub more_worktrees: fn(usize) -> String,
    pub depends_on: fn(&str, &str) -> String,
    pub depended_by: fn(&str, &str) -> String,

    // 开工 / 提问浮层
    pub need_question: &'static str,
    pub asking: &'static str,
    pub hint_can_ask: &'static str,
    pub hint_no_session: &'static str,
    pub start_work_in: fn(&str) -> String,
    pub ask_agent: &'static str,
    pub new_session: &'static str,
    pub no_session_to_ask: &'static str,

    // 图例
    pub legend_dep: &'static str,
    pub row_tip_reply: &'static str,
    pub row_tip_view: &'static str,
    pub sub_asking: fn(&str, &str) -> String,
    pub waiting_on_ai: fn(&str, &str, i64) -> String,
    pub sub_tell_pending: fn(&str, &str) -> String,
    pub sub_tell_done: fn(&str, &str) -> String,
    /// 委派:(发起方, 任务) 挂在接活的那一行下;(接活的线, 任务) 挂在发起的那一行下
    pub sub_delegated_from: fn(&str, &str) -> String,
    pub sub_delegated_to: fn(&str, &str) -> String,
    pub answer_ready: fn(&str) -> String,
    pub legend_ai: &'static str,
    /// 留了话一直没送到、对方又不在列表里:(谁, 给谁, 话)
    pub tell_stuck: fn(&str, &str, &str) -> String,
    pub loading_projects: &'static str,
    pub no_projects: &'static str,

    // 往来
    pub fork_note: &'static str,
    pub copy_answer: &'static str,
    /// 关系图缩放工具条
    pub zoom_in: &'static str,
    pub zoom_out: &'static str,
    pub zoom_fit: &'static str,

    // 依赖说明(gtree-net 记下的 `via`)
    pub via_cargo_path: &'static str,
    pub via_cargo_git: &'static str,
    pub via_npm_local: &'static str,
    pub via_npm_git: &'static str,
    pub via_npm: &'static str,
    pub via_manual: &'static str,
}

pub const EN: Network = Network {
    you: "You",
    summary: |projects, wts| format!("{projects} projects · {wts} worktrees"),
    summary_busy: |n| if n == 1 { " · 1 AI working".into() } else { format!(" · {n} AIs working") },


    n_worktrees: |n| if n == 1 { "1 worktree".into() } else { format!("{n} worktrees") },
    no_worktrees: "This folder is gone",
    n_changes: |n| if n == 1 { "1 change".into() } else { format!("{n} changes") },
    go_look: "Take a look",
    start_here: "Start here",
    collapse: "Collapse",
    more_worktrees: |n| if n == 1 { "1 more worktree".into() } else { format!("{n} more worktrees") },
    depends_on: |name, via| format!("Depends on {name} ({via})"),
    depended_by: |name, via| format!("Used by {name} ({via})"),

    need_question: "Write down a question to ask or a task to hand off first",
    asking: "Asking… it answers in the background without stopping its work; the answer appears on the right",
    hint_can_ask: "↩ new session · ⌘↩ ask the AI here (it answers in the background without stopping its work)",
    hint_no_session: "↩ new session — no AI is running here yet",
    start_work_in: |place| format!("Start working in {place}"),
    ask_agent: "Ask the AI here",
    new_session: "New session",
    no_session_to_ask: "No AI is running on this worktree, so there's no one to ask. Start a new session to put it to work",

    legend_dep: "Depends on (arrow → project used)",
    legend_ai: "AIs talking now",
    tell_stuck: |from, to, q| format!("{from} left {to} a message, not delivered yet: {q}"),
    answer_ready: |p| format!("The AI in {p} answered your question"),
    sub_tell_done: |from, q| format!("{from} left it a message: {q}"),
    sub_delegated_from: |from, q| format!("Delegated by {from}: {q}"),
    sub_delegated_to: |to, q| format!("Delegated to {to}: {q}"),
    sub_tell_pending: |from, q| format!("{from} left it a message, not delivered yet: {q}"),
    waiting_on_ai: |p, to, m| format!("{p} has waited {m} min for {to} to answer"),
    sub_asking: |to, q| format!("Asking {to}: {q}"),
    row_tip_view: "Take a look",
    row_tip_reply: "Go reply",
    loading_projects: "Loading projects…",
    no_projects: "No projects yet — open one under Projects in the sidebar",

    fork_note: "Answered in the background — its work wasn't interrupted",
    copy_answer: "Copy answer",
    zoom_in: "Zoom in (⌘= · pinch)",
    zoom_out: "Zoom out (⌘- · pinch)",
    zoom_fit: "Fit (⌘0 · double-click)",

    via_cargo_path: "Cargo path dependency",
    via_cargo_git: "Cargo git dependency",
    via_npm_local: "npm local dependency",
    via_npm_git: "npm git dependency",
    via_npm: "npm dependency",
    via_manual: "marked by you",
    inbox_title: "Inbox",
    n_waiting: |n| if n == 1 { "1 thing is waiting for you".into() } else { format!("{n} things are waiting for you") },
    maybe_watch: "Worth a look",
    waiting_line: |place, what| if what.is_empty() { format!("{place} is waiting for you") } else { format!("{place}: {what}") },
    error_line: |place, what| format!("{place} · {what}"),
    quiet_line: |place, m| format!("{place} hasn't done anything for {m} min"),
    overlap_line: |who, path, n, kind| if n == 1 { format!("{path} was changed in {who} ({kind})") } else { format!("{path} and {} more files were changed in {who} ({kind})", n - 1) },
    compare: "Compare",
    dismiss: "Got it",
    working_now: "Working now",
    all_good: "All good",
    all_good_busy: |n| if n == 1 { "1 AI is working, nothing is waiting for you".into() } else { format!("{n} AIs are working, nothing is waiting for you") },
    all_good_idle: "No AI is working right now",
    all_good_note: "When an AI is waiting for you or two lines of work change the same file, it shows up here",
    go_ai: "Start one on the AI page →",
    not_connected_title: "Can't see what your AIs are doing yet",
    not_connected_hint: "Connect Claude Code and anything waiting for you — or two worktrees changing the same file — shows up here",
    show_graph: "Project map",
    hide_graph: "Project map",
    more_overlaps: |n| format!("{n} more"),
    notify_title: |place| format!("{place} is waiting for you"),
    notify_body: "The AI stopped and is waiting for you",
    team_same_line: |name, path, lines| format!("{name} is also changing {path} ({lines}) — the same place you're changing, not pushed yet"),
    team_file_line: |name, path| format!("{name} is also changing {path} — a different part from yours, not pushed yet"),
    team_lines: |ls| if ls.iter().all(|&(a, _)| a == 0) { "new file".into() } else { let mut v: Vec<String> = ls.iter().take(3).map(|&(a, b)| if a == b { format!("line {a}") } else { format!("lines {a}–{b}") }).collect(); if ls.len() > 3 { v.push("…".into()); } v.join(", ") },
    view_theirs: "See their changes",
    msg_line: |name, text| format!("{name} left you a message: {text}"),
    msg_notify_title: |name| format!("{name} left you a message"),
    hand_to_ai: "Hand to my AI",
    msg_typed: |wt| format!("Typed into the AI in {wt}"),
    msg_queued: |wt| format!("The AI in {wt} will see it at its next step"),
    msg_new: |wt| format!("Started a new AI in {wt} with it"),
    msg_preview: |name, email, n, head| format!("{name} <{email}> left you {n} characters: \"{head}\" — your AI sees the full text only if you allow"),
};

pub const JA: Network = Network {
    you: "あなた",
    summary: |projects, wts| format!("{projects} プロジェクト · {wts} worktree"),
    summary_busy: |n| format!(" · AI {n} 個が作業中"),


    n_worktrees: |n| format!("{n} 個の worktree"),
    no_worktrees: "このフォルダが見つかりません",
    n_changes: |n| format!("{n} 件の変更"),
    go_look: "見に行く",
    start_here: "ここで開始",
    collapse: "閉じる",
    more_worktrees: |n| format!("ほか {n} 個の worktree"),
    depends_on: |name, via| format!("{name} に依存({via})"),
    depended_by: |name, via| format!("{name} から依存({via})"),

    need_question: "まず聞きたいこと、または任せたいタスクを書いてください",
    asking: "質問中… 作業を止めずに裏で答えます。回答は右側に表示されます",
    hint_can_ask: "↩ 新しいセッション · ⌘↩ ここの AI に質問(作業を止めずに裏で答えます)",
    hint_no_session: "↩ 新しいセッション —— ここではまだ AI が動いていません",
    start_work_in: |place| format!("{place} で作業を開始"),
    ask_agent: "ここの AI に質問",
    new_session: "新しいセッション",
    no_session_to_ask: "この worktree では AI が動いていないので、質問できる相手がいません。「新しいセッション」で作業を始められます",

    legend_dep: "依存(矢印は使われる側へ)",
    legend_ai: "AI 同士がやり取り中",
    tell_stuck: |from, to, q| format!("{from} から {to} への伝言はまだ届いていません:{q}"),
    answer_ready: |p| format!("{p} の AI があなたの質問に答えました"),
    sub_tell_done: |from, q| format!("{from} からの伝言:{q}"),
    sub_delegated_from: |from, q| format!("{from} から委任:{q}"),
    sub_delegated_to: |to, q| format!("{to} に委任:{q}"),
    sub_tell_pending: |from, q| format!("{from} からの伝言(未配達):{q}"),
    waiting_on_ai: |p, to, m| format!("{p} は {to} の回答を {m} 分待っています"),
    sub_asking: |to, q| format!("{to} に質問中:{q}"),
    row_tip_view: "見に行く",
    row_tip_reply: "返信しに行く",
    loading_projects: "プロジェクトを読み込み中…",
    no_projects: "プロジェクトはまだありません —— サイドバーの「プロジェクト」から開いてください",

    fork_note: "裏で回答したもので、相手の作業は止まっていません",
    copy_answer: "回答をコピー",
    zoom_in: "拡大(⌘= · ピンチ)",
    zoom_out: "縮小(⌘- · ピンチ)",
    zoom_fit: "全体を表示(⌘0 · ダブルクリック)",

    via_cargo_path: "Cargo path 依存",
    via_cargo_git: "Cargo git 依存",
    via_npm_local: "npm ローカル依存",
    via_npm_git: "npm git 依存",
    via_npm: "npm 依存",
    via_manual: "あなたが付けた",
    inbox_title: "対応待ち",
    n_waiting: |n| format!("{n} 件があなたを待っています"),
    maybe_watch: "念のため確認",
    waiting_line: |place, what| if what.is_empty() { format!("{place} があなたを待っています") } else { format!("{place}:{what}") },
    error_line: |place, what| format!("{place} · {what}"),
    quiet_line: |place, m| format!("{place} は {m} 分間動きがありません"),
    overlap_line: |who, path, n, kind| if n == 1 { format!("{who} がどれも {path} を変更({kind})") } else { format!("{who} がどれも {path} など {n} ファイルを変更({kind})") },
    compare: "比較を見る",
    dismiss: "了解",
    working_now: "作業中",
    all_good: "すべて順調",
    all_good_busy: |n| format!("AI {n} 個が作業中、あなたを待っているものはありません"),
    all_good_idle: "いま作業中の AI はありません",
    all_good_note: "AI があなたを待っているときや、2 つの作業が同じファイルを変えたときは、ここに表示されます",
    go_ai: "AI ページで始める →",
    not_connected_title: "AI が何をしているかまだ見えません",
    not_connected_hint: "Claude Code に接続すると、あなたを待っているものや同じファイルを変えている作業がここに表示されます",
    show_graph: "プロジェクトの関係図",
    hide_graph: "プロジェクトの関係図",
    more_overlaps: |n| format!("ほか {n} 組"),
    notify_title: |place| format!("{place} があなたを待っています"),
    notify_body: "AI が止まってあなたを待っています",
    team_same_line: |name, path, lines| format!("{name} さんも {path} の{lines}を変更中 —— あなたの変更と同じ箇所です(まだプッシュされていません)"),
    team_file_line: |name, path| format!("{name} さんも {path} を変更中 —— あなたとは別の箇所です(まだプッシュされていません)"),
    team_lines: |ls| if ls.iter().all(|&(a, _)| a == 0) { "新しいファイル".into() } else { let mut v: Vec<String> = ls.iter().take(3).map(|&(a, b)| if a == b { format!("{a} 行目") } else { format!("{a}–{b} 行目") }).collect(); if ls.len() > 3 { v.push("…".into()); } v.join("、") },
    view_theirs: "相手の変更を見る",
    msg_line: |name, text| format!("{name} さんからの伝言:{text}"),
    msg_notify_title: |name| format!("{name} さんから伝言があります"),
    hand_to_ai: "自分の AI に渡す",
    msg_typed: |wt| format!("{wt} の AI に入力しました"),
    msg_queued: |wt| format!("{wt} の AI が次のステップで受け取ります"),
    msg_new: |wt| format!("{wt} で新しい AI を起動して渡しました"),
    msg_preview: |name, email, n, head| format!("{name} <{email}> さんから {n} 文字の伝言:「{head}」—— 許可すると AI が全文を読みます"),
};

pub const ZH: Network = Network {
    you: "你",
    summary: |projects, wts| format!("{projects} 个项目 · {wts} 个 worktree"),
    summary_busy: |n| format!(" · {n} 个 AI 在干活"),


    n_worktrees: |n| format!("{n} 个 worktree"),
    no_worktrees: "这个目录找不到了",
    n_changes: |n| format!("{n} 处改动"),
    go_look: "去看看",
    start_here: "在这开工",
    collapse: "收起",
    more_worktrees: |n| format!("还有 {n} 个 worktree"),
    depends_on: |name, via| format!("依赖 {name}({via})"),
    depended_by: |name, via| format!("被 {name} 依赖({via})"),

    need_question: "先写下要问的问题或要交代的任务",
    asking: "正在请教…它在后台回答,不影响手上的活;回答会出现在右边",
    hint_can_ask: "↩ 新开会话 · ⌘↩ 请教这里的 AI(它在后台回答,不影响手上的活)",
    hint_no_session: "↩ 新开会话 —— 这里还没有 AI 在跑",
    start_work_in: |place| format!("在 {place} 开始工作"),
    ask_agent: "请教这里的 AI",
    new_session: "新开会话",
    no_session_to_ask: "这个 worktree 上没有 AI 在跑,没人可问。可以「新开会话」让它开工",

    legend_dep: "依赖(箭头指向被用到的项目)",
    legend_ai: "AI 之间正在说话",
    tell_stuck: |from, to, q| format!("{from} 给 {to} 留了话,还没送到:{q}"),
    answer_ready: |p| format!("{p} 的 AI 回答了你的问题"),
    sub_tell_done: |from, q| format!("{from} 给它留了话:{q}"),
    sub_delegated_from: |from, q| format!("{from} 委派来的:{q}"),
    sub_delegated_to: |to, q| format!("委派给 {to}:{q}"),
    sub_tell_pending: |from, q| format!("{from} 给它留了话,还没送到:{q}"),
    waiting_on_ai: |p, to, m| format!("{p} 在等 {to} 回答,{m} 分钟了"),
    sub_asking: |to, q| format!("正在问 {to}:{q}"),
    row_tip_view: "去看看",
    row_tip_reply: "去回复它",
    loading_projects: "正在读取项目…",
    no_projects: "还没有项目 —— 在侧栏「项目」里打开一个",

    fork_note: "它在后台回答的,没有打断手上的活",
    copy_answer: "复制回答",
    zoom_in: "放大(⌘= · 双指张开)",
    zoom_out: "缩小(⌘- · 双指捏合)",
    zoom_fit: "整张放进窗口(⌘0 · 双击空白处)",

    via_cargo_path: "Cargo path 依赖",
    via_cargo_git: "Cargo git 依赖",
    via_npm_local: "npm 本地依赖",
    via_npm_git: "npm git 依赖",
    via_npm: "npm 依赖",
    via_manual: "你标记的",
    inbox_title: "待处理",
    n_waiting: |n| format!("{n} 件事在等你"),
    maybe_watch: "也许要留意",
    waiting_line: |place, what| if what.is_empty() { format!("{place} 在等你") } else { format!("{place} {what}") },
    error_line: |place, what| format!("{place} · {what}"),
    quiet_line: |place, m| format!("{place} 已经 {m} 分钟没有动静"),
    overlap_line: |who, path, n, kind| if n == 1 { format!("{who} 都改了 {path}({kind})") } else { format!("{who} 都改了 {path} 等 {n} 个文件({kind})") },
    compare: "看对比",
    dismiss: "知道了",
    working_now: "正在干活",
    all_good: "一切正常",
    all_good_busy: |n| format!("{n} 个 AI 在干活,没有在等你的"),
    all_good_idle: "现在没有 AI 在干活",
    all_good_note: "以后有 AI 在等你、两条线改到同一个文件,都会出现在这里",
    go_ai: "去 AI 页开一个 →",
    not_connected_title: "还看不到 AI 在干什么",
    not_connected_hint: "连上 Claude Code 后,谁在等你、谁和谁改了同一个文件,都会出现在这里",
    show_graph: "项目关系图",
    hide_graph: "项目关系图",
    more_overlaps: |n| format!("还有 {n} 组"),
    notify_title: |place| format!("{place} 在等你"),
    notify_body: "AI 停下来等你处理",
    team_same_line: |name, path, lines| format!("{}也在改 {path} 的{lines} —— 和你改的是同一处(还没推送)", super::zh_name(name)),
    team_file_line: |name, path| format!("{}也在改 {path} —— 和你改的不是同一处(还没推送)", super::zh_name(name)),
    team_lines: |ls| if ls.iter().all(|&(a, _)| a == 0) { "新文件".into() } else { let mut v: Vec<String> = ls.iter().take(3).map(|&(a, b)| if a == b { format!("第 {a} 行") } else { format!("第 {a}–{b} 行") }).collect(); if ls.len() > 3 { v.push("…".into()); } v.join("、") },
    view_theirs: "看对方的改动",
    msg_line: |name, text| format!("{}给你留话:{text}", super::zh_name(name)),
    msg_notify_title: |name| format!("{}给你留话", super::zh_name(name)),
    hand_to_ai: "交给我的 AI",
    msg_typed: |wt| format!("已打进 {wt} 的 AI"),
    msg_queued: |wt| format!("{wt} 的 AI 下一步时会看到"),
    msg_new: |wt| format!("已在 {wt} 新开一个 AI 交给它"),
    msg_preview: |name, email, n, head| format!("{}<{email}> 给你留了 {n} 字:「{head}」—— 允许后 AI 才看得到原文", super::zh_name(name)),
};

impl Network {
    /// 依赖边的 `via`(gtree-net 识别依赖时写下的中文说明)翻成当前语言;
    /// 用户手写的说明原样返回。
    pub fn via(&self, via: &str) -> String {
        let table = [
            ("Cargo path 依赖", self.via_cargo_path),
            ("Cargo git 依赖", self.via_cargo_git),
            ("npm 本地依赖", self.via_npm_local),
            ("npm git 依赖", self.via_npm_git),
            ("npm 依赖", self.via_npm),
        ];
        if via == "手动声明" {
            return self.via_manual.to_string();
        }
        for (zh, tr) in table {
            if let Some(rest) = via.strip_prefix(zh) {
                return format!("{tr}{rest}");
            }
        }
        via.to_string()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn 依赖说明按措辞翻译_认不出的原样保留() {
        assert_eq!(super::EN.via("npm 依赖 @x/ui"), "npm dependency @x/ui");
        assert_eq!(super::EN.via("Cargo path 依赖 gtree-core"), "Cargo path dependency gtree-core");
        assert_eq!(super::JA.via("npm 本地依赖 @x/ui"), "npm ローカル依存 @x/ui");
        assert_eq!(super::EN.via("手动声明"), "marked by you");
        // 用户手写的说明不动
        assert_eq!(super::EN.via("调用登录接口"), "调用登录接口");
    }
}
