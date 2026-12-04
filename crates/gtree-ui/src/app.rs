use gpui::*;
use gpui_component::{Root, init};
use gpui_kit_assets::Assets;
use crate::state::workspace::WorkspaceState;
use crate::views::root::RootView;

// 编译期扫 `assets/icons/lucide/` 生成的图标表(build.rs)。
include!(concat!(env!("OUT_DIR"), "/lucide_icons.rs"));

/// 应用资产源:gtree 自带的 lucide 图标(`lucide/*.svg`,编译期内嵌)优先,
/// 其余(gpui-component 组件内置图标等)回落到 `gpui_kit_assets::Assets`。
/// UI 里用 `Icon::default().path("lucide/xxx.svg")` 引用,杜绝 emoji 图标。
///
/// 图标表由 build.rs 扫目录生成 —— 早先是手写白名单,新增 svg 忘了登记就会
/// **静默不显示**(load 回落到 Assets 也找不到,不报错、不打日志)。
struct GtreeAssets;

impl AssetSource for GtreeAssets {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = lucide_icon(path) {
            return Ok(Some(std::borrow::Cow::Borrowed(bytes)));
        }
        Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Assets.list(path)
    }
}

/// macOS:把 Dock 图标设为内置 logo。
/// GPUI 没有设置图标的 API,直接跑二进制(`cargo run`)时 Dock 会显示默认的
/// 终端/可执行图标 —— 这里在启动时用 AppKit 把它改成 logo,无需打包成 .app。
#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    // 图标随二进制内嵌,运行时不依赖 assets/ 路径。
    static ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/logo-512.png");

    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("[dock-icon] 非主线程,跳过");
        return;
    };
    let data = NSData::with_bytes(ICON_PNG);
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
        eprintln!("[dock-icon] NSImage 创建失败({} bytes)", ICON_PNG.len());
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: 主线程上对共享 NSApplication 设置图标。
    unsafe { app.setApplicationIconImage(Some(&image)) };
    eprintln!("[dock-icon] 已设置 Dock 图标({} bytes)", ICON_PNG.len());
}

pub fn run() {
    // 必须在 cx.spawn 异步任务里打开窗口（与 gpui-component 官方示例一致）。
    // 若在 run 闭包里同步 open_window，macOS 的文字/字体系统尚未在 run loop
    // 中初始化完成，首帧文字无法 shaping —— 表现为背景/边框正常但文字全空。
    // with_assets(Assets) 提供 gpui-component 的图标 SVG（文字走系统 .SystemUIFont）。
    let app = gpui_platform::application().with_assets(GtreeAssets);
    // 重新激活(macOS 点 Dock 图标 / 重新打开)且当前无窗口时重建窗口 ——
    // 否则关掉窗口后进程虽在 Dock 但再也唤不起界面。
    app.on_reopen(|cx| {
        if cx.windows().is_empty() {
            // 重建走欢迎页(不复用启动时的 --repo,避免误开已关闭的仓库)
            open_main_window(None, cx);
        }
    });
    // 要打开的路径从三处来:`gtree <路径>`(单实例通道)、Finder「打开方式」/ `open -a gtree <路径>`(这里)、
    // 内嵌终端里 ⌘ 点(直接调 RootView)。前两处在主线程外 / 没有 cx,先进队列,主线程那头逐个处理(见 open_request.rs)。
    // 冷启动时 Finder 的文件可能在窗口建好之前就到了:队列等着,窗口有了再开
    let (open_tx, open_rx) = async_channel::unbounded::<Vec<crate::open_request::OpenRequest>>();
    {
        let tx = open_tx.clone();
        app.on_open_urls(move |urls| {
            let reqs: Vec<_> = urls.iter().filter_map(|u| crate::open_request::from_url(u)).collect();
            if !reqs.is_empty() {
                let _ = tx.try_send(reqs);
            }
        });
    }
    app.run(move |cx: &mut App| {
        init(cx);
        // 先按系统外观定一个初值;之后的切换由每个窗口的外观观察者跟进(见 open_main_window)
        sync_theme(None, cx);
        // 调试 / 截图实例后台启动,不抢用户的焦点(见 background.rs)
        if !crate::background::enabled() {
            cx.activate(true);
        }
        // 首次启动引导:建窗之前判定(带 --repo 启动时建窗那一刻就会写 recent.json,
        // 晚了会把新用户认成老用户),也让下面的 start_update_checks 看得见它
        crate::views::onboarding::init_first_run(cx);

        // macOS:把 Dock 图标设为 logo(NSApplication 此时已由 application() 创建)
        #[cfg(target_os = "macos")]
        set_dock_icon();

        // 全局快捷键:Cmd/Ctrl+F → 搜当前所在的地方(终端 / 文件 / 其余是 Graph,见 RootView 的 FocusGraphSearch)
        cx.bind_keys([
            KeyBinding::new("cmd-p", crate::views::root::QuickOpen, None),
            KeyBinding::new("ctrl-p", crate::views::root::QuickOpen, None),
            KeyBinding::new("cmd-shift-p", crate::views::root::CommandPalette, None),
            KeyBinding::new("ctrl-shift-p", crate::views::root::CommandPalette, None),
            KeyBinding::new("cmd-f", crate::views::root::FocusGraphSearch, None),
            KeyBinding::new("ctrl-f", crate::views::root::FocusGraphSearch, None),
            // 全局搜索必须排在 cmd-f 之后 —— 否则 cmd-shift-f 会先被 cmd-f 吃掉
            KeyBinding::new("cmd-shift-f", crate::views::root::GlobalFind, None),
            KeyBinding::new("ctrl-shift-f", crate::views::root::GlobalFind, None),
            // 编辑器(gpui-component)在 Input 里把 ⌘⇧F 绑成了「文件内替换」:焦点在编辑器里时它更内层、先拿到,
            // 按 ⌘⇧F 出来的是替换条而不是全局搜索。在同一层再绑回全局搜索(后绑的赢);文件内替换改成 ⌘⌥F
            KeyBinding::new("cmd-shift-f", crate::views::root::GlobalFind, Some("Input")),
            KeyBinding::new("cmd-g", crate::views::root::FindNext, None),
            KeyBinding::new("cmd-shift-g", crate::views::root::FindPrev, None),
            // 复制 Diff 选中行(仅 diff 内容区有焦点时;不影响输入框内的 Cmd+C)
            KeyBinding::new("cmd-c", crate::views::root::CopyDiffSelection, Some("DiffContent")),
            KeyBinding::new("ctrl-c", crate::views::root::CopyDiffSelection, Some("DiffContent")),
            // 终端里这些键归 shell / claude:ctrl-p 上一条历史、ctrl-f 光标右移、tab 补全。
            // 上面的全局绑定和 gpui-component 的 tab 切焦点在终端里让路
            KeyBinding::new("ctrl-p", NoAction, Some("Terminal")),
            // ⌃G 在终端里是 shell / claude 的(Claude Code 用它在外部编辑器里写提示),别被「跳到行」拿走
            KeyBinding::new("ctrl-g", NoAction, Some("Terminal")),
            KeyBinding::new("ctrl-shift-p", NoAction, Some("Terminal")),
            KeyBinding::new("ctrl-f", NoAction, Some("Terminal")),
            KeyBinding::new("tab", NoAction, Some("Terminal")),
            KeyBinding::new("shift-tab", NoAction, Some("Terminal")),
            // 模拟器画面有键盘焦点时,这些键要转进设备(见 sim_screen.rs):别被 gpui-component 的
            // tab 切焦点、浮层的 esc / 回车 / 方向键这类绑定先拿走(动作分发在 on_key_down 之前)
            KeyBinding::new("tab", NoAction, Some("SimScreen")),
            KeyBinding::new("shift-tab", NoAction, Some("SimScreen")),
            KeyBinding::new("escape", NoAction, Some("SimScreen")),
            KeyBinding::new("enter", NoAction, Some("SimScreen")),
            KeyBinding::new("backspace", NoAction, Some("SimScreen")),
            KeyBinding::new("delete", NoAction, Some("SimScreen")),
            KeyBinding::new("up", NoAction, Some("SimScreen")),
            KeyBinding::new("down", NoAction, Some("SimScreen")),
            KeyBinding::new("left", NoAction, Some("SimScreen")),
            KeyBinding::new("right", NoAction, Some("SimScreen")),
        ]);

        let repo_path = std::env::args()
            .skip_while(|a| a != "--repo")
            .nth(1)
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        // 仅当路径确实在 git 仓库内才作为初始 workspace;否则(如从 Dock/Finder
        // 启动时 cwd 是 "/")进入欢迎页:顶部只有 ＋,主区域展示最近打开 + 打开文件夹。
        let initial_repo = gtree_core::worktree::discover_workspace_root(&repo_path).ok();

        cx.spawn(async move |cx| {
            cx.update(|cx| open_main_window(initial_repo.clone(), cx));

            // 窗口打开后(NSApp 事件循环已运行)再设一次 Dock 图标 —— 此时设置最稳,
            // 不会被启动流程覆盖。spawn 的 future 在主线程 foreground executor 上执行。
            #[cfg(target_os = "macos")]
            set_dock_icon();

            // 开发模式(`scripts/dev.sh` 设 GTREE_DEV_DIR):盯着这个目录,收到截图请求就截自己的窗口。
            // 这样验证界面不用另起实例 —— 一直开着的那个窗口就能拍
            #[cfg(target_os = "macos")]
            if let Some(dir) = std::env::var_os("GTREE_DEV_DIR").map(std::path::PathBuf::from) {
                let request = dir.join("snapshot.request");
                let done = dir.join("snapshot.done");
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                    let Ok(target) = std::fs::read_to_string(&request) else { continue };
                    let _ = std::fs::remove_file(&request);
                    let target = std::path::PathBuf::from(target.trim());
                    let msg = match crate::capture::own_window_png(&target) {
                        Ok(()) => format!("ok {}", target.display()),
                        Err(e) => format!("err {e}"),
                    };
                    let _ = std::fs::write(&done, msg);
                }
            }

            // `--snapshot <png>`:等界面稳定后截下自己的窗口,然后退出(开发 / 设计验收用)
            if let Some(path) = snapshot_target() {
                let delay = std::env::args()
                    .skip_while(|a| a != "--snapshot-delay")
                    .nth(1)
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(6);
                cx.background_executor().timer(std::time::Duration::from_secs(delay)).await;
                #[cfg(target_os = "macos")]
                match crate::capture::own_window_png(&path) {
                    Ok(()) => eprintln!("[snapshot] 已保存 {}", path.display()),
                    Err(e) => eprintln!("[snapshot] 失败: {e}"),
                }
                cx.update(|cx| cx.quit());
            }
        })
        .detach();

        install_menus(cx);
        start_update_checks(cx);
        // 单实例通道:`gtree <路径>` 交过来的请求(调试 / 截图实例不听,见 open_request.rs)
        let (rpc_tx, rpc_rx) = async_channel::unbounded::<crate::views::gui_rpc::RpcMsg>();
        crate::open_request::serve(open_tx.clone(), rpc_tx);
        // 委派命令(MCP 经 gui.sock 发来):主线程执行,结果交回服务线程写给调用方
        cx.spawn(async move |cx| {
            while let Ok((cmd, peer, reply)) = rpc_rx.recv().await {
                let r = cx.update(|cx| crate::views::gui_rpc::dispatch(cmd, peer, cx));
                let _ = reply.send(r);
            }
        })
        .detach();
        cx.on_app_quit(|_| {
            crate::open_request::cleanup();
            async {}
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Ok(reqs) = open_rx.recv().await {
                // 窗口还没建好(冷启动)就等一等
                for _ in 0..50 {
                    if cx.update(|cx| root_view(cx).is_some()) {
                        break;
                    }
                    cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                }
                cx.update(|cx| dispatch_open(reqs, cx));
            }
        })
        .detach();
        // 「gtree 命令」装没装(命令面板据此列「安装」还是「卸载」)
        cx.background_executor().spawn(async { crate::cli_install::refresh() }).detach();
        // 默认就装「gtree 命令」:正式版第一次启动时装一次(从浏览器下载、拖进应用程序的用户没跑过安装脚本)。
        // 只做一次,用户在设置里卸了就不再装回去;Dev 版 / 调试 / 截图 / 被 macOS 转移运行的不做(见 cli_install.rs)
        cx.spawn(async move |cx| {
            let res = cx
                .background_executor()
                .spawn(async {
                    if !crate::cli_install::auto_allowed() {
                        return None;
                    }
                    let env = crate::cli_install::Env::current()?;
                    let exe = std::env::current_exe().ok()?.to_string_lossy().into_owned();
                    let r = crate::cli_install::auto_install(&env, &exe);
                    match &r {
                        Some(Ok(m)) => tracing::info!(?m, "gtree command auto-installed"),
                        Some(Err(e)) => tracing::warn!(error = %e, "gtree command auto-install failed"),
                        None => {}
                    }
                    crate::cli_install::refresh();
                    r.and_then(Result::ok)
                })
                .await;
            let Some(m) = res else { return };
            // 窗口还没建好就等一等,引导开着就等它关掉再提示
            for _ in 0..100 {
                if cx.update(|cx| root_view(cx).is_some()) {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
            }
            cx.update(|cx| crate::views::onboarding::when_closed(cx, move |cx| crate::views::settings::notify_cli_auto(&m, cx)));
        })
        .detach();
        // 固定入口指向自己,老版本装的集成迁过去(正式版才做;可能起 claude 子进程查 MCP,放后台),
        // 完了再读集成状态(工作台提示条用)—— 迁移前读到的是「需要更新」,会白闪一下
        cx.spawn(async move |cx| {
            cx.background_executor().spawn(async { crate::claude_integration::on_launch() }).await;
            cx.update(|cx| crate::views::claude_section::refresh(false, cx));
        })
        .detach();
        start_ledger_prune(cx);
    });
}

