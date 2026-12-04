//! 「gtree 命令」:让系统自带的终端里也能敲 `gtree <路径>`。
//!
//! 默认就装:curl 安装脚本装完 .app 跑一次 `gtree install-cli --auto`;从浏览器下载、拖进应用程序的,
//! 正式版**第一次启动**时自动装一次(`auto_install`)。设置 → 通用、⌘⇧P 里可以手动装 / 卸。
//! 自动装只做一次(`~/.gtree/settings.json` 的 `cli_auto_installed`):用户手动卸了就不再装回去。
//!
//! 命令本身是固定入口 `~/.gtree/bin/gtree`(Claude Code 的 hook / MCP 也用它,见 `claude_integration`)。
//! 这里只负责让它出现在 PATH 上,两种做法按顺序试:
//! 1. 在**用户终端的 PATH 里已有、且可写**的目录建软链指过去(`/opt/homebrew/bin`、`/usr/local/bin`、
//!    `~/.local/bin`、`~/bin`,按这个顺序)—— 所有 shell 立刻可用。不可写**不 sudo**;那里已经有一个不是我们的
//!    `gtree` 也不覆盖。「在不在 PATH 里」要按用户登录 shell 的 PATH 判:从 Finder / Dock 起的 App 拿到的
//!    是 launchd 的精简 PATH(没有 /opt/homebrew/bin),所以起一次 `$SHELL -lc env`(带超时)读出来。
//! 2. 都不行才在登录 shell 的配置末尾加一行带标记的 PATH(zsh `~/.zprofile`;bash 按 bash 自己的读取顺序找
//!    已有的 `~/.bash_profile` / `~/.bash_login` / `~/.profile`,都没有才建 `~/.bash_profile` —— 凭空建一个
//!    `.bash_profile` 会让 bash 不再读用户原有的 `~/.profile`;fish 写 `~/.config/fish/conf.d/gtree.fish`),
//!    新开的终端生效。卸载时只删带标记的那行,别的一个字不动。
//!
//! 卸载把**所有**候选位置都清一遍:各候选目录里**指向入口**的软链(别人的同名文件不碰)、各配置文件里带标记的行
//! (fish 那个文件删空了就整个删掉)。
//!
//! 入口不存在(从没跑过正式版)时按当前可执行文件补一个;已经有的不改 —— 改它的内容会让 hook 那边变「需要更新」。
//! 测试开关:`GTREE_CLI_BIN_DIR` 把候选目录换成这一个(并当它在 PATH 里),别在真机器上往系统目录里写;
//! `GTREE_CLI_AUTO_TEST=1` 让调试版也走首次启动的自动安装(配临时 HOME)。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

/// 写进 shell 配置那一行末尾的标记:认「这行是 gtree 加的」只看它。
pub const MARK: &str = "# added by gtree: gtree command";

/// `~/.gtree/settings.json` 里记「自动装过 / 用户自己动过」的键:有它就不再自动装。
const AUTO_KEY: &str = "cli_auto_installed";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Method {
    /// `<目录>/gtree` → 入口
    Symlink(PathBuf),
    /// 在这个 shell 配置文件里加了一行
    Profile(PathBuf),
}

pub struct Env {
    pub home: PathBuf,
    /// 软链的候选目录,按优先级。卸载、查状态时全看一遍
    pub link_dirs: Vec<PathBuf>,
    /// 用户终端里的 PATH;None = 装的时候再去登录 shell 里取
    pub path: Option<Vec<PathBuf>>,
    /// 用户的登录 shell(`$SHELL`),决定写哪个配置文件
    pub shell: String,
}

