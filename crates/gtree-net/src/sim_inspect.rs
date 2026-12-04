//! 不靠截图看 App 里发生了什么:日志(`sim_logs`)、崩溃报告(`sim_crashes`)、本地数据(`sim_app_data`,只读)。
//!
//! 读取的核心在 `gtree_sim::{applog, crash, appdata}`;这里只管参数和给 agent 的话(中英两份)。返回要省 token:
//! 默认只给最近的、有用的部分,截掉的地方写明「还有 N 行,用 xx 参数看更多」。
//! 和 `sim_tools.rs` 分开放,那边只在工具表、分发处各接一行,以及动作后的「App 好像崩了」提示([`crash_note`])。

use anyhow::{anyhow, Result};
use gtree_sim::{appdata, applog, crash, registry, simctl};
use serde_json::{json, Value};
use std::path::Path;

pub fn handles(name: &str) -> bool {
    matches!(name, "sim_logs" | "sim_crashes" | "sim_app_data")
}

/// 不需要设备开着的(读宿主机上的崩溃报告):不为它去开机。
pub fn needs_boot(name: &str) -> bool {
    name != "sim_crashes"
}

pub fn tools() -> Vec<Value> {
    let d = crate::tr;
    let bundle = json!({ "type": "string", "description": d(
        "App 的 bundle id;不给就用最近一次 sim_launch / sim_build 启动的那个",
        "The app's bundle id; defaults to the one most recently started by sim_launch / sim_build") });
    vec![
        json!({
            "name": "sim_logs",
            "description": d(
                "看模拟器里 App 的日志,不用靠截图猜:① stdout / stderr(Swift 的 print、崩溃时的 Fatal error 文字;只有经 gtree 启动的 App 才有 —— sim_launch / sim_build / 拖进面板)② 统一日志(os_log / Logger / NSLog,以及系统报给这个 App 的错误),带时间。默认只给 App 自己的日志、每段最后 80 行。",
                "Read the app's logs in the simulator instead of guessing from screenshots: (1) stdout / stderr (Swift print, the Fatal error text on a crash; only for apps started by gtree: sim_launch / sim_build / dropped on the panel), (2) the unified log (os_log / Logger / NSLog, plus errors the system reports about this app), with timestamps. By default only the app's own logs, last 80 lines per section."),
            "inputSchema": { "type": "object", "properties": {
                "bundle_id": bundle.clone(),
                "since": { "type": "number", "description": d("统一日志看最近几秒,默认 120", "Seconds of unified log to look back, default 120") },
                "level": { "type": "string", "enum": ["all", "error"], "description": d("error = 只看 error / fault(stdout 按字眼认 error、fatal、exception 等),默认 all", "error = only error / fault (stdout lines are matched by words like error, fatal, exception), default all") },
                "grep": { "type": "string", "description": d("只留包含这个关键字的行(不分大小写)", "Keep only lines containing this keyword (case-insensitive)") },
                "lines": { "type": "number", "description": d("每段最多几行(取最后的),默认 80", "Max lines per section (the latest ones), default 80") },
                "system": { "type": "boolean", "description": d("连 App 进程里 Apple 框架自己的日志也给(很吵,一次点击几十行),默认 false", "Also include Apple frameworks' own logs from the app process (noisy: dozens of lines per tap), default false") }
            } }
        }),
        json!({
            "name": "sim_crashes",
            "description": d(
                "看 App 在这台模拟器里的崩溃报告(宿主机 ~/Library/Logs/DiagnosticReports 的 .ips,崩溃后 10 秒左右才写出来,刚崩的会等它):异常类型、原因、崩溃线程的前 15 帧(带源文件:行),以及崩溃前最后几行 stdout / stderr(Swift 的 Fatal error 原文在那里)。默认看最近 30 分钟、详细列最新的一份。",
                "Read the app's crash reports from this simulator (.ips files in the host's ~/Library/Logs/DiagnosticReports, written ~10 seconds after the crash; if the app just crashed this waits for it): exception type, reason, the first 15 frames of the crashed thread (with source file:line), and the last stdout / stderr lines before the crash (Swift's Fatal error message is there). Defaults to the last 30 minutes, newest report in detail."),
            "inputSchema": { "type": "object", "properties": {
                "bundle_id": bundle.clone(),
                "since": { "type": "number", "description": d("看最近几秒内的报告,默认 1800(30 分钟)", "Look at reports from the last N seconds, default 1800 (30 minutes)") },
                "file": { "type": "string", "description": d("看指定的那份报告(文件名,列表里给的)", "Show this specific report (file name, as listed)") }
            } }
        }),
        json!({
            "name": "sim_app_data",
            "description": d(
                "只读地看 App 存在本地的数据(数据容器)。不给 path:列目录树,标出偏好设置 plist(UserDefaults)、sqlite、Documents。path 指向 plist:转成 JSON;指向 sqlite:列表名、行数、列名,给 query(只许 SELECT)就查;其他文本文件给前若干行;二进制文件只给大小和类型。path 相对数据容器(如 Library/Preferences/<bundle id>.plist)。",
                "Read the app's local data (its data container), read-only. Without path: a directory tree marking preference plists (UserDefaults), sqlite files and Documents. path to a plist: converted to JSON; to a sqlite file: tables with row counts and columns, or run query (SELECT only); other text files: the first lines; binary files: size and type only. path is relative to the data container (e.g. Library/Preferences/<bundle id>.plist)."),
            "inputSchema": { "type": "object", "properties": {
                "bundle_id": bundle,
                "path": { "type": "string", "description": d("容器里的文件或目录(相对路径)", "File or directory inside the container (relative path)") },
                "query": { "type": "string", "description": d("sqlite 的 SELECT 语句(只读打开,不许写)", "A SELECT statement for a sqlite file (opened read-only; no writes)") },
                "limit": { "type": "number", "description": d("查询最多返回几行,默认 50", "Max rows a query returns, default 50") },
                "lines": { "type": "number", "description": d("文本 / plist 最多给几行,默认 80", "Max lines of a text file / plist, default 80") },
                "offset": { "type": "number", "description": d("文本 / plist 从第几行开始(从 0 数),看后面的部分用", "Start at this line of a text file / plist (0-based), to read further") }
            } }
        }),
    ]
}