/// 账本(`~/.gtree/gtree.db`)定期清旧记录:启动 1 分钟后一次,之后每 6 小时问一次。
/// `memory::prune` 自己一天最多真做一次(和 hook 每轮结束时的那次共用同一个时间戳),所以这里只是保证
/// 不用 hook 的人、长时间开着不重启的也清得到。在后台线程跑(删几万行 + 偶尔 VACUUM)。
fn start_ledger_prune(cx: &mut App) {
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        executor.timer(std::time::Duration::from_secs(60)).await;
        loop {
            executor.spawn(async { gtree_net::memory::prune(30) }).await;
            executor.timer(std::time::Duration::from_secs(6 * 3600)).await;
        }
    })
    .detach();
}

/// 正式版定期检查更新:启动 10 秒后查一次,之后每 6 小时一次。
/// 有新版本就在侧栏底部挂一张卡片(`views/update_card.rs`),点了才下载替换。
fn start_update_checks(cx: &mut App) {
    cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let Some(bundle) = executor.spawn(async { crate::updater::updatable_bundle() }).await else {
            return;
        };
        // 从下载处直接打开、被 macOS 转移运行的,原地更新不了:引导一结束就请用户移到应用程序,
        // 别等到想更新时才碰壁。检查照常跑(日活靠它),只是不挂更新卡片
        let translocated = crate::updater::is_translocated(&bundle);
        {
            let bundle = bundle.clone();
            cx.update(|cx| crate::views::update_card::set_bundle(bundle, cx));
        }
        if translocated {
            let bundle = bundle.clone();
            cx.update(|cx| {
                crate::views::onboarding::when_closed(cx, move |cx| crate::views::move_card::show(bundle, cx))
            });
        }
        // 第一次启动正式版:挂告知卡片、记下「已告知」,之后的检查才开始带统计头。
        // 首次启动引导开着时等它关掉再挂 —— 「已告知」也等卡片真正显示时才记,
        // 先告知、后上报的承诺不变(引导期间到点的检查照常不带统计头)
        if executor.spawn(async { crate::telemetry::notice_pending() }).await {
            let bundle = bundle.clone();
            cx.update(|cx| {
                crate::views::onboarding::when_closed(cx, move |cx| {
                    crate::telemetry::mark_notice_shown();
                    crate::views::privacy_card::show(cx);
                    // 告知之后立刻补查一次(这次带统计头)。否则新用户看引导时,启动 10 秒那次检查
                    // 不带统计头,下一次要等 6 小时 —— 装完试用一会儿就关的人,当天既不算新增也不算活跃
                    cx.spawn(async move |cx| {
                        let checked = cx.background_executor().spawn(async { crate::updater::check() }).await;
                        if let (Ok(Some(m)), false) = (checked, translocated) {
                            cx.update(|cx| crate::views::update_card::offer(m, bundle, cx));
                        }
                    })
                    .detach();
                })
            });
        }
        executor.timer(std::time::Duration::from_secs(10)).await;
        loop {
            match executor.spawn(async { crate::updater::check() }).await {
                Ok(Some(_)) if translocated => {}
                Ok(Some(m)) => {
                    let bundle = bundle.clone();
                    cx.update(|cx| crate::views::update_card::offer(m, bundle, cx));
                }
                Ok(None) => {}
                // 断网、GitHub 抽风都是常态,静默等下一轮
                Err(e) => tracing::debug!("检查更新失败: {e:#}"),
            }
            executor.timer(std::time::Duration::from_secs(6 * 3600)).await;
        }
    })
    .detach();
}

