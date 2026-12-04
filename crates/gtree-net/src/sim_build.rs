//! MCP 工具 `sim_build`:编译这个 worktree 的 iOS 工程,装进它的模拟器并启动,给用户看。
//!
//! 编译 / 找 .app / 认是不是模拟器版 / 装 / 启动的核心在 `gtree_sim::build`;这里只管参数和给 agent 的话(中英两份)。
//! 和其余 `sim_*` 一样在单独线程里跑(见 `mcp.rs`),编译几分钟也不堵别的请求;gtree 这边不设超时。

use crate::mcp::Caller;
use serde_json::{json, Value};

/// 工具定义(本机能用模拟器时才列出,和 `sim_tools::tools` 一起)。
pub fn tools() -> Vec<Value> {
    let d = crate::tr;
    vec![json!({
        "name": "sim_build",
        "description": d(
            "编译这个 worktree 的 iOS App(xcodebuild,模拟器版),装进这个 worktree 当前的模拟器并启动,在 gtree 右侧面板显示给用户看。自动找 .xcworkspace / .xcodeproj(根目录或下一层)、只有一个 scheme 时自动选;可能要几分钟。失败时只返回编译错误那几行。成功时返回一张截图。",
            "Build this worktree's iOS app (xcodebuild, simulator build), install it on this worktree's current simulator, launch it and show it to the user in gtree's right panel. Finds the .xcworkspace / .xcodeproj (at the root or one level down) and picks the scheme when there is only one; may take a few minutes. On failure returns just the compiler error lines. On success returns a screenshot."),
        "inputSchema": { "type": "object", "properties": {
            "project": { "type": "string", "description": d(".xcworkspace 或 .xcodeproj 的路径(找到多个时必填)", "path to the .xcworkspace or .xcodeproj (required when several are found)") },
            "scheme": { "type": "string", "description": d("scheme 名(有多个时必填)", "scheme name (required when there are several)") },
            "configuration": { "type": "string", "description": d("编译配置,默认用 scheme 自己的(通常 Debug)", "build configuration, defaults to the scheme's own (usually Debug)") },
            "screenshot": { "type": "boolean", "description": d("启动后是否附一张截图,默认 true", "Attach a screenshot after launch, default true") }
        } }
    })]
}

/// 「这是真机版 / .ipa,模拟器装不了」这类:`sim_install`、`sim_build` 共用。
pub fn not_installable(n: &gtree_sim::build::NotInstallable) -> String {
    use gtree_sim::build::NotInstallable;
    let tr = crate::tr;
    match n {
        NotInstallable::Ipa => tr(
            "这是 .ipa 安装包(给真机 / 商店的),模拟器装不了。要用模拟器版本编译出 .app:xcodebuild -sdk iphonesimulator(或直接用 sim_build)。",
            "This is an .ipa package (for devices / the App Store); the simulator can't install it. Build a simulator .app instead: xcodebuild -sdk iphonesimulator (or just use sim_build).",
        )
        .into(),
        NotInstallable::DeviceBuild => tr(
            "这是真机版,模拟器装不了,要用模拟器版本编译:xcodebuild -sdk iphonesimulator(或直接用 sim_build)。",
            "This is a device build; the simulator can't install it. Build it for the simulator: xcodebuild -sdk iphonesimulator (or just use sim_build).",
        )
        .into(),
        NotInstallable::OtherPlatform(p) => format!(
            "{} {p}{}",
            tr("这个 App 是给", "This app is built for"),
            tr(" 编的,不是 iOS 模拟器版,装不了。", ", not the iOS simulator, so it can't be installed.")
        ),
        NotInstallable::NotAnApp => tr("不是 .app 包(要的是编译出来的 .app 目录)", "Not an .app bundle (expected a built .app directory)").into(),
    }
}

/// 把 `gtree_sim::build` 的错误换成给 agent 看的话;别的错误原样返回。
pub fn explain(e: anyhow::Error) -> anyhow::Error {
    use gtree_sim::build::{BuildError, NotInstallable};
    let tr = crate::tr;
    if let Some(n) = e.downcast_ref::<NotInstallable>() {
        return anyhow::anyhow!(not_installable(n));
    }
    let Some(b) = e.downcast_ref::<BuildError>() else { return e };
    let msg = match b {
        BuildError::NoProject(d) => format!(
            "{} {}{}",
            tr("在", "No .xcworkspace / .xcodeproj found in"),
            d.display(),
            tr(" 里(和下一层目录)没找到 .xcworkspace / .xcodeproj,用 project 参数指定", " (or one level down); pass it with the project parameter")
        ),
        BuildError::ManyProjects(ps) => format!(
            "{}\n{}",
            tr("找到好几个工程,用 project 参数指定一个:", "Several projects found; pick one with the project parameter:"),
            ps.iter().map(|p| format!("- {}", p.display())).collect::<Vec<_>>().join("\n")
        ),
        BuildError::NoScheme(p) => format!(
            "{}{}",
            p.display(),
            tr(
                " 里没有 scheme(共享 scheme 可能没提交;在 Xcode 里勾上 Shared,或用 scheme 参数指定)",
                " has no scheme (shared schemes may not be committed; mark it Shared in Xcode, or pass the scheme parameter)"
            ),
        ),
        BuildError::ManySchemes(s) => {
            format!("{} {}", tr("有好几个 scheme,用 scheme 参数指定一个:", "Several schemes; pick one with the scheme parameter:"), s.join(", "))
        }
        BuildError::UnknownScheme { scheme, schemes } => {
            format!("{} {scheme:?}{} {}", tr("没有 scheme", "No scheme"), tr(",现有:", "; available:"), schemes.join(", "))
        }
        BuildError::Failed { summary, log } => {
            format!("{}\n{summary}\n\n{} {}", tr("编译失败:", "Build failed:"), tr("完整日志:", "Full log:"), log.display())
        }
        BuildError::NoApp(d) => format!(
            "{} {}{}",
            tr("编译成功,但", "Build succeeded but there is no .app in"),
            d.display(),
            tr(" 里没有 .app(这个 scheme 编的可能是库;换一个 App 的 scheme)", " (this scheme may build a library; use an app scheme)")
        ),
    };
    anyhow::anyhow!(msg)
}