/// 调一个工具,返回给 agent 的文字。
pub fn call(udid: &str, name: &str, args: &Value) -> Result<String> {
    match name {
        "sim_logs" => logs(udid, args),
        "sim_crashes" => crashes(udid, args),
        "sim_app_data" => app_data(udid, args),
        other => Err(anyhow!("unknown tool: {other}")),
    }
}

fn arg_s<'a>(args: &'a Value, k: &str) -> Option<&'a str> {
    args.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty())
}

fn arg_n(args: &Value, k: &str, default: u64, max: u64) -> u64 {
    args.get(k).and_then(|v| v.as_f64()).map(|v| v.max(1.0) as u64).unwrap_or(default).clamp(1, max)
}

/// 要看哪个 App:参数给的,或这台设备上最近一次经 gtree 启动的。
fn bundle_of(udid: &str, args: &Value) -> Result<String> {
    if let Some(b) = arg_s(args, "bundle_id") {
        return Ok(b.to_string());
    }
    registry::get(udid).map(|r| r.last_app).filter(|b| !b.is_empty()).ok_or_else(|| {
        anyhow!(
            "{}",
            crate::tr(
                "这台模拟器上还没有经 gtree 启动过 App,用 bundle_id 参数指定要看哪个",
                "No app has been started by gtree on this simulator yet; pass bundle_id to say which app"
            )
        )
    })
}

// ───────────────────────── sim_logs ─────────────────────────

