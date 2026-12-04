//! 后台下载 iOS 运行时:`xcodebuild -downloadPlatform iOS`(下载的是本机 Xcode 配套的最新 iOS 运行时,好几 GB)。
//!
//! 进度从它的输出里解析百分比(输出用 `\r` 原地刷新,按 `\r` / `\n` 切行);解析不了时 `percent` 为 None,
//! 界面显示「下载中」+ 已用时间。可以取消:子进程放进自己的进程组,取消时整组 SIGTERM,3 秒后还在就 SIGKILL。
//!
//! 测试 / 调试时用 `GTREE_SIM_DOWNLOAD_CMD` 把命令换成别的(交给 `/bin/sh -c`),**别真的跑下载**。

use anyhow::{Context, Result};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 下载到哪一步了。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// 0–100;输出里没有百分比时 None
    pub percent: Option<f32>,
    /// 输出的最后一行(失败时当原因)
    pub last_line: String,
    /// 结束了:Ok = 下载完成;Err = 失败的原因
    pub done: Option<std::result::Result<(), String>>,
    /// 是用户取消的
    pub cancelled: bool,
}

pub struct Download {
    pid: i32,
    state: Arc<Mutex<Progress>>,
    started: Instant,
}

/// 实际跑的命令(`GTREE_SIM_DOWNLOAD_CMD` 可以换掉)。
pub fn command() -> Command {
    match std::env::var("GTREE_SIM_DOWNLOAD_CMD") {
        Ok(c) if !c.trim().is_empty() => {
            let mut cmd = Command::new("/bin/sh");
            cmd.arg("-c").arg(c);
            cmd
        }
        _ => {
            let mut cmd = Command::new("xcodebuild");
            cmd.args(["-downloadPlatform", "iOS"]);
            cmd
        }
    }
}

/// 一行输出里的百分比(取最后一个「数字%」)。
pub fn parse_percent(line: &str) -> Option<f32> {
    let b = line.as_bytes();
    let mut found = None;
    for (i, &c) in b.iter().enumerate() {
        if c != b'%' {
            continue;
        }
        let mut j = i;
        while j > 0 && (b[j - 1].is_ascii_digit() || b[j - 1] == b'.') {
            j -= 1;
        }
        if j < i {
            if let Ok(v) = line[j..i].trim_start_matches('.').parse::<f32>() {
                if (0.0..=100.0).contains(&v) {
                    found = Some(v);
                }
            }
        }
    }
    found
}

fn feed(state: &Mutex<Progress>, chunk: &str) {
    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
    for line in chunk.split(['\r', '\n']) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(p) = parse_percent(line) {
            st.percent = Some(p);
        }
        st.last_line = line.chars().take(300).collect();
    }
}

/// 开始下载(马上返回,在后台跑)。
pub fn start() -> Result<Download> {
    let mut cmd = command();
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().context("start downloading the iOS runtime")?;
    let pid = child.id() as i32;
    tracing::info!(pid, "simulator: downloading the iOS runtime");
    let state = Arc::new(Mutex::new(Progress::default()));
    let mut readers = Vec::new();
    let pipes: Vec<Box<dyn Read + Send>> = [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    .collect();
    for mut pipe in pipes {
        let st = state.clone();
        readers.push(std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            // 一行可能被切在两次 read 之间:没遇到换行的尾巴留到下次
            let mut rest = String::new();
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                rest.push_str(&String::from_utf8_lossy(&buf[..n]));
                if let Some(cut) = rest.rfind(['\r', '\n']) {
                    feed(&st, &rest[..cut]);
                    rest.drain(..=cut);
                }
            }
            feed(&st, &rest);
        }));
    }
    let st = state.clone();
    std::thread::spawn(move || {
        let status = child.wait();
        for r in readers {
            let _ = r.join();
        }
        let mut s = st.lock().unwrap_or_else(|e| e.into_inner());
        s.done = Some(match status {
            Ok(code) if code.success() && !s.cancelled => Ok(()),
            _ if s.cancelled => Err("cancelled".into()),
            Ok(code) => Err(if s.last_line.is_empty() { format!("exit {code}") } else { s.last_line.clone() }),
            Err(e) => Err(e.to_string()),
        });
        tracing::info!(done = ?s.done, "simulator: iOS runtime download finished");
    });
    Ok(Download { pid, state, started: Instant::now() })
}

impl Download {
    pub fn progress(&self) -> Progress {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// 取消:整个进程组 SIGTERM,3 秒后还没结束就 SIGKILL。
    pub fn cancel(&self) {
        {
            let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if s.done.is_some() {
                return;
            }
            s.cancelled = true;
        }
        let pid = self.pid;
        kill_group(pid, false);
        let st = self.state.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            if st.lock().unwrap_or_else(|e| e.into_inner()).done.is_none() {
                kill_group(pid, true);
            }
        });
    }
}

fn kill_group(pid: i32, hard: bool) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-pid, if hard { libc::SIGKILL } else { libc::SIGTERM });
    }
    #[cfg(not(unix))]
    let _ = (pid, hard);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析百分比() {
        assert_eq!(parse_percent("Downloading iOS 18.4 Simulator (22E238): 45.2% (3.1 GB of 7.4 GB)"), Some(45.2));
        assert_eq!(parse_percent("100%"), Some(100.0));
        assert_eq!(parse_percent("Preparing…"), None);
        assert_eq!(parse_percent("a 5% b 7%"), Some(7.0));
        assert_eq!(parse_percent("%"), None);
    }

    fn wait(d: &Download) -> Progress {
        let t0 = Instant::now();
        loop {
            let p = d.progress();
            if p.done.is_some() || t0.elapsed() > Duration::from_secs(10) {
                return p;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    // 三个用例都改同一个环境变量,串行跑
    static ENV: Mutex<()> = Mutex::new(());

    #[test]
    fn 假下载_进度和完成() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("GTREE_SIM_DOWNLOAD_CMD", r"printf 'Downloading: 10.0%%\r'; sleep 0.1; printf 'Downloading: 55.5%%\r'; sleep 0.1; printf 'Done\n'");
        let d = start().unwrap();
        let p = wait(&d);
        std::env::remove_var("GTREE_SIM_DOWNLOAD_CMD");
        assert_eq!(p.done, Some(Ok(())));
        assert_eq!(p.percent, Some(55.5));
        assert_eq!(p.last_line, "Done");
    }

    #[test]
    fn 假下载_失败带最后一行() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("GTREE_SIM_DOWNLOAD_CMD", "echo 'error: no network' >&2; exit 3");
        let d = start().unwrap();
        let p = wait(&d);
        std::env::remove_var("GTREE_SIM_DOWNLOAD_CMD");
        assert_eq!(p.done, Some(Err("error: no network".into())));
    }

    #[test]
    fn 假下载_取消() {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("GTREE_SIM_DOWNLOAD_CMD", "printf '3%%\\n'; sleep 30");
        let d = start().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(d.progress().percent, Some(3.0));
        d.cancel();
        let p = wait(&d);
        std::env::remove_var("GTREE_SIM_DOWNLOAD_CMD");
        assert!(p.cancelled);
        assert_eq!(p.done, Some(Err("cancelled".into())));
        assert!(d.elapsed() < Duration::from_secs(5), "取消后应很快结束");
    }
}
