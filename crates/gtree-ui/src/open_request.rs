//! 「像 `code` 一样在终端里打开」:`gtree <路径>[:行[:列]]`,以及 Finder「打开方式」/ `open -a gtree <路径>`、
//! 内嵌终端里 ⌘ 点 `path:line:col`。三条路最后都变成一组 [`OpenRequest`],交给界面里同一个入口
//! (`app::dispatch_open` → `RootView::open_requests`)。
//!
//! ## 单实例通道
//! 正式界面启动后在 `~/.gtree/gui.sock`(Unix socket)上收请求;Dev 版 / `cargo run` 用 `~/.gtree/gui-dev.sock`,
//! 两者互不抢。调试 / 截图实例(`background::enabled()`:dev.sh、`--snapshot`、任何 `GTREE_DEBUG_*`)**不听** ——
//! 和 `gui.pid` 那个坑一样,临时实例占了通道、一退出,正开着的界面就收不到了;要在调试实例上验收就显式设
//! `GTREE_LISTEN=1`。socket 文件还在但连不上(上次崩了没删)就删掉重建;连得上说明别的实例在听,这个就不听。
//! Unix socket 路径上限 104 字节(含 NUL):HOME 很深、`~/.gtree/gui.sock` 超了时两头都改用
//! `/tmp/gtree-<uid>/<HOME 的短哈希>-gui.sock`(目录 0700、必须归当前用户),见 [`socket_for`]。
//!
//! 协议:客户端连上写一行 JSON(`{"v":1,"open":[{"path":"/abs","line":20,"col":5}]}`),界面回一行 `ok`。
//! 路径在客户端就按它的工作目录解析成绝对路径,界面不关心调用方在哪。
//!
//! 内嵌终端里设 `GTREE_SOCK=<这个实例在听的 socket>`:在哪个窗口的终端里敲 `gtree`,就开在哪个实例里
//! (哪怕 PATH 里的 `gtree` 是正式版、这个窗口是 Dev 版)。

use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// 一个要打开的东西。`line` / `col` 从 1 数(和编译器、`code -g` 一样)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenRequest {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub col: Option<u32>,
}

#[derive(Serialize, Deserialize)]
struct Wire {
    v: u32,
    open: Vec<OpenRequest>,
}

/// 内嵌终端里告诉 `gtree` 命令「开在我这个实例里」的环境变量。
pub use gtree_net::gui_rpc::SOCK_ENV;

// ── 解析参数 ─────────────────────────────────────────────────────────────

/// `src/main.rs:20:5` → (`src/main.rs`, 20, 5)。末尾不是 `:数字` 的原样返回。
/// 行号是 0 的不认(当成文件名的一部分)。
pub fn split_position(s: &str) -> (&str, Option<u32>, Option<u32>) {
    fn tail(s: &str) -> Option<(&str, u32)> {
        let (head, n) = s.rsplit_once(':')?;
        let n: u32 = n.parse().ok().filter(|n| *n > 0)?;
        (!head.is_empty()).then_some((head, n))
    }
    match tail(s) {
        Some((head, b)) => match tail(head) {
            Some((path, a)) => (path, Some(a), Some(b)),
            None => (head, Some(b), None),
        },
        None => (s, None, None),
    }
}

/// 只按字面去掉 `.` / `..`(不跟符号链接):不存在的路径也能给出干净的绝对路径(报错时好看)。
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// 一个命令行参数 → 要打开的东西。相对路径按 `cwd` 解析;`~/` 开头的按 `home`(一般 shell 已经展开过)。
/// 文件名本身带 `:数字`(真有这个文件)时优先当文件名,不拆行号。
pub fn parse_target(arg: &str, cwd: &Path, home: Option<&Path>) -> OpenRequest {
    let abs = |s: &str| -> PathBuf {
        let p = match (s.strip_prefix("~/"), home) {
            (Some(rest), Some(h)) => h.join(rest),
            _ if s == "~" && home.is_some() => home.unwrap_or(cwd).to_path_buf(),
            _ => PathBuf::from(s),
        };
        normalize(&if p.is_absolute() { p } else { cwd.join(p) })
    };
    let whole = abs(arg);
    if whole.exists() {
        return OpenRequest { path: whole, line: None, col: None };
    }
    let (path, line, col) = split_position(arg);
    OpenRequest { path: abs(path), line, col }
}