fn logs(udid: &str, args: &Value) -> Result<String> {
    let tr = crate::tr;
    let bundle = bundle_of(udid, args)?;
    let since = arg_n(args, "since", 120, 7 * 86400);
    let n = arg_n(args, "lines", 80, 2000) as usize;
    let errors_only = arg_s(args, "level") == Some("error");
    let system = args.get("system").and_then(|v| v.as_bool()).unwrap_or(false);
    let grep = arg_s(args, "grep");
    let rec = registry::get(udid);
    let exe = applog::executable_name(udid, &bundle);
    let exe_name = exe.as_ref().map(String::as_str).unwrap_or_default();

    let mut out = format!("{bundle}{}\n", if exe_name.is_empty() { String::new() } else { format!(" ({exe_name})") });

    // ① stdout / stderr
    let log = applog::host_view(udid, &applog::log_path(udid, &bundle));
    out.push_str(tr("\n【stdout / stderr】print 的输出,没有时间戳", "\n[stdout / stderr] print output, no timestamps"));
    if let Some(r) = rec.as_ref().filter(|r| r.last_app == bundle && r.last_launch_at > 0) {
        out.push_str(&format!("{}{}", tr(";本次启动于 ", "; this launch started at "), applog::clock(r.last_launch_at)));
    }
    out.push('\n');
    match applog::read_tail(&log, 1 << 20) {
        Ok((lines, cut)) => {
            let (got, skip) = applog::last_matching(lines.iter().map(String::as_str), grep, errors_only, n);
            if got.is_empty() {
                out.push_str(if grep.is_some() || errors_only { tr("(没有匹配的行)\n", "(no matching lines)\n") } else { tr("(还没有输出)\n", "(no output yet)\n") });
            }
            for l in &got {
                out.push_str(&applog::one_line(l, 500));
                out.push('\n');
            }
            if skip > 0 || cut {
                out.push_str(&more_hint(skip, cut));
            }
            out.push_str(&format!("{} {}\n", tr("完整输出:", "Full output:"), log.display()));
        }
        Err(_) => out.push_str(tr(
            "(没有记录:这次不是经 gtree 启动的(sim_launch / sim_build / 拖进 gtree 面板才会记)。用 sim_launch 重启一次就有。)\n",
            "(not captured: the app wasn't started by gtree this time (only sim_launch / sim_build / dropping it on the gtree panel capture it). Relaunch it with sim_launch.)\n",
        )),
    }

    // ② 统一日志
    out.push_str(&format!(
        "\n{}{since}{}\n",
        tr("【统一日志】os_log / Logger / NSLog,最近 ", "[Unified log] os_log / Logger / NSLog, last "),
        tr(" 秒;级别 ·=default I=info D=debug E=error F=fault", "s; level ·=default I=info D=debug E=error F=fault")
    ));
    let entries = exe.and_then(|exe| applog::unified(udid, &exe, &bundle, since, errors_only, system).map(|e| (exe, e)));
    match entries {
        Ok((exe, entries)) => {
            let lines: Vec<String> = entries.iter().map(|e| e.line(&exe)).collect();
            let (got, skip) = applog::last_matching(lines.iter().map(String::as_str), grep, false, n);
            if got.is_empty() {
                out.push_str(tr("(这段时间里没有)\n", "(nothing in this period)\n"));
            }
            for l in got {
                out.push_str(l);
                out.push('\n');
            }
            if skip > 0 {
                out.push_str(&more_hint(skip, false));
            }
        }
        Err(e) => out.push_str(&format!("{} {e:#}\n", tr("(读不出来:", "(couldn't read it:"))),
    }
    if !system {
        out.push_str(tr(
            "(只列 App 自己的日志;Apple 框架的日志加 system=true)\n",
            "(only the app's own logs; add system=true for Apple frameworks' logs)\n",
        ));
    }
    Ok(out)
}

fn more_hint(skip: usize, cut: bool) -> String {
    let tr = crate::tr;
    let earlier = if cut { tr(",更早的没读", "; even earlier output not read") } else { "" };
    format!(
        "{}{skip}{}{earlier}{}\n",
        tr("(前面还有 ", "(… "),
        tr(" 行", " earlier lines"),
        tr(",用 lines 加大或 grep 过滤)", "; raise lines or filter with grep)")
    )
}

// ───────────────────────── sim_crashes ─────────────────────────

const MAX_FRAMES: usize = 15;

