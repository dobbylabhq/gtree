//! 界面多语言(English / 日本語 / 中文)。
//!
//! ## 结构
//! 每条文案是一个**结构体字段**,按界面区域分组(`sidebar` / `graph` / `diff` …,一个区域
//! 一个文件),每个区域文件里有结构体定义和 `EN` / `JA` / `ZH` 三个 const 实例。
//! 漏翻一条 = 少一个字段 = 编译错误 —— 比字符串 key 安全,也不用运行时查表。
//! 带参数的文案用 `fn(..) -> String` 字段(非捕获闭包可以直接写进 const)。
//!
//! ## 取文案
//! `t().sidebar.projects`。当前语言放在一个原子变量里,不挂在 GPUI 的 `App` 上 ——
//! 这样后台线程(git 操作的错误、更新器)、没有窗口的子命令(系统通知)也能用同一套文案。
//! 切换语言后由 `set_language` 负责重画所有窗口、重建菜单栏。
//!
//! ## 默认语言
//! 环境变量 `GTREE_LANG=en|ja|zh` > `~/.gtree/settings.json` 里用户选过的 > macOS 首选语言
//! (ja* → 日文,zh* → 中文,其余 → 英文)。
//!
//! ## 不翻译的
//! 日志、注释、测试、git 自己的输出。发给 Claude / MCP 的文字(给 agent 读的)也不走这里的结构体,
//! 而是在 gtree-net 里中英二选一(`gtree_net::tr` / `gtree_net::en()`):中文界面 → 中文,其余 → 英文。
//! 开关在 `main` 开头和 [`set_language`] 里按界面语言设。

pub mod ai;
pub mod cards;
pub mod claude;
pub mod common;
pub mod diff;
pub mod editor;
pub mod file;
pub mod find;
pub mod graph;
pub mod menu;
pub mod network;
pub mod onboarding;
pub mod overview;
pub mod plugins;
pub mod delegate;
pub mod root;
pub mod settings;
pub mod settings_nav;
pub mod sim;
pub mod sidebar;
pub mod ports;
pub mod status;
pub mod stop;
pub mod handoff;
pub mod timeline;
pub mod workspace;

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Ja,
    Zh,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::Ja, Lang::Zh];

    /// 存进 settings.json / `GTREE_LANG` 用的代码
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ja => "ja",
            Lang::Zh => "zh",
        }
    }

    /// 按语言代码前缀认:`ja-JP` → 日文,`zh-Hans-CN` → 中文。认不出是 None。
    pub fn from_code(code: &str) -> Option<Lang> {
        let c = code.trim().to_ascii_lowercase();
        if c.starts_with("ja") {
            Some(Lang::Ja)
        } else if c.starts_with("zh") {
            Some(Lang::Zh)
        } else if c.starts_with("en") {
            Some(Lang::En)
        } else {
            None
        }
    }

    /// 语言自己的名字(设置面板的分段按钮):不随界面语言变,谁都认得出自己的语言
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ja => "日本語",
            Lang::Zh => "中文",
        }
    }

    /// 侧栏左下角入口上的简写
    pub fn short_name(self) -> &'static str {
        match self {
            Lang::En => "EN",
            Lang::Ja => "日本語",
            Lang::Zh => "中文",
        }
    }

    fn strings(self) -> &'static Strings {
        match self {
            Lang::En => &EN,
            Lang::Ja => &JA,
            Lang::Zh => &ZH,
        }
    }
}

/// 全部文案。字段 = 界面区域。
pub struct Strings {
    pub common: common::Common,
    pub menu: menu::Menu,
    pub sidebar: sidebar::Sidebar,
    pub ports: ports::Ports,
    pub settings: settings::Settings,
    pub settings_nav: settings_nav::SettingsNav,
    pub claude: claude::Claude,
    pub cards: cards::Cards,
    pub root: root::Root,
    pub workspace: workspace::Workspace,
    pub overview: overview::Overview,
    pub graph: graph::Graph,
    pub diff: diff::Diff,
    pub timeline: timeline::Timeline,
    pub file: file::File,
    pub ai: ai::Ai,
    pub network: network::Network,
    pub find: find::Find,
    pub sim: sim::Sim,
    pub status: status::Status,
    pub onboarding: onboarding::Onboarding,
    pub plugins: plugins::Plugins,
    pub delegate: delegate::Delegate,
    pub editor: editor::Editor,
    pub stop: stop::Stop,
    pub handoff: handoff::Handoff,
}

