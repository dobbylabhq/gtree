//! 给 agent 的模拟器工具(`sim_*`):打开这个 worktree 的 iOS 模拟器、截图、点击、滑动、输入、装 App、启动 App。
//!
//! 设备由 gtree 建(名字以「gtree · 」开头),用户自己的模拟器不碰。每个 worktree 可以有多台(不同机型 / 系统),
//! 其中一台是「当前」的,所有 `sim_*` 工具都操作当前那台;`sim_open` 带 `device_type` / `runtime` 就是切换。
//! 打开设备和启动 App 时会请求 gtree 界面把画面显示在右侧面板(见 `gtree_sim::registry`)。
//! 坐标一律用「点」:截图按点的分辨率出,截图上的像素坐标就是点击坐标。

use crate::mcp::Caller;
use serde_json::{json, Value};

/// 本机能用模拟器时才列出这些工具。
pub fn tools() -> Vec<Value> {
    if !gtree_sim::supported() {
        return Vec::new();
    }
    let d = crate::tr;
    let shot = json!({ "type": "boolean", "description": d("动作做完后是否附一张截图,默认 true", "Attach a screenshot after the action, default true") });
    let num = |zh: &str, en: &str| json!({ "type": "number", "description": d(zh, en) });
    let mut v = vec![
        json!({
            "name": "sim_open",
            "description": d(
                "打开这个 worktree 专属的 iOS 模拟器(没有就建一台,第一次约 30 秒),并在 gtree 右侧面板显示给用户看。返回一张截图。坐标一律用「点」:截图上的像素坐标就是 sim_tap 的坐标。",
                "Open this worktree's own iOS simulator (created on first use, ~30s) and show it to the user in gtree's right panel. Returns a screenshot. All coordinates are in points: pixel coordinates in the screenshot are sim_tap coordinates."),
            "inputSchema": { "type": "object", "properties": open_props() }
        }),
        list_devices_tool(),
        json!({
            "name": "sim_screenshot",
            "description": d("模拟器当前画面的截图(按点的分辨率)", "Screenshot of the simulator's current screen (at point resolution)"),
            "inputSchema": { "type": "object", "properties": {} }
        }),
        // 坐标点击,或按 text / id / role 找元素点(sim_ui.rs)
        crate::sim_ui::tap_tool(),
        json!({
            "name": "sim_swipe",
            "description": d("从 (x1,y1) 滑到 (x2,y2);往上滑页面向下滚", "Swipe from (x1,y1) to (x2,y2); swiping up scrolls the page down"),
            "inputSchema": { "type": "object", "properties": {
                "x1": num("起点横坐标", "start x"), "y1": num("起点纵坐标", "start y"),
                "x2": num("终点横坐标", "end x"), "y2": num("终点纵坐标", "end y"),
                "ms": num("用时毫秒,默认 300", "duration in ms, default 300"), "screenshot": shot
            }, "required": ["x1", "y1", "x2", "y2"] }
        }),
        json!({
            "name": "sim_type",
            "description": d("往当前聚焦的输入框里输入文字(先 sim_tap 点中输入框)", "Type text into the focused field (sim_tap the field first)"),
            "inputSchema": { "type": "object", "properties": { "text": { "type": "string" }, "screenshot": shot }, "required": ["text"] }
        }),
        json!({
            "name": "sim_button",
            "description": d("按硬件按钮:home(回主屏)、lock(锁屏键)", "Press a hardware button: home, lock"),
            "inputSchema": { "type": "object", "properties": { "button": { "type": "string", "enum": ["home", "lock"] }, "screenshot": shot }, "required": ["button"] }
        }),
        json!({
            "name": "sim_install",
            "description": d("把编译好的 .app(模拟器版)装进模拟器;真机版 / .ipa 会被拒绝。想从源码编译再装,用 sim_build", "Install a built .app (simulator build) on the simulator; device builds and .ipa files are rejected. To build from source and install, use sim_build"),
            "inputSchema": { "type": "object", "properties": { "path": { "type": "string", "description": d(".app 的路径", "path to the .app") } }, "required": ["path"] }
        }),
        json!({
            "name": "sim_launch",
            "description": d("启动 App(已在跑就先结束再启动),并在 gtree 右侧面板显示给用户看", "Launch an app (restarting it if running) and show it to the user in gtree's right panel"),
            "inputSchema": { "type": "object", "properties": {
                "bundle_id": { "type": "string" },
                "args": { "type": "array", "items": { "type": "string" }, "description": d("启动参数", "launch arguments") },
                "screenshot": shot
            }, "required": ["bundle_id"] }
        }),
        json!({
            "name": "sim_terminate",
            "description": d("结束 App", "Terminate an app"),
            "inputSchema": { "type": "object", "properties": { "bundle_id": { "type": "string" } }, "required": ["bundle_id"] }
        }),
        json!({
            "name": "sim_open_url",
            "description": d("在模拟器里打开链接(网页或 App 的 scheme / universal link)", "Open a URL in the simulator (web page, app scheme or universal link)"),
            "inputSchema": { "type": "object", "properties": { "url": { "type": "string" }, "screenshot": shot }, "required": ["url"] }
        }),
        json!({
            "name": "sim_shutdown",
            "description": d("关掉这个 worktree 的模拟器(不删,下次 sim_open 很快)", "Shut down this worktree's simulator (kept, so the next sim_open is quick)"),
            "inputSchema": { "type": "object", "properties": {} }
        }),
    ];
    // 按界面元素操作的工具(读无障碍树、等元素出现 / 画面停稳),见 sim_ui.rs
    v.extend(crate::sim_ui::tools());
    // 编译、装进来并启动(sim_build.rs)
    v.extend(crate::sim_build::tools());
    // 日志、崩溃报告、本地数据(sim_inspect.rs)
    v.extend(crate::sim_inspect::tools());
    v
}

