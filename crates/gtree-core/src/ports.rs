//! 本机正在监听的端口,以及开它的进程还有没有人管。
//!
//! 一次 `lsof`(列监听端口,几十毫秒)+ 一次 `ps`(进程表),在内存里走祖先链。都只看当前用户自己的进程,
//! 不需要任何额外权限。归到哪个项目 / worktree、是不是 gtree 某个终端开的,交给界面层按目录和终端进程号对。
//!
//! 「有没有人管」只看事实,不猜:
//! - 祖先里有 AI 进程(claude / codex)且它还活着 → 那个 AI 开的,它还在;
//! - 祖先链一路走到 launchd(1 号进程)都没碰到有终端的 shell / AI / gtree → 开它的终端或会话早就没了;
//! - 进程的目录在 AI 会话的临时目录里(`/tmp/claude-<uid>/<项目>/<会话 id>/…`)→ 记下会话 id,界面再看那个会话还在不在。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 一个监听地址。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listen {
    pub port: u16,
    /// 只有本机连得上(127.0.0.1 / ::1);否则同一网络里的别人也连得上
    pub local_only: bool,
}

/// 一个在监听端口的进程。
#[derive(Debug, Clone)]
pub struct PortProc {
    pub pid: u32,
    /// 可执行文件名(node / bun / Python …)
    pub name: String,
    /// 完整命令行
    pub command: String,
    pub cwd: Option<PathBuf>,
    /// 跑了多久(秒)
    pub age_secs: u64,
    /// 按端口号排好、去重(IPv4 / IPv6 各报一次的合成一个)
    pub listens: Vec<Listen>,
    /// 祖先进程号,从父进程往上,到 1 号之前为止
    pub ancestors: Vec<u32>,
    /// 祖先里还活着的 AI 进程(claude / codex)
    pub agent_pid: Option<u32>,
    /// 开它的终端 / 会话都没了:祖先链直通 launchd,中间没有带终端的进程
    pub unattended: bool,
    /// 目录在 AI 会话的临时目录里时,那个会话的 id
    pub scratch_session: Option<String>,
    /// 是某个 App 自己的端口(可执行文件在 `.app` 里,如微信、Chrome),和项目无关
    pub app_bundle: bool,
    /// 环境变量里的 `GTREE_TAB`:它是 gtree 哪个终端标签里(的 agent)开的。agent 用 `nohup … &` 起的服务
    /// 父进程链早就断到 launchd 了,但环境变量一路继承下来,标签对得上就知道是谁开的、那个标签还在不在
    pub env_tab: Option<String>,
    /// 环境变量里的 `CLAUDE_CODE_SESSION_ID`:哪个 Claude Code 会话开的
    pub env_session: Option<String>,
    /// 关掉它时实际要停的进程:往上找到这一组的根(`npm exec vite` 里的 npm、`bun run dev` 里的 bun),
    /// 只停监听的那个子进程的话,外面那层包装常常会再拉起来或留着
    pub stop_root: u32,
}

/// `ps` 一行
#[derive(Debug, Clone)]
struct Row {
    ppid: u32,
    pgid: u32,
    tty: bool,
    age: u64,
    command: String,
}

/// 扫一遍。拿不到(`lsof` 不在、平台不支持)就是空表。
pub fn scan() -> Vec<PortProc> {
    let Some(listening) = lsof_listening() else { return Vec::new() };
    let table = ps_table();
    let me = std::process::id();
    let mut out: Vec<PortProc> = listening
        .into_iter()
        .filter(|(pid, _)| *pid != me)
        .filter_map(|(pid, listens)| build(pid, listens, &table, &|p| exe_path(p)))
        .collect();
    out.sort_by_key(|p| p.listens.first().map(|l| l.port).unwrap_or(0));
    out
}

