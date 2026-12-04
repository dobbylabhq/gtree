//! 模拟器里 App 的崩溃报告。
//!
//! 模拟器里的 App 崩了,报告由**宿主机**的 ReportCrash 写在 `~/Library/Logs/DiagnosticReports/<App>-<时间>.ips`
//! (崩溃后要几秒才出现)。.ips 是两段 JSON:第一行是头(`app_name` / `bundleID` / `platform` / `timestamp`),
//! 其余是正文(`exception` / `termination` / `threads` / `usedImages` …)。
//!
//! **怎么认出是「这台模拟器」的**(实测 Xcode 16.3):头里 `platform` 是 7(iOS 模拟器;真机的报告不在这个目录,
//! 是同步到 `CrashReporter/MobileDevice` 下的),正文的 `coalitionName` 是 `com.apple.CoreSimulator.SimDevice.<UDID>`。
//! `procPath` 被系统打了码(`/private/tmp/*/Demo.app/Demo`),认不了设备。没有 `coalitionName` 的老格式只能按进程名 + 时间,
//! [`Report::device_confirmed`] 为假,调用方要告诉 agent「不确定是这台」。
//!
//! 只读,不删任何报告(那是用户的系统目录)。

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// 一份崩溃报告的精简版。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Report {
    pub path: PathBuf,
    pub app_name: String,
    pub bundle_id: String,
    /// 头里的时间(「2026-11-02 14:43:48.00 +0800」)
    pub timestamp: String,
    /// 正文 `coalitionName` 里的模拟器 UDID;没有就空
    pub device_udid: String,
    /// `EXC_BREAKPOINT (SIGTRAP)`
    pub exception: String,
    /// `termination.indicator` / 异常的 subtype、`asi` 里的说明(Swift 的 fatalError 文字通常不在这里,在 stderr 里)
    pub reason: String,
    /// 崩溃线程:编号、名字 / 队列
    pub thread: String,
    pub frames: Vec<String>,
    /// 一共多少帧(frames 只留前若干)
    pub total_frames: usize,
}

impl Report {
    /// 能从报告里确认是这台设备的(而不只是名字、时间对得上)。
    pub fn device_confirmed(&self, udid: &str) -> bool {
        !self.device_udid.is_empty() && self.device_udid.eq_ignore_ascii_case(udid)
    }
}