/// `sim_open` 的可选参数:换机型 / 系统。
fn open_props() -> Value {
    let d = crate::tr;
    json!({
        "device_type": { "type": "string", "description": d(
            "机型名或 id,如 \"iPhone 16 Pro\"、\"iPad Pro 13-inch (M4)\"(可选的见 sim_list_devices)。给了就切到这个机型的设备(没有就建),之前那台关机保留;不给就用当前那台",
            "Device type name or id, e.g. \"iPhone 16 Pro\", \"iPad Pro 13-inch (M4)\" (see sim_list_devices). Switches to a device of this type (created if needed); the previous one is shut down and kept. Omit to use the current device") },
        "runtime": { "type": "string", "description": d(
            "系统版本,如 \"iOS 18.4\";不给就用支持这个机型的最新版本",
            "OS version, e.g. \"iOS 18.4\"; defaults to the newest one that supports the device type") },
    })
}

fn list_devices_tool() -> Value {
    let d = crate::tr;
    json!({
        "name": "sim_list_devices",
        "description": d(
            "列出这个 worktree 已有的模拟器(哪台是当前的)和本机可选的机型 / 系统版本,以及暂时用不了的机型(需要下载运行时 / 需要升级 Xcode)和原因。切换用 sim_open 的 device_type / runtime",
            "List this worktree's simulators (and which is current), the device types / OS versions available on this Mac, and device types that can't be used yet (need a runtime download / a newer Xcode) with the reason. Switch with sim_open's device_type / runtime"),
        "inputSchema": { "type": "object", "properties": {} }
    })
}

/// 界面上选择设备时要切到哪台。
pub enum SimWant {
    /// 这个 worktree 已有的某台
    Existing(String),
    /// 指定机型 + 系统(id),没有就建
    Make { device_type: String, runtime: String },
}

/// 界面的设备选择浮层用:把这个 worktree 的当前设备换成 `want`(没有就建、没开就开,旧的那台关机保留),并请求显示。
/// 会阻塞(新建约 30 秒),放后台跑。
#[cfg(target_os = "macos")]
pub fn switch_device(workdir: &std::path::Path, want: SimWant) -> anyhow::Result<gtree_sim::registry::DeviceRecord> {
    let workdir = mac::workdir(workdir);
    // 早期建在默认设备组的先换掉;选的正是被换掉的那台,就选接替它的
    let moved = gtree_sim::registry::migrate_legacy(&workdir);
    match want {
        SimWant::Existing(udid) => {
            let udid = moved
                .iter()
                .find(|m| m.old_udid == udid)
                .and_then(|m| m.new.as_ref().map(|n| n.udid.clone()))
                .unwrap_or(udid);
            let r = gtree_sim::registry::all_for_workdir(&workdir)
                .into_iter()
                .find(|r| r.udid == udid)
                .filter(gtree_sim::registry::still_ours)
                .ok_or_else(|| anyhow::anyhow!("{}", crate::tr("这台设备已经不在了", "That device no longer exists")))?;
            mac::make_current(&r, gtree_sim::registry::for_workdir(&workdir));
        }
        SimWant::Make { device_type, runtime } => {
            mac::switch(&workdir, Some(&device_type), Some(&runtime))?;
        }
    }
    let (r, _) = mac::open(&workdir)?;
    gtree_sim::registry::touch(&r.udid, "", true);
    Ok(r)
}

/// 用不了的机型:给 agent 的完整原因(中英两份)。界面那边的三语版本在 `gtree-ui/src/views/sim_picker.rs`。
pub fn unusable_reason(u: &gtree_sim::models::Unusable, host: &gtree_sim::models::Host) -> String {
    use gtree_sim::models::Blocked;
    let tr = crate::tr;
    match &u.blocked {
        Blocked::NeedRuntime => tr(
            "需要下载 iOS 运行时:本机 Xcode 认识这个机型,但没有支持它的系统。下载本机 Xcode 配套的最新 iOS 运行时(几个 GB)就能用 —— 请用户在 gtree 右面板的机型选择里点「下载 iOS 运行时」,或在终端运行 xcodebuild -downloadPlatform iOS。",
            "Needs an iOS runtime download: this Mac's Xcode knows the device type, but no installed iOS runtime supports it. Downloading the latest iOS runtime for this Xcode (several GB) fixes it: ask the user to click \"Download iOS runtime\" in the device picker in gtree's right panel, or run xcodebuild -downloadPlatform iOS in a terminal.",
        )
        .to_string(),
        Blocked::NeedOldRuntime { max_major } => format!(
            "{}{max_major}{}{max_major}{}",
            tr("只有 iOS ", "Only iOS "),
            tr(
                " 及更早的系统支持这个机型,本机 Xcode 配套的新运行时不支持;要用的话在 Xcode 的 设置 → Components 里装 iOS ",
                " and earlier support this device type, and the newer runtime that goes with this Xcode doesn't. To use it, install an iOS ",
            ),
            tr(" 的运行时。", " runtime in Xcode → Settings → Components."),
        ),
        Blocked::BrokenRuntime { runtime, problem } => {
            format!("{}{runtime}{}{}", tr("支持它的 ", "The "), tr(" 运行时已下载但不可用:", " runtime that supports it is downloaded but unavailable: "), runtime_problem(problem))
        }
        Blocked::NeedXcode { min_xcode, min_macos } => format!(
            "{}{}",
            xcode_reason(min_xcode.as_deref(), min_macos.as_deref(), host),
            tr(
                "。本机 Xcode 不认识这个机型(机型定义随 Xcode 发),没法绕开,只能升级 Xcode(App Store)。",
                ". This Mac's Xcode doesn't know this device type (device definitions ship with Xcode); there's no way around it other than updating Xcode (App Store).",
            )
        ),
    }
}