fn build(
    pid: u32,
    mut listens: Vec<Listen>,
    table: &HashMap<u32, Row>,
    exe: &dyn Fn(u32) -> Option<String>,
) -> Option<PortProc> {
    let row = table.get(&pid)?;
    listens.sort_by_key(|l| (l.port, !l.local_only));
    // 同一端口 v4 / v6 各一条:合成一条,有一条是对外的就算对外
    let mut merged: Vec<Listen> = Vec::new();
    for l in listens {
        match merged.last_mut() {
            Some(m) if m.port == l.port => m.local_only &= l.local_only,
            _ => merged.push(l),
        }
    }
    let exe_path = exe(pid).unwrap_or_default();
    let name = exe_path
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| first_word(&row.command));
    let ancestors = ancestors_of(pid, table);
    let agent_pid = ancestors.iter().copied().find(|p| exe(*p).is_some_and(|e| looks_like_agent(&e)));
    let held = |p: &u32| table.get(p).is_some_and(|r| r.tty) || exe(*p).is_some_and(|e| looks_like_holder(&e));
    // 自己带终端也算有人管(在某个终端标签里前台跑着)
    let unattended = !row.tty && agent_pid.is_none() && !ancestors.iter().any(held);
    let cwd = process_cwd(pid);
    let scratch_session = cwd.as_deref().and_then(scratch_session_of);
    let env = process_env(pid, &["GTREE_TAB", "CLAUDE_CODE_SESSION_ID"]);
    let mut env = env.into_iter();
    let (env_tab, env_session) = (env.next().flatten(), env.next().flatten());
    Some(PortProc {
        env_tab,
        env_session,
        pid,
        name,
        command: row.command.clone(),
        age_secs: row.age,
        listens: merged,
        stop_root: stop_root(pid, &ancestors, table),
        ancestors,
        agent_pid,
        unattended,
        scratch_session,
        app_bundle: is_installed_app(&exe_path),
        cwd,
    })
}

/// 装好的 App(微信、Chrome、Raycast…):可执行文件在 `/Applications`、`~/Applications`、`/System` 下的 `.app` 里。
/// 只看 `.app/` 不行 —— Homebrew 的 Python 也在 `Python.framework/…/Python.app` 里。
fn is_installed_app(exe: &str) -> bool {
    let home_apps = std::env::var("HOME").map(|h| format!("{h}/Applications/")).unwrap_or_default();
    exe.contains(".app/")
        && (exe.starts_with("/Applications/") || exe.starts_with("/System/") || (!home_apps.is_empty() && exe.starts_with(&home_apps)))
}

fn first_word(s: &str) -> String {
    let w = s.split_whitespace().next().unwrap_or(s);
    w.rsplit('/').next().unwrap_or(w).to_string()
}

fn ancestors_of(pid: u32, table: &HashMap<u32, Row>) -> Vec<u32> {
    let mut out = Vec::new();
    let mut cur = pid;
    for _ in 0..64 {
        let Some(r) = table.get(&cur) else { break };
        if r.ppid <= 1 || out.contains(&r.ppid) {
            break;
        }
        out.push(r.ppid);
        cur = r.ppid;
    }
    out
}

/// 往上走,父进程还是「同一组开发服务」的就继续:同一个进程组、没有终端、不是 shell / AI / gtree。
fn stop_root(pid: u32, ancestors: &[u32], table: &HashMap<u32, Row>) -> u32 {
    let Some(me) = table.get(&pid) else { return pid };
    let mut root = pid;
    for a in ancestors {
        let Some(r) = table.get(a) else { break };
        let word = first_word(&r.command);
        if r.pgid != me.pgid || r.tty || is_shell(&word) || looks_like_agent(&r.command) || looks_like_holder(&r.command) {
            break;
        }
        root = *a;
    }
    root
}

fn is_shell(word: &str) -> bool {
    let w = word.trim_start_matches('-');
    matches!(w, "sh" | "bash" | "zsh" | "fish" | "dash" | "login")
}

fn looks_like_agent(exe_or_cmd: &str) -> bool {
    let p = exe_or_cmd.to_ascii_lowercase();
    p.contains("/claude/versions/") || p.ends_with("/claude") || p.contains("codex")
}

/// 会替人「拿着」进程的程序:gtree 自己、终端 App。
fn looks_like_holder(exe_or_cmd: &str) -> bool {
    let p = exe_or_cmd.to_ascii_lowercase();
    ["gtree", "terminal.app", "iterm", "ghostty", "kitty", "wezterm", "alacritty", "warp", "zed", "visual studio code", "cursor"]
        .iter()
        .any(|k| p.contains(k))
}

/// `/private/tmp/claude-501/<项目>/<会话 id>/scratchpad/…` → 会话 id。
pub fn scratch_session_of(cwd: &Path) -> Option<String> {
    let parts: Vec<String> = cwd.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let i = parts.iter().position(|p| p.starts_with("claude-") && p[7..].chars().all(|c| c.is_ascii_digit()) && p.len() > 7)?;
    let sid = parts.get(i + 2)?;
    (sid.len() == 36 && sid.chars().filter(|c| *c == '-').count() == 4).then(|| sid.clone())
}

/// 停止的结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopResult {
    Stopped,
    /// 停了,但同一个目录下又有进程在听同一个端口(nodemon / pm2 之类又把它拉了起来)
    Restarted,
    /// 发了信号还在
    Failed,
    /// 扫描之后进程已经换了(退出了、进程号被别的程序拿到了):什么都没做
    Changed,
}