actions!(gtree, [About, OpenSettings, Quit, Hide, HideOthers, ShowAll, Minimize, Zoom, CloseWindow, InstallCli, UninstallCli]);

/// macOS 菜单栏(应用菜单 + 窗口菜单)和对应的快捷键。GPUI 不会自动生成这些 ——
/// 不设的话菜单栏只有一个空壳应用名,⌘Q 也没人接。
fn install_menus(cx: &mut App) {
    cx.on_action(|_: &About, _cx| show_about_panel());
    cx.on_action(|_: &OpenSettings, cx| crate::views::settings::toggle(cx));
    crate::views::settings::init(cx);
    // 「gtree 命令」装 / 卸(⌘⇧P 里;设置面板里的按钮走同一个函数)
    cx.on_action(|_: &InstallCli, cx| crate::views::settings::set_cli(true, cx));
    cx.on_action(|_: &UninstallCli, cx| crate::views::settings::set_cli(false, cx));
    cx.on_action(quit);
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    // 菜单 / 快捷键触发动作时,GPUI 正在更新当前窗口;这时再 `update` 同一个窗口会
    // 静默失败(什么都不发生)。要动窗口的,`defer` 到这一轮分发结束之后再做。
    let with_window = |cx: &mut App, f: fn(&mut Window)| {
        cx.defer(move |cx| {
            if let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) {
                let _ = w.update(cx, |_, window, _| f(window));
            }
        });
    };
    cx.on_action(move |_: &Minimize, cx| with_window(cx, |w| w.minimize_window()));
    cx.on_action(move |_: &Zoom, cx| with_window(cx, |w| w.zoom_window()));
    // 关窗不退出:RootView 被全局强引用着,终端和后台拉取照常,点 Dock 图标原样回来
    cx.on_action(move |_: &CloseWindow, cx| with_window(cx, |w| w.remove_window()));
    // ⌘W 在「在新窗口打开」的窗口里:焦点不在窗口里任何元素上时,动作派不到它的视图(只到窗口根),
    // 没人接就冒泡到这里 —— 是文件窗口就关掉它(主窗口的 ⌘W 由 RootView 接,到不了这里)
    cx.on_action(|_: &crate::views::chrome::CloseActive, cx| {
        cx.defer(|cx| {
            if let Some(w) = cx.active_window().filter(|w| crate::views::file_window::is_file_window(w.window_id())) {
                tracing::info!("file window closed by cmd-w (global)");
                let _ = w.update(cx, |_, window, _| window.remove_window());
            }
        });
    });

    use crate::views::chrome::*;
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-shift-w", CloseWindow, None),
        // 下面这些在 RootView 上处理(views/chrome.rs)
        KeyBinding::new("cmd-w", CloseActive, None),
        // 新开 AI 会话(有 Codex 时弹选择框),同终端 / 浏览器的 ⌘T。只在 AI 视图里生效,所以不进菜单
        KeyBinding::new("cmd-t", NewAgentSession, None),
        // 历史对话弹窗(同 Safari / Chrome 的「显示历史记录」),只在 AI 视图里生效,所以不进菜单
        KeyBinding::new("cmd-y", ToggleHistory, None),
        KeyBinding::new("cmd-o", OpenRepo, None),
        KeyBinding::new("cmd-b", ToggleSidebar, None),
        // 右边的文件面板,和 ⌘B 一左一右(同 VS Code 的副侧栏)
        KeyBinding::new("alt-cmd-b", ToggleFiles, None),
        // 右面板的两个标签(同 VS Code 的资源管理器 / 源代码管理);只在有右面板的视图里生效,所以不进菜单
        KeyBinding::new("shift-cmd-e", ShowFilesTab, None),
        KeyBinding::new("ctrl-shift-g", ShowChangesTab, None),
        KeyBinding::new("cmd-[", NavBack, None),
        KeyBinding::new("cmd-]", NavForward, None),
        // 主区域分屏:开合、焦点左右切(同 VS Code 的 ⌘\、iTerm2 的 ⌘⌥方向键);只在这条线的主页里起作用
        KeyBinding::new("cmd-\\", SplitRight, None),
        KeyBinding::new("cmd-shift-\\", SplitDown, None),
        // 焦点换块:⌃⌘ 方向键哪里都能用(菜单里显示的是它,排在前面)。⌘⌥ 方向键(同 iTerm2)也留着,
        // 但焦点在代码编辑器里时 ⌘⌥↑↓ 归编辑器「在上 / 下一行加光标」(更内层的绑定先拿到),只有 ←→ 照常换块
        KeyBinding::new("ctrl-cmd-left", FocusPaneLeft, None),
        KeyBinding::new("ctrl-cmd-right", FocusPaneRight, None),
        KeyBinding::new("ctrl-cmd-up", FocusPaneUp, None),
        KeyBinding::new("ctrl-cmd-down", FocusPaneDown, None),
        KeyBinding::new("cmd-alt-left", FocusPaneLeft, None),
        KeyBinding::new("cmd-alt-right", FocusPaneRight, None),
        KeyBinding::new("cmd-alt-up", FocusPaneUp, None),
        KeyBinding::new("cmd-alt-down", FocusPaneDown, None),
        KeyBinding::new("cmd-shift-enter", MaximizePane, None),
        // 委派请求卡片(右下角):⌘↩ 批准、⌘. 拒绝(macOS 的「取消」惯例)
        KeyBinding::new("cmd-enter", crate::views::chrome::ApproveCard, None),
        KeyBinding::new("cmd-.", crate::views::chrome::DeclineCard, None),
        // 文件页的代码编辑器里 ⌘[ ⌘] 是减少 / 增加缩进,后退前进另配 VS Code 的 ⌃- / ⌃⇧-(全局都能用)
        KeyBinding::new("ctrl--", NavBack, None),
        KeyBinding::new("ctrl-shift--", NavForward, None),
        // 跳到定义(⌘ 点击名字、右键菜单之外的键盘入口),同 VS Code
        KeyBinding::new("f12", gpui_component::input::GoToDefinition, Some("Input")),
        // 文件视图存盘(别的视图里不起作用)
        KeyBinding::new("cmd-s", SaveFile, None),
        // 文件编辑器的命令(同 VS Code;views/editor_cmds.rs)。⌃G / ⌘⇧O 打开 ⌘P 浮层的 `:` / `@` 模式;
        // 工作区符号的 ⌘T 已经是「新开会话」,只走命令面板和 ⌘P 的 `#`
        KeyBinding::new("ctrl-g", crate::views::editor_cmds::GoToLine, None),
        KeyBinding::new("cmd-shift-o", crate::views::editor_cmds::GoToSymbol, None),
        KeyBinding::new("cmd-alt-f", crate::views::editor_cmds::FindReplace, None),
        // 这几个只在焦点在文件编辑器里时生效(终端里的 ⌘D、⌘/ 不拦)
        KeyBinding::new("cmd-/", crate::views::editor_cmds::ToggleLineComment, Some("FileEditor")),
        // 行操作(同 VS Code)。绑在「FileEditor 里的 Input」上:编辑器自己把 ⇧⌥↑↓ 绑成了加光标(同一层,后绑的赢),
        // 加光标还有 ⌘⌥↑↓;只挂在文件编辑器里,别的输入框(提交说明、搜索框)不受影响
        KeyBinding::new("alt-up", crate::views::editor_cmds::MoveLineUp, Some("FileEditor > Input")),
        KeyBinding::new("alt-down", crate::views::editor_cmds::MoveLineDown, Some("FileEditor > Input")),
        KeyBinding::new("shift-alt-up", crate::views::editor_cmds::CopyLineUp, Some("FileEditor > Input")),
        KeyBinding::new("shift-alt-down", crate::views::editor_cmds::CopyLineDown, Some("FileEditor > Input")),
        KeyBinding::new("cmd-shift-k", crate::views::editor_cmds::DeleteLine, Some("FileEditor > Input")),
        KeyBinding::new("cmd-l", crate::views::editor_cmds::SelectLine, Some("FileEditor > Input")),
        // ⌘↩ / ⌘⇧↩ 在编辑器里插新行(同 VS Code);全局的 ⌘↩ 是批准委派卡片 —— 有卡片时编辑器里也照样批准(见 editor_cmds),
        // ⌘⇧↩ 的「最大化这一块」在编辑器里让给插行,别处照旧
        KeyBinding::new("cmd-enter", crate::views::editor_cmds::InsertLineBelow, Some("FileEditor > Input")),
        KeyBinding::new("cmd-shift-enter", crate::views::editor_cmds::InsertLineAbove, Some("FileEditor > Input")),
        KeyBinding::new("shift-alt-a", crate::views::editor_cmds::ToggleBlockComment, Some("FileEditor > Input")),
        KeyBinding::new("cmd-alt-[", crate::views::editor_cmds::FoldHere, Some("FileEditor > Input")),
        KeyBinding::new("cmd-alt-]", crate::views::editor_cmds::UnfoldHere, Some("FileEditor > Input")),
        KeyBinding::new("cmd-k cmd-0", crate::views::editor_cmds::FoldAll, Some("FileEditor > Input")),
        KeyBinding::new("cmd-k cmd-j", crate::views::editor_cmds::UnfoldAll, Some("FileEditor > Input")),
        KeyBinding::new("cmd-d", crate::views::editor_cmds::SelectNextOccurrence, Some("FileEditor")),
        KeyBinding::new("cmd-shift-l", crate::views::editor_cmds::SelectAllOccurrences, Some("FileEditor")),
        // ⌥Z 切换自动换行(同 VS Code);只在文件编辑器里,终端 / 输入框里 ⌥Z 照常打字
        KeyBinding::new("alt-z", crate::views::editor_cmds::ToggleSoftWrap, Some("FileEditor")),
        // 行号旁的 git 改动:下一处 / 上一处(同 VS Code);F2 重命名当前文件(编辑器没有「重命名符号」,同 VS Code 资源管理器里的 F2)
        KeyBinding::new("alt-f5", crate::views::git_gutter::NextChange, Some("FileEditor")),
        KeyBinding::new("shift-alt-f5", crate::views::git_gutter::PrevChange, Some("FileEditor")),
        KeyBinding::new("f2", crate::views::file_ops::RenameInTree, Some("FileEditor")),
        // 焦点在文件树上(点过树里的行):F2 / ↩ 重命名选中的那一行(同 macOS Finder、VS Code mac 的资源管理器)。
        // 就地改名的输入框在树里面,它的 ↩ 绑在更内层的 Input 上,先拿到
        KeyBinding::new("f2", crate::views::file_ops::RenameSelectedInTree, Some("FileTree")),
        KeyBinding::new("enter", crate::views::file_ops::RenameSelectedInTree, Some("FileTree")),
        // ⌘ 数字 = 侧栏第几项(和 Safari / Xcode 一样,不用记)
        KeyBinding::new("cmd-1", ShowNetwork, None),
        KeyBinding::new("cmd-2", ShowOverview, None),
        KeyBinding::new("cmd-3", ShowChanges, None),
        KeyBinding::new("cmd-4", ShowAi, None),
        // 协作视图的关系图缩放(别的视图里不起作用)
        KeyBinding::new("cmd-=", NetZoomIn, None),
        KeyBinding::new("cmd-+", NetZoomIn, None),
        KeyBinding::new("cmd--", NetZoomOut, None),
        KeyBinding::new("cmd-0", NetZoomFit, None),
        // 文件页看图:焦点在图上时(点一下图)⌘0 / ⌘1 / ⌘= / ⌘- 管缩放,盖过上面的侧栏切换 / 关系图缩放
        KeyBinding::new("cmd-0", crate::views::image_view::ImageFit, Some("ImageViewer")),
        KeyBinding::new("cmd-1", crate::views::image_view::ImageActual, Some("ImageViewer")),
        KeyBinding::new("cmd-=", crate::views::image_view::ImageZoomIn, Some("ImageViewer")),
        KeyBinding::new("cmd-+", crate::views::image_view::ImageZoomIn, Some("ImageViewer")),
        KeyBinding::new("cmd--", crate::views::image_view::ImageZoomOut, Some("ImageViewer")),
    ]);
    install_menu_bar(cx);
}