/// 「需要 Xcode 27.1(要求 macOS 26.6)· 本机是 Xcode 16.3 / macOS 15.3」;本机 macOS 已经够就只说 Xcode,不知道版本就说「更新版本的 Xcode」。
pub fn xcode_reason(min_xcode: Option<&str>, min_macos: Option<&str>, host: &gtree_sim::models::Host) -> String {
    let tr = crate::tr;
    let macos_short = min_macos.filter(|m| !host.macos_ok(m));
    let need = match (min_xcode, macos_short) {
        (Some(x), Some(m)) => format!("{} {x}{} {m}{}", tr("需要 Xcode", "Needs Xcode"), tr("(要求 macOS", " (requires macOS"), tr(")", ")")),
        (Some(x), None) => format!("{} {x}", tr("需要 Xcode", "Needs Xcode")),
        (None, _) => tr("需要更新版本的 Xcode", "Needs a newer Xcode").to_string(),
    };
    let mut here = Vec::new();
    if let Some(x) = &host.xcode {
        here.push(format!("Xcode {x}"));
    }
    if macos_short.is_some() {
        if let Some(m) = &host.macos {
            here.push(format!("macOS {m}"));
        }
    }
    if here.is_empty() {
        need
    } else {
        // 中文的括号后面不再空格
        let sep = if need.ends_with(')') { tr("· ", " · ") } else { " · " };
        format!("{need}{sep}{}{}", tr("本机是 ", "this Mac has "), here.join(" / "))
    }
}

fn runtime_problem(p: &gtree_sim::models::RuntimeProblem) -> String {
    use gtree_sim::models::RuntimeProblem as P;
    let tr = crate::tr;
    match p {
        P::XcodeMismatch => tr(
            "它和本机的 Xcode 版本不配套(运行时比 Xcode 新或旧)。下载本机 Xcode 配套的运行时(xcodebuild -downloadPlatform iOS),或换成配套的 Xcode。",
            "it doesn't match this Mac's Xcode version (the runtime is newer or older than Xcode). Download the runtime that goes with this Xcode (xcodebuild -downloadPlatform iOS), or switch to the matching Xcode.",
        )
        .into(),
        P::MountFailed => tr(
            "它的磁盘映像没能挂载。重启 Mac 往往就好;不行就在 Xcode 的 设置 → Components 里删掉重新下载。",
            "its disk image couldn't be mounted. Restarting the Mac usually fixes it; otherwise delete and re-download it in Xcode → Settings → Components.",
        )
        .into(),
        P::NeedsNewerMacos => tr("它要求更新的 macOS。", "it requires a newer macOS.").into(),
        P::Other(e) => format!("{}{e}", tr("simctl 的说法:", "simctl says: ")),
    }
}

