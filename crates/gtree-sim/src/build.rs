//! 编译、检查、安装 iOS App:找工程 → `xcodebuild` 编出模拟器版 → 找到 .app → 装进设备并启动。
//!
//! - [`build`]:在 worktree 里找 .xcworkspace / .xcodeproj(或调用方指定),选 scheme,编译,返回产出的 .app;
//!   编译失败时只留 `error:` 那几行和前后几行([`condense_log`]),完整日志写在 derived data 目录里。
//!   目的地用 `generic/platform=iOS Simulator`:gtree 的设备在自己的设备组里(见 `simctl`),xcodebuild 不认识它们。
//! - [`inspect_app`]:装之前认清楚是不是**模拟器版**:Info.plist 的 `CFBundleSupportedPlatforms` 要有 `iPhoneSimulator`,
//!   可执行文件 Mach-O 里的 `LC_BUILD_VERSION` 平台要是 7(iOS 模拟器),哪条不满足都不装(读不出来的那条不算)。
//!   真机版、.ipa、Mac 的 App 都给出明确的原因([`NotInstallable`]),别把 simctl 那句含糊的报错交给用户 / agent。
//! - [`install_and_launch`]:检查 + `simctl install` + 按 bundle id 启动。MCP 的 `sim_build` / `sim_install`
//!   和界面的拖放安装共用。
//!
//! 错误类型不带界面文字(这一层不懂多语言):调用方 `downcast_ref` 出 [`BuildError`] / [`NotInstallable`] 自己写话。

use crate::simctl;
use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 为什么这个包装不进模拟器。
#[derive(Debug, Clone, PartialEq)]
pub enum NotInstallable {
    /// .ipa:给真机 / 商店的安装包
    Ipa,
    /// .app,但编的是真机(iphoneos)
    DeviceBuild,
    /// 别的平台(Mac、Apple TV 模拟器……),带平台名
    OtherPlatform(String),
    /// 不是 .app
    NotAnApp,
}

impl std::fmt::Display for NotInstallable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ipa => write!(f, "this is an .ipa (device package); the simulator needs a simulator .app"),
            Self::DeviceBuild => write!(f, "this is a device build; the simulator can't install it"),
            Self::OtherPlatform(p) => write!(f, "this app is built for {p}, not the iOS simulator"),
            Self::NotAnApp => write!(f, "not an .app bundle"),
        }
    }
}

impl std::error::Error for NotInstallable {}

/// 编译这一步的失败原因。
#[derive(Debug, Clone)]
pub enum BuildError {
    /// 目录里(和下一层)找不到 .xcworkspace / .xcodeproj
    NoProject(PathBuf),
    /// 找到好几个,得指定
    ManyProjects(Vec<PathBuf>),
    /// 工程里一个 scheme 都没有(共享的 scheme 没提交时常见)
    NoScheme(PathBuf),
    /// 好几个 scheme,得指定
    ManySchemes(Vec<String>),
    /// 指定的 scheme 不存在
    UnknownScheme { scheme: String, schemes: Vec<String> },
    /// xcodebuild 失败:精简后的错误 + 完整日志的位置
    Failed { summary: String, log: PathBuf },
    /// 编译成功,但产物目录里没有 .app(scheme 编的是库 / 框架)
    NoApp(PathBuf),
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoProject(d) => write!(f, "no .xcworkspace / .xcodeproj under {}", d.display()),
            Self::ManyProjects(ps) => write!(f, "several projects found: {}", join_paths(ps)),
            Self::NoScheme(p) => write!(f, "no scheme in {}", p.display()),
            Self::ManySchemes(s) => write!(f, "several schemes: {}", s.join(", ")),
            Self::UnknownScheme { scheme, schemes } => write!(f, "no scheme {scheme:?} (have: {})", schemes.join(", ")),
            Self::Failed { summary, log } => write!(f, "build failed:\n{summary}\n(full log: {})", log.display()),
            Self::NoApp(d) => write!(f, "build succeeded but no .app in {}", d.display()),
        }
    }
}

impl std::error::Error for BuildError {}

fn join_paths(ps: &[PathBuf]) -> String {
    ps.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
}

/// 一个装得进模拟器的 App。
#[derive(Clone, Debug, PartialEq)]
pub struct AppInfo {
    pub path: PathBuf,
    pub bundle_id: String,
    /// 显示名(CFBundleDisplayName / CFBundleName / 文件名)
    pub name: String,
}