/// 界面点「停止」时调:先核对 `p.pid` 还是扫描时那个进程(命令行一样),再停 `p.stop_root` 整棵树,
/// 停完 3 秒内看同一目录有没有又听上同一个端口。慢(最多几秒),放后台线程。
pub fn stop_checked(p: &PortProc) -> StopResult {
    let table = ps_table();
    let same = table.get(&p.pid).is_some_and(|r| r.command == p.command)
        && (p.stop_root == p.pid || table.contains_key(&p.stop_root));
    if !same {
        return StopResult::Changed;
    }
    if !stop(p.stop_root, std::time::Duration::from_secs(3)) {
        return StopResult::Failed;
    }
    let ports: Vec<u16> = p.listens.iter().map(|l| l.port).collect();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let back = lsof_listening().unwrap_or_default().into_iter().any(|(pid, ls)| {
            ls.iter().any(|l| ports.contains(&l.port)) && process_cwd(pid).is_some_and(|c| Some(&c) == p.cwd.as_ref())
        });
        if back {
            return StopResult::Restarted;
        }
    }
    StopResult::Stopped
}

/// 停掉:先 SIGTERM,最多等 `grace`,还在就 SIGKILL。停的是 `stop_root` 和它下面的整棵树。
/// 返回是否都停了。只会停当前用户自己的进程(别人的 kill 也没权限)。
pub fn stop(root: u32, grace: std::time::Duration) -> bool {
    if root <= 1 || root == std::process::id() {
        return false;
    }
    let table = ps_table();
    let mut tree = vec![root];
    let mut i = 0;
    while i < tree.len() {
        let p = tree[i];
        tree.extend(table.iter().filter(|(_, r)| r.ppid == p).map(|(c, _)| *c));
        i += 1;
    }
    for p in &tree {
        unsafe { libc::kill(*p as i32, libc::SIGTERM) };
    }
    let deadline = std::time::Instant::now() + grace;
    while std::time::Instant::now() < deadline {
        if tree.iter().all(|p| !alive(*p)) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    for p in &tree {
        if alive(*p) {
            unsafe { libc::kill(*p as i32, libc::SIGKILL) };
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    tree.iter().all(|p| !alive(*p))
}

fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

/// pid → 监听地址。`lsof -F` 的输出:`p<pid>` 开一段,`n<地址:端口>` 一行一个。
fn lsof_listening() -> Option<Vec<(u32, Vec<Listen>)>> {
    let out = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"])
        .output()
        .or_else(|_| std::process::Command::new("lsof").args(["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"]).output())
        .ok()?;
    Some(parse_lsof(&String::from_utf8_lossy(&out.stdout)))
}

fn parse_lsof(s: &str) -> Vec<(u32, Vec<Listen>)> {
    let mut out: Vec<(u32, Vec<Listen>)> = Vec::new();
    for line in s.lines() {
        if let Some(p) = line.strip_prefix('p') {
            if let Ok(pid) = p.parse() {
                out.push((pid, Vec::new()));
            }
        } else if let Some(n) = line.strip_prefix('n') {
            let Some((host, port)) = n.rsplit_once(':') else { continue };
            let Ok(port) = port.parse::<u16>() else { continue };
            let host = host.trim_matches(|c| c == '[' || c == ']');
            let local_only = host == "127.0.0.1" || host == "::1" || host == "localhost" || host.starts_with("127.");
            if let Some((_, v)) = out.last_mut() {
                v.push(Listen { port, local_only });
            }
        }
    }
    out.retain(|(_, v)| !v.is_empty());
    out
}

fn ps_table() -> HashMap<u32, Row> {
    let Ok(out) = std::process::Command::new("ps").args(["-axo", "pid=,ppid=,pgid=,tty=,etime=,command="]).output() else {
        return HashMap::new();
    };
    parse_ps(&String::from_utf8_lossy(&out.stdout))
}

fn parse_ps(s: &str) -> HashMap<u32, Row> {
    s.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let ppid = it.next()?.parse().ok()?;
            let pgid = it.next()?.parse().ok()?;
            let tty = it.next()?;
            let age = parse_etime(it.next()?)?;
            let command = it.collect::<Vec<_>>().join(" ");
            Some((pid, Row { ppid, pgid, tty: tty != "??" && tty != "-", age, command }))
        })
        .collect()
}

/// `ps` 的 etime:`[[dd-]hh:]mm:ss`
fn parse_etime(s: &str) -> Option<u64> {
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, s),
    };
    let nums: Vec<u64> = rest.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let (h, m, sec) = match nums.as_slice() {
        [m, s] => (0, *m, *s),
        [h, m, s] => (*h, *m, *s),
        _ => return None,
    };
    Some(days * 86400 + h * 3600 + m * 60 + sec)
}

