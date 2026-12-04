//! macOS 菜单栏、退出确认。日文按 macOS 日文界面的惯用说法(設定…、終了、ほかを隠す…)。

pub struct Menu {
    pub about: &'static str,
    pub settings: &'static str,
    pub services: &'static str,
    pub hide: &'static str,
    pub hide_others: &'static str,
    pub show_all: &'static str,
    pub quit: &'static str,

    pub file: &'static str,
    pub open_repo: &'static str,
    pub clone_repo: &'static str,
    pub close: &'static str,

    pub view: &'static str,
    pub toggle_sidebar: &'static str,
    pub toggle_files: &'static str,
    pub back: &'static str,
    pub forward: &'static str,
    /// 主区域分屏:开 / 合(⌘\)、焦点移到左 / 右一块(⌘⌥← / ⌘⌥→)
    pub split_right: &'static str,
    pub split_down: &'static str,
    pub focus_left_pane: &'static str,
    pub focus_right_pane: &'static str,
    pub focus_up_pane: &'static str,
    pub focus_down_pane: &'static str,
    pub maximize_pane: &'static str,

    pub window: &'static str,
    pub minimize: &'static str,
    pub zoom: &'static str,
    pub close_window: &'static str,

    /// 退出确认:还有 n 个 claude 在跑
    pub quit_running: fn(usize) -> String,
    /// 参数:重开后会不会让在干活的接着做(设置里的开关)
    pub quit_running_detail: fn(bool) -> &'static str,
    pub quit_confirm: &'static str,
}

pub const EN: Menu = Menu {
    about: "About gtree",
    settings: "Settings…",
    services: "Services",
    hide: "Hide gtree",
    hide_others: "Hide Others",
    show_all: "Show All",
    quit: "Quit gtree",

    file: "File",
    open_repo: "Open Repository…",
    clone_repo: "Clone Repository…",
    close: "Close",

    view: "View",
    toggle_sidebar: "Show / Hide Sidebar",
    toggle_files: "Show / Hide Files",
    back: "Back",
    forward: "Forward",
    split_right: "Split Right",
    split_down: "Split Down",
    focus_left_pane: "Focus Left Pane",
    focus_right_pane: "Focus Right Pane",
    focus_up_pane: "Focus Pane Above",
    focus_down_pane: "Focus Pane Below",
    maximize_pane: "Maximize / Restore Pane",

    window: "Window",
    minimize: "Minimize",
    zoom: "Zoom",
    close_window: "Close Window",

    quit_running: |n| {
        if n == 1 { "1 Claude session is still running".into() } else { format!("{n} Claude sessions are still running") }
    },
    quit_running_detail: |cont| {
        if cont {
            "Quitting will end them. Next time gtree opens they're reopened in place, and the ones still working carry on."
        } else {
            "Quitting will end them. Next time gtree opens they're reopened in place and wait for you."
        }
    },
    quit_confirm: "Quit",
};

pub const JA: Menu = Menu {
    about: "gtree について",
    settings: "設定…",
    services: "サービス",
    hide: "gtree を隠す",
    hide_others: "ほかを隠す",
    show_all: "すべてを表示",
    quit: "gtree を終了",

    file: "ファイル",
    open_repo: "リポジトリを開く…",
    clone_repo: "リポジトリをクローン…",
    close: "閉じる",

    view: "表示",
    toggle_sidebar: "サイドバーを表示 / 隠す",
    toggle_files: "ファイルパネルを表示 / 隠す",
    back: "戻る",
    forward: "進む",
    split_right: "右に分割",
    split_down: "下に分割",
    focus_left_pane: "左のペインへ移動",
    focus_right_pane: "右のペインへ移動",
    focus_up_pane: "上のペインへ移動",
    focus_down_pane: "下のペインへ移動",
    maximize_pane: "ペインを最大化 / 元に戻す",

    window: "ウインドウ",
    minimize: "しまう",
    zoom: "拡大/縮小",
    close_window: "ウインドウを閉じる",

    quit_running: |n| format!("Claude のセッションが {n} 件実行中です"),
    quit_running_detail: |cont| {
        if cont {
            "終了するとこれらも終了します。次回起動時に同じ場所で再開し、作業中だったものは続きから進めます。"
        } else {
            "終了するとこれらも終了します。次回起動時に同じ場所で再開し、指示を待ちます。"
        }
    },
    quit_confirm: "終了",
};

pub const ZH: Menu = Menu {
    about: "关于 gtree",
    settings: "设置…",
    services: "服务",
    hide: "隐藏 gtree",
    hide_others: "隐藏其他",
    show_all: "全部显示",
    quit: "退出 gtree",

    file: "文件",
    open_repo: "打开仓库…",
    clone_repo: "Clone 仓库…",
    close: "关闭",

    view: "视图",
    toggle_sidebar: "显示 / 隐藏侧栏",
    toggle_files: "显示 / 隐藏文件面板",
    back: "后退",
    forward: "前进",
    split_right: "向右分屏",
    split_down: "向下分屏",
    focus_left_pane: "焦点移到左边一块",
    focus_right_pane: "焦点移到右边一块",
    focus_up_pane: "焦点移到上面一块",
    focus_down_pane: "焦点移到下面一块",
    maximize_pane: "最大化 / 还原这一块",

    window: "窗口",
    minimize: "最小化",
    zoom: "缩放",
    close_window: "关闭窗口",

    quit_running: |n| format!("还有 {n} 个 claude 会话在运行"),
    quit_running_detail: |cont| {
        if cont {
            "退出会结束它们。下次打开 gtree 会在原位接回,还在干活的会接着做。"
        } else {
            "退出会结束它们。下次打开 gtree 会在原位接回,等你发话。"
        }
    },
    quit_confirm: "退出",
};