// ───────────────────────── 检查:是不是模拟器版 ─────────────────────────

/// Mach-O 的平台号(`LC_BUILD_VERSION.platform`)。
pub const PLATFORM_IOS: u32 = 2;
pub const PLATFORM_IOS_SIMULATOR: u32 = 7;

fn platform_name(p: u32) -> &'static str {
    match p {
        1 => "macOS",
        2 => "iOS (device)",
        3 => "tvOS",
        4 => "watchOS",
        6 => "Mac Catalyst",
        7 => "iOS Simulator",
        8 => "tvOS Simulator",
        9 => "watchOS Simulator",
        11 => "visionOS",
        12 => "visionOS Simulator",
        _ => "unknown platform",
    }
}

/// 认清这个包能不能装进 iOS 模拟器;能的话读出 bundle id 和名字。
pub fn inspect_app(path: &Path) -> Result<AppInfo> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if ext == "ipa" {
        return Err(NotInstallable::Ipa.into());
    }
    if ext != "app" || !path.is_dir() {
        return Err(NotInstallable::NotAnApp.into());
    }
    let plist = path.join("Info.plist");
    if !plist.is_file() {
        // Mac 的 App:Info.plist 在 Contents/ 里
        if path.join("Contents/Info.plist").is_file() {
            return Err(NotInstallable::OtherPlatform("macOS".into()).into());
        }
        return Err(NotInstallable::NotAnApp.into());
    }
    let bundle_id = plist_str(&plist, "CFBundleIdentifier").ok_or(NotInstallable::NotAnApp)?;
    // 先看可执行文件自己写的平台(最可靠);老的工具链只写 LC_VERSION_MIN_*、分不出真机和模拟器,再退回 Info.plist
    let platforms = plist_str(&plist, "CFBundleExecutable")
        .map(|exe| macho_platforms(&path.join(exe)))
        .unwrap_or_default();
    if let Some(reason) = verdict(&platforms, &plist_platforms(&plist)) {
        return Err(reason.into());
    }
    let name = plist_str(&plist, "CFBundleDisplayName")
        .or_else(|| plist_str(&plist, "CFBundleName"))
        .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    Ok(AppInfo { path: path.to_path_buf(), bundle_id, name })
}

/// 由 Mach-O 平台号和 Info.plist 的 `CFBundleSupportedPlatforms` 判断。`None` = 能装。
/// 两边都要说「iOS 模拟器」:Mach-O 有平台号却没有 7,或 Info.plist 列了平台却没有 iPhoneSimulator,都不装;
/// 读不出来的那边不算(老工具链只写 `LC_VERSION_MIN_*`,没有 `LC_BUILD_VERSION`)。
fn verdict(macho: &[u32], plist: &[String]) -> Option<NotInstallable> {
    let device = macho.contains(&PLATFORM_IOS) || plist.iter().any(|p| p == "iPhoneOS");
    let macho_bad = !macho.is_empty() && !macho.contains(&PLATFORM_IOS_SIMULATOR);
    let plist_bad = !plist.is_empty() && !plist.iter().any(|p| p == "iPhoneSimulator");
    if !macho_bad && !plist_bad {
        return None;
    }
    if device {
        return Some(NotInstallable::DeviceBuild);
    }
    let name = match macho.iter().find(|p| **p != PLATFORM_IOS_SIMULATOR) {
        Some(p) => platform_name(*p).to_string(),
        None => plist.join(", "),
    };
    Some(NotInstallable::OtherPlatform(name))
}