/// `sim_list_devices` 里「暂时用不了」的几组:需要下载运行时 / 需要升级 Xcode / 运行时不可用(没有就不写)。
pub fn unusable_text(lineup: &gtree_sim::models::Lineup) -> String {
    use gtree_sim::models::Blocked;
    let tr = crate::tr;
    let mut out = String::new();
    let line = |u: &gtree_sim::models::Unusable| -> String {
        let why = match &u.blocked {
            Blocked::NeedRuntime => tr("下载本机 Xcode 配套的最新 iOS 运行时就能用", "works after downloading the latest iOS runtime for this Xcode").to_string(),
            Blocked::NeedOldRuntime { max_major } => format!("{}{max_major}{}", tr("只有 iOS ", "only iOS "), tr(" 及更早支持,要装旧版运行时", " and earlier support it; needs an older runtime")),
            Blocked::NeedXcode { min_xcode, min_macos } => xcode_reason(min_xcode.as_deref(), min_macos.as_deref(), &lineup.host),
            Blocked::BrokenRuntime { runtime, problem } => format!("{runtime}{}{}", tr(" 已下载但不可用:", " is downloaded but unavailable: "), runtime_problem(problem)),
        };
        format!("  {} — {why}\n", u.name)
    };
    let group = |out: &mut String, head: &str, foot: &str, pick: &dyn Fn(&Blocked) -> bool| {
        let items: Vec<_> = lineup.unusable.iter().filter(|u| pick(&u.blocked)).collect();
        if items.is_empty() {
            return;
        }
        out.push_str(head);
        for u in items {
            out.push_str(&line(u));
        }
        out.push_str(foot);
    };
    // 只有老机型(要旧版运行时)时别建议下载最新的 —— 下了也不支持它们
    let any_latest = lineup.unusable.iter().any(|u| u.blocked.downloadable());
    group(
        &mut out,
        tr("\n【需要下载运行时】本机 Xcode 认识、但没有支持它们的系统:\n", "\n[Needs a runtime download] this Mac's Xcode knows these, but no installed runtime supports them:\n"),
        if any_latest {
            tr(
                "  请用户在 gtree 机型选择里点「下载 iOS 运行时」(几个 GB),或运行 xcodebuild -downloadPlatform iOS。\n",
                "  Ask the user to click \"Download iOS runtime\" in gtree's device picker (several GB), or run xcodebuild -downloadPlatform iOS.\n",
            )
        } else {
            tr("  旧版运行时在 Xcode 的 设置 → Components 里装。\n", "  Older runtimes are installed in Xcode → Settings → Components.\n")
        },
        &|b| matches!(b, Blocked::NeedRuntime | Blocked::NeedOldRuntime { .. }),
    );
    group(
        &mut out,
        tr("\n【需要升级 Xcode】本机 Xcode 不认识的更新机型:\n", "\n[Needs a newer Xcode] newer device types this Mac's Xcode doesn't know:\n"),
        tr("  机型定义随 Xcode 发,没法绕开,只能升级 Xcode(App Store)。\n", "  Device definitions ship with Xcode; the only way is updating Xcode (App Store).\n"),
        &|b| b.needs_xcode(),
    );
    group(&mut out, tr("\n【运行时不可用】\n", "\n[Runtime unavailable]\n"), "", &|b| matches!(b, Blocked::BrokenRuntime { .. }));
    out
}

pub fn is_sim_tool(name: &str) -> bool {
    name.starts_with("sim_")
}

/// 调一个模拟器工具,返回 MCP 的 content 数组。
pub fn call(caller: &Caller, name: &str, args: &Value) -> anyhow::Result<Vec<Value>> {
    #[cfg(target_os = "macos")]
    {
        if name == "sim_build" {
            return crate::sim_build::call(caller, args);
        }
        mac::call(caller, name, args)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (caller, name, args);
        anyhow::bail!("{}", crate::tr("模拟器只在 macOS 上可用", "The simulator is only available on macOS"))
    }
}

/// 打开(没有就建、没开就开)这个 worktree 的模拟器,并请求界面显示。界面上的「打开 iPhone 模拟器」按钮用。
/// 会阻塞(第一次约 30 秒),放后台跑。
#[cfg(target_os = "macos")]
pub fn open_device(workdir: &std::path::Path) -> anyhow::Result<gtree_sim::registry::DeviceRecord> {
    // 早期建在默认设备组的先换掉(界面靠新登记的 `replaced` 提示用户)
    gtree_sim::registry::migrate_legacy(workdir);
    let (r, _) = mac::open(workdir)?;
    gtree_sim::registry::touch(&r.udid, "", true);
    Ok(r)
}

#[cfg(target_os = "macos")]
pub(crate) mod mac {
    use super::*;
    use anyhow::{anyhow, bail, Result};
    use base64::Engine as _;
    use gtree_sim::{display::Display, hid, registry, simctl};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    pub fn call(caller: &Caller, name: &str, args: &Value) -> Result<Vec<Value>> {
        let tr = crate::tr;
        let f = |k: &str| args.get(k).and_then(|v| v.as_f64()).map(|v| v as f32);
        let s = |k: &str| args.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty());
        let need_f = |k: &str| f(k).ok_or_else(|| anyhow!("{} {k}", tr("缺参数", "missing parameter")));
        let need_s = |k: &str| s(k).ok_or_else(|| anyhow!("{} {k}", tr("缺参数", "missing parameter")));
        let want_shot = args.get("screenshot").and_then(|v| v.as_bool()).unwrap_or(true);
        let workdir = workdir(&caller.cwd);
        // 早期建在 Xcode 默认设备组里的设备:第一次用到时换成 gtree 设备组里的新设备,告诉 agent 一声
        let migrated = migrate(&workdir);
        let with_note = |mut out: Vec<Value>| {
            if let Some(n) = &migrated {
                out.insert(0, text(n));
            }
            out
        };

        if name == "sim_shutdown" {
            let Some(r) = registry::for_workdir(&workdir) else {
                return Ok(vec![text(tr("这个 worktree 还没有模拟器", "This worktree has no simulator yet"))]);
            };
            simctl::shutdown(&r.udid)?;
            registry::touch(&r.udid, "shutdown", false);
            return Ok(with_note(vec![text(tr("模拟器已关闭", "Simulator shut down"))]));
        }
        if name == "sim_list_devices" {
            return Ok(with_note(vec![text(&list_devices(&workdir)?)]));
        }
        // sim_open 带了机型 / 系统:先把当前设备换过去(旧的关机保留),下面照常打开当前那台
        let mut switched_from = None;
        if name == "sim_open" && (s("device_type").is_some() || s("runtime").is_some()) {
            switched_from = switch(&workdir, s("device_type"), s("runtime"))?;
        }

