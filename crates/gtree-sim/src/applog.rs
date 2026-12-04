//! App 的日志:stdout / stderr(gtree 启动 App 时重定向到文件,见 [`crate::simctl::launch`])和设备的统一日志
//! (os_log / Logger / NSLog,`simctl spawn <udid> log show`)。给 MCP 的 `sim_logs` 用;文字(中英)在 gtree-net 拼。
//!
//! 日志文件:`<登记表目录>/logs/<udid>/<bundle id>.log`,每次启动前把上一次的轮转成 `.prev.log`(只留一份)。
//! **模拟器把 `/tmp`、`/private/tmp` 映射进设备自己的 `data/tmp`**(实测:给 simctl `--stdout=/tmp/x` 文件落在
//! `<设备>/data/tmp/x`),所以登记表目录在 /tmp 下(测试时)要到设备目录里去读,见 [`host_view`]。

use anyhow::{Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// 交给 simctl 的日志路径(App 那边看到的)。
pub fn log_path(udid: &str, bundle_id: &str) -> PathBuf {
    crate::registry::dir().join("logs").join(udid).join(format!("{}.log", safe_name(bundle_id)))
}

/// 上一次启动的日志。
pub fn prev_path(log: &Path) -> PathBuf {
    log.with_extension("prev.log")
}

fn safe_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' }).collect()
}

/// 日志文件在宿主机上的真实位置:路径在 /tmp 下时,模拟器把它写进了设备自己的 `data/tmp`。
pub fn host_view(udid: &str, p: &Path) -> PathBuf {
    host_view_in(&crate::simctl::set_dir(), udid, p)
}

pub fn host_view_in(set_dir: &Path, udid: &str, p: &Path) -> PathBuf {
    let rest = p.strip_prefix("/private/tmp").or_else(|_| p.strip_prefix("/tmp"));
    match rest {
        Ok(rest) => set_dir.join(udid).join("data/tmp").join(rest),
        Err(_) => p.to_path_buf(),
    }
}

/// 启动前:建好目录,把上一次的日志挪成 `.prev.log`。
pub fn rotate(udid: &str, log: &Path) {
    let real = host_view(udid, log);
    if let Some(d) = real.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if real.exists() {
        let _ = std::fs::rename(&real, prev_path(&real));
    }
}

/// 读文件最后 `max_bytes` 字节,按行切(第一行可能被切断,丢掉)。返回 (行, 前面是否还有没读的)。
pub fn read_tail(p: &Path, max_bytes: u64) -> Result<(Vec<String>, bool)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(p).with_context(|| format!("open {}", p.display()))?;
    let len = f.metadata()?.len();
    let start = len.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    Ok((lines, start > 0))
}

/// 一条统一日志。
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// 「14:42:30.788」
    pub time: String,
    /// Default / Info / Debug / Error / Fault
    pub level: String,
    pub subsystem: String,
    pub category: String,
    pub process: String,
    pub message: String,
}

impl Entry {
    pub fn is_error(&self) -> bool {
        matches!(self.level.as_str(), "Error" | "Fault")
    }

    /// 一行:`14:42:30.788 E [sub:cat] 消息`;不是这个 App 的进程时消息前带 `进程名:`。
    pub fn line(&self, app_process: &str) -> String {
        let lv = match self.level.as_str() {
            "Error" => "E",
            "Fault" => "F",
            "Info" => "I",
            "Debug" => "D",
            _ => "·",
        };
        let mut s = format!("{} {lv} ", self.time);
        if self.process != app_process && !self.process.is_empty() {
            s.push_str(&self.process);
            s.push_str(": ");
        }
        if !self.subsystem.is_empty() {
            s.push_str(&format!("[{}:{}] ", self.subsystem, self.category));
        }
        s.push_str(&one_line(&self.message, 500));
        s
    }
}

/// 多行消息压成一行(` ⏎ ` 连接),太长截断。
pub fn one_line(s: &str, max_chars: usize) -> String {
    let joined = s.trim_end().lines().collect::<Vec<_>>().join(" ⏎ ");
    if joined.chars().count() > max_chars {
        format!("{}…", joined.chars().take(max_chars).collect::<String>())
    } else {
        joined
    }
}

/// 解析 `log show --style ndjson` 的输出(一行一个 JSON;解析不了的行跳过)。
pub fn parse_ndjson(out: &str) -> Vec<Entry> {
    out.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        // 最后一行是统计摘要,不是日志
        .filter(|v| v["eventType"].as_str() == Some("logEvent"))
        .map(|v| {
            let ts = v["timestamp"].as_str().unwrap_or_default();
            // 「2026-11-02 14:42:30.788373+0800」→「14:42:30.788」
            let time = ts
                .split(' ')
                .nth(1)
                .and_then(|t| t.split(['+', '-']).next())
                .map(|t| t.chars().take(12).collect())
                .unwrap_or_default();
            let process = v["processImagePath"].as_str().and_then(|p| p.rsplit('/').next()).unwrap_or_default().to_string();
            Entry {
                time,
                level: v["messageType"].as_str().unwrap_or("Default").to_string(),
                subsystem: v["subsystem"].as_str().unwrap_or_default().to_string(),
                category: v["category"].as_str().unwrap_or_default().to_string(),
                process,
                message: v["eventMessage"].as_str().unwrap_or_default().to_string(),
            }
        })
        .collect()
}