/// `gtree` 后面的参数 → 要打开的东西。`-g` / `--goto` 是 `code -g` 的兼容写法(位置总是认的,写不写都行)。
/// 别的 `-` 开头的参数不认,返回 Err(那个参数)。
pub fn parse_args(args: &[String], cwd: &Path, home: Option<&Path>) -> Result<Vec<OpenRequest>, String> {
    let mut out = Vec::new();
    let mut only_paths = false;
    for a in args {
        match a.as_str() {
            "--" if !only_paths => only_paths = true,
            "-g" | "--goto" if !only_paths => {}
            s if !only_paths && s.starts_with('-') && s.len() > 1 => return Err(s.to_string()),
            s => out.push(parse_target(s, cwd, home)),
        }
    }
    Ok(out)
}

/// 这一串参数是不是「打开路径」(而不是启动界面的 `--repo` 这类开关、也不是子命令)。
/// 第一个参数是 `-g` / `--goto` / `--`,或者不以 `-` 开头。
pub fn is_open_invocation(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some("-g" | "--goto" | "--") => true,
        Some(a) => !a.starts_with('-'),
        None => false,
    }
}

/// Finder / `open -a` / 终端 OSC-8 送来的 `file:///…`(百分号编码,可带 `#L10-L20` / `#L10:5` / `:10:5`)
/// → 要打开的东西。别的网址不认。
pub fn from_url(url: &str) -> Option<OpenRequest> {
    let rest = url.strip_prefix("file://")?;
    // `file://localhost/x` 也是合法写法
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    // 先拆掉 `#fragment` 和 `?query`(文件名里真正的 `#` / `?` 在 URL 里是 `%23` / `%3F`)
    let (before_frag, frag) = match rest.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (rest, None),
    };
    let raw_path = before_frag.split_once('?').map_or(before_frag, |(p, _)| p);
    let bytes = raw_path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let path = String::from_utf8(out).ok()?;
    // 文件夹的网址带尾斜杠
    let path = if path.len() > 1 { path.trim_end_matches('/').to_string() } else { path };
    if !path.starts_with('/') {
        return None;
    }
    let (mut line, mut col) = frag.map(parse_url_fragment).unwrap_or((None, None));
    let final_path = if line.is_none() && !Path::new(&path).exists() {
        let (p, l, c) = split_position(&path);
        if l.is_some() {
            line = l;
            col = c;
            PathBuf::from(p)
        } else {
            PathBuf::from(path)
        }
    } else {
        PathBuf::from(path)
    };
    Some(OpenRequest { path: final_path, line, col })
}

/// 解析 `file://` URL 的行号片段:`L123` / `L123-L145` / `L123:5` / `L123C5` / `123` / `123:5`。
/// 行号从 1 起,0 或非法格式忽略。
fn parse_url_fragment(frag: &str) -> (Option<u32>, Option<u32>) {
    let s = frag.trim();
    let s = s.strip_prefix('L').or_else(|| s.strip_prefix('l')).unwrap_or(s);
    // 区间只取起始行(`L10-L20` / `10-20`)
    let s = s.split_once('-').map_or(s, |(a, _)| a);
    let (line_s, col_s) = if let Some((a, b)) = s.split_once(':') {
        (a, Some(b))
    } else if let Some((a, b)) = s.split_once('C').or_else(|| s.split_once('c')) {
        (a, Some(b))
    } else {
        (s, None)
    };
    let Some(line) = line_s.parse::<u32>().ok().filter(|n| *n > 0) else {
        return (None, None);
    };
    let col = col_s.and_then(|c| c.parse::<u32>().ok()).filter(|n| *n > 0);
    (Some(line), col)
}

// ── 线上格式 ─────────────────────────────────────────────────────────────