impl Env {
    pub fn current() -> Option<Env> {
        let home = PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty())?);
        let shell = std::env::var("SHELL").unwrap_or_default();
        let (link_dirs, path) = match std::env::var_os("GTREE_CLI_BIN_DIR").filter(|d| !d.is_empty()) {
            Some(d) => (vec![PathBuf::from(&d)], Some(vec![PathBuf::from(d)])),
            None => (default_link_dirs(&home), None),
        };
        Some(Env { home, link_dirs, path, shell })
    }
    pub fn launcher(&self) -> PathBuf {
        self.home.join(".gtree").join("bin").join("gtree")
    }
    fn prefs_path(&self) -> PathBuf {
        crate::prefs::path_in(&self.home)
    }
    fn fish_conf(&self) -> PathBuf {
        self.home.join(".config/fish/conf.d/gtree.fish")
    }
    /// 可能写过的配置文件(卸载、查状态时都看一遍)
    fn profiles(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = [".zprofile", ".bash_profile", ".bash_login", ".profile"].iter().map(|n| self.home.join(n)).collect();
        v.push(self.fish_conf());
        v
    }
    /// 按登录 shell 选要写的那个
    fn profile_for_shell(&self) -> PathBuf {
        let name = Path::new(&self.shell).file_name().and_then(|n| n.to_str()).unwrap_or("");
        match name {
            // bash 登录时只读 .bash_profile / .bash_login / .profile 里**第一个存在的**
            "bash" => [".bash_profile", ".bash_login", ".profile"]
                .iter()
                .map(|n| self.home.join(n))
                .find(|p| p.exists())
                .unwrap_or_else(|| self.home.join(".bash_profile")),
            "fish" => self.fish_conf(),
            "zsh" | "" => self.home.join(".zprofile"),
            _ => self.home.join(".profile"),
        }
    }
    fn profile_line_for(&self, p: &Path) -> String {
        if p == self.fish_conf() {
            format!("set -gx PATH $HOME/.gtree/bin $PATH {MARK}")
        } else {
            format!("export PATH=\"$HOME/.gtree/bin:$PATH\" {MARK}")
        }
    }
}

/// 软链的候选目录(优先级从高到低)。
fn default_link_dirs(home: &Path) -> Vec<PathBuf> {
    vec![PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin"), home.join(".local/bin"), home.join("bin")]
}

/// 用户在终端里拿到的 PATH:起一次登录 shell 读 `env`(3 秒超时)。取不到就用本进程的 PATH + `/etc/paths`。
fn login_path(shell: &str) -> Vec<PathBuf> {
    use std::io::Read;
    let shell = if shell.is_empty() { "/bin/zsh" } else { shell };
    let from_shell = (|| {
        let mut child = std::process::Command::new(shell)
            .args(["-l", "-c", "/usr/bin/env"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(30)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    tracing::info!("gtree command: login shell timed out reading PATH");
                    return None;
                }
            }
        }
        let mut out = String::new();
        child.stdout.take()?.read_to_string(&mut out).ok()?;
        out.lines().find_map(|l| l.strip_prefix("PATH=")).map(split_path)
    })();
    from_shell.unwrap_or_else(|| {
        let mut v = split_path(&std::env::var("PATH").unwrap_or_default());
        v.extend(std::fs::read_to_string("/etc/paths").unwrap_or_default().lines().map(|l| PathBuf::from(l.trim())));
        v
    })
}

fn split_path(s: &str) -> Vec<PathBuf> {
    s.split(':').filter(|p| !p.is_empty()).map(|p| PathBuf::from(p.trim_end_matches('/'))).collect()
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || std::fs::canonicalize(a).ok().is_some_and(|ca| std::fs::canonicalize(b).ok().is_some_and(|cb| ca == cb))
}

/// `dir/gtree` 是指向入口的软链。
fn is_our_link(env: &Env, dir: &Path) -> bool {
    std::fs::read_link(dir.join("gtree")).is_ok_and(|t| t == env.launcher())
}