fn plist_str(plist: &Path, key: &str) -> Option<String> {
    let out = Command::new("plutil").args(["-extract", key, "raw", "-o", "-"]).arg(plist).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

fn plist_platforms(plist: &Path) -> Vec<String> {
    let Ok(out) = Command::new("plutil").args(["-extract", "CFBundleSupportedPlatforms", "json", "-o", "-"]).arg(plist).output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    serde_json::from_slice::<Vec<String>>(&out.stdout).unwrap_or_default()
}

/// 可执行文件里所有架构切片的 `LC_BUILD_VERSION` 平台号(通用二进制每个切片一个)。读不出来返回空。
pub fn macho_platforms(exe: &Path) -> Vec<u32> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(exe) else { return Vec::new() };
    let mut head = [0u8; 8];
    if f.read_exact(&mut head).is_err() {
        return Vec::new();
    }
    let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    let magic = be(&head[..4]);
    // 通用二进制:头是大端的,列出每个切片的偏移
    let slices: Vec<u64> = match magic {
        0xcafe_babe | 0xcafe_babf => {
            let n = be(&head[4..8]).min(32) as usize;
            let wide = magic == 0xcafe_babf;
            let entry = if wide { 32 } else { 20 };
            let mut tbl = vec![0u8; n * entry];
            if f.read_exact(&mut tbl).is_err() {
                return Vec::new();
            }
            tbl.chunks_exact(entry)
                .map(|e| {
                    if wide {
                        u64::from_be_bytes(e[8..16].try_into().unwrap_or_default())
                    } else {
                        be(&e[8..12]) as u64
                    }
                })
                .collect()
        }
        _ => vec![0],
    };
    let mut out = Vec::new();
    for off in slices {
        let mut hdr = [0u8; 32];
        if f.seek(SeekFrom::Start(off)).is_err() || f.read_exact(&mut hdr).is_err() {
            continue;
        }
        let le = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let header_len = match le(&hdr[..4]) {
            0xfeed_facf => 32,
            0xfeed_face => 28,
            _ => continue,
        };
        let (ncmds, size) = (le(&hdr[16..20]) as usize, (le(&hdr[20..24]) as usize).min(4 << 20));
        let mut cmds = vec![0u8; size];
        if f.seek(SeekFrom::Start(off + header_len)).is_err() || f.read_exact(&mut cmds).is_err() {
            continue;
        }
        out.extend(build_versions(&cmds, ncmds));
    }
    out.dedup();
    out
}

/// 在 load commands 里找 `LC_BUILD_VERSION`(0x32),取平台号。
fn build_versions(cmds: &[u8], ncmds: usize) -> Vec<u32> {
    const LC_BUILD_VERSION: u32 = 0x32;
    let le = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let mut out = Vec::new();
    let mut at = 0usize;
    for _ in 0..ncmds {
        if at + 12 > cmds.len() {
            break;
        }
        let (cmd, len) = (le(&cmds[at..]), le(&cmds[at + 4..]) as usize);
        if cmd == LC_BUILD_VERSION {
            out.push(le(&cmds[at + 8..]));
        }
        if len < 8 {
            break;
        }
        at += len;
    }
    out
}

// ───────────────────────── 安装 ─────────────────────────

/// 检查 → 装进设备 → 启动(已在跑就重启)。返回装好的 App。
pub fn install_and_launch(udid: &str, app: &Path) -> Result<AppInfo> {
    let info = inspect_app(app)?;
    install_checked(udid, &info)?;
    simctl::launch(udid, &info.bundle_id, &[]).with_context(|| format!("launch {}", info.bundle_id))?;
    Ok(info)
}

/// 检查 → 装进设备(不启动)。
pub fn install(udid: &str, app: &Path) -> Result<AppInfo> {
    let info = inspect_app(app)?;
    install_checked(udid, &info)?;
    Ok(info)
}

fn install_checked(udid: &str, info: &AppInfo) -> Result<()> {
    simctl::install(udid, &info.path.to_string_lossy()).with_context(|| format!("install {}", info.path.display()))
}

// ───────────────────────── 编译 ─────────────────────────

/// 工程容器:workspace 优先(CocoaPods 等要它才能编)。
#[derive(Clone, Debug, PartialEq)]
pub enum Container {
    Workspace(PathBuf),
    Project(PathBuf),
}

impl Container {
    pub fn path(&self) -> &Path {
        match self {
            Self::Workspace(p) | Self::Project(p) => p,
        }
    }
    fn args(&self) -> [&std::ffi::OsStr; 2] {
        match self {
            Self::Workspace(p) => ["-workspace".as_ref(), p.as_os_str()],
            Self::Project(p) => ["-project".as_ref(), p.as_os_str()],
        }
    }
    fn of(p: &Path) -> Option<Self> {
        match p.extension()?.to_str()? {
            "xcworkspace" => Some(Self::Workspace(p.to_path_buf())),
            "xcodeproj" => Some(Self::Project(p.to_path_buf())),
            _ => None,
        }
    }
}