pub fn encode(reqs: &[OpenRequest]) -> String {
    serde_json::to_string(&Wire { v: 1, open: reqs.to_vec() }).unwrap_or_default()
}

pub fn decode(line: &str) -> Option<Vec<OpenRequest>> {
    serde_json::from_str::<Wire>(line.trim()).ok().map(|w| w.open)
}

// ── socket ───────────────────────────────────────────────────────────────

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// 这个可执行文件该用哪个 socket:正式版 `gui.sock`,其余(Dev 版、`cargo run`)`gui-dev.sock`。
pub fn own_socket() -> Option<PathBuf> {
    static RELEASE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let release = *RELEASE.get_or_init(|| crate::updater::release_bundle().is_some());
    Some(socket_in(&home()?, release))
}

pub fn socket_in(home: &Path, release: bool) -> PathBuf {
    socket_for(home, release, current_uid(), Path::new(SHORT_SOCK_BASE))
}

// socket 路径规则和 MCP 那头共用一份(见 gtree_net::gui_rpc)
pub use gtree_net::gui_rpc::{current_uid, socket_for, SHORT_SOCK_BASE};
#[cfg(test)]
use gtree_net::gui_rpc::SOCK_PATH_MAX;

/// 退到短路径时那个目录:没有就建成 0700;已有的必须是当前用户的真目录(不是符号链接),否则不用
/// (别人抢先建了同名目录,就不往里放 socket、也不往里连)。平常的 `~/.gtree` 照旧只管建。
#[cfg(unix)]
fn prepare_sock_dir(sock: &Path, create: bool) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let Some(dir) = sock.parent() else { return false };
    let short = !dir.ends_with(".gtree");
    if !short {
        if create {
            let _ = std::fs::create_dir_all(dir);
        }
        return true;
    }
    if create && std::fs::symlink_metadata(dir).is_err() {
        let _ = std::fs::create_dir(dir);
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    match std::fs::symlink_metadata(dir) {
        Ok(m) => m.is_dir() && m.uid() == current_uid() && m.mode() & 0o077 == 0,
        Err(_) => false,
    }
}

/// 把请求交给在 `sock` 上听的界面;它回了 `ok` 才算送到。
#[cfg(unix)]
pub fn send(sock: &Path, reqs: &[OpenRequest]) -> std::io::Result<()> {
    use std::os::unix::net::UnixStream;
    let mut s = UnixStream::connect(sock)?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    s.write_all(encode(reqs).as_bytes())?;
    s.write_all(b"\n")?;
    let mut reply = String::new();
    BufReader::new(&s).read_line(&mut reply)?;
    if reply.trim() == "ok" {
        Ok(())
    } else {
        Err(std::io::Error::other(format!("unexpected reply: {}", reply.trim())))
    }
}

#[cfg(not(unix))]
pub fn send(_sock: &Path, _reqs: &[OpenRequest]) -> std::io::Result<()> {
    Err(std::io::Error::other("unsupported"))
}

/// 这次启动要不要在通道上听:调试 / 截图实例默认不听(`GTREE_LISTEN=1` 强制听,`0` 强制不听)。
pub fn should_listen() -> bool {
    match std::env::var("GTREE_LISTEN").ok().as_deref().map(str::trim) {
        Some("1" | "true") => true,
        Some("0" | "false") => false,
        _ => !crate::background::enabled(),
    }
}

static LISTENING: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 这个实例正在听的 socket(内嵌终端里设成 `GTREE_SOCK`)。没在听是 None。
pub fn listening() -> Option<&'static Path> {
    LISTENING.get().map(PathBuf::as_path)
}