#[cfg(target_os = "macos")]
pub(crate) fn call(caller: &Caller, args: &Value) -> anyhow::Result<Vec<Value>> {
    use crate::sim_tools::mac;
    use base64::Engine as _;
    use gtree_sim::{build, display::Display, registry};
    use std::time::Duration;

    let tr = crate::tr;
    let s = |k: &str| args.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty());
    let want_shot = args.get("screenshot").and_then(|v| v.as_bool()).unwrap_or(true);
    let workdir = mac::workdir(&caller.cwd);

    // 先把工程和 scheme 认清楚(快),认不清就不必去开设备
    let base = if s("project").is_some() { caller.cwd.clone() } else { workdir.clone() };
    let container = build::find_container(&base, s("project")).map_err(explain)?;
    let scheme = build::pick_scheme(&container, &build::schemes(&container)?, s("scheme")).map_err(explain)?;

    // 设备:早期建在默认设备组的先换掉,拿到这条 worktree 的当前设备(没有就建,不启动);启动(第一次约 30 秒)和编译同时做
    let migrated = mac::migrate(&workdir);
    let rec = match registry::for_workdir(&workdir).filter(registry::still_ours) {
        Some(r) => r,
        None => registry::ensure_for_worktree(&workdir, &mac::label(&workdir))?,
    };
    registry::touch(&rec.udid, &format!("{} {scheme}", tr("正在编译", "building")), true);
    let boot = {
        let wd = workdir.clone();
        std::thread::spawn(move || mac::open(&wd).map(|(r, _)| r))
    };

    let req = build::BuildRequest {
        container,
        scheme: scheme.clone(),
        configuration: s("configuration").map(String::from),
        derived_data: build::derived_data_dir(&workdir),
    };
    let built = build::build(&req).map_err(explain);
    // 编译失败也等启动做完:别留一个半开的设备给下一次调用
    let booted = boot.join().unwrap_or_else(|_| Err(anyhow::anyhow!("boot thread panicked")));
    let built = built?;
    let rec = booted?;
    let udid = rec.udid.as_str();

    let app = build::install_and_launch(udid, &built.app).map_err(explain)?;
    registry::touch(udid, &format!("{} {}", tr("启动了", "launched"), app.name), true);

    let mut out = Vec::new();
    if let Some(note) = migrated {
        out.push(mac::text(&note));
    }
    let (secs, device) = (built.secs, format!("{} · {}", rec.model, rec.runtime));
    let done = if crate::en() {
        format!("Built in {secs:.0}s · installed and launched {} ({}) on {device} ✓", app.name, app.bundle_id)
    } else {
        format!("编译成功,用时 {secs:.0} 秒 · 已装进 {device} 并启动 {}({})✓", app.name, app.bundle_id)
    };
    out.push(mac::text(&format!("{done}\n{}", built.app.display())));
    if want_shot {
        let d = Display::open(udid)?;
        // 冷启动的 App 比按钮动画慢:多给点时间开始变化
        mac::wait_stable(&d, Duration::from_millis(1500), Duration::from_millis(400), Duration::from_millis(5000));
        let (png, w, h) = d.png_at_points()?;
        out.push(mac::text(&format!("{} {w}×{h} {}", tr("截图", "screenshot"), tr("(点)", "(points)"))));
        out.push(json!({ "type": "image", "mimeType": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(png) }));
    }
    // 启动就崩的:告诉 agent 去看崩溃报告(stdout / stderr 已经记在日志文件里,见 sim_logs)
    if let Some(n) = crate::sim_inspect::crash_note(udid, registry::get(udid).map(|r| r.last_pid), want_shot) {
        out.insert(out.len().min(1), mac::text(&n));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtree_sim::build::NotInstallable;

    #[test]
    fn 真机版和ipa给清楚的原因() {
        for n in [NotInstallable::DeviceBuild, NotInstallable::Ipa] {
            let s = not_installable(&n);
            assert!(s.contains("iphonesimulator"), "{s}");
        }
        let e = explain(anyhow::Error::new(NotInstallable::DeviceBuild));
        assert_eq!(format!("{e}"), not_installable(&NotInstallable::DeviceBuild));
        // 别的错误原样
        assert_eq!(format!("{}", explain(anyhow::anyhow!("boom"))), "boom");
    }
}