/// 找工程:`explicit` 给了就用它(相对 `dir`);否则看 `dir` 和下一层子目录(`ios/` 这类),
/// 同一目录里有 workspace 就不要 project。找到多个时报错让调用方指定。
pub fn find_container(dir: &Path, explicit: Option<&str>) -> Result<Container> {
    if let Some(p) = explicit {
        let p = if Path::new(p).is_absolute() { PathBuf::from(p) } else { dir.join(p) };
        return Container::of(&p).filter(|_| p.exists()).ok_or_else(|| BuildError::NoProject(p).into());
    }
    let mut found = containers_in(dir);
    if found.is_empty() {
        let mut subs: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && Container::of(p).is_none())
            .filter(|p| {
                let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                !n.starts_with('.') && !matches!(n.as_str(), "Pods" | "node_modules" | "build" | "DerivedData" | "Carthage")
            })
            .collect();
        subs.sort();
        for s in subs {
            found.extend(containers_in(&s));
        }
    }
    match found.len() {
        0 => Err(BuildError::NoProject(dir.to_path_buf()).into()),
        1 => Ok(found.remove(0)),
        _ => Err(BuildError::ManyProjects(found.iter().map(|c| c.path().to_path_buf()).collect()).into()),
    }
}

/// 一个目录里的工程(不往下找):有 workspace 就只要 workspace。
fn containers_in(dir: &Path) -> Vec<Container> {
    let mut all: Vec<Container> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Container::of(&e.path())).collect();
    all.sort_by(|a, b| a.path().cmp(b.path()));
    if all.iter().any(|c| matches!(c, Container::Workspace(_))) {
        all.retain(|c| matches!(c, Container::Workspace(_)));
    }
    all
}

/// 工程里的 scheme(`xcodebuild -list -json`)。
pub fn schemes(c: &Container) -> Result<Vec<String>> {
    let out = Command::new("xcodebuild").arg("-list").arg("-json").args(c.args()).output().context("xcodebuild -list")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(anyhow!("xcodebuild -list: {}", condense_log(&err)));
    }
    // 输出前面偶尔有警告行,从第一个 `{` 开始解析
    let s = String::from_utf8_lossy(&out.stdout);
    let v: serde_json::Value = serde_json::from_str(&s[s.find('{').unwrap_or(0)..]).context("xcodebuild -list -json")?;
    let list = v.get("workspace").or_else(|| v.get("project")).and_then(|x| x.get("schemes")).and_then(|x| x.as_array());
    Ok(list.into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect())
}

/// 选 scheme:指定了就核对存在;只有一个(去掉 CocoaPods 的 `Pods-*`)就用它;有和工程同名的就用它;否则报错列出来。
pub fn pick_scheme(c: &Container, all: &[String], explicit: Option<&str>) -> Result<String> {
    if let Some(s) = explicit {
        return if all.iter().any(|x| x == s) {
            Ok(s.to_string())
        } else {
            Err(BuildError::UnknownScheme { scheme: s.into(), schemes: all.to_vec() }.into())
        };
    }
    let own: Vec<&String> = all.iter().filter(|s| !s.starts_with("Pods-")).collect();
    let stem = c.path().file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    match own.as_slice() {
        [] => Err(BuildError::NoScheme(c.path().to_path_buf()).into()),
        [one] => Ok((*one).clone()),
        many => many
            .iter()
            .find(|s| **s == &stem)
            .map(|s| (*s).clone())
            .ok_or_else(|| BuildError::ManySchemes(many.iter().map(|s| (*s).clone()).collect()).into()),
    }
}

/// 一次编译要什么。
#[derive(Clone, Debug)]
pub struct BuildRequest {
    pub container: Container,
    pub scheme: String,
    /// None = scheme 自己的(通常 Debug)
    pub configuration: Option<String>,
    pub derived_data: PathBuf,
}

/// 编译成功的结果。
#[derive(Clone, Debug)]
pub struct Built {
    pub app: PathBuf,
    pub secs: f32,
    pub log: PathBuf,
}

/// derived data 放哪:`~/Library/Caches/gtree/build/<worktree 名>-<路径的 hash>`(`GTREE_SIM_BUILD_DIR` 可改根目录)。
/// 每个 worktree 一份(增量编译快,互不覆盖)。不放进 worktree —— 那样每个仓库都要改 .gitignore;
/// 不放 Xcode 默认的 DerivedData —— 和用户自己在 Xcode 里的编译互不打架。
pub fn derived_data_dir(workdir: &Path) -> PathBuf {
    let root = std::env::var("GTREE_SIM_BUILD_DIR").map(PathBuf::from).unwrap_or_else(|_| {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
        PathBuf::from(home).join("Library/Caches/gtree/build")
    });
    let canon = workdir.canonicalize().unwrap_or_else(|_| workdir.to_path_buf());
    // FNV-1a:跨 Rust 版本稳定(DefaultHasher 不保证),升级 gtree 后还是同一个缓存目录
    let h = canon.to_string_lossy().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    let name: String = canon
        .file_name()
        .map(|n| n.to_string_lossy().chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect())
        .unwrap_or_default();
    root.join(format!("{name}-{:08x}", h as u32))
}

