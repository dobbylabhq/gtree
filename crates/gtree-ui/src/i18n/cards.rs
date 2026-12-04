//! 侧栏底部的两张卡片(有新版本 / 匿名统计告知),以及自更新过程中会显示出来的错误。

pub struct Cards {
    // 更新卡片
    pub update_available: fn(&str) -> String,
    pub update_current: fn(&str) -> String,
    /// 更新卡片:打开官网这个版本的完整更新说明
    pub update_notes_link: &'static str,
    pub update_install: &'static str,
    pub update_downloading: &'static str,
    pub update_failed: fn(&str) -> String,
    pub update_retry: &'static str,

    // 更新器错误(显示在「更新失败:…」后面)
    pub err_plist: fn(&str) -> String,
    pub err_curl: &'static str,
    pub err_download: fn(&str) -> String,
    pub err_manifest: &'static str,
    pub err_checksum_calc: &'static str,
    pub err_no_asset: fn(&str) -> String,
    pub err_bundle_path: &'static str,
    pub err_not_writable: fn(&str) -> String,
    pub err_translocated: &'static str,
    pub err_copy_app: &'static str,
    pub err_checksum_mismatch: &'static str,
    pub err_unzip: &'static str,
    pub err_no_app: &'static str,
    pub err_manifest_mismatch: &'static str,
    pub err_move_old: &'static str,
    pub err_place_new: &'static str,
    pub err_relaunch: &'static str,

    // 「移到应用程序」卡片(从下载处直接打开、被 macOS 转移运行时)
    pub move_title: &'static str,
    pub move_body: &'static str,
    pub move_action: &'static str,
    pub move_working: &'static str,
    pub move_failed: fn(&str) -> String,

    // 匿名统计告知卡片
    pub privacy_title: &'static str,
    pub privacy_body: &'static str,
    pub privacy_ok: &'static str,
    pub privacy_hint: &'static str,
}

pub const EN: Cards = Cards {
    update_available: |v| format!("Update to {v}"),
    update_current: |v| format!("Current {v} · updating restarts gtree and closes embedded terminals"),
    update_notes_link: "See what's new",
    update_install: "Update and restart",
    update_downloading: "Downloading and replacing — gtree will restart when done…",
    update_failed: |e| format!("Update failed: {e}"),
    update_retry: "Retry",

    err_plist: |k| format!("Can't read {k} from Info.plist"),
    err_curl: "Couldn't run curl",
    err_download: |e| format!("Download failed: {e}"),
    err_manifest: "The update manifest is malformed",
    err_checksum_calc: "Couldn't compute the checksum",
    err_no_asset: |arch| format!("This version has no package for {arch}"),
    err_bundle_path: "Unexpected app bundle path",
    err_not_writable: |dir| {
        format!("{dir} isn't writable — reinstall gtree into ~/Applications to enable automatic updates")
    },
    err_translocated: "macOS is running gtree from a temporary read-only copy (it was opened straight from where it was downloaded), \
                       so it can't update itself. Move gtree.app into Applications in Finder (skip if already there), \
                       quit gtree, open it again, then update",
    err_copy_app: "Couldn't copy gtree.app",
    err_checksum_mismatch: "Package checksum mismatch — update aborted",
    err_unzip: "Couldn't unpack the package",
    err_no_app: "The package contains no .app",
    err_manifest_mismatch: "The package doesn't match the version manifest — update aborted",
    err_move_old: "Couldn't move the old version aside",
    err_place_new: "Couldn't put the new version in place — restored the old one",
    err_relaunch: "Couldn't schedule the restart",

    move_title: "Move to Applications",
    move_body: "gtree was opened straight from where it was downloaded, so macOS runs it from a read-only copy \
                and it can't update itself. Move it once and gtree restarts from Applications.",
    move_action: "Move and restart",
    move_working: "Copying — gtree will restart when done…",
    move_failed: |e| format!("Move failed: {e}"),

    privacy_title: "Anonymous usage statistics",
    privacy_body: "Only counts how many people use gtree and which version — nothing that identifies you. \
                   No code, files, repository info or conversations are collected.",
    privacy_ok: "Got it",
    privacy_hint: "You can turn this off anytime in Settings (⌘,)",
};