/// 能建软链的候选目录:在 PATH 里、是目录、`gtree` 这个名字空着(坏掉的软链也算占着 —— 不是我们的就不动)。
/// 可不可写不在这里判,建的时候失败了就换下一个。
pub fn link_candidates(env: &Env, path: &[PathBuf]) -> Vec<PathBuf> {
    env.link_dirs
        .iter()
        .filter(|d| path.iter().any(|p| same_dir(p, d)))
        .filter(|d| d.is_dir() && std::fs::symlink_metadata(d.join("gtree")).is_err())
        .cloned()
        .collect()
}

/// 现在装着没有、怎么装的。
pub fn status(env: &Env) -> Option<Method> {
    if let Some(d) = env.link_dirs.iter().find(|d| is_our_link(env, d)) {
        return Some(Method::Symlink(d.join("gtree")));
    }
    env.profiles()
        .into_iter()
        .find(|p| std::fs::read_to_string(p).is_ok_and(|s| has_mark(&s)))
        .map(Method::Profile)
}

fn has_mark(s: &str) -> bool {
    s.lines().any(|l| l.contains(MARK))
}

/// 末尾加一行;已经有带标记的行就返回 None(不重复加)。原文末尾没换行时先补一个。
fn with_line(content: &str, line: &str) -> Option<String> {
    if has_mark(content) {
        return None;
    }
    let mut s = content.to_string();
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    s.push_str(line);
    s.push('\n');
    Some(s)
}

/// 删掉带标记的行,其余原样(包括末尾有没有换行);没有标记行返回 None。
fn without_line(content: &str) -> Option<String> {
    if !has_mark(content) {
        return None;
    }
    let mut out = String::with_capacity(content.len());
    for seg in content.split_inclusive('\n') {
        if !seg.contains(MARK) {
            out.push_str(seg);
        }
    }
    Some(out)
}

/// 装上。已经装着就原样返回。`exe`:入口不存在时让它指向谁。
pub fn install(env: &Env, exe: &str) -> std::io::Result<Method> {
    if !env.launcher().exists() {
        let cenv = crate::claude_integration::Env { home: env.home.clone(), exe: exe.to_string() };
        crate::claude_integration::write_launcher(&cenv, exe)?;
    }
    if let Some(m) = status(env) {
        return Ok(m);
    }
    // 1. 软链
    let path = env.path.clone().unwrap_or_else(|| login_path(&env.shell));
    for dir in link_candidates(env, &path) {
        let link = dir.join("gtree");
        #[cfg(unix)]
        match std::os::unix::fs::symlink(env.launcher(), &link) {
            Ok(()) => return Ok(Method::Symlink(link)),
            Err(e) => tracing::info!(dir = %dir.display(), error = %e, "gtree command: symlink failed, trying next"),
        }
    }
    // 2. shell 配置末尾加一行
    let p = env.profile_for_shell();
    let s = std::fs::read_to_string(&p).unwrap_or_default();
    if let Some(new) = with_line(&s, &env.profile_line_for(&p)) {
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&p, new)?;
    }
    Ok(Method::Profile(p))
}

/// 卸掉:各候选目录里指向入口的软链、各配置文件里带标记的行。别的不碰。
pub fn uninstall(env: &Env) -> std::io::Result<()> {
    let mut first_err = None;
    for d in &env.link_dirs {
        if is_our_link(env, d) {
            if let Err(e) = std::fs::remove_file(d.join("gtree")) {
                first_err.get_or_insert(e);
            }
        }
    }
    for p in env.profiles() {
        let Ok(s) = std::fs::read_to_string(&p) else { continue };
        let Some(out) = without_line(&s) else { continue };
        // fish 那个文件是我们建的,删空了就整个删掉
        let r = if p == env.fish_conf() && out.trim().is_empty() { std::fs::remove_file(&p) } else { std::fs::write(&p, out) };
        if let Err(e) = r {
            first_err.get_or_insert(e);
        }
    }
    first_err.map_or(Ok(()), Err)
}

// ── 默认安装

/// 用户 / 自动安装动过之后记下,之后不再自动装(手动卸了就别装回去)。
pub fn mark_handled(env: &Env) {
    crate::prefs::set_at(&env.prefs_path(), AUTO_KEY, serde_json::Value::Bool(true));
}