static EN: Strings = Strings {
    common: common::EN,
    menu: menu::EN,
    sidebar: sidebar::EN,
    ports: ports::EN,
    settings: settings::EN,
    settings_nav: settings_nav::EN,
    claude: claude::EN,
    cards: cards::EN,
    root: root::EN,
    workspace: workspace::EN,
    overview: overview::EN,
    graph: graph::EN,
    diff: diff::EN,
    timeline: timeline::EN,
    file: file::EN,
    ai: ai::EN,
    network: network::EN,
    find: find::EN,
    sim: sim::EN,
    status: status::EN,
    onboarding: onboarding::EN,
    plugins: plugins::EN,
    delegate: delegate::EN,
    editor: editor::EN,
    stop: stop::EN,
    handoff: handoff::EN,
};
static JA: Strings = Strings {
    common: common::JA,
    menu: menu::JA,
    sidebar: sidebar::JA,
    ports: ports::JA,
    settings: settings::JA,
    settings_nav: settings_nav::JA,
    claude: claude::JA,
    cards: cards::JA,
    root: root::JA,
    workspace: workspace::JA,
    overview: overview::JA,
    graph: graph::JA,
    diff: diff::JA,
    timeline: timeline::JA,
    file: file::JA,
    ai: ai::JA,
    network: network::JA,
    find: find::JA,
    sim: sim::JA,
    status: status::JA,
    onboarding: onboarding::JA,
    plugins: plugins::JA,
    delegate: delegate::JA,
    editor: editor::JA,
    stop: stop::JA,
    handoff: handoff::JA,
};
static ZH: Strings = Strings {
    common: common::ZH,
    menu: menu::ZH,
    sidebar: sidebar::ZH,
    ports: ports::ZH,
    settings: settings::ZH,
    settings_nav: settings_nav::ZH,
    claude: claude::ZH,
    cards: cards::ZH,
    root: root::ZH,
    workspace: workspace::ZH,
    overview: overview::ZH,
    graph: graph::ZH,
    diff: diff::ZH,
    timeline: timeline::ZH,
    file: file::ZH,
    ai: ai::ZH,
    network: network::ZH,
    find: find::ZH,
    sim: sim::ZH,
    status: status::ZH,
    onboarding: onboarding::ZH,
    plugins: plugins::ZH,
    delegate: delegate::ZH,
    editor: editor::ZH,
    stop: stop::ZH,
    handoff: handoff::ZH,
};

/// 还没决定语言(第一次用到时才去读设置 / 系统语言)
const UNSET: u8 = u8::MAX;
static CURRENT: AtomicU8 = AtomicU8::new(UNSET);

fn to_u8(l: Lang) -> u8 {
    match l {
        Lang::En => 0,
        Lang::Ja => 1,
        Lang::Zh => 2,
    }
}

/// 当前界面语言。
pub fn lang() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        0 => Lang::En,
        1 => Lang::Ja,
        2 => Lang::Zh,
        _ => {
            let l = detect();
            CURRENT.store(to_u8(l), Ordering::Relaxed);
            l
        }
    }
}

/// 中文里人名后面接汉字:英文名(tzy、zhiyong)要空一格才不挤,中文名(王小明)不空。
pub(crate) fn zh_name(name: &str) -> String {
    if name.chars().last().is_some_and(|c| c.is_ascii_alphanumeric()) { format!("{name} ") } else { name.to_string() }
}

/// 当前语言的全部文案。
pub fn t() -> &'static Strings {
    lang().strings()
}

/// 启动时的语言:`GTREE_LANG` > settings.json > 系统首选语言。
fn detect() -> Lang {
    if let Some(l) = std::env::var("GTREE_LANG").ok().as_deref().and_then(Lang::from_code) {
        return l;
    }
    if let Some(l) = crate::prefs::get_str("language").as_deref().and_then(Lang::from_code) {
        return l;
    }
    system_lang()
}

