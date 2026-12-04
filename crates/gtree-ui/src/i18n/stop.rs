//! agent 被迫停下(额度用完、断网、要重新登录……)的说法:标签上的短标记、侧栏 / 待处理的一句、终端下方的「怎么办」、通知。
//! 见 `views/stopped.rs`(交接 P1)。限流和「别的错误」界面上合并成「中途停了」。

pub struct Stop {
    // ── 标签上的短标记 ──
    pub tag_usage: &'static str,
    pub tag_network: &'static str,
    pub tag_auth: &'static str,
    pub tag_account: &'static str,
    pub tag_context: &'static str,
    /// 限流 / 别的错误,以及没有结构化错误的 agent(Codex 等)
    pub tag_other: &'static str,
    // ── 侧栏副标题(额度用完的是 tag_usage + 几点恢复)──
    pub sub_network: &'static str,
    pub sub_auth: &'static str,
    pub sub_account: &'static str,
    pub sub_context: &'static str,
    pub sub_other: &'static str,
    // ── 终端下方的「怎么办」──
    pub how_usage: &'static str,
    pub how_network: &'static str,
    pub how_auth: &'static str,
    pub how_account: &'static str,
    pub how_context: &'static str,
    pub how_other: &'static str,
    /// 今天几点恢复:「5:00 恢复」
    pub back_at: fn(&str) -> String,
    /// 明天几点恢复
    pub back_tomorrow: fn(&str) -> String,
    /// 更晚:(月, 日, 钟点)
    pub back_on: fn(u32, u32, &str) -> String,
    /// 12 小时制的钟点:(时 1–12, 分, 是不是下午)
    pub clock12: fn(u32, u32, bool) -> String,
    /// 标记和后半句之间的分隔
    pub dot: &'static str,
    /// 几个会话同一种额度 / 账号问题合成一行:(几个, 那一句)
    pub merged: fn(usize, &str) -> String,
    /// 到点了、额度恢复的通知正文
    pub recovered: &'static str,
}

pub const EN: Stop = Stop {
    tag_usage: "Out of usage",
    tag_network: "Offline",
    tag_auth: "Sign in again",
    tag_account: "Account blocked",
    tag_context: "Too long",
    tag_other: "Stopped",
    sub_network: "Connection dropped mid-way",
    sub_auth: "Sign-in expired",
    sub_account: "Account unavailable for now",
    sub_context: "Conversation too long, stopped",
    sub_other: "Error on their end, stopped",
    how_usage: "Say \"continue\" once it's back",
    how_network: "Say \"continue\" once you're back online",
    how_auth: "Type /login in this terminal",
    how_account: "Check your AI account or provider settings",
    how_context: "Type /compact, then say \"continue\" — or start a new one",
    how_other: "Say \"continue\" to try again",
    back_at: |c| format!("back at {c}"),
    back_tomorrow: |c| format!("back tomorrow {c}"),
    back_on: |m, d, c| {
        const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        format!("back {} {d}, {c}", M[(m.clamp(1, 12) - 1) as usize])
    },
    clock12: |h, m, pm| format!("{h}:{m:02} {}", if pm { "PM" } else { "AM" }),
    dot: " · ",
    merged: |n, s| format!("{n} agents: {s}"),
    recovered: "Usage is back · say \"continue\" to pick up",
};

pub const JA: Stop = Stop {
    tag_usage: "上限到達",
    tag_network: "接続切れ",
    tag_auth: "再ログイン",
    tag_account: "利用不可",
    tag_context: "長すぎ",
    tag_other: "途中停止",
    sub_network: "ネットが切れて途中で停止",
    sub_auth: "ログインの期限切れ",
    sub_account: "アカウントが一時的に使えません",
    sub_context: "会話が長すぎて停止",
    sub_other: "向こうでエラー、停止",
    how_usage: "回復したら「続けて」と伝えてください",
    how_network: "ネットが戻ったら「続けて」と伝えてください",
    how_auth: "このターミナルで /login と入力",
    how_account: "AI のアカウントかプロバイダ設定を確認してください",
    how_context: "/compact と入力して「続けて」、または新しく開く",
    how_other: "「続けて」と伝えて再試行",
    back_at: |c| format!("{c} に回復"),
    back_tomorrow: |c| format!("明日 {c} に回復"),
    back_on: |m, d, c| format!("{m}月{d}日 {c} に回復"),
    clock12: |h, m, pm| format!("{}{h}:{m:02}", if pm { "午後" } else { "午前" }),
    dot: " · ",
    merged: |n, s| format!("{n} 個の agent:{s}"),
    recovered: "上限が回復しました · 「続けて」と伝えると再開します",
};

pub const ZH: Stop = Stop {
    tag_usage: "额度用完",
    tag_network: "连不上",
    tag_auth: "要重新登录",
    tag_account: "账号用不了",
    tag_context: "对话太长",
    tag_other: "中途停了",
    sub_network: "网断了,停在半路",
    sub_auth: "登录过期了",
    sub_account: "账号暂时用不了",
    sub_context: "对话太长,停下了",
    sub_other: "那边出错,停下了",
    how_usage: "恢复后对它说「继续」",
    how_network: "网络好了对它说「继续」",
    how_auth: "在这个终端里输入 /login",
    how_account: "检查 AI 账号或供应商设置",
    how_context: "输入 /compact 后说「继续」,或新开一个",
    how_other: "对它说「继续」再试一次",
    back_at: |c| format!("{c} 恢复"),
    back_tomorrow: |c| format!("明天 {c} 恢复"),
    back_on: |m, d, c| format!("{m}月{d}日 {c} 恢复"),
    clock12: |h, m, pm| format!("{}{h}:{m:02}", if pm { "下午" } else { "上午" }),
    dot: " · ",
    merged: |n, s| format!("{n} 个 agent {s}"),
    recovered: "额度恢复了 · 对它说「继续」接着做",
};