fn handled(env: &Env) -> bool {
    crate::prefs::get_at(&env.prefs_path(), AUTO_KEY).is_some_and(|v| v.as_bool() == Some(true))
}

/// 自动安装(安装脚本、首次启动)。只做一次:
/// - 记过「动过了」→ None(什么都不做);
/// - 已经装着(以前手动装的)→ 记下、None(不用再提示);
/// - 装上了 → 记下、`Some(Ok(方式))`;失败 → `Some(Err)`,不记,下次启动再试。
pub fn auto_install(env: &Env, exe: &str) -> Option<std::io::Result<Method>> {
    if handled(env) {
        return None;
    }
    if status(env).is_some() {
        mark_handled(env);
        return None;
    }
    let r = install(env, exe);
    if r.is_ok() {
        mark_handled(env);
    }
    Some(r)
}

/// 首次启动要不要自动装:只有正式版(`com.dobbylab.gtree`)、不在 macOS 转移路径下、不是调试 / 截图实例。
/// 会起 plutil,放后台调。`GTREE_CLI_AUTO_TEST=1` 强制要(调试版实测用,配临时 HOME + `GTREE_CLI_BIN_DIR`)。
pub fn auto_allowed() -> bool {
    if std::env::var("GTREE_CLI_AUTO_TEST").is_ok_and(|v| v == "1") {
        return true;
    }
    if crate::background::enabled() {
        return false;
    }
    crate::updater::release_bundle().is_some_and(|b| !crate::updater::is_translocated(&b))
}

// ── 给界面用的缓存(命令面板每帧都要问「装了没有」,别每帧碰磁盘)

static CACHED: AtomicU8 = AtomicU8::new(0);