/// 界面这边:在自己的 socket 上收请求,收到的交给 `tx`(主线程那头逐个处理)。
/// 不该听 / 别的实例已经在听 / 建不了,都只记日志,不影响启动。
#[cfg(unix)]
pub fn serve(tx: async_channel::Sender<Vec<OpenRequest>>, rpc_tx: async_channel::Sender<crate::views::gui_rpc::RpcMsg>) {
    use std::os::unix::net::{UnixListener, UnixStream};
    // socket 和批准结果都在 ~/.gtree 下:目录只许自己进(老版本建成了 0755 的也改过来)
    gtree_net::gui_rpc::ensure_gtree_home();
    if !should_listen() {
        return;
    }
    let Some(path) = own_socket() else { return };
    if !prepare_sock_dir(&path, true) {
        tracing::warn!(sock = %path.display(), "open channel: socket dir not usable (owner / mode), skip");
        return;
    }
    if path.exists() {
        if UnixStream::connect(&path).is_ok() {
            tracing::info!(sock = %path.display(), "open channel: another instance is listening, skip");
            return;
        }
        // 上次没删干净(崩了 / 被杀了)
        let _ = std::fs::remove_file(&path);
    }
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(sock = %path.display(), error = %e, "open channel: bind failed");
            return;
        }
    };
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    let _ = LISTENING.set(path.clone());
    tracing::info!(sock = %path.display(), "open channel: listening");
    std::thread::Builder::new()
        .name("gtree-open".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                // 一行有上限:连上来的进程不停地写、不换行,别让它把内存吃光
                let mut w = &stream;
                let line = match read_line_capped(&stream, gtree_net::gui_rpc::MAX_LINE) {
                    Ok(Some(l)) => l,
                    Ok(None) => {
                        tracing::warn!("open channel: request line too long, rejected");
                        let _ = w.write_all(b"bad request\n");
                        continue;
                    }
                    Err(_) => continue,
                };
                // v2:委派(开标签 / 发话 / 批准 / 列标签),要等界面执行完回结果(见 gtree_net::gui_rpc)
                if let Some(cmd) = gtree_net::gui_rpc::decode(&line) {
                    // 连上来的进程是哪个 agent 拉起的(内核给的对端进程号,对方改不了;沿父进程链找 claude / codex)。
                    // 跑一次 `ps`,在这个服务线程里做,别占界面主线程
                    // 要批准的命令和读屏(别的标签屏幕上可能有密钥、私人对话)要认;列标签、撤回不用跑 ps
                    let peer = if matches!(
                        cmd,
                        gtree_net::gui_rpc::Cmd::OpenTab { .. }
                            | gtree_net::gui_rpc::Cmd::SendInput { .. }
                            | gtree_net::gui_rpc::Cmd::Approve { .. }
                            | gtree_net::gui_rpc::Cmd::Interrupt { .. }
                            | gtree_net::gui_rpc::Cmd::ReadScreen { .. }
                    ) {
                        crate::views::gui_rpc::Peer::of(peer_pid(&stream))
                    } else {
                        crate::views::gui_rpc::Peer::default()
                    };
                    let (reply_tx, reply_rx) = std::sync::mpsc::channel();
                    let reply = if rpc_tx.send_blocking((cmd, peer, reply_tx)).is_ok() {
                        reply_rx.recv_timeout(Duration::from_secs(10)).ok()
                    } else {
                        None
                    };
                    let reply = reply.unwrap_or(gtree_net::gui_rpc::Reply::Failed { error: "gtree did not respond".into(), code: String::new() });
                    let _ = w.write_all(serde_json::to_string(&reply).unwrap_or_default().as_bytes());
                    let _ = w.write_all(b"\n");
                    continue;
                }
                match decode(&line) {
                    Some(reqs) => {
                        tracing::info!(n = reqs.len(), "open channel: request {}", line.trim());
                        let _ = tx.send_blocking(reqs);
                        let _ = w.write_all(b"ok\n");
                    }
                    None => {
                        let _ = w.write_all(b"bad request\n");
                    }
                }
            }
        })
        .ok();
}

/// 读一行,最多 `max` 字节(不含换行)。超了返回 `Ok(None)`,不再往下读。
fn read_line_capped(r: impl std::io::Read, max: usize) -> std::io::Result<Option<String>> {
    use std::io::Read as _;
    let mut line = String::new();
    BufReader::new(r.take(max as u64 + 1)).read_line(&mut line)?;
    let body = line.strip_suffix('\n').unwrap_or(&line);
    Ok((body.len() <= max).then(|| line.clone()))
}