/// 跑 xcodebuild(会阻塞几十秒到几分钟,不设超时)。输出写进 derived data 里的 `gtree-build.log`;失败时返回精简过的错误。
///
/// 只编本机的架构(`ARCHS=arm64` / `x86_64`):通用目的地默认把 arm64 和 x86_64 都编一遍,时间翻倍。
/// 工程排除了本机架构(老的 `EXCLUDED_ARCHS`)时这样编不出来、而且报的不是代码错误 —— 失败日志里没有
/// 「文件:行:列: error:」这种编译错误时,去掉 ARCHS 再编一次。
pub fn build(req: &BuildRequest) -> Result<Built> {
    std::fs::create_dir_all(&req.derived_data)?;
    let log = req.derived_data.join("gtree-build.log");
    let t0 = std::time::Instant::now();
    let mut ok = run_xcodebuild(req, &log, Some(host_arch()))?;
    if !ok && !has_compile_error(&std::fs::read_to_string(&log).unwrap_or_default()) {
        tracing::info!("simulator build: failed without a compile error for the host arch only; retrying for all archs");
        ok = run_xcodebuild(req, &log, None)?;
    }
    if !ok {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        return Err(BuildError::Failed { summary: condense_log(&text), log }.into());
    }
    let products = req.derived_data.join("Build/Products");
    let app = find_app(&products, &req.scheme, req.configuration.as_deref()).ok_or(BuildError::NoApp(products))?;
    Ok(Built { app, secs: t0.elapsed().as_secs_f32(), log })
}

fn host_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" }
}

fn run_xcodebuild(req: &BuildRequest, log: &Path, arch: Option<&str>) -> Result<bool> {
    let file = std::fs::File::create(log)?;
    let mut cmd = Command::new("xcodebuild");
    cmd.args(req.container.args()).args(["-scheme", &req.scheme]);
    if let Some(c) = &req.configuration {
        cmd.args(["-configuration", c]);
    }
    // 具体设备当目的地(`id=…`)不行:gtree 的设备在自己的设备组里,xcodebuild 只认默认组
    cmd.args(["-sdk", "iphonesimulator", "-destination", "generic/platform=iOS Simulator"])
        .arg("-derivedDataPath")
        .arg(&req.derived_data)
        // 不建索引:编得快一点,agent 用不上
        .arg("COMPILER_INDEX_STORE_ENABLE=NO");
    if let Some(a) = arch {
        cmd.arg(format!("ARCHS={a}")).arg("ONLY_ACTIVE_ARCH=YES");
    }
    cmd.arg("build").stdin(Stdio::null()).stdout(file.try_clone()?).stderr(file);
    Ok(cmd.status().context("xcodebuild")?.success())
}

/// 日志里有没有编译器报的错(`/path/File.swift:3:5: error: …`)。
fn has_compile_error(log: &str) -> bool {
    log.lines().any(|l| {
        l.split_once(": error:").is_some_and(|(head, _)| {
            let mut parts = head.rsplitn(3, ':');
            let (col, line) = (parts.next(), parts.next());
            col.is_some_and(|c| c.trim().parse::<u32>().is_ok()) && line.is_some_and(|c| c.trim().parse::<u32>().is_ok())
        })
    })
}

/// 产物目录里的 .app:`<配置>-iphonesimulator/*.app`。和 scheme 同名的优先,否则取最新改过的。
pub fn find_app(products: &Path, scheme: &str, configuration: Option<&str>) -> Option<PathBuf> {
    let dirs = std::fs::read_dir(products).ok()?.flatten().map(|e| e.path()).filter(|p| {
        let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        n.ends_with("-iphonesimulator") && configuration.is_none_or(|c| n == format!("{c}-iphonesimulator"))
    });
    let mut apps: Vec<PathBuf> = dirs
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "app"))
        .collect();
    let mtime = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    apps.sort_by_key(|p| std::cmp::Reverse(mtime(p)));
    let named = format!("{scheme}.app");
    apps.iter().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == named)).cloned().or_else(|| apps.first().cloned())
}