/// 上次读到的状态:None = 还没读过。
pub fn cached_installed() -> Option<bool> {
    match CACHED.load(Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// 重读一次(放后台跑也行,很快)。
pub fn refresh() -> Option<Method> {
    let m = Env::current().and_then(|e| status(&e));
    CACHED.store(if m.is_some() { 2 } else { 1 }, Ordering::Relaxed);
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn tmp(name: &str) -> Tmp {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let d = std::env::temp_dir().join(format!("gtree-cli-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d.canonicalize().unwrap())
    }
    /// home + 若干候选目录(都建出来);PATH 默认等于全部候选
    fn mk(d: &Path, shell: &str, dirs: &[&str]) -> Env {
        let home = d.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let link_dirs: Vec<PathBuf> = dirs.iter().map(|n| d.join(n)).collect();
        for l in &link_dirs {
            std::fs::create_dir_all(l).unwrap();
        }
        Env { home, path: Some(link_dirs.clone()), link_dirs, shell: shell.into() }
    }

    #[test]
    fn 软链可写时用软链_卸载删干净() {
        let t = tmp("link");
        let env = mk(&t.0, "/bin/zsh", &["bin"]);
        let m = install(&env, "/Applications/gtree.app/Contents/MacOS/gtree").unwrap();
        assert_eq!(m, Method::Symlink(t.0.join("bin/gtree")));
        assert!(env.launcher().exists(), "入口补上了");
        assert_eq!(status(&env), Some(m.clone()));
        assert_eq!(install(&env, "/x").unwrap(), m, "再装一次原样返回");
        uninstall(&env).unwrap();
        assert_eq!(status(&env), None);
        assert!(std::fs::symlink_metadata(t.0.join("bin/gtree")).is_err());
    }

    #[test]
    fn 候选目录_按优先级_只选在_path_里且名字空着的() {
        let t = tmp("pick");
        let mut env = mk(&t.0, "/bin/zsh", &["brew", "local", "dotlocal", "missing"]);
        std::fs::remove_dir(t.0.join("missing")).unwrap();
        // brew 不在 PATH 里(GUI 进程常见)、local 里的 gtree 是别人的
        env.path = Some(vec![t.0.join("local"), t.0.join("dotlocal"), t.0.join("missing")]);
        std::fs::write(t.0.join("local/gtree"), "someone else").unwrap();
        assert_eq!(link_candidates(&env, env.path.as_ref().unwrap()), vec![t.0.join("dotlocal")]);
        assert_eq!(install(&env, "/x").unwrap(), Method::Symlink(t.0.join("dotlocal/gtree")));
        // 坏掉的软链(不是我们的)也算占着
        std::os::unix::fs::symlink("/nonexistent", t.0.join("brew/gtree")).unwrap();
        env.path = Some(env.link_dirs.clone());
        assert!(!link_candidates(&env, env.path.as_ref().unwrap()).contains(&t.0.join("brew")));
        uninstall(&env).unwrap();
        assert!(std::fs::symlink_metadata(t.0.join("dotlocal/gtree")).is_err());
        assert_eq!(std::fs::read_to_string(t.0.join("local/gtree")).unwrap(), "someone else", "别人的不删");
        assert_eq!(std::fs::read_link(t.0.join("brew/gtree")).unwrap(), PathBuf::from("/nonexistent"), "别人的坏链接也不删");
    }

    #[test]
    fn 不可写目录跳到下一个() {
        use std::os::unix::fs::PermissionsExt;
        let t = tmp("ro");
        let env = mk(&t.0, "/bin/zsh", &["ro", "rw"]);
        std::fs::set_permissions(t.0.join("ro"), std::fs::Permissions::from_mode(0o555)).unwrap();
        let m = install(&env, "/x").unwrap();
        std::fs::set_permissions(t.0.join("ro"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(m, Method::Symlink(t.0.join("rw/gtree")));
    }

    #[test]
    fn 卸载只删指向自己的软链_各候选目录都清() {
        let t = tmp("unlink");
        let env = mk(&t.0, "/bin/zsh", &["a", "b", "c"]);
        std::os::unix::fs::symlink(env.launcher(), t.0.join("a/gtree")).unwrap();
        std::os::unix::fs::symlink(env.launcher(), t.0.join("b/gtree")).unwrap();
        std::os::unix::fs::symlink("/usr/bin/true", t.0.join("c/gtree")).unwrap();
        uninstall(&env).unwrap();
        assert!(std::fs::symlink_metadata(t.0.join("a/gtree")).is_err());
        assert!(std::fs::symlink_metadata(t.0.join("b/gtree")).is_err());
        assert_eq!(std::fs::read_link(t.0.join("c/gtree")).unwrap(), PathBuf::from("/usr/bin/true"));
    }

    #[test]
    fn 配置行增删幂等() {
        let line = format!("export PATH=\"$HOME/.gtree/bin:$PATH\" {MARK}");
        // 末尾没换行
        let a = with_line("export FOO=1", &line).unwrap();
        assert_eq!(a, format!("export FOO=1\n{line}\n"));
        assert_eq!(with_line(&a, &line), None, "不重复加");
        assert_eq!(without_line(&a).unwrap(), "export FOO=1\n");
        // 空文件
        assert_eq!(with_line("", &line).unwrap(), format!("{line}\n"));
        // 标记行夹在中间、原文末尾没换行:其余原样
        let mid = format!("a\n{line}\nb");
        assert_eq!(without_line(&mid).unwrap(), "a\nb");
        assert_eq!(without_line("a\nb\n"), None);
    }

    #[test]
    fn 目录都不行时写配置_只删自己那行() {
        let t = tmp("profile");
        let env = mk(&t.0, "/bin/zsh", &[]);
        let zp = env.home.join(".zprofile");
        std::fs::write(&zp, "export FOO=1\neval \"$(brew shellenv)\"").unwrap();
        let m = install(&env, "/x/gtree").unwrap();
        assert_eq!(m, Method::Profile(zp.clone()));
        let s = std::fs::read_to_string(&zp).unwrap();
        assert!(s.starts_with("export FOO=1\neval \"$(brew shellenv)\"\nexport PATH=\"$HOME/.gtree/bin:$PATH\""));
        install(&env, "/x/gtree").unwrap();
        assert_eq!(std::fs::read_to_string(&zp).unwrap().matches(MARK).count(), 1);
        uninstall(&env).unwrap();
        assert_eq!(std::fs::read_to_string(&zp).unwrap(), "export FOO=1\neval \"$(brew shellenv)\"\n");
        assert_eq!(status(&env), None);
    }

    #[test]
    fn bash_写已有的那个配置_fish_写_conf_d() {
        let t = tmp("shells");
        // bash:只有 .profile 时写 .profile(别新建 .bash_profile 把它盖掉)
        let env1 = mk(&t.0.join("1"), "/bin/bash", &[]);
        std::fs::write(env1.home.join(".profile"), "x=1\n").unwrap();
        assert_eq!(install(&env1, "/x").unwrap(), Method::Profile(env1.home.join(".profile")));
        assert!(!env1.home.join(".bash_profile").exists());
        uninstall(&env1).unwrap();
        assert_eq!(std::fs::read_to_string(env1.home.join(".profile")).unwrap(), "x=1\n");
        // bash:什么都没有 → .bash_profile
        let env2 = mk(&t.0.join("2"), "/usr/local/bin/bash", &[]);
        assert_eq!(install(&env2, "/x").unwrap(), Method::Profile(env2.home.join(".bash_profile")));
        // fish:conf.d 里单独一个文件,卸载删空了就删文件
        let env3 = mk(&t.0.join("3"), "/opt/homebrew/bin/fish", &[]);
        let f = env3.home.join(".config/fish/conf.d/gtree.fish");
        assert_eq!(install(&env3, "/x").unwrap(), Method::Profile(f.clone()));
        assert!(std::fs::read_to_string(&f).unwrap().starts_with("set -gx PATH $HOME/.gtree/bin $PATH"));
        uninstall(&env3).unwrap();
        assert!(!f.exists());
    }

    #[test]
    fn 名字被占时写配置_不覆盖() {
        let t = tmp("taken");
        let env = mk(&t.0, "/bin/bash", &["bin"]);
        std::fs::write(t.0.join("bin/gtree"), "someone else").unwrap();
        assert_eq!(install(&env, "/x/gtree").unwrap(), Method::Profile(env.home.join(".bash_profile")));
        uninstall(&env).unwrap();
        assert_eq!(std::fs::read_to_string(t.0.join("bin/gtree")).unwrap(), "someone else");
    }

    #[test]
    fn 已有入口不改() {
        let t = tmp("keep");
        let env = mk(&t.0, "zsh", &["bin"]);
        std::fs::create_dir_all(env.launcher().parent().unwrap()).unwrap();
        std::fs::write(env.launcher(), "original").unwrap();
        install(&env, "/other").unwrap();
        assert_eq!(std::fs::read_to_string(env.launcher()).unwrap(), "original");
    }

    #[test]
    fn 自动安装只做一次_手动卸了不装回去() {
        let t = tmp("auto");
        let env = mk(&t.0, "/bin/zsh", &["bin"]);
        assert_eq!(auto_install(&env, "/x").unwrap().unwrap(), Method::Symlink(t.0.join("bin/gtree")));
        uninstall(&env).unwrap();
        assert!(auto_install(&env, "/x").is_none(), "记过了,不再装");
        assert_eq!(status(&env), None);

        // 以前手动装过的:记下,不再提示
        let t2 = tmp("auto2");
        let env2 = mk(&t2.0, "/bin/zsh", &["bin"]);
        install(&env2, "/x").unwrap();
        assert!(auto_install(&env2, "/x").is_none());
        uninstall(&env2).unwrap();
        assert!(auto_install(&env2, "/x").is_none());
    }
}