/// macOS「语言与地区」里排第一的语言;只认日文和中文,别的都按英文。
fn system_lang() -> Lang {
    system_language_codes()
        .first()
        .and_then(|c| Lang::from_code(c))
        .unwrap_or(Lang::En)
}

#[cfg(target_os = "macos")]
fn system_language_codes() -> Vec<String> {
    objc2_foundation::NSLocale::preferredLanguages().iter().map(|s| s.to_string()).collect()
}

#[cfg(not(target_os = "macos"))]
fn system_language_codes() -> Vec<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .take(1)
        .collect()
}

/// claude 正在做什么的一句话(`gtree_core::agent::tool_summary` / `phase_of` 产出的)。
///
/// 那句话是 hook 子进程写进状态文件的,写的时候是中文;这里在显示时按已知的几种
/// 措辞翻成当前语言。认不出的(用户的提问、claude 的通知原文、命令行)原样返回。
pub fn agent_detail(d: &str) -> String {
    // 原始命令(`$ cd /Users/… && …`)不上界面:看不懂、还常带本机路径。只说在跑命令
    if d.starts_with("$ ") {
        return agent_detail("执行命令");
    }
    let l = lang();
    // Claude Code 的通知原话是英文的(Notification hook 的 message),最常见的两句翻过来
    if let Some(tool) = d.strip_prefix("Claude needs your permission to use ") {
        return match l {
            Lang::Zh => format!("要用 {tool},等你授权"),
            Lang::Ja => format!("{tool} の使用許可を待っています"),
            Lang::En => format!("Needs your permission to use {tool}"),
        };
    }
    if d == gtree_core::agent::IDLE_WAIT_MESSAGE {
        return match l {
            Lang::Zh => "答完了,等你回复".to_string(),
            Lang::Ja => "返信を待っています".to_string(),
            Lang::En => "Waiting for your reply".to_string(),
        };
    }
    // hook 没带出原因的「出错」(StopFailure 认不出、别家 agent):界面上统一叫「中途停了」
    if d == "出错" {
        return t().stop.tag_other.to_string();
    }
    if l == Lang::Zh {
        return d.to_string();
    }
    let ja = l == Lang::Ja;
    let exact = [
        ("编辑文件", "Edit file", "ファイルを編集"),
        ("读文件", "Read file", "ファイルを読む"),
        ("执行命令", "Run command", "コマンドを実行"),
        ("搜索", "Search", "検索"),
        ("子任务", "Subtask", "サブタスク"),
        ("执行工具", "Run tool", "ツールを実行"),
        ("等待授权", "Waiting for permission", "承認待ち"),
        ("在问你", "Asking you a question", "質問しています"),
    ];
    for (zh, en, jp) in exact {
        if d == zh {
            return if ja { jp } else { en }.to_string();
        }
    }
    if let Some(x) = d.strip_prefix("编辑 ") {
        return if ja { format!("{x} を編集") } else { format!("Edit {x}") };
    }
    if let Some(x) = d.strip_prefix("读 ") {
        return if ja { format!("{x} を読む") } else { format!("Read {x}") };
    }
    if let Some(x) = d.strip_prefix("搜索 ") {
        return if ja { format!("{x} を検索") } else { format!("Search {x}") };
    }
    if let Some(x) = d.strip_prefix("子任务:") {
        return if ja { format!("サブタスク:{x}") } else { format!("Subtask: {x}") };
    }
    d.to_string()
}