/// 崩溃报告的目录(`GTREE_CRASH_DIR` 可改,测试用)。
pub fn reports_dir() -> PathBuf {
    if let Ok(d) = std::env::var("GTREE_CRASH_DIR") {
        return PathBuf::from(d);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join("Library/Logs/DiagnosticReports")
}

/// 解析一份 .ips 的文字。不是模拟器的报告(`platform` 不是 7)返回 None。`max_frames` 是崩溃线程留几帧。
pub fn parse_ips(text: &str, max_frames: usize) -> Option<Report> {
    let (head, body) = text.split_once('\n')?;
    let head: Value = serde_json::from_str(head.trim()).ok()?;
    if head["platform"].as_i64() != Some(7) {
        return None;
    }
    let body: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let mut r = Report {
        app_name: head["app_name"].as_str().or(head["name"].as_str()).unwrap_or_default().into(),
        bundle_id: head["bundleID"].as_str().unwrap_or_default().into(),
        timestamp: head["timestamp"].as_str().unwrap_or_default().into(),
        ..Default::default()
    };
    if let Some(c) = body["coalitionName"].as_str() {
        if let Some(u) = c.strip_prefix("com.apple.CoreSimulator.SimDevice.") {
            r.device_udid = u.to_string();
        }
    }
    let ex = &body["exception"];
    if let Some(t) = ex["type"].as_str() {
        r.exception = match ex["signal"].as_str() {
            Some(sig) => format!("{t} ({sig})"),
            None => t.to_string(),
        };
    }
    let mut reason = Vec::new();
    if let Some(s) = ex["subtype"].as_str() {
        reason.push(s.to_string());
    }
    if let Some(s) = body["termination"]["indicator"].as_str() {
        reason.push(s.to_string());
    }
    // asi:各个库留下的说明(abort 的原因、ObjC 异常的 reason 常在这里)
    if let Some(asi) = body["asi"].as_object() {
        for v in asi.values() {
            for s in v.as_array().into_iter().flatten().filter_map(|s| s.as_str()) {
                reason.push(s.trim().to_string());
            }
        }
    }
    if let Some(s) = body["exception"]["message"].as_str() {
        reason.push(s.to_string());
    }
    r.reason = reason.join(" · ");

    let images = body["usedImages"].as_array().cloned().unwrap_or_default();
    let image_name = |i: Option<u64>| -> String {
        i.and_then(|i| images.get(i as usize)).and_then(|im| im["name"].as_str()).unwrap_or("???").to_string()
    };
    // ObjC 异常:真正的现场在 lastExceptionBacktrace,崩溃线程上只剩 abort
    let (frames, label) = match body["lastExceptionBacktrace"].as_array() {
        Some(f) if !f.is_empty() => (f.clone(), "Last Exception Backtrace".to_string()),
        _ => {
            let ti = body["faultingThread"].as_u64().unwrap_or(0) as usize;
            let t = &body["threads"][ti];
            let mut label = format!("Thread {ti}");
            if let Some(n) = t["name"].as_str().or(t["queue"].as_str()) {
                label.push_str(&format!(" ({n})"));
            }
            (t["frames"].as_array().cloned().unwrap_or_default(), label)
        }
    };
    r.thread = label;
    r.total_frames = frames.len();
    r.frames = frames.iter().take(max_frames).enumerate().map(|(i, f)| frame_line(i, f, &image_name(f["imageIndex"].as_u64()))).collect();
    Some(r)
}

/// 一帧:符号化了的给「库 符号 + 偏移 (文件:行)」,没符号化的给「库 + 0x偏移」(按 image 偏移,能用 atos 自己符号化)。
fn frame_line(i: usize, f: &Value, image: &str) -> String {
    let off = f["imageOffset"].as_u64().unwrap_or(0);
    match f["symbol"].as_str() {
        Some(sym) => {
            let mut s = format!("{i:<2} {image}  {sym} + {}", f["symbolLocation"].as_u64().unwrap_or(0));
            if let (Some(file), Some(line)) = (f["sourceFile"].as_str(), f["sourceLine"].as_u64()) {
                s.push_str(&format!(" ({file}:{line})"));
            }
            s
        }
        None => format!("{i:<2} {image}  +0x{off:x}"),
    }
}

/// 这个 App 的报告(按名字 / bundle id 认),只看最近 `since_secs` 秒里改过的文件,新的在前。
/// 不认设备 —— 调用方按 [`Report::device_confirmed`] 分。
pub fn find(dir: &Path, bundle_id: &str, app_name: &str, since_secs: u64, max_frames: usize) -> Vec<Report> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let cutoff = SystemTime::now() - std::time::Duration::from_secs(since_secs);
    let mut files: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "ips"))
        .filter_map(|e| {
            let m = e.metadata().ok()?.modified().ok()?;
            (m >= cutoff).then(|| (m, e.path()))
        })
        // 文件名就是「进程名-时间.ips」:名字对不上的不用打开
        .filter(|(_, p)| app_name.is_empty() || p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&format!("{app_name}-"))))
        .collect();
    files.sort_by_key(|(m, _)| std::cmp::Reverse(*m));
    files
        .into_iter()
        .filter_map(|(_, p)| {
            let text = std::fs::read_to_string(&p).ok()?;
            let mut r = parse_ips(&text, max_frames)?;
            if !(r.bundle_id == bundle_id || (!app_name.is_empty() && r.app_name == app_name)) {
                return None;
            }
            r.path = p;
            Some(r)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(platform: i64, coalition: Option<&str>) -> String {
        let head = serde_json::json!({ "app_name": "Demo", "timestamp": "2026-11-02 14:43:48.00 +0800", "platform": platform, "bundleID": "com.example.demo", "name": "Demo" });
        let mut body = serde_json::json!({
            "exception": { "type": "EXC_BREAKPOINT", "signal": "SIGTRAP", "codes": "0x1" },
            "termination": { "indicator": "Trace/BPT trap: 5" },
            "faultingThread": 1,
            "threads": [
                { "frames": [] },
                { "queue": "com.apple.main-thread", "frames": [
                    { "imageOffset": 177752, "imageIndex": 1 },
                    { "imageOffset": 15484, "imageIndex": 0, "symbol": "closure #5 in DemoApp.body.getter", "symbolLocation": 364, "sourceFile": "DemoApp.swift", "sourceLine": 29 },
                    { "imageOffset": 16, "imageIndex": 9 }
                ] }
            ],
            "usedImages": [ { "name": "Demo" }, { "name": "libswiftCore.dylib" } ]
        });
        if let Some(c) = coalition {
            body["coalitionName"] = c.into();
        }
        format!("{head}\n{}", serde_json::to_string_pretty(&body).unwrap())
    }

    #[test]
    fn 解析模拟器的崩溃报告() {
        let r = parse_ips(&sample(7, Some("com.apple.CoreSimulator.SimDevice.ABC-123")), 15).unwrap();
        assert_eq!(r.app_name, "Demo");
        assert_eq!(r.bundle_id, "com.example.demo");
        assert_eq!(r.exception, "EXC_BREAKPOINT (SIGTRAP)");
        assert_eq!(r.reason, "Trace/BPT trap: 5");
        assert_eq!(r.thread, "Thread 1 (com.apple.main-thread)");
        assert_eq!(r.total_frames, 3);
        assert_eq!(r.frames[0], "0  libswiftCore.dylib  +0x2b658");
        assert_eq!(r.frames[1], "1  Demo  closure #5 in DemoApp.body.getter + 364 (DemoApp.swift:29)");
        assert_eq!(r.frames[2], "2  ???  +0x10");
        assert!(r.device_confirmed("abc-123"));
        assert!(!r.device_confirmed("OTHER"));
        // 只留前几帧
        assert_eq!(parse_ips(&sample(7, None), 1).unwrap().frames.len(), 1);
    }

    #[test]
    fn 不是模拟器的报告不要_认不出设备时标出来() {
        assert!(parse_ips(&sample(1, None), 15).is_none());
        assert!(parse_ips(&sample(2, None), 15).is_none());
        assert!(parse_ips("garbage", 15).is_none());
        let r = parse_ips(&sample(7, Some("com.apple.something")), 15).unwrap();
        assert!(r.device_udid.is_empty() && !r.device_confirmed("X"));
    }

    #[test]
    fn 异常的现场优先() {
        let mut s = sample(7, None);
        s = s.replacen("\"faultingThread\"", "\"lastExceptionBacktrace\": [{\"imageOffset\": 1, \"imageIndex\": 0, \"symbol\": \"objc_exception_throw\", \"symbolLocation\": 4}], \"asi\": {\"CoreFoundation\": [\"*** Terminating app due to uncaught exception 'X'\"]}, \"faultingThread\"", 1);
        let r = parse_ips(&s, 15).unwrap();
        assert_eq!(r.thread, "Last Exception Backtrace");
        assert_eq!(r.frames, vec!["0  Demo  objc_exception_throw + 4"]);
        assert!(r.reason.contains("Terminating app due to uncaught exception"), "{}", r.reason);
    }

    #[test]
    fn 按名字和时间找() {
        let d = std::env::temp_dir().join(format!("gtree-crash-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("Demo-2026-11-02-144348.ips"), sample(7, Some("com.apple.CoreSimulator.SimDevice.U1"))).unwrap();
        std::fs::write(d.join("Other-2026-11-02-144348.ips"), sample(7, None)).unwrap();
        std::fs::write(d.join("Demo-2026-11-02-144349.ips"), sample(2, None)).unwrap();
        let got = find(&d, "com.example.demo", "Demo", 600, 15);
        assert_eq!(got.len(), 1);
        assert!(got[0].path.ends_with("Demo-2026-11-02-144348.ips"));
        assert!(find(&d, "com.example.demo", "Demo", 0, 15).len() <= 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