        // 读宿主机上的崩溃报告不需要设备开着:别为它开机
        if crate::sim_inspect::handles(name) && !crate::sim_inspect::needs_boot(name) {
            let r = registry::for_workdir(&workdir)
                .ok_or_else(|| anyhow!("{}", tr("这个 worktree 还没有模拟器", "This worktree has no simulator yet")))?;
            return Ok(with_note(vec![text(&crate::sim_inspect::call(&r.udid, name, args)?)]));
        }

        // 其余工具都要一台开着的设备:没有就建、没开就开(和 sim_open 一样),省得 agent 先猜要不要 open
        let (r, opened) = open(&workdir)?;
        let udid = r.udid.as_str();
        let mut ui_body: Option<String> = None;
        // 动作前最近启动的 App 还在跑的话记下进程号,动作后没了就提示「好像崩了」
        let mut watch = matches!(name, "sim_tap" | "sim_swipe" | "sim_type" | "sim_button" | "sim_open_url")
            .then(|| crate::sim_inspect::alive_pid(udid))
            .flatten();
        let (action, show, shot) = match name {
            "sim_open" => {
                let mut msg = if opened {
                    format!("{} {} · {}", tr("已打开", "Opened"), r.model, r.runtime)
                } else {
                    format!("{} {} · {}", tr("已经开着", "Already open:"), r.model, r.runtime)
                };
                if let Some(prev) = &switched_from {
                    msg.push_str(&format!(
                        "{}{}{}",
                        tr("(之前的 ", " (the previous "),
                        prev,
                        tr(" 已关机保留,sim_open 带它的机型就能切回)", " was shut down and kept; sim_open with its device_type switches back)")
                    ));
                }
                (msg, true, true)
            }
            "sim_screenshot" => (String::new(), false, true),
            "sim_tap" => {
                // 坐标,或按 text / id / role 找元素(sim_ui.rs)
                let (x, y, msg) = crate::sim_ui::tap_target(udid, args)?;
                hid::tap(udid, x, y)?;
                (msg, false, want_shot)
            }
            n if crate::sim_inspect::handles(n) => {
                ui_body = Some(crate::sim_inspect::call(udid, n, args)?);
                (String::new(), false, false)
            }
            n if crate::sim_ui::handles(n) => {
                let (msg, body, default_shot) = crate::sim_ui::call(udid, n, args)?;
                ui_body = Some(body);
                (msg, false, args.get("screenshot").and_then(|v| v.as_bool()).unwrap_or(default_shot))
            }
            "sim_swipe" => {
                let (a, b) = ((need_f("x1")?, need_f("y1")?), (need_f("x2")?, need_f("y2")?));
                let ms = args.get("ms").and_then(|v| v.as_u64()).unwrap_or(300).clamp(50, 5000);
                hid::swipe(udid, a, b, ms)?;
                (format!("{} ({:.0}, {:.0}) → ({:.0}, {:.0})", tr("滑动", "swiped"), a.0, a.1, b.0, b.1), false, want_shot)
            }
            "sim_type" => {
                let t = args.get("text").and_then(|v| v.as_str()).ok_or_else(|| anyhow!("{} text", tr("缺参数", "missing parameter")))?;
                hid::type_text(udid, t)?;
                (format!("{} {:?}", tr("输入了", "typed"), t.chars().take(40).collect::<String>()), false, want_shot)
            }
            "sim_button" => {
                let b = match need_s("button")? {
                    "home" => hid::Button::Home,
                    "lock" => hid::Button::Lock,
                    other => bail!("{} {other}", tr("不认识的按钮", "unknown button")),
                };
                hid::button(udid, b)?;
                (format!("{} {}", tr("按了", "pressed"), need_s("button")?), false, want_shot)
            }
            "sim_install" => {
                let p = need_s("path")?;
                let p = if Path::new(p).is_absolute() { PathBuf::from(p) } else { caller.cwd.join(p) };
                // 先认清是不是模拟器版(真机版、.ipa 给明确的原因),再装
                let app = gtree_sim::build::install(udid, &p).map_err(crate::sim_build::explain)?;
                (format!("{} {} ({})", tr("安装了", "installed"), app.name, app.bundle_id), false, false)
            }
            "sim_launch" => {
                let id = need_s("bundle_id")?;
                let extra: Vec<String> = args
                    .get("args")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                simctl::launch(udid, id, &extra)?;
                watch = registry::get(udid).map(|r| r.last_pid);
                (format!("{} {id}", tr("启动了", "launched")), true, want_shot)
            }
            "sim_terminate" => {
                let id = need_s("bundle_id")?;
                simctl::terminate(udid, id)?;
                (format!("{} {id}", tr("结束了", "terminated")), false, false)
            }
            "sim_open_url" => {
                let u = need_s("url")?;
                simctl::open_url(udid, u)?;
                (format!("{} {u}", tr("打开了", "opened")), false, want_shot)
            }
            other => bail!("unknown tool: {other}"),
        };
        registry::touch(udid, &action, show || opened);
        let mut out = Vec::new();
        if let Some(body) = &ui_body {
            out.push(text(body));
        } else if !action.is_empty() {
            out.push(text(&format!("{} ✓", action)));
        }
        if shot {
            // 等动作的画面效果结束再截:先等它开始变(最多 0.6 秒),再等 300ms 不变,总共最多 2.5 秒
            let d = Display::open(udid)?;
            if name != "sim_screenshot" && ui_body.is_none() {
                wait_stable(&d, Duration::from_millis(600), Duration::from_millis(300), Duration::from_millis(2500));
            }
            let (png, w, h) = d.png_at_points()?;
            out.push(text(&format!("{} {w}×{h} {}", tr("截图", "screenshot"), tr("(点)", "(points)"))));
            out.push(json!({ "type": "image", "mimeType": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(png) }));
        }
        if let Some(n) = crate::sim_inspect::crash_note(udid, watch, shot) {
            out.insert(out.len().min(1), text(&n));
        }
        Ok(with_note(out))
    }

    /// 把这个 worktree 早期建在 Xcode 默认设备组里的设备换成 gtree 设备组里的(见 `registry::migrate_legacy`)。
    /// 换了的话返回给 agent 的说明。
    pub(crate) fn migrate(workdir: &Path) -> Option<String> {
        let tr = crate::tr;
        let moved = registry::migrate_legacy(workdir);
        let names: Vec<String> = moved.iter().map(|m| format!("「{}」", m.old_name)).collect();
        (!names.is_empty()).then(|| {
            format!(
                "{}{}{}",
                tr("gtree 的模拟器搬进了自己的设备组(Simulator.app 开着时不再弹窗口),已建好接替的新设备。旧设备 ", "gtree's simulators moved into their own device set (Simulator.app no longer pops up windows for them); a replacement device was created. The old device "),
                names.join(" "),
                tr(" 已关机、不再由 gtree 管理,还留在 Xcode 的设备列表里,里面装的东西没动;不用的话可以自己删。", " was shut down and is no longer managed by gtree; it stays in Xcode's device list with everything installed on it. Delete it yourself if you don't need it."),
            )
        })
    }

    /// 这个 worktree 的设备,确保已启动。返回 (记录, 这次是否刚启动)。
    pub(crate) fn open(workdir: &Path) -> Result<(registry::DeviceRecord, bool)> {
        // 常见情况(已登记、开着)只查一次 simctl;`simctl list` 每次要几百毫秒
        let known = registry::for_workdir(workdir).and_then(|r| {
            let d = simctl::device(&r.udid).ok().flatten()?;
            d.name.starts_with(registry::NAME_PREFIX).then_some((r, d.booted()))
        });
        let (r, booted) = match known {
            Some(k) => k,
            None => {
                let r = registry::ensure_for_worktree(workdir, &label(workdir))?;
                let b = simctl::device(&r.udid)?.is_some_and(|d| d.booted());
                (r, b)
            }
        };
        if !booted {
            simctl::boot(&r.udid)?;
            // 同时开着的 gtree 设备有上限,超了关最久没用的
            let off = registry::enforce_boot_limit(&r.udid);
            if !off.is_empty() {
                tracing::info!(?off, "simulator: too many booted, shut down the least recently used");
            }
        }
        Ok((r, !booted))
    }

    /// 把这个 worktree 的当前设备换成指定机型 / 系统的那台(没有就建)。之前的当前设备关机保留。
    /// 返回之前那台的「机型 · 系统」(真换了的话)。不启动新的 —— 交给 [`open`]。
    pub(super) fn switch(workdir: &Path, device_type: Option<&str>, runtime: Option<&str>) -> Result<Option<String>> {
        let tr = crate::tr;
        let lineup = gtree_sim::models::lineup()?;
        let catalog = &lineup.runtimes;
        let (rt, ty) = simctl::resolve(catalog, device_type, runtime).map_err(|e| anyhow!("{}", resolve_error(e, &lineup, device_type, runtime)))?;
        // 「原来的当前设备」要在建新的之前取:刚建的那台最近用过,旧登记(没选过)时会被排成当前的
        let prev = registry::for_workdir(workdir);
        let r = registry::ensure_variant(workdir, &label(workdir), ty, rt).map_err(|e| anyhow!("{} {e:#}", tr("建设备失败:", "Couldn't create the device:")))?;
        Ok(make_current(&r, prev))
    }

    /// 选 `r` 当这个 worktree 的当前设备;原来的当前设备 `prev` 不是它就关机(保留)。返回原来那台的「机型 · 系统」。
    pub(super) fn make_current(r: &registry::DeviceRecord, prev: Option<registry::DeviceRecord>) -> Option<String> {
        let prev = prev.filter(|p| p.udid != r.udid);
        registry::select(&r.udid);
        let prev = prev?;
        if let Err(e) = simctl::shutdown(&prev.udid) {
            tracing::warn!("simulator: shutting down the previous device: {e:#}");
        }
        Some(format!("{} · {}", prev.model, prev.runtime))
    }

    fn resolve_error(e: simctl::ResolveError, lineup: &gtree_sim::models::Lineup, device_type: Option<&str>, runtime: Option<&str>) -> String {
        let tr = crate::tr;
        let catalog = &lineup.runtimes;
        // 是「暂时用不了」的机型(缺运行时 / 本机 Xcode 不认识 / 运行时坏了):说清楚差什么,别只回一句「不认识」
        if let Some(u) = device_type.and_then(|q| lineup.find_unusable(q)) {
            if matches!(e, simctl::ResolveError::UnknownType(_) | simctl::ResolveError::NoRuntime) {
                return format!("{}{}", u.name, tr(" 暂时用不了。", " can't be used yet. ")) + &super::unusable_reason(u, &lineup.host);
            }
        }
        // 指定的系统是下载了但不可用的运行时
        if let (simctl::ResolveError::UnknownRuntime(q), Some(b)) =
            (&e, runtime.and_then(|q| lineup.broken.iter().find(|b| b.name.eq_ignore_ascii_case(q.trim()) || b.name.to_lowercase().ends_with(&format!(" {}", q.trim().to_lowercase())))))
        {
            return format!("{q}{}{}", tr(" 已下载但不可用:", " is downloaded but unavailable: "), super::runtime_problem(&b.problem));
        }
        let runtimes = catalog.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", ");
        match e {
            simctl::ResolveError::NoRuntime => tr("本机没有可用的 iOS 模拟器系统,先在 Xcode 里装一个", "No iOS simulator runtime is installed; install one in Xcode first").into(),
            simctl::ResolveError::UnknownRuntime(q) => format!("{} {q}{} {runtimes}", tr("不认识的系统版本", "Unknown OS version"), tr(",本机可选:", "; available:")),
            simctl::ResolveError::UnknownType(q) => format!("{} {q}{}", tr("不认识的机型", "Unknown device type"), tr(",可选的机型见 sim_list_devices", "; see sim_list_devices for the options")),
            simctl::ResolveError::Unsupported { device_type, runtime } => {
                format!("{device_type} {} {runtime}{} {runtimes}", tr("不支持", "isn't supported on"), tr(",本机的系统:", "; installed OS versions:"))
            }
        }
    }

    /// `sim_list_devices` 的文字:这个 worktree 已有的设备(当前的打 *),再按系统列可选机型。
    fn list_devices(workdir: &Path) -> Result<String> {
        let tr = crate::tr;
        let lineup = gtree_sim::models::lineup()?;
        let catalog = &lineup.runtimes;
        let devs = simctl::devices().unwrap_or_default();
        let mut out = String::new();
        let mine: Vec<_> = registry::all_for_workdir(workdir)
            .into_iter()
            .filter(|r| devs.iter().any(|d| d.udid.eq_ignore_ascii_case(&r.udid) && d.name.starts_with(registry::NAME_PREFIX)))
            .collect();
        if mine.is_empty() {
            out.push_str(tr("这个 worktree 还没有模拟器(sim_open 会建一台)。\n", "This worktree has no simulator yet (sim_open creates one).\n"));
        } else {
            out.push_str(tr("这个 worktree 的模拟器(* = 当前,sim_* 工具都操作它):\n", "This worktree's simulators (* = current; all sim_* tools act on it):\n"));
            for (i, r) in mine.iter().enumerate() {
                let on = devs.iter().any(|d| d.udid.eq_ignore_ascii_case(&r.udid) && d.booted());
                out.push_str(&format!(
                    "{} {} · {} · {}\n",
                    if i == 0 { "*" } else { " " },
                    r.model,
                    r.runtime,
                    if on { tr("开着", "booted") } else { tr("关着", "shut down") }
                ));
            }
        }
        out.push_str(&format!(
            "{}{}{}\n",
            tr("同时最多开 ", "At most "),
            registry::MAX_BOOTED,
            tr(" 台 gtree 模拟器,超了会关掉最久没用的。", " gtree simulators stay booted at once; the least recently used is shut down beyond that.")
        ));
        if !catalog.is_empty() {
            out.push_str(tr("\n【可用】\n", "\n[Available]\n"));
        }
        for rt in catalog {
            out.push_str(&format!("{} {}:\n", rt.name, tr("可选机型", "device types")));
            for fam in ["iPhone", "iPad"] {
                let names: Vec<&str> = rt.types.iter().filter(|t| t.family == fam).map(|t| t.name.as_str()).collect();
                if !names.is_empty() {
                    out.push_str(&format!("  {fam}: {}\n", names.join(", ")));
                }
            }
        }
        out.push_str(&super::unusable_text(&lineup));
        out.push_str(tr(
            "\n切换:sim_open {\"device_type\": \"iPhone 16 Pro\", \"runtime\": \"iOS 18.4\"}(之前那台关机保留)",
            "\nSwitch: sim_open {\"device_type\": \"iPhone 16 Pro\", \"runtime\": \"iOS 18.4\"} (the previous one is shut down and kept)",
        ));
        Ok(out)
    }

    /// 等动作的画面效果结束再截图。按下之后画面要过一会儿才开始动(回主屏、打开 App 的动画),
    /// 只等「一段时间不变」会在动画开始前就截了(agent 报过:按 home 后的截图还是原来的页面)。
    /// 所以先等画面开始变(最多 `start`,一直不变就是这下没效果,直接截),再等它 `quiet` 不变,总共最多 `max`。
    pub(crate) fn wait_stable(d: &Display, start: Duration, quiet: Duration, max: Duration) {
        let t0 = Instant::now();
        let seed0 = d.seed();
        while d.seed() == seed0 {
            if t0.elapsed() >= start {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut seed = d.seed();
        let mut since = Instant::now();
        while t0.elapsed() < max {
            std::thread::sleep(Duration::from_millis(50));
            let s = d.seed();
            if s != seed {
                seed = s;
                since = Instant::now();
            } else if since.elapsed() >= quiet {
                return;
            }
        }
    }

    pub(crate) fn workdir(cwd: &Path) -> PathBuf {
        crate::look::workdir_of(cwd).unwrap_or_else(|| cwd.to_path_buf())
    }

    /// 设备名里的「项目/worktree」:主工作区只写项目名。
    pub(crate) fn label(workdir: &Path) -> String {
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let project = crate::look::common_dir(workdir)
            .and_then(|c| c.parent().map(Path::to_path_buf))
            .map(|p| name(&p))
            .unwrap_or_else(|| name(workdir));
        let wt = name(workdir);
        if wt == project { project } else { format!("{project}/{wt}") }
    }

    pub(crate) fn text(t: &str) -> Value {
        json!({ "type": "text", "text": t })
    }
}

#[cfg(test)]
mod tests {
    use super::{unusable_reason, unusable_text, xcode_reason};
    use gtree_sim::models::{Blocked, Host, Lineup, RuntimeProblem, Unusable};

    fn host() -> Host {
        Host { xcode: Some("16.3".into()), macos: Some("15.3.1".into()) }
    }
    fn u(name: &str, blocked: Blocked) -> Unusable {
        Unusable { name: name.into(), family: "iPhone".into(), id: None, blocked }
    }

    #[test]
    fn 升级xcode的原因_本机macos不够时带上要求() {
        crate::set_english(false);
        assert_eq!(xcode_reason(Some("27.1"), Some("26.6"), &host()), "需要 Xcode 27.1(要求 macOS 26.6)· 本机是 Xcode 16.3 / macOS 15.3.1");
        // macOS 已经够:只说 Xcode
        let h = Host { xcode: Some("26.2".into()), macos: Some("26.6".into()) };
        assert_eq!(xcode_reason(Some("27.1"), Some("26.6"), &h), "需要 Xcode 27.1 · 本机是 Xcode 26.2");
        assert_eq!(xcode_reason(None, None, &host()), "需要更新版本的 Xcode · 本机是 Xcode 16.3");
        assert_eq!(xcode_reason(None, None, &Host::default()), "需要更新版本的 Xcode");
        crate::set_english(true);
        assert_eq!(xcode_reason(Some("27.1"), Some("26.6"), &host()), "Needs Xcode 27.1 (requires macOS 26.6) · this Mac has Xcode 16.3 / macOS 15.3.1");
    }

    #[test]
    fn 每种原因都说清楚() {
        crate::set_english(false);
        assert!(unusable_reason(&u("iPhone 16e", Blocked::NeedRuntime), &host()).contains("xcodebuild -downloadPlatform iOS"));
        assert!(unusable_reason(&u("iPhone 8", Blocked::NeedOldRuntime { max_major: 16 }), &host()).contains("iOS 16"));
        let r = unusable_reason(&u("iPad", Blocked::BrokenRuntime { runtime: "iOS 17.0".into(), problem: RuntimeProblem::XcodeMismatch }), &host());
        assert!(r.contains("iOS 17.0") && r.contains("不配套"), "{r}");
        let r = unusable_reason(&u("iPhone Duo", Blocked::NeedXcode { min_xcode: Some("27.1".into()), min_macos: Some("26.6".into()) }), &host());
        assert!(r.starts_with("需要 Xcode 27.1(要求 macOS 26.6)") && r.contains("只能升级 Xcode"), "{r}");
        crate::set_english(true);
        assert!(unusable_reason(&u("iPhone 16e", Blocked::NeedRuntime), &host()).starts_with("Needs an iOS runtime download"));
    }

    #[test]
    fn 列表分成需要下载运行时和需要升级xcode() {
        crate::set_english(false);
        let l = Lineup {
            unusable: vec![
                u("iPhone Duo", Blocked::NeedXcode { min_xcode: Some("27.1".into()), min_macos: Some("26.6".into()) }),
                u("iPhone 17", Blocked::NeedXcode { min_xcode: None, min_macos: None }),
                u("iPhone 16e", Blocked::NeedRuntime),
            ],
            host: host(),
            ..Default::default()
        };
        let t = unusable_text(&l);
        let a = t.find("【需要下载运行时】").unwrap();
        let b = t.find("【需要升级 Xcode】").unwrap();
        assert!(a < b && !t.contains("【运行时不可用】"));
        assert!(t.contains("  iPhone Duo — 需要 Xcode 27.1(要求 macOS 26.6)· 本机是 Xcode 16.3 / macOS 15.3.1\n"));
        assert!(t.contains("  iPhone 17 — 需要更新版本的 Xcode · 本机是 Xcode 16.3\n"));
        assert!(t[a..b].contains("iPhone 16e"));
        assert_eq!(unusable_text(&Lineup::default()), "");
    }
}
