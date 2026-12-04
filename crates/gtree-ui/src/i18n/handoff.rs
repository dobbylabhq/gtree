//! 「换谁接着做?」决策卡、接手后的标签 / 提示条、交回(交接 P2,产品评审定稿 2026-11-30)。
//! 界面上只说「换谁接着做」「接着做」,不出现「任务」「交接包」「#id」「帮手」。见 `views/handoff_card.rs`。

pub struct Handoff {
    /// 卡片标题(所有场景同一个)
    pub title: &'static str,
    /// 副标题② agent 主动交出:(原 agent, 接手方)
    pub sub_requested: fn(&str, &str) -> String,
    /// 「手上的事」第 2 行的几段
    pub steps_left: fn(usize) -> String,
    pub dirty: fn(usize) -> String,
    pub stopped_at: fn(&str) -> String,
    pub sep: &'static str,
    // ── 候选行 ──
    pub cand_ready: &'static str,
    pub cand_quota: fn(u32) -> String,
    pub cand_signed_out: &'static str,
    /// 推荐理由(灰字)
    pub why_last: &'static str,
    pub why_requested: &'static str,
    /// 原 agent 那一行(只在被迫停下时列,点它 = 关卡片):额度几点恢复 / 重新登录 / 等网 / 其他
    pub orig_wait_at: fn(&str) -> String,
    pub orig_wait: &'static str,
    pub orig_login: &'static str,
    pub orig_network: &'static str,
    pub orig_other: &'static str,
    /// 勾选项:(接手方)
    pub remember: fn(&str) -> String,
    /// 主按钮:(接手方)
    pub confirm: fn(&str) -> String,
    /// 主按钮,原 agent 还在干活:(原 agent, 接手方)
    pub confirm_stop: fn(&str, &str) -> String,
    /// 底部键盘提示:(候选行数)
    pub keys: fn(usize) -> String,
    pub loading: &'static str,
    pub nobody: &'static str,
    /// 终端下方提示条上的入口按钮 / 标签右键菜单
    pub open: &'static str,
    // ── 接手之后 ──
    /// 新标签名后缀
    pub took_over: &'static str,
    /// 原标签名后缀:(接手方)
    pub handed_to: fn(&str) -> String,
    /// 原标签下方的提示条:(接手方)
    pub handed_bar: fn(&str) -> String,
    pub view: &'static str,
    /// 已自动交给(这个项目设了「不再问」):(接手方)
    pub auto_ran: fn(&str) -> String,
    // ── 交回 ──
    /// 电脑通知:(原 agent)
    pub back_notify: fn(&str) -> String,
    /// 待处理里的一行:(原 agent)
    pub back_row: fn(&str) -> String,
    pub back_btn: fn(&str) -> String,
    pub keep_btn: fn(&str) -> String,
}

pub const EN: Handoff = Handoff {
    title: "Who should continue?",
    sub_requested: |from, to| format!("{from} wants {to} to take over"),
    steps_left: |n| if n == 1 { "1 step left".into() } else { format!("{n} steps left") },
    dirty: |n| if n == 1 { "1 uncommitted file".into() } else { format!("{n} uncommitted files") },
    stopped_at: |s| format!("Stopped at: {s}"),
    sep: " · ",
    cand_ready: "Ready",
    cand_quota: |p| format!("{p}% of usage used"),
    cand_signed_out: "Not signed in",
    why_last: "Last choice",
    why_requested: "Requested",
    orig_wait_at: |t| format!("Wait until it's back at {t}"),
    orig_wait: "Wait until it's back",
    orig_login: "Sign in again in its terminal",
    orig_network: "Wait for the network",
    orig_other: "Handle it in its terminal",
    remember: |a| format!("Don't ask again for this project — hand to {a} (you'll still be notified)"),
    confirm: |a| format!("Continue with {a}"),
    confirm_stop: |from, to| format!("Stop {from}, continue with {to}"),
    keys: |n| if n > 1 { format!("↩ Confirm · 1–{n} Choose · Esc Not now") } else { "↩ Confirm · Esc Not now".into() },
    loading: "Checking who can continue…",
    nobody: "No other agent can continue here — install Codex or another agent first.",
    open: "Who should continue?",
    took_over: "Took over",
    handed_to: |a| format!("Handed to {a}"),
    handed_bar: |a| format!("{a} is continuing"),
    view: "View",
    auto_ran: |a| format!("{a} is continuing (you chose not to be asked for this project)"),
    back_notify: |a| format!("{a} is back · Hand it back?"),
    back_row: |a| format!("{a} is back — can take over again"),
    back_btn: |a| format!("Hand back to {a}"),
    keep_btn: |a| format!("Keep {a}"),
};