/// `log show` 的过滤条件。默认只要 App 自己的:App 包里的代码(含内嵌的框架)写的、NSLog(Foundation 写的、没有 subsystem)、
/// 非 Apple 的 subsystem、Swift 运行时(fatalError、越界的原文)、以及这个进程里 Apple 框架报的 fault;外加别的进程提到这个 bundle id 的 fault、权限服务(tccd)的 error
/// (系统报给这个 App 的问题)。`system` 为真时不滤 Apple 框架的日志(很吵,一次点击几十行),别的进程的 error 也全要。
///
/// 注意:没有 subsystem 的日志(ndjson 里是 `""`)在过滤条件里是 nil,`subsystem != ""` 对它为真 —— 判「有 subsystem」要用 `LIKE "?*"`。
/// App 包里的代码也会带 Apple 的 subsystem(dyld / libxpc 初始化时以主程序的名义写的 `com.apple.os_debug_log`),所以按发送者认之外还要排除 Apple 的。
pub fn predicate(exe: &str, bundle_id: &str, errors_only: bool, system: bool) -> String {
    let exe = quote(exe);
    let bundle = quote(bundle_id);
    // 「真」在 log 的过滤条件里不能写 TRUE(报 Bad predicate),system 时这一段整个不要
    let own = if system {
        String::new()
    } else {
        format!(
            " AND ((senderImagePath CONTAINS \"/{exe}.app/\" AND NOT subsystem BEGINSWITH \"com.apple.\") \
             OR (senderImagePath ENDSWITH \"/Foundation\" AND NOT subsystem LIKE \"?*\") \
             OR senderImagePath ENDSWITH \"/libswiftCore.dylib\" \
             OR (subsystem LIKE \"?*\" AND NOT subsystem BEGINSWITH \"com.apple.\") OR messageType == \"fault\")"
        )
    };
    // `messageType IN {"error", "fault"}` 什么都匹配不到(实测),要写成两个 ==
    let level = if errors_only { " AND (messageType == \"error\" OR messageType == \"fault\")" } else { "" };
    // 别的进程:SpringBoard / runningboardd 每次启动、退出都会就这个 App 报好几条无关紧要的 error(实测),
    // 默认只要 fault 和权限服务(tccd)的 error;system 为真时全要
    let others = if system {
        "(messageType == \"error\" OR messageType == \"fault\")"
    } else {
        "(messageType == \"fault\" OR (messageType == \"error\" AND process == \"tccd\"))"
    };
    format!("(process == \"{exe}\"{own}{level}) OR (process != \"{exe}\" AND {others} AND eventMessage CONTAINS \"{bundle}\")")
}

fn quote(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 取设备的统一日志(最近 `since_secs` 秒)。会阻塞约 1 秒。
pub fn unified(udid: &str, exe: &str, bundle_id: &str, since_secs: u64, errors_only: bool, system: bool) -> Result<Vec<Entry>> {
    let last = format!("{since_secs}s");
    let pred = predicate(exe, bundle_id, errors_only, system);
    let out = crate::simctl::spawn(udid, &["log", "show", "--last", &last, "--info", "--debug", "--style", "ndjson", "--predicate", &pred])?;
    Ok(parse_ndjson(&out))
}

/// App 的可执行文件名(Info.plist 的 `CFBundleExecutable`;统一日志里的进程名就是它)。
pub fn executable_name(udid: &str, bundle_id: &str) -> Result<String> {
    let app = crate::simctl::app_container(udid, bundle_id, "app")?;
    let out = std::process::Command::new("plutil")
        .args(["-extract", "CFBundleExecutable", "raw", "-o", "-"])
        .arg(app.join("Info.plist"))
        .output()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && !s.is_empty() {
        Ok(s)
    } else {
        Ok(app.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
    }
}

/// stdout / stderr 里像出错的行(没有级别,只能按字眼认;按整词认 —— 「defaults」里有 fault)。
pub fn looks_like_error(line: &str) -> bool {
    const WORDS: [&str; 10] = ["error", "fatal", "exception", "fault", "failed", "failure", "crash", "crashed", "warning", "panic"];
    line.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| WORDS.iter().any(|k| w.eq_ignore_ascii_case(k)))
}

/// 按关键字(不分大小写)过滤后取最后 `n` 行。返回 (取到的行, 过滤后前面还剩几行)。
pub fn last_matching<'a>(lines: impl Iterator<Item = &'a str>, grep: Option<&str>, errors_only: bool, n: usize) -> (Vec<&'a str>, usize) {
    let g = grep.map(str::to_lowercase);
    let all: Vec<&str> = lines
        .filter(|l| g.as_ref().is_none_or(|g| l.to_lowercase().contains(g)))
        .filter(|l| !errors_only || looks_like_error(l))
        .collect();
    let skip = all.len().saturating_sub(n);
    (all[skip..].to_vec(), skip)
}