fn crashes(udid: &str, args: &Value) -> Result<String> {
    let tr = crate::tr;
    let dir = crash::reports_dir();
    // 指定了某一份
    if let Some(f) = arg_s(args, "file") {
        let name = Path::new(f).file_name().map(|n| n.to_owned()).unwrap_or_default();
        let p = dir.join(&name);
        if p.extension().is_none_or(|x| x != "ips") || !p.is_file() {
            return Err(anyhow!("{} {}", tr("没有这份崩溃报告:", "No such crash report:"), p.display()));
        }
        let text = std::fs::read_to_string(&p)?;
        let mut r = crash::parse_ips(&text, MAX_FRAMES).ok_or_else(|| anyhow!("{}", tr("这不是 iOS 模拟器里的崩溃报告", "This isn't a crash report from the iOS simulator")))?;
        r.path = p;
        let bundle = r.bundle_id.clone();
        return Ok(report_text(&r, udid, &bundle));
    }

    let bundle = bundle_of(udid, args)?;
    let since = arg_n(args, "since", 1800, 30 * 86400);
    let exe = applog::executable_name(udid, &bundle).unwrap_or_default();
    let mut all = crash::find(&dir, &bundle, &exe, since, MAX_FRAMES);
    // 刚崩的:报告要 10 秒左右才写出来(实测)。gtree 启动的这个 App 进程已经没了、却还没有这次启动之后的报告时,
    // 等它最多 20 秒 —— 否则 agent 拿到的是上一次崩溃的报告,还以为是这次的
    let mut pending = false;
    if let Some(r) = registry::get(udid).filter(|r| r.last_app == bundle && r.last_launch_at > 0 && r.last_pid > 0 && !applog::app_alive(r.last_pid, udid)) {
        let launched = std::time::UNIX_EPOCH + std::time::Duration::from_millis(r.last_launch_at as u64);
        let newer = |v: &[crash::Report]| v.iter().any(|c| std::fs::metadata(&c.path).and_then(|m| m.modified()).is_ok_and(|m| m >= launched));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !newer(&all) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            all = crash::find(&dir, &bundle, &exe, since, MAX_FRAMES);
        }
        pending = !newer(&all);
    }
    // 认得出是别的模拟器的不要;认不出设备的(老格式)留着,但要说明
    let other_devices = all.iter().filter(|r| !r.device_udid.is_empty() && !r.device_confirmed(udid)).count();
    let mine: Vec<&crash::Report> = all.iter().filter(|r| r.device_udid.is_empty() || r.device_confirmed(udid)).collect();
    let mins = since.div_ceil(60);
    let Some(first) = mine.first() else {
        let mut s = if crate::en() {
            format!("No crash reports for {bundle} on this simulator in the last {mins} minutes.")
        } else {
            format!("最近 {mins} 分钟里没有 {bundle} 在这台模拟器上的崩溃报告。")
        };
        if other_devices > 0 {
            s.push_str(&format!("{}{other_devices}{}", tr("(别的模拟器上有 ", " ("), tr(" 份,不列)", " from other simulators, not listed)")));
        }
        s.push_str(tr(
            "\n报告在崩溃后 10 秒左右才写出来,刚崩的话稍等再查;没崩但界面不对,看 sim_logs。",
            "\nReports are written about 10 seconds after a crash; if it just crashed, wait a moment and retry. If it didn't crash but misbehaves, see sim_logs.",
        ));
        return Ok(s);
    };
    let mut out = String::new();
    if pending {
        out.push_str(tr(
            "注意:App 这次启动后退出了,但还没等到这次的崩溃报告(可能不是崩溃,或报告还没写完);下面是更早的一份,不是这次的。\n",
            "Note: the app exited after its latest launch, but no report for that has appeared yet (maybe it didn't crash, or the report isn't written yet); below is an earlier one, not this time's.\n",
        ));
    }
    out.push_str(&report_text(first, udid, &bundle));
    if mine.len() > 1 {
        out.push_str(&format!(
            "\n{}{}{}\n",
            tr("还有 ", ""),
            mine.len() - 1,
            tr(" 份更早的(用 file 参数看):", " earlier report(s) (view with the file parameter):")
        ));
        for r in mine.iter().skip(1).take(5) {
            out.push_str(&format!("  {} · {}\n", r.path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(), r.exception));
        }
    }
    if other_devices > 0 {
        out.push_str(&format!("{}{other_devices}{}\n", tr("(别的模拟器上的 ", "("), tr(" 份没列)", " report(s) from other simulators not listed)")));
    }
    Ok(out)
}