/// gtree-core 里会冒到界面上的几句话(错误、占位)翻成当前语言。
///
/// gtree-core 只懂 git、不依赖界面,它的错误是写死的中文;这里按已知的措辞认出来再翻。
/// 认不出的原样返回 —— 宁可露一句中文,也不要把信息吞掉。
pub fn core_message(s: &str) -> String {
    let l = lang();
    if l == Lang::Zh {
        return s.to_string();
    }
    let ja = l == Lang::Ja;
    let pick = |en: &str, jp: &str| if ja { jp.to_string() } else { en.to_string() };
    match s {
        "文件不存在" => return pick("File not found", "ファイルが存在しません"),
        "读文件失败" => return pick("Couldn't read the file", "ファイルを読み込めませんでした"),
        "写文件失败" => return pick("Couldn't write the file", "ファイルに書き込めませんでした"),
        "二进制文件,无法以文本查看" => {
            return pick("Binary file — can't be shown as text", "バイナリファイルのためテキストでは表示できません")
        }
        "当前处于 detached HEAD,请先切换到分支" => {
            return pick("HEAD is detached — switch to a branch first", "HEAD が detached 状態です。先にブランチに切り替えてください")
        }
        "没有 origin 远程,无法创建 MR" => {
            return pick("No origin remote — can't create an MR", "origin リモートがないため MR を作成できません")
        }
        "无工作区(bare 仓库)" => return pick("No working tree (bare repository)", "ワーキングツリーがありません(bare リポジトリ)"),
        "工作区" => return pick("working tree", "ワーキングツリー"),
        _ => {}
    }
    // 带参数的:按前后缀拆出参数
    if let Some(kb) = s.strip_prefix("文件过大(").and_then(|r| r.strip_suffix(" KB),不在此处查看")) {
        return if ja {
            format!("ファイルが大きすぎるため({kb} KB)ここでは表示しません")
        } else {
            format!("File too large ({kb} KB) to view here")
        };
    }
    if let Some(b) = s.strip_prefix("「").and_then(|r| r.strip_suffix("」就是主分支,请在特性分支上创建 MR")) {
        return if ja {
            format!("「{b}」はメインブランチです。フィーチャーブランチで MR を作成してください")
        } else {
            format!("\"{b}\" is the main branch — create the MR from a feature branch")
        };
    }
    if let Some(r) = s.strip_prefix("无法从 remote 推导 web 地址: ") {
        return if ja { format!("リモートから Web の URL を導けません:{r}") } else { format!("Can't derive a web URL from the remote: {r}") };
    }
    if let Some(rest) = s.strip_prefix("push 分支「") {
        if let Some((b, out)) = rest.split_once("」失败:\n") {
            return if ja {
                format!("ブランチ「{b}」のプッシュに失敗しました:\n{out}")
            } else {
                format!("Pushing branch \"{b}\" failed:\n{out}")
            };
        }
    }
    if let Some(n) = s.strip_prefix("该文件在第 ").and_then(|r| r.strip_suffix(" 轮为二进制/过大,未保存内容,无法回滚")) {
        return if ja {
            format!("このファイルは第 {n} ラウンドでバイナリ / 大きすぎたため内容が保存されておらず、戻せません")
        } else {
            format!("This file was binary / too large in round {n}, so its content wasn't saved and can't be rolled back")
        };
    }
    if let Some(e) = s.strip_prefix("git grep 失败: ") {
        return if ja { format!("git grep に失敗しました:{e}") } else { format!("git grep failed: {e}") };
    }
    s.to_string()
}

/// 用户在设置面板里选了语言:立即生效、记到 settings.json、菜单栏跟着换。
///
/// 只改全局状态、重建菜单、请求重画 —— 不直接 `update` 窗口,所以从菜单动作 / 按钮
/// 回调里调都安全(见 CLAUDE.md「全局动作里别直接 update 窗口」)。
pub fn set_language(l: Lang, cx: &mut gpui::App) {
    CURRENT.store(to_u8(l), Ordering::Relaxed);
    gtree_net::set_english(l != Lang::Zh);
    crate::prefs::set_str("language", l.code());
    crate::app::install_menu_bar(cx);
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::Lang;

    #[test]
    fn 语言代码按前缀识别() {
        assert_eq!(Lang::from_code("ja-JP"), Some(Lang::Ja));
        assert_eq!(Lang::from_code("zh-Hans-CN"), Some(Lang::Zh));
        assert_eq!(Lang::from_code("zh-Hant-TW"), Some(Lang::Zh));
        assert_eq!(Lang::from_code("en-US"), Some(Lang::En));
        assert_eq!(Lang::from_code("fr-FR"), None);
        assert_eq!(Lang::from_code(" JA "), Some(Lang::Ja));
    }

    #[test]
    fn 代码往返() {
        for l in Lang::ALL {
            assert_eq!(Lang::from_code(l.code()), Some(l));
        }
    }
}