pub const JA: Cards = Cards {
    update_available: |v| format!("{v} に更新できます"),
    update_current: |v| format!("現在 {v} · アップデートすると再起動し、内蔵ターミナルは閉じます"),
    update_notes_link: "更新内容をすべて見る",
    update_install: "アップデートして再起動",
    update_downloading: "ダウンロードして置き換えています。完了後に自動で再起動します…",
    update_failed: |e| format!("アップデートに失敗しました:{e}"),
    update_retry: "再試行",

    err_plist: |k| format!("Info.plist の {k} を読み取れません"),
    err_curl: "curl を実行できませんでした",
    err_download: |e| format!("ダウンロードに失敗しました:{e}"),
    err_manifest: "アップデート情報の形式が正しくありません",
    err_checksum_calc: "チェックサムを計算できませんでした",
    err_no_asset: |arch| format!("このバージョンには {arch} 用のパッケージがありません"),
    err_bundle_path: "アプリのパスが想定外です",
    err_not_writable: |dir| {
        format!("{dir} に書き込めません。gtree を ~/Applications に入れ直すと自動アップデートできます")
    },
    err_translocated: "ダウンロードした場所から直接開いたため、macOS が読み取り専用の一時コピーで gtree を実行しており、\
                       アップデートできません。Finder で gtree.app を「アプリケーション」に移動し(移動済みなら不要)、\
                       gtree を終了して開き直してからアップデートしてください",
    err_copy_app: "gtree.app をコピーできませんでした",
    err_checksum_mismatch: "パッケージのチェックサムが一致しないため、アップデートを中止しました",
    err_unzip: "パッケージを展開できませんでした",
    err_no_app: "パッケージに .app が含まれていません",
    err_manifest_mismatch: "パッケージがバージョン情報と一致しないため、アップデートを中止しました",
    err_move_old: "旧バージョンを移動できませんでした",
    err_place_new: "新バージョンを配置できなかったため、元に戻しました",
    err_relaunch: "再起動を予約できませんでした",

    move_title: "「アプリケーション」に移動",
    move_body: "ダウンロードした場所から直接開いたため、macOS が読み取り専用のコピーで実行しており、\
                アップデートできません。一度移動すると「アプリケーション」から再起動します。",
    move_action: "移動して再起動",
    move_working: "コピーしています。完了後に自動で再起動します…",
    move_failed: |e| format!("移動に失敗しました:{e}"),

    privacy_title: "匿名の利用統計",
    privacy_body: "利用者数と使用中のバージョンだけを集計し、個人は特定できません。\
                   コード、ファイル、リポジトリ情報、会話の内容は収集しません。",
    privacy_ok: "了解",
    privacy_hint: "設定(⌘,)からいつでもオフにできます",
};

pub const ZH: Cards = Cards {
    update_available: |v| format!("新版本 {v}"),
    update_current: |v| format!("当前 {v} · 更新会重启,内嵌终端会关闭"),
    update_notes_link: "查看完整更新说明",
    update_install: "更新并重启",
    update_downloading: "正在下载并替换,完成后自动重启…",
    update_failed: |e| format!("更新失败:{e}"),
    update_retry: "重试",

    err_plist: |k| format!("读不到 Info.plist 的 {k}"),
    err_curl: "调用 curl 失败",
    err_download: |e| format!("下载失败: {e}"),
    err_manifest: "更新清单格式不对",
    err_checksum_calc: "计算校验和失败",
    err_no_asset: |arch| format!("这个版本没有 {arch} 的安装包"),
    err_bundle_path: "bundle 路径不对",
    err_not_writable: |dir| format!("{dir} 不可写,重新把 gtree 装到 ~/Applications 就能自动更新"),
    err_translocated: "gtree 是从下载位置直接打开的,macOS 让它跑在一个只读的临时副本里,没法原地更新。\
                       在 Finder 里把 gtree.app 拖进「应用程序」(已经挪过就跳过),退出 gtree 重新打开后再更新",
    err_copy_app: "复制 gtree.app 失败",
    err_checksum_mismatch: "安装包校验和不符,已放弃更新",
    err_unzip: "解压安装包失败",
    err_no_app: "安装包里没有 .app",
    err_manifest_mismatch: "安装包和版本清单不一致,已放弃更新",
    err_move_old: "移走旧版本失败",
    err_place_new: "放入新版本失败,已还原",
    err_relaunch: "无法安排重启",

    move_title: "移到「应用程序」",
    move_body: "gtree 是从下载位置直接打开的,macOS 让它跑在只读副本里,这样没法自动更新。\
                移一次就好,移完会从「应用程序」重启。",
    move_action: "移过去并重启",
    move_working: "正在复制,完成后自动重启…",
    move_failed: |e| format!("移动失败:{e}"),

    privacy_title: "匿名使用统计",
    privacy_body: "只统计有多少人在用、用的是哪个版本,不能对应到你本人。\
                   不收集代码、文件、仓库信息和对话内容。",
    privacy_ok: "知道了",
    privacy_hint: "随时可以在设置(⌘,)里关闭",
};