fn report_text(r: &crash::Report, udid: &str, bundle: &str) -> String {
    let tr = crate::tr;
    let file = r.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut out = format!("{} {file}({})\n", tr("崩溃报告", "Crash report"), r.timestamp);
    if !r.device_confirmed(udid) {
        out.push_str(tr(
            "注意:这份报告里没有设备标识,只是按 App 名字和时间认的,不一定是这台模拟器上的。\n",
            "Note: this report has no device identifier; it was matched by app name and time only and may not be from this simulator.\n",
        ));
    }
    if !r.exception.is_empty() {
        out.push_str(&format!("{} {}\n", tr("异常:", "Exception:"), r.exception));
    }
    if !r.reason.is_empty() {
        out.push_str(&format!("{} {}\n", tr("原因:", "Reason:"), applog::one_line(&r.reason, 600)));
    }
    out.push_str(&format!(
        "{} {}{}{}{}\n",
        tr("崩溃线程", "Crashed thread"),
        r.thread,
        tr(",前 ", ", first "),
        r.frames.len(),
        if crate::en() { format!(" of {} frames (+0x… = offset in that image):", r.total_frames) } else { format!(" 帧(共 {} 帧;+0x… 是在那个库里的偏移):", r.total_frames) }
    ));
    for f in &r.frames {
        out.push_str("  ");
        out.push_str(f);
        out.push('\n');
    }
    // 崩溃前最后几行输出:Swift 的 fatalError、数组越界的原文只在 stderr 里
    if let Some(tail) = output_before(udid, bundle, &r.path) {
        out.push_str(tr("崩溃前最后几行 stdout / stderr:\n", "Last stdout / stderr lines before the crash:\n"));
        for l in tail {
            out.push_str("  ");
            out.push_str(&applog::one_line(&l, 500));
            out.push('\n');
        }
    }
    out.push_str(&format!("{} {}\n", tr("完整报告:", "Full report:"), r.path.display()));
    out
}

/// 那次运行的输出的最后 6 行:本次的日志或上一次的(App 崩了之后又启动过的话),取最后修改时间在报告之前、离它最近的那份。
fn output_before(udid: &str, bundle: &str, report: &Path) -> Option<Vec<String>> {
    let rt = std::fs::metadata(report).ok()?.modified().ok()?;
    let log = applog::host_view(udid, &applog::log_path(udid, bundle));
    let slack = std::time::Duration::from_secs(10);
    let pick = [log.clone(), applog::prev_path(&log)]
        .into_iter()
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .filter(|(m, _)| *m <= rt + slack)
        .max_by_key(|(m, _)| *m)?;
    // 太早的(那次运行在报告前很久就没再输出)也算,只要是报告前最后的那份 —— 崩溃那一刻它不一定写了东西
    let (lines, _) = applog::read_tail(&pick.1, 16 << 10).ok()?;
    let tail: Vec<String> = lines.into_iter().filter(|l| !l.trim().is_empty()).rev().take(6).collect::<Vec<_>>().into_iter().rev().collect();
    (!tail.is_empty()).then_some(tail)
}

// ───────────────────────── sim_app_data ─────────────────────────