pub const JA: Handoff = Handoff {
    title: "誰に続けてもらう?",
    sub_requested: |from, to| format!("{from} が {to} への引き継ぎを希望"),
    steps_left: |n| format!("残り {n} ステップ"),
    dirty: |n| format!("未コミット {n} 件"),
    stopped_at: |s| format!("停止位置:{s}"),
    sep: " · ",
    cand_ready: "利用可",
    cand_quota: |p| format!("使用量 {p}%"),
    cand_signed_out: "未ログイン",
    why_last: "前回の選択",
    why_requested: "指名",
    orig_wait_at: |t| format!("{t} の回復を待つ"),
    orig_wait: "回復を待つ",
    orig_login: "そのターミナルで再ログイン",
    orig_network: "ネットワーク回復を待つ",
    orig_other: "そのターミナルで対応",
    remember: |a| format!("このプロジェクトでは今後確認せず {a} に任せる(通知あり)"),
    confirm: |a| format!("{a} で続ける"),
    confirm_stop: |from, to| format!("{from} を止めて {to} で続ける"),
    keys: |n| if n > 1 { format!("↩ 決定 · 1–{n} 選択 · Esc 後で") } else { "↩ 決定 · Esc 後で".into() },
    loading: "続けられるエージェントを確認中…",
    nobody: "ここで続けられる他のエージェントがありません。先に Codex などを入れてください。",
    open: "誰に続けてもらう?",
    took_over: "引き継ぎ",
    handed_to: |a| format!("{a} に引き継ぎ済み"),
    handed_bar: |a| format!("{a} が続行中"),
    view: "見る",
    auto_ran: |a| format!("{a} が続行中(このプロジェクトは確認なしの設定)"),
    back_notify: |a| format!("{a} が回復 · 戻しますか?"),
    back_row: |a| format!("{a} が回復、戻せます"),
    back_btn: |a| format!("{a} に戻す"),
    keep_btn: |a| format!("{a} のまま"),
};

pub const ZH: Handoff = Handoff {
    title: "换谁接着做?",
    sub_requested: |from, to| format!("{from} 想交给 {to} 接着做"),
    steps_left: |n| format!("还剩 {n} 步"),
    dirty: |n| format!("{n} 个文件没提交"),
    stopped_at: |s| format!("停在:{s}"),
    sep: " · ",
    cand_ready: "可以接着做",
    cand_quota: |p| format!("额度已用 {p}%"),
    cand_signed_out: "还没登录(点开终端登录)",
    why_last: "上次选的",
    why_requested: "它点名的",
    orig_wait_at: |t| format!("等它 {t} 恢复"),
    orig_wait: "等它恢复",
    orig_login: "在它的终端里重新登录",
    orig_network: "等网好了",
    orig_other: "在它的终端里处理",
    remember: |a| format!("这个项目以后不再问,直接交给 {a}(仍会通知你)"),
    confirm: |a| format!("交给 {a} 接着做"),
    confirm_stop: |from, to| format!("停下 {from},交给 {to}"),
    keys: |n| if n > 1 { format!("↩ 确定 · 1–{n} 选 · Esc 先不换") } else { "↩ 确定 · Esc 先不换".into() },
    loading: "正在看谁能接着做…",
    nobody: "这里没有别的 agent 能接着做,先装好 Codex 等再试。",
    open: "换谁接着做?",
    took_over: "接手",
    handed_to: |a| format!("已交给 {a}"),
    handed_bar: |a| format!("已交给 {a} 接着做"),
    view: "去看看",
    auto_ran: |a| format!("已交给 {a} 接着做(这个项目设了不再问)"),
    back_notify: |a| format!("{a} 恢复了 · 要交回给它接着做吗?"),
    back_row: |a| format!("{a} 恢复了,可以交回"),
    back_btn: |a| format!("交回 {a}"),
    keep_btn: |a| format!("留给 {a}"),
};