#[cfg(target_os = "macos")]
fn exe_path(pid: u32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

#[cfg(target_os = "linux")]
fn exe_path(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| p.to_string_lossy().into_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn exe_path(_pid: u32) -> Option<String> {
    None
}

/// 读进程环境变量里的这几个(按 `keys` 的顺序返回,没有的是 None)。只读得到当前用户自己的进程。
pub fn process_env(pid: u32, keys: &[&str]) -> Vec<Option<String>> {
    let raw = raw_env(pid).unwrap_or_default();
    keys.iter()
        .map(|k| {
            let pre = format!("{k}=");
            raw.iter().rev().find_map(|e| e.strip_prefix(&pre)).filter(|v| !v.is_empty()).map(str::to_string)
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn raw_env(pid: u32) -> Option<Vec<String>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
    let mut size: libc::size_t = 0;
    // SAFETY:先问大小,再按大小分配缓冲区
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) } != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size];
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } != 0 {
        return None;
    }
    buf.truncate(size);
    parse_procargs2(&buf)
}

#[cfg(target_os = "linux")]
fn raw_env(pid: u32) -> Option<Vec<String>> {
    let b = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    Some(b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn raw_env(_pid: u32) -> Option<Vec<String>> {
    None
}

/// `KERN_PROCARGS2` 的布局:argc(int)、可执行文件路径、若干 `\0` 填充、argc 个参数、环境变量(各以 `\0` 结尾,空串收尾)。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_procargs2(buf: &[u8]) -> Option<Vec<String>> {
    let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?).max(0) as usize;
    let mut i = 4;
    // 可执行文件路径
    while i < buf.len() && buf[i] != 0 {
        i += 1;
    }
    while i < buf.len() && buf[i] == 0 {
        i += 1;
    }
    let mut strs = buf[i..].split(|c| *c == 0);
    for _ in 0..argc {
        strs.next()?;
    }
    Some(strs.take_while(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect())
}

/// 进程的当前目录。macOS 用 `proc_pidinfo`,Linux 读 `/proc/<pid>/cwd`。
fn process_cwd(pid: u32) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
        // SAFETY:缓冲区按结构体大小清零分配,内核最多写这么多
        let n = unsafe {
            libc::proc_pidinfo(pid as libc::c_int, libc::PROC_PIDVNODEPATHINFO, 0, &mut info as *mut _ as *mut libc::c_void, size)
        };
        if n != size {
            return None;
        }
        let raw = &info.pvi_cdir.vip_path;
        let bytes: &[u8] = unsafe { std::slice::from_raw_parts(raw.as_ptr() as *const u8, 32 * 32) };
        let len = bytes.iter().position(|&b| b == 0)?;
        (len > 1).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&bytes[..len])))
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(ppid: u32, pgid: u32, tty: bool, command: &str) -> Row {
        Row { ppid, pgid, tty, age: 60, command: command.into() }
    }

    #[test]
    fn lsof_merges_v4_v6_and_marks_public() {
        let got = parse_lsof("p10\nf3\nn127.0.0.1:5173\nf4\nn[::1]:5173\np11\nf5\nn*:8080\np12\n");
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].1, vec![Listen { port: 5173, local_only: true }, Listen { port: 5173, local_only: true }]);
        assert!(!got[1].1[0].local_only);
    }

    #[test]
    fn installed_apps_only() {
        assert!(is_installed_app("/Applications/WeChat.app/Contents/MacOS/WeChat"));
        assert!(!is_installed_app("/opt/homebrew/Cellar/python@3.13/3.13.1/Frameworks/Python.framework/Versions/3.13/Resources/Python.app/Contents/MacOS/Python"));
        assert!(!is_installed_app("/Users/a/.nvm/versions/node/v22/bin/node"));
    }

    #[test]
    fn etime_formats() {
        assert_eq!(parse_etime("01:05"), Some(65));
        assert_eq!(parse_etime("02:00:01"), Some(7201));
        assert_eq!(parse_etime("08-21:39:44"), Some(8 * 86400 + 21 * 3600 + 39 * 60 + 44));
        assert_eq!(parse_etime("x"), None);
    }

    #[test]
    fn scratch_session_from_path() {
        let p = Path::new("/private/tmp/claude-501/-Users-a-proj/3ecec8a7-8cc2-490a-8679-abfe6ddf7549/scratchpad/demo/app");
        assert_eq!(scratch_session_of(p).as_deref(), Some("3ecec8a7-8cc2-490a-8679-abfe6ddf7549"));
        assert_eq!(scratch_session_of(Path::new("/Users/a/proj")), None);
    }

    #[test]
    fn orphan_vs_held_and_stop_root() {
        // 实测形状:bun run dev(父进程 launchd)→ vite 监听;另一个在终端标签里前台跑的 vite
        let t: HashMap<u32, Row> = [
            (1931, row(1, 1887, false, "bun run dev --mode staging")),
            (1935, row(1931, 1887, false, "node /p/node_modules/.bin/vite")),
            (500, row(1, 500, false, "/Applications/gtree.app/Contents/MacOS/gtree")),
            (501, row(500, 501, true, "-zsh")),
            (502, row(501, 502, true, "npm run dev")),
            (503, row(502, 502, true, "node vite")),
        ]
        .into_iter()
        .collect();
        let exe = |p: u32| t.get(&p).map(|r| r.command.clone());
        let orphan = build(1935, vec![Listen { port: 5173, local_only: true }], &t, &exe).unwrap();
        assert!(orphan.unattended);
        assert_eq!(orphan.stop_root, 1931, "停整组,连外面的 bun 一起");
        let held = build(503, vec![Listen { port: 5174, local_only: true }], &t, &exe).unwrap();
        assert!(!held.unattended);
        assert_eq!(held.stop_root, 503, "带终端的 npm 是用户自己开的那层,不往上停");
        assert_eq!(held.ancestors, vec![502, 501, 500]);
    }

    #[test]
    fn procargs2_layout() {
        let mut b = 2i32.to_ne_bytes().to_vec();
        b.extend_from_slice(b"/usr/bin/bun\0\0\0\0bun\0run dev\0GTREE_TAB=1-2\0A=b\0\0junk\0");
        assert_eq!(parse_procargs2(&b), Some(vec!["GTREE_TAB=1-2".to_string(), "A=b".to_string()]));
    }

    #[test]
    fn reads_own_env() {
        // 读的是内核里启动时那份环境(set_var 改不到),拿一定有的 PATH 核对
        let got = process_env(std::process::id(), &["PATH", "GTREE_NO_SUCH"]);
        assert!(got[0].is_some());
        assert_eq!(got[1], None);
    }

    #[test]
    fn agent_ancestor_counts_as_held() {
        let t: HashMap<u32, Row> = [
            (700, row(1, 700, false, "/Users/a/.local/share/claude/versions/2.1.325 --resume x")),
            (701, row(700, 701, false, "/bin/zsh -c npm run dev")),
            (702, row(701, 701, false, "node vite")),
        ]
        .into_iter()
        .collect();
        let exe = |p: u32| t.get(&p).map(|r| r.command.split_whitespace().next().unwrap().to_string());
        let p = build(702, vec![Listen { port: 4321, local_only: true }], &t, &exe).unwrap();
        assert_eq!(p.agent_pid, Some(700));
        assert!(!p.unattended);
        assert_eq!(p.stop_root, 702, "shell 那层是 AI 的工具调用,不往上停");
    }
}

#[cfg(test)]
mod real_process {
    /// 真起一个「外面一层 sh、里面 python 在听」的服务,扫得到、停得掉整组
    #[test]
    fn scan_and_stop_whole_group() {
        let port = 47000 + (std::process::id() % 1000) as u16;
        let mut child = std::process::Command::new("sh")
            .args(["-c", &format!("python3 -m http.server {port} --bind 127.0.0.1 >/dev/null 2>&1; echo done")])
            .spawn()
            .unwrap();
        let wrapper = child.id();
        let mut found = None;
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            found = super::scan().into_iter().find(|p| p.listens.iter().any(|l| l.port == port));
            if found.is_some() {
                break;
            }
        }
        let p = found.expect("扫得到自己起的服务");
        assert!(p.listens[0].local_only);
        assert_eq!(p.ancestors.first(), Some(&wrapper));
        // 这一次的 python 是测试进程的孙子:sh 是 shell,stop_root 停在 python 自己
        assert_eq!(p.stop_root, p.pid);
        assert_eq!(super::stop_checked(&p), super::StopResult::Stopped);
        // 核对失败的情况:进程已经没了 → 什么都不做
        assert_eq!(super::stop_checked(&p), super::StopResult::Changed);
        let _ = child.wait();
    }
}