fn app_data(udid: &str, args: &Value) -> Result<String> {
    let tr = crate::tr;
    let bundle = bundle_of(udid, args)?;
    let root = simctl::app_container(udid, &bundle, "data").map_err(|e| {
        anyhow!("{}{bundle}{} ({e:#})", tr("找不到 ", "Couldn't find the data container of "), tr(" 的数据容器(装了吗?)", " (is it installed?)"))
    })?;
    let Some(given) = arg_s(args, "path") else {
        return Ok(tree_text(&root, &root, 4, &bundle));
    };
    let p = appdata::confine(&root, given).map_err(|e| {
        if e.is::<appdata::OutsideContainer>() {
            anyhow!("{}", tr("path 必须在这个 App 的数据容器里", "path must be inside this app's data container"))
        } else {
            anyhow!("{} {given}{}", tr("容器里没有", "Not found in the container:"), tr("(不给 path 可以先看目录树)", " (call without path to see the tree)"))
        }
    })?;
    let root_c = root.canonicalize().unwrap_or(root.clone());
    let rel = p.strip_prefix(&root_c).unwrap_or(&p).display().to_string();
    if p.is_dir() {
        return Ok(tree_text(&root_c, &p, 3, &bundle));
    }
    let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    let lines = arg_n(args, "lines", 80, 2000) as usize;
    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    match appdata::kind_of(&p) {
        appdata::Kind::Sqlite => {
            if let Some(q) = arg_s(args, "query") {
                let limit = arg_n(args, "limit", 50, 1000) as usize;
                let r = appdata::sqlite_query(&p, q, limit).map_err(|e| {
                    if e.is::<appdata::NotReadOnly>() {
                        anyhow!("{}", tr("只许一条 SELECT(只读),不能改数据", "Only a single SELECT is allowed (read-only); data can't be changed"))
                    } else {
                        anyhow!("sqlite: {e:#}")
                    }
                })?;
                let mut out = format!("{rel} · {}\n{}\n", q, r.columns.join(" | "));
                for row in &r.rows {
                    out.push_str(&row.join(" | "));
                    out.push('\n');
                }
                if r.rows.is_empty() {
                    out.push_str(tr("(没有行)\n", "(no rows)\n"));
                }
                if r.more {
                    out.push_str(&format!("{}{limit}{}\n", tr("(只给了前 ", "(only the first "), tr(" 行,用 limit 加大或在 SQL 里加条件)", " rows; raise limit or narrow the SQL)")));
                }
                return Ok(out);
            }
            let tables = appdata::sqlite_tables(&p).map_err(|e| anyhow!("sqlite: {e:#}"))?;
            let mut out = format!("{rel} · sqlite · {}\n", human(size));
            for t in &tables {
                let rows = match t.rows {
                    Some(n) => format!("{n} {}", tr("行", "rows")),
                    None => t.kind.clone(),
                };
                out.push_str(&format!("  {} ({rows}) · {}\n", t.name, t.columns.join(", ")));
            }
            if tables.is_empty() {
                out.push_str(tr("  (没有表)\n", "  (no tables)\n"));
            }
            out.push_str(tr("用 query 参数查,只许 SELECT,例如 SELECT * FROM 表名 LIMIT 20\n", "Query it with the query parameter (SELECT only), e.g. SELECT * FROM <table> LIMIT 20\n"));
            Ok(out)
        }
        appdata::Kind::Plist => {
            let (text, is_json) = appdata::plist_text(&p)?;
            let head = format!("{rel} · plist{}\n", if is_json { " → JSON" } else { tr("(含日期 / 二进制数据,转不了 JSON,下面是 plutil -p 的格式)", " (has dates / data that JSON can't hold; plutil -p format below)") });
            Ok(head + &page(&text, offset, lines))
        }
        appdata::Kind::Text => {
            let text = read_limited(&p, 2 << 20)?;
            Ok(format!("{rel} · {}\n", human(size)) + &page(&text, offset, lines))
        }
        appdata::Kind::Binary => Ok(format!("{rel} · {} · {}\n{}", human(size), appdata::file_type(&p), tr("(二进制文件,不显示内容)", "(binary file, content not shown)"))),
    }
}

fn read_limited(p: &Path, max: u64) -> Result<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(p)?.take(max).read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// 从第 `offset` 行起给 `n` 行,后面还有就提示。
fn page(text: &str, offset: usize, n: usize) -> String {
    let tr = crate::tr;
    let all: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    for l in all.iter().skip(offset).take(n) {
        out.push_str(&applog::one_line(l, 500));
        out.push('\n');
    }
    let rest = all.len().saturating_sub(offset + n);
    if rest > 0 {
        out.push_str(&format!(
            "{}{rest}{}{}{})\n",
            tr("(还有 ", "("),
            tr(" 行,用 offset=", " more lines; use offset="),
            offset + n,
            tr(" 接着看", " to continue")
        ));
    }
    out
}