/// 把 xcodebuild 几千行的输出压成 agent 读得过来的几十行:每条 `error:` 和它前 2 行、后 3 行,
/// 外加「下面这些命令失败了」那一段;同一条错误只留一次,每行最多 300 字,总共最多 60 行。
/// 一条 `error:` 都没有时取最后 30 行。
pub fn condense_log(log: &str) -> String {
    const BEFORE: usize = 2;
    const AFTER: usize = 3;
    const MAX_LINES: usize = 60;
    const MAX_COLS: usize = 300;
    let lines: Vec<&str> = log.lines().collect();
    let is_err = |l: &str| l.contains("error:") || l.contains("** BUILD FAILED **");
    let mut keep = vec![false; lines.len()];
    let mut seen = std::collections::HashSet::new();
    let mut any = false;
    for (i, l) in lines.iter().enumerate() {
        if is_err(l) && seen.insert(l.trim()) {
            any = true;
            for k in keep.iter_mut().take((i + AFTER + 1).min(lines.len())).skip(i.saturating_sub(BEFORE)) {
                *k = true;
            }
        }
    }
    // 「The following build commands failed:」到空行为止
    if let Some(s) = lines.iter().position(|l| l.contains("The following build commands failed")) {
        for (i, l) in lines.iter().enumerate().skip(s) {
            if i > s && l.trim().is_empty() {
                break;
            }
            keep[i] = true;
        }
    }
    let clip = |l: &str| -> String {
        if l.chars().count() > MAX_COLS {
            format!("{}…", l.chars().take(MAX_COLS).collect::<String>())
        } else {
            l.to_string()
        }
    };
    if !any {
        let tail: Vec<String> = lines.iter().rev().take(30).rev().map(|l| clip(l)).collect();
        return tail.join("\n");
    }
    let mut out = Vec::new();
    let mut last: Option<usize> = None;
    for (i, l) in lines.iter().enumerate() {
        if !keep[i] {
            continue;
        }
        if last.is_some_and(|j| i > j + 1) {
            out.push("…".to_string());
        }
        out.push(clip(l));
        last = Some(i);
        if out.len() >= MAX_LINES {
            out.push(format!("… ({} more lines)", keep.iter().skip(i + 1).filter(|k| **k).count()));
            break;
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 压缩日志只留错误和前后几行() {
        let mut log = String::new();
        for i in 0..500 {
            log.push_str(&format!("CompileSwift normal arm64 /x/File{i}.swift\n"));
        }
        log.push_str("/x/A.swift:3:5: error: cannot find 'foo' in scope\n    foo()\n    ^~~\n");
        for i in 0..200 {
            log.push_str(&format!("noise {i}\n"));
        }
        // Xcode 会把同一条错误再报一遍
        log.push_str("/x/A.swift:3:5: error: cannot find 'foo' in scope\n");
        log.push_str("The following build commands failed:\n\tCompileSwift normal arm64 /x/A.swift\n(1 failure)\n\n** BUILD FAILED **\n");
        let s = condense_log(&log);
        assert!(s.contains("cannot find 'foo'"));
        assert_eq!(s.matches("cannot find 'foo'").count(), 1);
        assert!(s.contains("The following build commands failed"));
        assert!(s.contains("BUILD FAILED"));
        assert!(s.lines().count() < 30, "{s}");
        assert!(!s.contains("File10.swift"));
    }

    #[test]
    fn 认得出代码错误() {
        assert!(has_compile_error("x\n/a/B.swift:3:5: error: cannot find 'foo' in scope\n"));
        assert!(!has_compile_error("error: unable to resolve product type\n** BUILD FAILED **\n"));
        assert!(!has_compile_error("CopySwiftLibs /a/B.app\n** BUILD FAILED **\n"));
    }

    #[test]
    fn 没有错误行就取最后几行() {
        let log: String = (0..100).map(|i| format!("line {i}\n")).collect();
        let s = condense_log(&log);
        assert!(s.ends_with("line 99") && !s.contains("line 50\n"));
    }

    #[test]
    fn 平台判断() {
        let sim = || vec!["iPhoneSimulator".to_string()];
        assert_eq!(verdict(&[PLATFORM_IOS_SIMULATOR], &sim()), None);
        assert_eq!(verdict(&[PLATFORM_IOS_SIMULATOR], &[]), None);
        assert_eq!(verdict(&[], &sim()), None);
        // 读不出来:交给 simctl
        assert_eq!(verdict(&[], &[]), None);
        // 任何一边说不是模拟器都不装
        assert_eq!(verdict(&[PLATFORM_IOS], &sim()), Some(NotInstallable::DeviceBuild));
        assert_eq!(verdict(&[PLATFORM_IOS_SIMULATOR], &["iPhoneOS".into()]), Some(NotInstallable::DeviceBuild));
        assert_eq!(verdict(&[], &["iPhoneOS".into()]), Some(NotInstallable::DeviceBuild));
        assert_eq!(verdict(&[1], &[]), Some(NotInstallable::OtherPlatform("macOS".into())));
        assert_eq!(verdict(&[], &["AppleTVSimulator".into()]), Some(NotInstallable::OtherPlatform("AppleTVSimulator".into())));
    }

    #[test]
    fn 缓存目录按_worktree_分_不在仓库里() {
        let a = derived_data_dir(Path::new("/w/app"));
        let b = derived_data_dir(Path::new("/w2/app"));
        assert_ne!(a, b);
        assert_eq!(a, derived_data_dir(Path::new("/w/app")));
        assert!(a.file_name().unwrap().to_string_lossy().starts_with("app-"));
        assert!(!a.starts_with("/w/app"));
    }

    #[test]
    fn 读_load_command_里的平台() {
        // 两条命令:LC_UUID(0x1b, 24 字节),LC_BUILD_VERSION(0x32, 24 字节, platform = 7)
        let mut cmds = Vec::new();
        cmds.extend(0x1bu32.to_le_bytes());
        cmds.extend(24u32.to_le_bytes());
        cmds.extend([0u8; 16]);
        cmds.extend(0x32u32.to_le_bytes());
        cmds.extend(24u32.to_le_bytes());
        cmds.extend(7u32.to_le_bytes());
        cmds.extend([0u8; 12]);
        assert_eq!(build_versions(&cmds, 2), vec![7]);
        // 截断的数据不越界
        assert!(build_versions(&cmds[..30], 2).is_empty());
    }

    #[test]
    fn 认安装包的类型() {
        let d = std::env::temp_dir().join(format!("gtree-sim-inspect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Mac.app/Contents")).unwrap();
        std::fs::write(d.join("Mac.app/Contents/Info.plist"), "<plist/>").unwrap();
        std::fs::write(d.join("x.ipa"), b"PK").unwrap();
        let reason = |p: &str| inspect_app(&d.join(p)).unwrap_err().downcast::<NotInstallable>().unwrap();
        assert_eq!(reason("x.ipa"), NotInstallable::Ipa);
        assert_eq!(reason("Mac.app"), NotInstallable::OtherPlatform("macOS".into()));
        assert_eq!(reason("nothing"), NotInstallable::NotAnApp);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn 找工程_同目录_workspace_优先_找不到往下一层() {
        let d = std::env::temp_dir().join(format!("gtree-sim-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("ios/App.xcodeproj")).unwrap();
        std::fs::create_dir_all(d.join("ios/App.xcworkspace")).unwrap();
        std::fs::create_dir_all(d.join("ios/Pods/Pods.xcodeproj")).unwrap();
        assert_eq!(find_container(&d, None).unwrap(), Container::Workspace(d.join("ios/App.xcworkspace")));
        std::fs::create_dir_all(d.join("other/B.xcodeproj")).unwrap();
        assert!(matches!(
            find_container(&d, None).unwrap_err().downcast::<BuildError>().unwrap(),
            BuildError::ManyProjects(v) if v.len() == 2
        ));
        assert_eq!(find_container(&d, Some("other/B.xcodeproj")).unwrap(), Container::Project(d.join("other/B.xcodeproj")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn 选_scheme() {
        let c = Container::Project("/x/App.xcodeproj".into());
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(pick_scheme(&c, &s(&["Pods-App", "App2"]), None).unwrap(), "App2");
        assert_eq!(pick_scheme(&c, &s(&["App", "AppTests"]), None).unwrap(), "App");
        assert!(pick_scheme(&c, &s(&["A", "B"]), None).is_err());
        assert!(pick_scheme(&c, &s(&["A"]), Some("Z")).is_err());
        assert_eq!(pick_scheme(&c, &s(&["A", "B"]), Some("B")).unwrap(), "B");
    }
}