/// 毫秒时间戳 → 本地时间「14:42:27」(和统一日志的时间对得上)。
pub fn clock(ms: i64) -> String {
    #[cfg(unix)]
    {
        let t: libc::time_t = (ms / 1000) as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if !unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
            return format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec);
        }
    }
    let s = (ms / 1000).rem_euclid(86400);
    format!("{:02}:{:02}:{:02} UTC", s / 3600, s / 60 % 60, s % 60)
}

/// 进程还在不在,而且还是模拟器里的这个 App(防进程号被复用):看 `proc_pidpath` 是不是这台设备的 App 包里的。
#[cfg(target_os = "macos")]
pub fn app_alive(pid: i64, udid: &str) -> bool {
    if pid <= 0 {
        return false;
    }
    let mut buf = vec![0u8; 4096];
    let n = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return false;
    }
    let path = String::from_utf8_lossy(&buf[..n as usize]);
    path.contains(udid) && path.contains(".app/")
}

#[cfg(not(target_os = "macos"))]
pub fn app_alive(_pid: i64, _udid: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tmp下的路径映射进设备目录() {
        let set = Path::new("/Users/me/.gtree/sim/devices");
        assert_eq!(
            host_view_in(set, "U1", Path::new("/private/tmp/x/logs/U1/a.log")),
            PathBuf::from("/Users/me/.gtree/sim/devices/U1/data/tmp/x/logs/U1/a.log")
        );
        assert_eq!(host_view_in(set, "U1", Path::new("/tmp/a.log")), PathBuf::from("/Users/me/.gtree/sim/devices/U1/data/tmp/a.log"));
        assert_eq!(host_view_in(set, "U1", Path::new("/Users/me/.gtree/sim/logs/a.log")), PathBuf::from("/Users/me/.gtree/sim/logs/a.log"));
        // 只认整段目录名
        assert_eq!(host_view_in(set, "U1", Path::new("/tmpx/a.log")), PathBuf::from("/tmpx/a.log"));
    }

    #[test]
    fn 解析统一日志() {
        let out = r#"{"timestamp":"2026-11-02 14:42:30.788373+0800","messageType":"Error","eventType":"logEvent","subsystem":"com.example.demo","category":"demo","processImagePath":"/x/Demo.app/Demo","eventMessage":"boom\nsecond line"}
{"timestamp":"2026-11-02 14:42:31.000000+0800","messageType":"Default","eventType":"activityCreateEvent","processImagePath":"/x/Demo.app/Demo","eventMessage":"act"}
not json
{"timestamp":"2026-11-02 14:42:32.5+0800","messageType":"Fault","eventType":"logEvent","subsystem":"","category":"","processImagePath":"/usr/libexec/runningboardd","eventMessage":"killed com.example.demo"}"#;
        let e = parse_ndjson(out);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].line("Demo"), "14:42:30.788 E [com.example.demo:demo] boom ⏎ second line");
        assert_eq!(e[1].line("Demo"), "14:42:32.5 F runningboardd: killed com.example.demo");
        assert!(e[0].is_error() && e[1].is_error());
    }

    #[test]
    fn 过滤和截断() {
        let lines = ["a", "Fatal error: x", "b", "DEMO 1", "demo 2", "warning: y"];
        let (got, more) = last_matching(lines.iter().copied(), None, false, 2);
        assert_eq!((got, more), (vec!["demo 2", "warning: y"], 4));
        let (got, more) = last_matching(lines.iter().copied(), Some("Demo"), false, 10);
        assert_eq!((got, more), (vec!["DEMO 1", "demo 2"], 0));
        let (got, _) = last_matching(lines.iter().copied(), None, true, 10);
        assert_eq!(got, vec!["Fatal error: x", "warning: y"]);
        assert!(!looks_like_error("defaults saved"));
        assert!(looks_like_error("Thread 1: Fatal error: Index out of range"));
        assert_eq!(one_line("abcdef", 3), "abc…");
    }

    #[test]
    fn 过滤条件转义并带上bundle() {
        let p = predicate("My\"App", "com.x.y", true, false);
        assert!(p.contains("process == \"My\\\"App\""), "{p}");
        assert!(p.contains("eventMessage CONTAINS \"com.x.y\""));
        assert!(p.contains("AND (messageType == \"error\" OR messageType == \"fault\")"));
        assert!(!p.contains(" IN "));
        assert!(predicate("A", "b", false, true).starts_with("(process == \"A\") OR"), "{}", predicate("A", "b", false, true));
        assert!(predicate("A", "b", false, false).starts_with("(process == \"A\" AND ((senderImagePath"));
    }

    #[test]
    fn 读文件尾部丢掉被切断的第一行() {
        let d = std::env::temp_dir().join(format!("gtree-applog-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.log");
        std::fs::write(&f, "line one\nline two\nline three\n").unwrap();
        let (l, more) = read_tail(&f, 1 << 20).unwrap();
        assert_eq!((l.len(), more), (3, false));
        let (l, more) = read_tail(&f, 15).unwrap();
        assert_eq!((l, more), (vec!["line three".to_string()], true));
        let _ = std::fs::remove_dir_all(&d);
    }
}