/// Unix socket 对端的进程号(macOS:`LOCAL_PEERPID`)。
#[cfg(target_os = "macos")]
fn peer_pid(s: &std::os::unix::net::UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: 往一个 pid_t 大小的缓冲区里取一个整数选项
    let r = unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERPID, &mut pid as *mut _ as *mut libc::c_void, &mut len) };
    (r == 0 && pid > 0).then_some(pid as u32)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn peer_pid(_s: &std::os::unix::net::UnixStream) -> Option<u32> {
    None
}

#[cfg(not(unix))]
pub fn serve(_tx: async_channel::Sender<Vec<OpenRequest>>, _rpc_tx: async_channel::Sender<crate::views::gui_rpc::RpcMsg>) {}

/// 退出时删掉自己建的 socket 文件(别的实例的不碰:只有真在听的才记了 `LISTENING`)。
pub fn cleanup() {
    if let Some(p) = LISTENING.get() {
        let _ = std::fs::remove_file(p);
    }
}

// ── 命令行那一头 ─────────────────────────────────────────────────────────

/// `gtree <路径>…`:交给开着的界面;没开就把它拉起来再交。返回进程退出码。
pub fn run_cli(args: &[String]) -> i32 {
    let t = &crate::i18n::t().claude;
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let reqs = match parse_args(args, &cwd, home().as_deref()) {
        Ok(r) => r,
        Err(flag) => {
            eprintln!("{}", (t.open_bad_flag)(&flag));
            return 2;
        }
    };
    // 不存在的不送过去(界面那头没法替你说清楚是哪个)
    let missing: Vec<&OpenRequest> = reqs.iter().filter(|r| !r.path.exists()).collect();
    for r in &missing {
        eprintln!("{}", (t.open_missing)(&r.path.to_string_lossy()));
    }
    let reqs: Vec<OpenRequest> = reqs.iter().filter(|r| r.path.exists()).cloned().collect();
    if reqs.is_empty() {
        return 1;
    }
    let code = if missing.is_empty() { 0 } else { 1 };
    // 内嵌终端里:开在敲命令的这个实例
    if let Some(sock) = std::env::var_os(SOCK_ENV).map(PathBuf::from) {
        if send(&sock, &reqs).is_ok() {
            return code;
        }
    }
    let Some(sock) = own_socket() else {
        eprintln!("{}", t.open_failed);
        return 1;
    };
    // 短路径的目录要是别人的,就别往里连(那头的 socket 不是我们的界面)
    #[cfg(unix)]
    let sock_ok = prepare_sock_dir(&sock, false) || !sock.parent().is_some_and(|d| d.exists());
    #[cfg(not(unix))]
    let sock_ok = true;
    if !sock_ok {
        eprintln!("{}", t.open_failed);
        return 1;
    }
    if send(&sock, &reqs).is_ok() {
        return code;
    }
    // 没开:拉起来(正式版 / Dev 版的 .app 交给 LaunchServices,不挂在这个终端上;裸二进制另起一个脱离终端的进程)
    if let Err(e) = launch_gui() {
        eprintln!("{}: {e}", t.open_failed);
        return 1;
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
        if send(&sock, &reqs).is_ok() {
            return code;
        }
    }
    eprintln!("{}", t.open_timeout);
    1
}