fn tree_text(root: &Path, start: &Path, depth: usize, bundle: &str) -> String {
    let tr = crate::tr;
    let (entries, omitted) = appdata::tree(root, start, depth, 120);
    let mut out = format!("{} {}\n{}\n", bundle, tr("的数据容器", "data container"), start.display());
    for e in &entries {
        let name = e.rel.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let indent = "  ".repeat(e.depth + 1);
        let what = if e.is_dir {
            format!("{name}/ ({} {})", e.children, tr("项", "items"))
        } else {
            format!("{name}  {}", human(e.size))
        };
        let mark = match e.mark {
            Some("prefs") => tr("  ← 偏好设置(UserDefaults)", "  ← preferences (UserDefaults)"),
            Some("sqlite") => "  ← sqlite",
            Some("documents") => "  ← Documents",
            _ => "",
        };
        out.push_str(&format!("{indent}{what}{mark}\n"));
    }
    if entries.is_empty() {
        out.push_str(tr("  (空的)\n", "  (empty)\n"));
    }
    if omitted > 0 {
        out.push_str(&format!("{}{omitted}{}\n", tr("(还有 ", "("), tr(" 项没列出,用 path 指定子目录看)", " more entries not listed; pass a subdirectory as path)")));
    }
    out.push_str(tr("用 path 看某个文件(相对上面的容器路径)\n", "Pass path (relative to the container above) to read a file\n"));
    out
}

fn human(n: u64) -> String {
    match n {
        n if n < 1024 => format!("{n} B"),
        n if n < 1 << 20 => format!("{:.1} KB", n as f64 / 1024.0),
        n => format!("{:.1} MB", n as f64 / (1 << 20) as f64),
    }
}

// ───────────────────────── 动作后的「App 好像崩了」 ─────────────────────────

/// 动作前:最近启动的 App 还在跑的话,记下它的进程号。
pub fn alive_pid(udid: &str) -> Option<i64> {
    let r = registry::get(udid)?;
    applog::app_alive(r.last_pid, udid).then_some(r.last_pid)
}

/// 动作后:`pid` 那个 App 进程没了就返回提示。`waited` 为假(没等截图)时再给它最多 0.5 秒 —— 崩溃到进程退出要一小会儿。
pub fn crash_note(udid: &str, pid: Option<i64>, waited: bool) -> Option<String> {
    let pid = pid.filter(|p| *p > 0)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(if waited { 0 } else { 500 });
    while applog::app_alive(pid, udid) {
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let app = registry::get(udid).map(|r| r.last_app).unwrap_or_default();
    Some(format!(
        "{}{app}{}",
        tr_owned("⚠ App 好像崩了(", "⚠ The app seems to have crashed ("),
        tr_owned(
            " 的进程在这次动作后没了)。用 sim_crashes 看崩溃栈(报告 10 秒左右才写出来,它会等),sim_logs 看崩溃前的输出。",
            "'s process is gone after this action). Use sim_crashes for the stack (the report takes ~10 seconds to appear; it waits) and sim_logs for the output before the crash.",
        )
    ))
}

fn tr_owned(zh: &str, en: &str) -> String {
    crate::tr(zh, en).to_string()
}

#[cfg(test)]
mod tests {
    use super::{human, page};

    #[test]
    fn 分页提示还有几行() {
        crate::set_english(false);
        let t = "a\nb\nc\nd";
        assert_eq!(page(t, 0, 2), "a\nb\n(还有 2 行,用 offset=2 接着看)\n");
        assert_eq!(page(t, 2, 5), "c\nd\n");
        crate::set_english(true);
        assert_eq!(page(t, 1, 1), "b\n(2 more lines; use offset=2 to continue)\n");
    }

    #[test]
    fn 大小() {
        assert_eq!(human(10), "10 B");
        assert_eq!(human(2048), "2.0 KB");
        assert_eq!(human(3 << 20), "3.0 MB");
    }
}