/// 菜单栏。切换语言时重新调用(`i18n::set_language`)—— GPUI 的菜单是一次性设进系统的,
/// 文字变了只能整份重设。只碰菜单不碰窗口,在动作回调里调也安全。
pub(crate) fn install_menu_bar(cx: &mut App) {
    use crate::views::chrome::*;
    let t = crate::i18n::t();
    let (m, c) = (&t.menu, &t.common);
    cx.set_menus([
        Menu::new("gtree").items([
            MenuItem::action(m.about, About),
            MenuItem::separator(),
            MenuItem::action(m.settings, OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu(m.services, SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(m.hide, Hide),
            MenuItem::action(m.hide_others, HideOthers),
            MenuItem::action(m.show_all, ShowAll),
            MenuItem::separator(),
            MenuItem::action(m.quit, Quit),
        ]),
        Menu::new(m.file).items([
            MenuItem::action(m.open_repo, OpenRepo),
            MenuItem::action(m.clone_repo, CloneRepo),
            MenuItem::separator(),
            MenuItem::action(t.file.m_new_file, crate::views::file_ops::NewFileInTree),
            MenuItem::action(t.file.m_new_folder, crate::views::file_ops::NewFolderInTree),
            MenuItem::separator(),
            MenuItem::action(m.close, CloseActive),
        ]),
        // 编辑 / 前往:文件编辑器的命令(views/editor_cmds.rs)
        Menu::new(t.editor.menu_edit).items([
            MenuItem::action(t.editor.find_replace, crate::views::editor_cmds::FindReplace),
            MenuItem::action(t.plugins.cmd_global_find, crate::views::root::GlobalFind),
            MenuItem::separator(),
            MenuItem::action(t.editor.toggle_comment, crate::views::editor_cmds::ToggleLineComment),
            MenuItem::action(t.editor.toggle_block_comment, crate::views::editor_cmds::ToggleBlockComment),
            MenuItem::separator(),
            MenuItem::action(t.editor.move_line_up, crate::views::editor_cmds::MoveLineUp),
            MenuItem::action(t.editor.move_line_down, crate::views::editor_cmds::MoveLineDown),
            MenuItem::action(t.editor.copy_line_up, crate::views::editor_cmds::CopyLineUp),
            MenuItem::action(t.editor.copy_line_down, crate::views::editor_cmds::CopyLineDown),
            MenuItem::action(t.editor.insert_line_below, crate::views::editor_cmds::InsertLineBelow),
            MenuItem::action(t.editor.insert_line_above, crate::views::editor_cmds::InsertLineAbove),
            MenuItem::action(t.editor.delete_line, crate::views::editor_cmds::DeleteLine),
            MenuItem::action(t.editor.select_line, crate::views::editor_cmds::SelectLine),
            MenuItem::separator(),
            MenuItem::action(t.editor.fold, crate::views::editor_cmds::FoldHere),
            MenuItem::action(t.editor.unfold, crate::views::editor_cmds::UnfoldHere),
            MenuItem::action(t.editor.fold_all, crate::views::editor_cmds::FoldAll),
            MenuItem::action(t.editor.unfold_all, crate::views::editor_cmds::UnfoldAll),
            MenuItem::separator(),
            MenuItem::action(t.editor.select_next, crate::views::editor_cmds::SelectNextOccurrence),
            MenuItem::action(t.editor.select_all_occurrences, crate::views::editor_cmds::SelectAllOccurrences),
        ]),
        Menu::new(m.view).items([
            MenuItem::action(c.tab_network, ShowNetwork),
            MenuItem::action(c.tab_current, ShowOverview),
            MenuItem::action(c.tab_changes, ShowChanges),
            MenuItem::separator(),
            // 「改动」的三段也能从菜单直达(原来的 Graph / Diff / 时间线)
            MenuItem::action(c.tab_timeline, ShowSnapshot),
            MenuItem::action((c.changes_sub)(c.tab_graph), ShowGraph),
            MenuItem::action((c.changes_sub)(c.tab_diff), ShowDiff),
            MenuItem::separator(),
            MenuItem::action(m.toggle_sidebar, ToggleSidebar),
            MenuItem::action(m.toggle_files, ToggleFiles),
            MenuItem::action(t.editor.toggle_word_wrap, crate::views::editor_cmds::ToggleSoftWrap),
            MenuItem::action(m.back, NavBack),
            MenuItem::action(m.forward, NavForward),
            MenuItem::separator(),
            MenuItem::action(m.split_right, SplitRight),
            MenuItem::action(m.split_down, SplitDown),
            MenuItem::action(m.maximize_pane, MaximizePane),
            MenuItem::action(m.focus_left_pane, FocusPaneLeft),
            MenuItem::action(m.focus_right_pane, FocusPaneRight),
            MenuItem::action(m.focus_up_pane, FocusPaneUp),
            MenuItem::action(m.focus_down_pane, FocusPaneDown),
        ]),
        Menu::new(t.editor.menu_go).items([
            MenuItem::action(t.plugins.cmd_quick_open, crate::views::root::QuickOpen),
            MenuItem::action(t.editor.go_to_line, crate::views::editor_cmds::GoToLine),
            MenuItem::action(t.editor.go_to_symbol, crate::views::editor_cmds::GoToSymbol),
            MenuItem::action(t.editor.go_to_workspace_symbol, crate::views::editor_cmds::GoToWorkspaceSymbol),
            MenuItem::separator(),
            MenuItem::action(t.editor.go_to_definition, gpui_component::input::GoToDefinition),
            MenuItem::action(t.editor.next_change, crate::views::git_gutter::NextChange),
            MenuItem::action(t.editor.prev_change, crate::views::git_gutter::PrevChange),
            MenuItem::action(m.back, NavBack),
            MenuItem::action(m.forward, NavForward),
        ]),
        Menu::new(m.window).items([
            MenuItem::action(m.minimize, Minimize),
            MenuItem::action(m.zoom, Zoom),
            MenuItem::separator(),
            MenuItem::action(m.close_window, CloseWindow),
        ]),
    ]);
}

/// 系统标准的「关于」面板:名字、版本、图标都从 Info.plist 读 —— 版本号后面括号里
/// 是打包时的提交(`CFBundleVersion`,见 scripts/bundle-macos.sh)。
fn show_about_panel() {
    #[cfg(target_os = "macos")]
    {
        let Some(mtm) = objc2::MainThreadMarker::new() else { return };
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        app.orderFrontStandardAboutPanel(None);
        // 面板要到前台:gtree 不在前台时(从菜单栏点进来一般在),不加这句会被压在别的窗口下
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }
}

/// ⌘Q:内嵌终端里还有 claude 在跑就先问一句 —— 退出会把这些会话一起结束,
/// 一个误触就断掉几个正在干活的 agent 代价太大。没有就直接退。
fn quit(_: &Quit, cx: &mut App) {
    // 有没存的文件先问(同关标签:保存 / 不保存 / 取消);问完再看 claude
    let unsaved: Vec<Entity<crate::state::file_buffer::FileBuffer>> = root_view(cx)
        .map(|root| root.read(cx).file_buffers.values().filter(|b| b.read(cx).edited).cloned().collect())
        .unwrap_or_default();
    if !unsaved.is_empty() {
        cx.defer(move |cx| confirm_quit_unsaved(unsaved, cx));
        return;
    }
    quit_checking_claude(cx);
}

/// ⌘Q 时有没存的文件:保存 / 不保存 / 取消。保存全部写上才接着退(有一个没存上就停下,提示留在那个文件上)。
fn confirm_quit_unsaved(unsaved: Vec<Entity<crate::state::file_buffer::FileBuffer>>, cx: &mut App) {
    let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else {
        quit_checking_claude(cx);
        return;
    };
    let _ = window.update(cx, |_, window, cx| {
        let t = crate::i18n::t();
        let names: Vec<String> = unsaved.iter().map(|b| b.read(cx).rel.rsplit('/').next().unwrap_or_default().to_string()).collect();
        let answer = window.prompt(
            PromptLevel::Warning,
            &(t.root.unsaved_close)(&names.join("、")),
            Some(t.root.unsaved_close_detail),
            &[t.file.save, t.root.dont_save, t.common.cancel],
            cx,
        );
        cx.spawn(async move |cx| {
            let Ok(choice) = answer.await else { return };
            if choice == 2 {
                return;
            }
            if choice == 0 {
                for b in &unsaved {
                    let (dir, rel, base, text) = cx.update(|cx| {
                        let b = b.read(cx);
                        (b.dir.clone(), b.rel.clone(), b.base.clone(), b.text.clone())
                    });
                    let t2 = text.clone();
                    let res = cx
                        .background_executor()
                        .spawn(async move { gtree_core::filetree::write_text_if_unchanged(&dir, &rel, &base, &t2) })
                        .await;
                    let ok = matches!(res, Ok(true));
                    cx.update(|cx| {
                        b.update(cx, |b, cx| {
                            if ok {
                                b.base = text;
                                b.edited = b.text != b.base;
                                b.note = None;
                            } else {
                                b.note = Some(match res {
                                    Err(e) => crate::state::file_buffer::FileNote::Failed(crate::i18n::core_message(&e.to_string())),
                                    _ => crate::state::file_buffer::FileNote::Conflict,
                                });
                            }
                            cx.notify();
                        })
                    });
                    if !ok {
                        return;
                    }
                }
            }
            cx.update(quit_checking_claude);
        })
        .detach();
    });
}

fn quit_checking_claude(cx: &mut App) {
    let running = cx
        .try_global::<GtreeRoot>()
        .map(|g| g.0.clone())
        .map(|root| root.read(cx).running_claude_count(cx))
        .unwrap_or(0);
    if running == 0 {
        cx.quit();
        return;
    }
    // 窗口这会儿正被 GPUI 占着(见 install_menus 里 with_window 的说明),延后再弹
    cx.defer(move |cx| confirm_quit(running, cx));
}

/// 有 claude 在跑时的退出确认(系统的提示框,挂在窗口上)。
fn confirm_quit(running: usize, cx: &mut App) {
    let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else {
        cx.quit();
        return;
    };
    let _ = window.update(cx, |_, window, cx| {
        let t = crate::i18n::t();
        let answer = window.prompt(
            PromptLevel::Warning,
            &(t.menu.quit_running)(running),
            Some((t.menu.quit_running_detail)(crate::views::session_restore::continue_busy())),
            &[t.menu.quit_confirm, t.common.cancel],
            cx,
        );
        cx.spawn(async move |cx| {
            if answer.await == Ok(0) {
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

/// 跨窗口存活的应用状态:强引用持有 RootView(承载所有 tab / workspace)。
/// 关闭窗口后视图树被 drop,但此处的强引用让 RootView 实体继续存活(含后台
/// 自动 fetch / 监听),重新打开窗口时复用它 —— 像原生 App,关窗不丢状态。
struct GtreeRoot(Entity<RootView>);
impl Global for GtreeRoot {}

/// 打开一组路径(`gtree <路径>`、Finder 打开、终端里 ⌘ 点都到这里):找到主窗口(关了就重建),
/// 提到前台 —— 这是用户主动要打开的,可以抢焦点 —— 交给 `RootView::open_requests`。
pub(crate) fn dispatch_open(reqs: Vec<crate::open_request::OpenRequest>, cx: &mut App) {
    let main = |cx: &App| cx.windows().into_iter().find(|w| !crate::views::file_window::is_file_window(w.window_id()));
    if main(cx).is_none() || root_view(cx).is_none() {
        open_main_window(None, cx);
    }
    let (Some(handle), Some(root)) = (main(cx), root_view(cx)) else { return };
    tracing::info!(n = reqs.len(), "open request dispatched");
    // 调试 / 截图实例(GTREE_LISTEN=1 验收时)照样不抢焦点
    let front = !crate::background::enabled();
    if front {
        cx.activate(true);
    }
    let _ = cx.update_window(handle, |_, window, cx| {
        if front {
            window.activate_window();
        }
        root.update(cx, |v, cx| v.open_requests(reqs, window, cx));
    });
}

/// 跨窗口存活的那个 RootView(还没建窗时为 None)。
pub(crate) fn root_view(cx: &App) -> Option<Entity<RootView>> {
    cx.try_global::<GtreeRoot>().map(|g| g.0.clone())
}

/// 深浅色跟系统走;`GTREE_THEME=light|dark` 可强制(截图验收用,不用去改系统外观)。
fn sync_theme(window: Option<&mut Window>, cx: &mut App) {
    use gpui_component::theme::{Theme, ThemeMode};
    match std::env::var("GTREE_THEME").ok().as_deref() {
        Some("dark") => Theme::change(ThemeMode::Dark, window, cx),
        Some("light") => Theme::change(ThemeMode::Light, window, cx),
        _ => Theme::sync_system_appearance(window, cx),
    }
    {
        use gpui_component::ActiveTheme;
        crate::views::tokens::set_dark(cx.theme().is_dark());
    }
}

fn snapshot_target() -> Option<std::path::PathBuf> {
    std::env::args().skip_while(|a| a != "--snapshot").nth(1).map(std::path::PathBuf::from)
}

/// `--tab overview|graph|diff|snapshot|file|ai|network`:启动时直接打开的视图。
/// 没给就回到上次关闭时停的那一页(第一次打开是工作台)。
fn initial_tab() -> Option<crate::views::root::ActiveTab> {
    use crate::views::root::ActiveTab;
    match std::env::args().skip_while(|a| a != "--tab").nth(1) {
        Some(name) => ActiveTab::from_key(&name),
        None => crate::prefs::get_str(crate::views::chrome::LAST_TAB_KEY).and_then(|k| ActiveTab::from_key(&k)),
    }
}

/// 升级到 4 个导航项后,老用户第一次打开提示一次。新用户(还没看完引导)不提示:他们没见过旧的。
fn nav_v2_notice_due() -> bool {
    const KEY: &str = "nav_v2";
    if crate::prefs::get_i64(KEY).is_some() {
        return false;
    }
    crate::prefs::set_i64(KEY, 1);
    crate::prefs::get_i64("onboarding").is_some_and(|v| v >= 1)
}

/// 恢复上次打开着的项目(`open_projects`)。一个都没记下(或都不在了)就还是欢迎页。
fn restore_open_projects(v: &Entity<RootView>, window: &mut Window, cx: &mut App) {
    let saved = crate::open_projects::load();
    if saved.projects.is_empty() {
        return;
    }
    v.update(cx, |v, cx| {
        for (root, wt) in &saved.projects {
            v.open_workspace(root.clone(), window, cx);
            if wt != root {
                if let Some(ws) = v.workspaces.iter().find(|w| w.read(cx).root == *root) {
                    ws.update(cx, |ws, _| ws.pending_worktree = Some(wt.clone()));
                }
            }
        }
        v.switch_ws(saved.active, cx);
        // 恢复途中每开一个都记了一次(那时 worktree 还没切过去),这里按恢复好的目标再记一次
        crate::open_projects::save(&saved);
    });
}

/// 打开主窗口(初始启动与 Dock 重新激活共用)。
/// 已有存活的 RootView(全局)则复用,保留之前的全部 tab 状态;否则新建并存入全局。
fn open_main_window(initial_repo: Option<std::path::PathBuf>, cx: &mut App) {
    // `GTREE_WINDOW_SIZE=640x700`:截图验收窄窗口(设置面板左栏收成图标等)用
    let (w, h) = std::env::var("GTREE_WINDOW_SIZE")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(w, h)| Some((w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?))))
        .unwrap_or((1280., 800.));
    let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
    // 后台启动:先不上屏、不成为 key 窗口,建好后再塞到用户眼前那个窗口下面(见 background.rs)
    let background = crate::background::for_launch_window();
    let handle = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // 标题栏透明、红绿灯落进侧栏顶部(macOS 原生 app 的布局,如 Finder / Codex)。
            // 拖动窗口由 gtree 自己处理(`RootView::drag_region`),所以要求 AppKit 别把
            // 顶部当成系统拖动区 —— 否则那一条上的按钮点击会被它延迟、双击被它抢走。
            titlebar: Some(TitlebarOptions {
                title: Some("gtree".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.), px(14.))),
            }),
            app_owns_titlebar_drag: true,
            focus: !background,
            show: !background,
            ..Default::default()
        },
        move |window, cx| {
            // 跟随系统深浅色。只在启动时同步一次是不够的:macOS 外观设成「自动」时
            // 会在日出日落切换,gtree 会停在启动那一刻的颜色。挂在窗口上而不是
            // RootView 里 —— RootView 跨窗口复用,关窗再从 Dock 打开时不会重新构造。
            window
                .observe_window_appearance(|window, cx| {
                    sync_theme(Some(window), cx);
                    window.refresh();
                })
                .detach();
            sync_theme(Some(window), cx);
            let view = if let Some(existing) = cx.try_global::<GtreeRoot>().map(|g| g.0.clone()) {
                existing
            } else {
                let workspace = initial_repo
                    .clone()
                    .map(|p| cx.new(|cx| WorkspaceState::new(p, cx)));
                let v = cx.new(|cx| RootView::new(workspace, window, cx));
                // `--tab <视图>`:启动直接进某个视图(只在首次建窗时生效)
                if let Some(tab) = initial_tab() {
                    v.update(cx, |v, cx| v.set_tab(tab, cx));
                }
                // `--select <worktree 路径>`:协作视图里预先选中一个 worktree(截图 / 演示用)
                if let Some(sel) = std::env::args().skip_while(|a| a != "--select").nth(1) {
                    v.update(cx, |v, _| v.net_selected = Some(std::path::PathBuf::from(sel)));
                }
                // `--find <词>`:打开全局搜索并搜这个词(截图 / 演示用)
                if let Some(q) = std::env::args().skip_while(|a| a != "--find").nth(1) {
                    v.update(cx, |v, cx| {
                        v.global_find_input.update(cx, |i, cx| i.set_value(q, window, cx));
                        v.toggle_global_find(window, cx);
                    });
                }
                // 从 Dock / Finder 打开(没指定仓库):恢复上次关掉前打开着的项目和各自选中的 worktree
                // (截图实例也恢复 —— 方便验收;它只是不往回写,见 `open_projects::enabled`)
                if initial_repo.is_none() {
                    restore_open_projects(&v, window, cx);
                }
                cx.set_global(GtreeRoot(v.clone()));
                v
            };
            cx.new(|cx| Root::new(view, window, cx))
        },
    )
    .expect("failed to open window");
    #[cfg(target_os = "macos")]
    if background {
        crate::background::order_in_behind_front_window();
    }
    // 调试版截图验收用:GTREE_DEBUG_MOUSE=<x>,<y>[,<秒>] 启动后等几秒(默认 6,等侧栏的行加载出来)把鼠标「移到」那里
    // (看悬停提示,截图拍不到真鼠标)。要等异步数据(MR 要查好几秒)就把秒数给大些
    if let Some((x, y, secs)) = cfg!(debug_assertions)
        .then(|| std::env::var("GTREE_DEBUG_MOUSE").ok())
        .flatten()
        .and_then(|v| {
            let mut it = v.split(',').map(|s| s.trim().parse::<f32>().ok());
            Some((it.next()??, it.next()??, it.next().flatten().unwrap_or(6.)))
        })
    {
        cx.spawn(async move |cx| {
            // 真鼠标会一路发移动事件;这里补两下(第二下落在已经画出来的元素上)
            for wait in [(secs * 1000.) as u64, 100] {
                cx.background_executor().timer(std::time::Duration::from_millis(wait)).await;
                let _ = handle.update(cx, |_, window, cx| {
                    let ev = MouseMoveEvent { position: point(px(x), px(y)), pressed_button: None, modifiers: Modifiers::default() };
                    let _ = window.dispatch_event(PlatformInput::MouseMove(ev), cx);
                });
            }
        })
        .detach();
    }
    // 调试版截图验收用:GTREE_DEBUG_OPEN_FILE=<相对路径>[,history] 启动 3 秒后(等 worktree 读出来)在文件页打开它,
    // 带 history 顺便打开「提交历史」栏
    if let Some(spec) = cfg!(debug_assertions).then(|| std::env::var("GTREE_DEBUG_OPEN_FILE").ok()).flatten() {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
            let _ = cx.update(|cx| {
                let Some(v) = cx.try_global::<GtreeRoot>().map(|g| g.0.clone()) else { return };
                let (rel, history) = match spec.split_once(',') {
                    Some((r, h)) => (r.to_string(), h == "history"),
                    None => (spec.clone(), false),
                };
                v.update(cx, |this, cx| {
                    this.open_file_in_main(rel, None, cx);
                    if history {
                        this.slide_to(|r| &mut r.file_history_panel, true, cx);
                        this.workspace.update(cx, |ws, cx| ws.set_file_history_wanted(true, cx));
                    }
                });
            });
        })
        .detach();
    }
    // 调试版截图验收用:GTREE_DEBUG_RENAME=<第几个项目> 启动 3 秒后进入侧栏改名(右键菜单截图里点不到)
    if let Some(i) = cfg!(debug_assertions)
        .then(|| std::env::var("GTREE_DEBUG_RENAME").ok())
        .flatten()
        .and_then(|v| v.trim().parse::<usize>().ok())
    {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
            let _ = handle.update(cx, |_, window, cx| {
                if let Some(v) = cx.try_global::<GtreeRoot>().map(|g| g.0.clone()) {
                    v.update(cx, |this, cx| this.start_project_rename(i, window, cx));
                }
            });
        })
        .detach();
    }
    // 调试版验收用:GTREE_DEBUG_START_ACTS="<worktree 名>:<按钮>;…" 启动 6 秒后依次替用户按开始页的按钮(每个隔 4 秒),
    // 见 `RootView::debug_start_act`
    if let Some(spec) = cfg!(debug_assertions).then(|| std::env::var("GTREE_DEBUG_START_ACTS").ok()).flatten() {
        let steps: Vec<(String, String)> =
            spec.split(';').filter_map(|p| p.split_once(':').map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))).collect();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(6)).await;
            for (wt, act) in steps {
                let _ = handle.update(cx, |_, window, cx| {
                    if let Some(v) = root_view(cx) {
                        v.update(cx, |v, cx| v.debug_start_act(&wt, &act, window, cx));
                    }
                });
                cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
            }
            eprintln!("[start-acts] done");
        })
        .detach();
    }
    // 调试版验收分屏用:GTREE_DEBUG_PANES=<步骤>;<步骤>… 启动 4 秒后依次做(每步隔 1 秒,`wait:<秒>` 多等):
    // `open:<相对路径>`(同 ⌘P 打开)、`split` / `splitdown`(⌘\ / ⌘⇧\)、`drop:<相对路径>:<left|right|top|bottom|center>`
    // (从文件树拖到焦点块的那个位置)、`focus:<第几块>`、`scroll:<行数>`(当前文件标签往下滚)、`type:<文字>`(在当前编辑器光标处输入)、
    // `window:<相对路径>`(在新窗口打开)、`shell:<命令>`(开一个只有 shell 的终端标签并敲这行,验终端链接用)。每步做完往日志写一行布局(`pane-debug`)
    if let Some(spec) = cfg!(debug_assertions).then(|| std::env::var("GTREE_DEBUG_PANES").ok()).flatten() {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
            for step in spec.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(w) = step.strip_prefix("wait:").and_then(|w| w.parse::<f32>().ok()) {
                    cx.background_executor().timer(std::time::Duration::from_secs_f32(w)).await;
                    continue;
                }
                let step = step.to_string();
                let _ = cx.update_window(handle.into(), |_, window, cx| {
                    if let Some(v) = root_view(cx) {
                        v.update(cx, |v, cx| v.debug_pane_op(&step, window, cx));
                    }
                });
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            }
        })
        .detach();
    }
    // 调试版截图验收用:GTREE_DEBUG_CLICK=<x>,<y>;<x>,<y>… 启动 8 秒后依次点这些位置(每下隔 1 秒);
    // 前面加 `cmd:` 表示按住 ⌘ 点(`cmd:120,300`,验 ⌘ 点链接用);`wait:<秒>` 先等一会儿(等模拟按键打完字);
    // `cmdhover:<x>,<y>` 按住 ⌘ 移到那里、不点(验 ⌘ 悬停预览);`drag:<x1>,<y1>,<x2>,<y2>` 按下拖过去再松开
    if let Some(points) = cfg!(debug_assertions).then(|| std::env::var("GTREE_DEBUG_CLICK").ok()).flatten() {
        let hovers: std::collections::HashSet<usize> = points
            .split(';')
            .enumerate()
            .filter(|(_, p)| p.trim().starts_with("cmdhover:"))
            .map(|(i, _)| i)
            .collect();
        // `wheel:<x>,<y>,<dy>` 在 (x,y) 处滚一下滚轮(和点击排在同一串里,验「滚动后再点」这类顺序);
        // `wheel:<x>,<y>,<dx>,<dy>` 带横向分量(触控板横滑,dx 负 = 内容往左、看右边)
        let wheels: std::collections::HashMap<usize, (f32, f32, f32, f32)> = points
            .split(';')
            .enumerate()
            .filter_map(|(i, p)| {
                let v: Vec<f32> = p.trim().strip_prefix("wheel:")?.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                match v.len() {
                    3 => Some((i, (v[0], v[1], 0., v[2]))),
                    4 => Some((i, (v[0], v[1], v[2], v[3]))),
                    _ => None,
                }
            })
            .collect();
        // `drag:<x1>,<y1>,<x2>,<y2>` 从 (x1,y1) 按下、分几步拖到 (x2,y2) 松开(拖分隔条这类,排在同一串里);
        // `draghold:` 同样拖过去但不松手(截拖动中的落点指示)
        let drags: std::collections::HashMap<usize, (f32, f32, f32, f32, bool)> = points
            .split(';')
            .enumerate()
            .filter_map(|(i, p)| {
                let (rest, hold) = match p.trim().strip_prefix("draghold:") {
                    Some(r) => (r, true),
                    None => (p.trim().strip_prefix("drag:")?, false),
                };
                let v: Vec<f32> = rest.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                (v.len() == 4).then(|| (i, (v[0], v[1], v[2], v[3], hold)))
            })
            .collect();
        // `rclick:<x>,<y>` 右键点(验右键菜单)
        let rights: std::collections::HashSet<usize> =
            points.split(';').enumerate().filter(|(_, p)| p.trim().starts_with("rclick:")).map(|(i, _)| i).collect();
        let points: Vec<(f32, f32, bool)> = points
            .split(';')
            .map(|p| p.trim().strip_prefix("rclick:").unwrap_or(p))
            .map(|p| if p.trim().starts_with("wheel:") || p.trim().starts_with("drag") { "0,0" } else { p })
            .filter_map(|p| {
                // wait:<秒> 记成 (秒, NaN):下面见到 NaN 就只等不点
                if let Some(w) = p.trim().strip_prefix("wait:") {
                    return Some((w.parse().ok()?, f32::NAN, false));
                }
                let p = p.trim().strip_prefix("cmdhover:").map(|r| format!("cmd:{r}")).unwrap_or_else(|| p.to_string());
                let (cmd, p) = match p.trim().strip_prefix("cmd:") {
                    Some(rest) => (true, rest),
                    None => (false, p.as_str()),
                };
                p.split_once(',').and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?, cmd)))
            })
            .collect();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(8)).await;
            for (i, (x, y, cmd)) in points.into_iter().enumerate() {
                if let Some(&(x1, y1, x2, y2, hold)) = drags.get(&i) {
                    let m = Modifiers::default();
                    let _ = cx.update_window(handle.into(), |_, window, cx| {
                        let p = point(px(x1), px(y1));
                        let _ = window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: None, modifiers: m }), cx);
                        let _ = window.dispatch_event(
                            PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: p, modifiers: m, click_count: 1, first_mouse: false }),
                            cx,
                        );
                    });
                    for step in 1..=12 {
                        cx.background_executor().timer(std::time::Duration::from_millis(40)).await;
                        let f = step as f32 / 12.;
                        let p = point(px(x1 + (x2 - x1) * f), px(y1 + (y2 - y1) * f));
                        let _ = cx.update_window(handle.into(), |_, window, cx| {
                            let _ = window.dispatch_event(
                                PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: Some(MouseButton::Left), modifiers: m }),
                                cx,
                            );
                        });
                    }
                    cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
                    if hold {
                        continue;
                    }
                    let _ = cx.update_window(handle.into(), |_, window, cx| {
                        let p = point(px(x2), px(y2));
                        let _ = window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: p, modifiers: m, click_count: 1 }), cx);
                    });
                    cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                    continue;
                }
                if let Some(&(wx, wy, dx, dy)) = wheels.get(&i) {
                    let _ = cx.update_window(handle.into(), |_, window, cx| {
                        let position = point(px(wx), px(wy));
                        let modifiers = Modifiers::default();
                        let _ = window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }), cx);
                        let _ = window.dispatch_event(
                            PlatformInput::ScrollWheel(ScrollWheelEvent {
                                position,
                                delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                                modifiers,
                                touch_phase: TouchPhase::Moved,
                            }),
                            cx,
                        );
                    });
                    cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                    continue;
                }
                if hovers.contains(&i) {
                    let _ = cx.update_window(handle.into(), |_, window, cx| {
                        let m = Modifiers { platform: true, ..Default::default() };
                        let _ = window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: point(px(x), px(y)), pressed_button: None, modifiers: m }), cx);
                    });
                    cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                    continue;
                }
                if y.is_nan() {
                    cx.background_executor().timer(std::time::Duration::from_secs_f32(x)).await;
                    continue;
                }
                let button = if rights.contains(&i) { MouseButton::Right } else { MouseButton::Left };
                let _ = cx.update_window(handle.into(), |_, window, cx| {
                    let position = point(px(x), px(y));
                    let m = Modifiers { platform: cmd, ..Default::default() };
                    let _ = window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers: m }), cx);
                    let _ = window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers: m, click_count: 1, first_mouse: false }),
                        cx,
                    );
                    let _ = window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers: m, click_count: 1 }), cx);
                });
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            }
        })
        .detach();
    }
    // 调试版截图验收用:GTREE_DEBUG_UPDATE_OFFER=<版本> 启动就当成「有新版本可更新」,说明取官网线上那版的清单文字
    // (看更新卡片排版用;不会真的去下载,按「更新并重启」前请关掉)
    if let Some(v) = cfg!(debug_assertions).then(|| std::env::var("GTREE_DEBUG_UPDATE_OFFER").ok()).flatten() {
        let notes = std::env::var("GTREE_DEBUG_UPDATE_NOTES").unwrap_or_else(|_| {
            "Go to definition in the file view: hold ⌘ and hover a name, then ⌘-click or press F12 to jump there; when a name is defined in several places, pick one from a list.".into()
        });
        let manifest = crate::updater::Manifest { version: v, notes, assets: Default::default() };
        crate::views::update_card::offer(manifest, std::path::PathBuf::from("/nonexistent/gtree.app"), cx);
    }
    // 调试版截图验收用:GTREE_DEBUG_DRAG=<x1>,<y1>,<x2>,<y2>[,<松手前停多少毫秒>] 启动 9 秒后从 (x1,y1) 按下、分几步拖到 (x2,y2) 松开
    // (拖动排序验收用;停久一点能截到拖动中的样子)
    if let Some(spec) = cfg!(debug_assertions).then(|| std::env::var("GTREE_DEBUG_DRAG").ok()).flatten() {
        let v: Vec<f32> = spec.split(',').filter_map(|n| n.trim().parse().ok()).collect();
        if v.len() >= 4 {
            let (x1, y1, x2, y2) = (v[0], v[1], v[2], v[3]);
            let hold = v.get(4).copied().unwrap_or(300.) as u64;
            cx.spawn(async move |cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(9)).await;
                let m = Modifiers::default();
                let _ = handle.update(cx, |_, window, cx| {
                    let p = point(px(x1), px(y1));
                    let _ = window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: None, modifiers: m }), cx);
                    let _ = window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: p, modifiers: m, click_count: 1, first_mouse: false }),
                        cx,
                    );
                });
                for k in 1..=8 {
                    cx.background_executor().timer(std::time::Duration::from_millis(60)).await;
                    let f = k as f32 / 8.;
                    let _ = handle.update(cx, |_, window, cx| {
                        let p = point(px(x1 + (x2 - x1) * f), px(y1 + (y2 - y1) * f));
                        let _ = window.dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: Some(MouseButton::Left), modifiers: m }),
                            cx,
                        );
                    });
                }
                cx.background_executor().timer(std::time::Duration::from_millis(hold)).await;
                let _ = handle.update(cx, |_, window, cx| {
                    let p = point(px(x2), px(y2));
                    let _ = window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: p, modifiers: m, click_count: 1 }), cx);
                });
            })
            .detach();
        }
    }
    // 调试版验收用:GTREE_DEBUG_DROP=<秒>,<x>,<y>,<松手前停多少毫秒>;<文件路径>[;<文件路径>…] 启动后过 <秒> 秒,
    // 模拟从 Finder 拖这些文件进窗口、移到 (x,y)、停一会儿再松开(拖放安装验收用;停久一点能截到拖动中的样子)
    if let Some(spec) = cfg!(debug_assertions).then(|| std::env::var("GTREE_DEBUG_DROP").ok()).flatten() {
        let mut parts = spec.split(';');
        let v: Vec<f32> = parts.next().unwrap_or_default().split(',').filter_map(|n| n.trim().parse().ok()).collect();
        let paths: Vec<std::path::PathBuf> = parts.map(|p| std::path::PathBuf::from(p.trim())).collect();
        if v.len() >= 4 && !paths.is_empty() {
            let (delay, x, y, hold) = (v[0], v[1], v[2], v[3] as u64);
            cx.spawn(async move |cx| {
                cx.background_executor().timer(std::time::Duration::from_secs_f32(delay)).await;
                let paths = ExternalPaths(paths.into_iter().collect());
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Entered { position: point(px(x - 40.), px(y - 40.)), paths }), cx);
                });
                for k in 1..=6 {
                    cx.background_executor().timer(std::time::Duration::from_millis(60)).await;
                    let f = k as f32 / 6.;
                    let _ = handle.update(cx, |_, window, cx| {
                        let position = point(px(x - 40. + 40. * f), px(y - 40. + 40. * f));
                        let _ = window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Pending { position }), cx);
                    });
                }
                eprintln!("[debug-drop] hovering");
                cx.background_executor().timer(std::time::Duration::from_millis(hold)).await;
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Submit { position: point(px(x), px(y)) }), cx);
                });
                eprintln!("[debug-drop] dropped");
            })
            .detach();
        }
    }
    // 调试版截图验收用:GTREE_DEBUG_WHEEL=<x>,<y>,<dx>,<dy>;… 启动 9 秒后在 (x,y) 处依次滚动滚轮(像素,每下隔 1 秒);
    // 验横向 / 纵向滚动用,dx 为负是往右看
    if let Some(wheels) = cfg!(debug_assertions).then(|| std::env::var("GTREE_DEBUG_WHEEL").ok()).flatten() {
        let wheels: Vec<(f32, f32, f32, f32)> = wheels
            .split(';')
            .filter_map(|w| {
                let v: Vec<f32> = w.split(',').filter_map(|n| n.trim().parse().ok()).collect();
                (v.len() == 4).then(|| (v[0], v[1], v[2], v[3]))
            })
            .collect();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(9)).await;
            for (x, y, dx, dy) in wheels {
                let _ = handle.update(cx, |_, window, cx| {
                    let position = point(px(x), px(y));
                    let modifiers = Modifiers::default();
                    let _ = window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }), cx);
                    let _ = window.dispatch_event(
                        PlatformInput::ScrollWheel(ScrollWheelEvent {
                            position,
                            delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                            modifiers,
                            touch_phase: TouchPhase::Moved,
                        }),
                        cx,
                    );
                });
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            }
        })
        .detach();
    }
    // 调试版截图验收用:GTREE_DEBUG_KEYS=<按键>;<按键>… 启动 8 秒后依次按下(每下隔 1 秒),如 `cmd-shift-p;s;e`;
    // `wait:<秒>` 先等一会儿
    if let Some(keys) = cfg!(debug_assertions).then(|| std::env::var("GTREE_DEBUG_KEYS").ok()).flatten() {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(8)).await;
            for k in keys.split(';').filter(|k| !k.is_empty()) {
                // `wait:<秒>` 先等一会儿(等浮层打开、和 GTREE_DEBUG_CLICK 的鼠标动作错开)
                if let Some(w) = k.trim().strip_prefix("wait:").and_then(|w| w.parse::<f32>().ok()) {
                    cx.background_executor().timer(std::time::Duration::from_secs_f32(w)).await;
                    continue;
                }
                let Ok(ks) = Keystroke::parse(k) else { continue };
                // 别用 `handle.update`:它借着根视图,按键再分发进根视图就重入 panic(见 CLAUDE.md)
                let _ = cx.update_window(handle.into(), |_, window, cx| window.dispatch_keystroke(ks, cx));
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            }
        })
        .detach();
    }
    // 导航改成 4 项后,老用户第一次打开说一声(晚一点弹,等窗口和 Root 的通知层就位)
    if nav_v2_notice_due() {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(1200)).await;
            // 用 AnyWindowHandle 更新窗口,**别用 `handle.update`**:后者会占住窗口的根节点(gpui-component 的 `Root`),
            // 而 push_notification 要读同一个 Root —— 自己读自己,当场 panic(「cannot read Root while it is already being
            // updated」)。从老版本升上来、第一次打开的用户就会撞上一次(弹之前已经记下「弹过了」,所以只崩一次)。
            let any: AnyWindowHandle = handle.into();
            let _ = cx.update_window(any, |_, window, cx| {
                use gpui_component::notification::Notification;
                use gpui_component::WindowExt as _;
                let c = &crate::i18n::t().common;
                window.push_notification(Notification::new().title(c.nav_v2_title).message(c.nav_v2_body), cx);
            });
        })
        .detach();
    }
    // 首次启动引导:窗口有了,开始截背板、打开(没有待打开的就什么也不做)
    cx.defer(crate::views::onboarding::start_pending);
    // `GTREE_OPEN_SETTINGS=1|<分类>|uninstall|search:<词>`:启动就打开设置面板(截图验收用)。
    // 分类:general / agent(旧名 claude)/ remote / plugins / team / privacy / about;
    // `uninstall` 到「隐私与数据」并展开删除确认;`search:hook` 在搜索框里填好「hook」
    if let Ok(v) = std::env::var("GTREE_OPEN_SETTINGS") {
        use crate::views::settings::{open_at, open_item, open_search, Item, Section};
        cx.defer(move |cx| match v.as_str() {
            "uninstall" => open_item(Item::Uninstall, cx),
            "claude" => open_at(Section::Agent, cx),
            q if q.starts_with("search:") => open_search(&q["search:".len()..], cx),
            k => open_at(Section::from_key(k).unwrap_or(Section::General), cx),
        });
    }
}