/// 起一个界面进程,和当前终端脱钩(关掉终端不会带走它)。
fn launch_gui() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    // `…/X.app/Contents/MacOS/gtree` → 交给 `open`,和双击一样
    if let Some(bundle) = exe.parent().and_then(Path::parent).and_then(Path::parent).filter(|b| b.extension().is_some_and(|e| e == "app")) {
        let st = std::process::Command::new("/usr/bin/open").arg("-a").arg(bundle).status()?;
        return if st.success() { Ok(()) } else { Err(std::io::Error::other(format!("open exited with {st}"))) };
    }
    let mut cmd = std::process::Command::new(exe);
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 请求行有上限() {
        let ok = format!("{}\n", "a".repeat(10));
        assert_eq!(read_line_capped(ok.as_bytes(), 10).unwrap().as_deref(), Some(ok.as_str()));
        assert_eq!(read_line_capped("a".repeat(11).as_bytes(), 10).unwrap(), None);
        // 超长的那行后面还有内容也不读进来
        let long = format!("{}\nnext\n", "a".repeat(50));
        assert_eq!(read_line_capped(long.as_bytes(), 10).unwrap(), None);
    }

    #[test]
    fn 位置后缀() {
        assert_eq!(split_position("src/main.rs:20:5"), ("src/main.rs", Some(20), Some(5)));
        assert_eq!(split_position("src/main.rs:20"), ("src/main.rs", Some(20), None));
        assert_eq!(split_position("src/main.rs"), ("src/main.rs", None, None));
        assert_eq!(split_position("a:b.rs:3"), ("a:b.rs", Some(3), None));
        assert_eq!(split_position("x.rs:0"), ("x.rs:0", None, None), "行号 0 不认");
        assert_eq!(split_position(":12"), (":12", None, None));
        assert_eq!(split_position("x.rs:abc"), ("x.rs:abc", None, None));
    }

    #[test]
    fn 相对路径按调用处解析() {
        let cwd = Path::new("/work/repo/sub");
        let home = Path::new("/Users/me");
        let r = parse_target("../src/main.rs:20:5", cwd, Some(home));
        assert_eq!(r, OpenRequest { path: "/work/repo/src/main.rs".into(), line: Some(20), col: Some(5) });
        assert_eq!(parse_target(".", cwd, Some(home)).path, PathBuf::from("/work/repo/sub"));
        assert_eq!(parse_target("/abs/x.rs:3", cwd, Some(home)), OpenRequest { path: "/abs/x.rs".into(), line: Some(3), col: None });
        assert_eq!(parse_target("~/a.txt", cwd, Some(home)).path, PathBuf::from("/Users/me/a.txt"));
    }

    #[test]
    fn 文件名本身带冒号数字时当文件名() {
        let dir = std::env::temp_dir().join(format!("gtree-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("log:12"), "x").unwrap();
        let r = parse_target("log:12", &dir, None);
        assert_eq!((r.path.file_name().unwrap().to_str().unwrap(), r.line), ("log:12", None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 参数() {
        let cwd = Path::new("/w");
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(is_open_invocation(&a(&["."])));
        assert!(is_open_invocation(&a(&["-g", "x:1"])));
        assert!(!is_open_invocation(&a(&["--repo", "."])));
        assert!(!is_open_invocation(&a(&[])));
        let r = parse_args(&a(&["-g", "a.rs:2", "b"]), cwd, None).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].line, Some(2));
        assert_eq!(parse_args(&a(&["--wat"]), cwd, None), Err("--wat".into()));
        assert_eq!(parse_args(&a(&["--", "-x"]), cwd, None).unwrap()[0].path, PathBuf::from("/w/-x"));
    }

    #[test]
    fn 往返() {
        let reqs = vec![
            OpenRequest { path: "/a b/中文.rs".into(), line: Some(20), col: Some(5) },
            OpenRequest { path: "/dir".into(), line: None, col: None },
        ];
        let line = encode(&reqs);
        assert!(!line.contains('\n'));
        assert_eq!(decode(&line), Some(reqs));
        assert_eq!(decode("garbage"), None);
        assert_eq!(decode(r#"{"v":1,"open":[{"path":"/x"}]}"#).unwrap()[0].line, None, "行列可省");
    }

    #[test]
    fn 网址() {
        assert_eq!(from_url("file:///Users/me/a%20b/%E4%B8%AD.rs").unwrap().path, PathBuf::from("/Users/me/a b/中.rs"));
        assert_eq!(from_url("file:///Users/me/dir/").unwrap().path, PathBuf::from("/Users/me/dir"));
        assert_eq!(from_url("file://localhost/x").unwrap().path, PathBuf::from("/x"));
        assert_eq!(
            from_url("file:///Users/me/a.rs#L10-L20").unwrap(),
            OpenRequest { path: PathBuf::from("/Users/me/a.rs"), line: Some(10), col: None }
        );
        assert_eq!(
            from_url("file:///Users/me/a.rs#L42:5").unwrap(),
            OpenRequest { path: PathBuf::from("/Users/me/a.rs"), line: Some(42), col: Some(5) }
        );
        assert_eq!(
            from_url("file:///Users/me/a.rs#L42C7").unwrap(),
            OpenRequest { path: PathBuf::from("/Users/me/a.rs"), line: Some(42), col: Some(7) }
        );
        assert_eq!(
            from_url("file:///Users/me/a.rs:18:3").unwrap(),
            OpenRequest { path: PathBuf::from("/Users/me/a.rs"), line: Some(18), col: Some(3) }
        );
        assert!(from_url("https://a.com").is_none());
    }

    #[test]
    fn socket_路径不超上限_两头一致() {
        let base = Path::new("/tmp");
        // 短 HOME:照旧放在 ~/.gtree 下
        let short = socket_for(Path::new("/Users/me"), true, 501, base);
        assert_eq!(short, PathBuf::from("/Users/me/.gtree/gui.sock"));
        assert_eq!(socket_for(Path::new("/Users/me"), false, 501, base), PathBuf::from("/Users/me/.gtree/gui-dev.sock"));
        // 长 HOME:退到 /tmp/gtree-<uid>/<哈希>-…
        let long_home = PathBuf::from(format!("/private/var/folders/{}/T/gth.XXXX", "x".repeat(120)));
        for release in [true, false] {
            let p = socket_for(&long_home, release, 501, base);
            assert!(p.as_os_str().len() <= SOCK_PATH_MAX, "{}", p.display());
            assert!(p.starts_with("/tmp/gtree-501"), "{}", p.display());
            // 服务端 / 客户端同一规则:同样的输入算出同一个路径
            assert_eq!(p, socket_for(&long_home, release, 501, base));
        }
        assert_ne!(socket_for(&long_home, true, 501, base), socket_for(&long_home, false, 501, base), "正式版 / Dev 版不抢");
        let other = PathBuf::from(format!("{}2", long_home.display()));
        assert_ne!(socket_for(&long_home, true, 501, base), socket_for(&other, true, 501, base), "不同 HOME 不撞");
        // 刚好到上限的不退
        let edge_len = SOCK_PATH_MAX - "/.gtree/gui-dev.sock".len();
        let edge = PathBuf::from(format!("/{}", "h".repeat(edge_len - 1)));
        let p = socket_for(&edge, false, 501, base);
        assert_eq!(p.as_os_str().len(), SOCK_PATH_MAX);
        assert!(p.starts_with(&edge));
    }

    #[cfg(unix)]
    #[test]
    fn 长路径_socket_真能_bind() {
        use std::os::unix::net::{UnixListener, UnixStream};
        let long_home = std::env::temp_dir().join(format!("gto-long-{}-{}", std::process::id(), "y".repeat(110)));
        let base = std::env::temp_dir().join(format!("gto-b-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let p = socket_for(&long_home, true, current_uid(), &base);
        assert!(p.as_os_str().len() <= SOCK_PATH_MAX);
        assert!(prepare_sock_dir(&p, true));
        let _l = UnixListener::bind(&p).unwrap();
        UnixStream::connect(socket_for(&long_home, true, current_uid(), &base)).unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn socket_收发() {
        use std::os::unix::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("gto-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("s.sock");
        let _ = std::fs::remove_file(&sock);
        let l = UnixListener::bind(&sock).unwrap();
        let h = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&s).read_line(&mut line).unwrap();
            (&s).write_all(b"ok\n").unwrap();
            decode(&line).unwrap()
        });
        let reqs = vec![OpenRequest { path: "/x/y.rs".into(), line: Some(1), col: None }];
        send(&sock, &reqs).unwrap();
        assert_eq!(h.join().unwrap(), reqs);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
