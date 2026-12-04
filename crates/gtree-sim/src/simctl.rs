//! 包一层 `xcrun simctl`:建 / 开 / 关 / 删设备,装 App、启动 App、打开链接。
//! 纯命令行调用,各平台都能编译(没有 xcrun 时返回错误)。
//!
//! **gtree 的设备都在 gtree 自己的设备组里**([`set_dir`],`simctl --set <目录>`),不在 Xcode 默认的设备组:
//! Simulator.app 只盯默认组,开着时会给那里每台启动的设备弹一个窗口;放进自己的组它就看不见了。
//! 代价是 Xcode 的运行目标列表里也看不到这些设备(这正是目的),编译要用 `generic/platform=iOS Simulator`(见 `build`)。
//! 默认组只在迁移早期建的设备时读 / 关([`default_set`])。

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// gtree 的设备组目录:`<登记表目录>/devices`(默认 `~/.gtree/sim/devices`,跟着 `GTREE_SIM_DIR` 走)。
pub fn set_dir() -> PathBuf {
    crate::registry::dir().join("devices")
}

/// `xcrun simctl [--set <dir>] …`;`set` 为 None 时是 Xcode 的默认设备组。
fn run(set: Option<&Path>, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("xcrun");
    cmd.arg("simctl");
    if let Some(d) = set {
        // 目录不存在时 simctl 不会自己建
        let _ = std::fs::create_dir_all(d);
        cmd.arg("--set").arg(d);
    }
    let out = cmd.args(args).output().context("xcrun simctl")?;
    if !out.status.success() {
        bail!("simctl {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// 在 gtree 的设备组里跑。
fn simctl(args: &[&str]) -> Result<String> {
    run(Some(&set_dir()), args)
}

fn json(args: &[&str]) -> Result<Value> {
    Ok(serde_json::from_str(&simctl(args)?)?)
}

/// `simctl list … -j`(运行时 / 机型表,和设备组无关),给 [`crate::models`] 用。
pub(crate) fn list_json(args: &[&str]) -> Result<Value> {
    json(args)
}

/// Xcode 默认设备组:只给迁移早期建在那里的设备用(读出来、关掉),别的一律不碰。
pub mod default_set {
    use super::*;

    pub fn devices() -> Result<Vec<DeviceInfo>> {
        Ok(parse_devices(&serde_json::from_str(&run(None, &["list", "devices", "-j"])?)?))
    }

    pub fn shutdown(udid: &str) -> Result<()> {
        match run(None, &["shutdown", udid]) {
            Err(e) if e.to_string().contains("current state: Shutdown") => Ok(()),
            r => r.map(|_| ()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    pub udid: String,
    pub name: String,
    /// "Booted" / "Shutdown" / "Booting" / "Shutting Down"
    pub state: String,
    pub runtime: String,
    pub device_type: String,
}

impl DeviceInfo {
    pub fn booted(&self) -> bool {
        self.state == "Booted"
    }
}

/// gtree 设备组里的所有设备。
pub fn devices() -> Result<Vec<DeviceInfo>> {
    Ok(parse_devices(&json(&["list", "devices", "-j"])?))
}

/// 解析 `simctl list devices -j`。
pub fn parse_devices(v: &Value) -> Vec<DeviceInfo> {
    let mut out = Vec::new();
    for (runtime, list) in v["devices"].as_object().into_iter().flatten() {
        for d in list.as_array().into_iter().flatten() {
            out.push(DeviceInfo {
                udid: d["udid"].as_str().unwrap_or_default().into(),
                name: d["name"].as_str().unwrap_or_default().into(),
                state: d["state"].as_str().unwrap_or_default().into(),
                runtime: runtime.clone(),
                device_type: d["deviceTypeIdentifier"].as_str().unwrap_or_default().into(),
            });
        }
    }
    out
}

pub fn device(udid: &str) -> Result<Option<DeviceInfo>> {
    Ok(devices()?.into_iter().find(|d| d.udid.eq_ignore_ascii_case(udid)))
}

/// 本机可用的最新 iOS 运行时,以及它支持的机型里最新的普通 iPhone(不要 Pro Max / Plus / SE / e)。
/// 返回 (runtime id, device type id, 机型名)。
pub fn pick_default() -> Result<(String, String, String)> {
    let v = json(&["list", "runtimes", "-j"])?;
    let mut runtimes: Vec<&Value> = v["runtimes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["isAvailable"].as_bool().unwrap_or(false) && r["platform"].as_str() == Some("iOS"))
        .collect();
    runtimes.sort_by_key(|r| version_key(r["version"].as_str().unwrap_or("0")));
    let rt = runtimes.last().ok_or_else(|| anyhow!("no iOS runtime installed"))?;
    let types: Vec<(String, String)> = rt["supportedDeviceTypes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["productFamily"].as_str() == Some("iPhone"))
        .map(|t| (t["identifier"].as_str().unwrap_or_default().to_string(), t["name"].as_str().unwrap_or_default().to_string()))
        .collect();
    // 要最新的普通款「iPhone 16」:名字正好是「iPhone + 数字」的里取数字最大的(列表不按发布先后排);没有就取最后一个
    let plain_num = |n: &str| n.strip_prefix("iPhone ").and_then(|v| v.parse::<u32>().ok());
    let (ty, name) = types
        .iter()
        .filter_map(|t| plain_num(&t.1).map(|v| (v, t)))
        .max_by_key(|(v, _)| *v)
        .map(|(_, t)| t)
        .or_else(|| types.last())
        .cloned()
        .ok_or_else(|| anyhow!("no iPhone device type for this runtime"))?;
    Ok((rt["identifier"].as_str().unwrap_or_default().into(), ty, name))
}

/// 一种机型(「iPhone 16 Pro」)。
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceType {
    /// `com.apple.CoreSimulator.SimDeviceType.iPhone-16-Pro`
    pub id: String,
    pub name: String,
    /// "iPhone" / "iPad"
    pub family: String,
}

/// 一个可用的 iOS 运行时,以及它支持的机型(iPhone 在前、iPad 在后,各自按新到旧)。
#[derive(Clone, Debug, PartialEq)]
pub struct Runtime {
    /// `com.apple.CoreSimulator.SimRuntime.iOS-18-4`
    pub id: String,
    /// 「iOS 18.4」
    pub name: String,
    pub version: String,
    pub types: Vec<DeviceType>,
}

impl Runtime {
    /// 默认机型:最新的普通款 iPhone(名字正好是「iPhone + 数字」的里取数字最大的),没有就取第一个 iPhone。
    pub fn default_type(&self) -> Option<&DeviceType> {
        let plain_num = |n: &str| n.strip_prefix("iPhone ").and_then(|v| v.parse::<u32>().ok());
        self.types
            .iter()
            .filter_map(|t| plain_num(&t.name).map(|v| (v, t)))
            .max_by_key(|(v, _)| *v)
            .map(|(_, t)| t)
            .or_else(|| self.types.iter().find(|t| t.family == "iPhone"))
    }
}

/// 本机能用的 iOS 运行时(不可用的不列),新的在前。
pub fn catalog() -> Result<Vec<Runtime>> {
    Ok(parse_catalog(&json(&["list", "runtimes", "-j"])?))
}

/// 解析 `simctl list runtimes -j`。机型保持 simctl 给的顺序(它本来就是新的在前),只把 iPhone 排到 iPad 前面。
pub fn parse_catalog(v: &Value) -> Vec<Runtime> {
    let mut out: Vec<Runtime> = v["runtimes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["isAvailable"].as_bool().unwrap_or(false) && r["platform"].as_str() == Some("iOS"))
        .map(|r| {
            let mut types: Vec<DeviceType> = r["supportedDeviceTypes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| {
                    let family = t["productFamily"].as_str()?;
                    (family == "iPhone" || family == "iPad").then(|| DeviceType {
                        id: t["identifier"].as_str().unwrap_or_default().into(),
                        name: t["name"].as_str().unwrap_or_default().into(),
                        family: family.into(),
                    })
                })
                .filter(|t| !t.id.is_empty())
                .collect();
            types.sort_by_key(|t| t.family != "iPhone");
            let id: String = r["identifier"].as_str().unwrap_or_default().into();
            let version: String = r["version"].as_str().unwrap_or_default().into();
            let name = r["name"].as_str().map(String::from).unwrap_or_else(|| runtime_label(&id));
            Runtime { id, name, version, types }
        })
        .filter(|r| !r.id.is_empty())
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(version_key(&r.version)));
    out
}

/// 运行时 id 换成给人看的名字:`…SimRuntime.iOS-18-4` → 「iOS 18.4」。
pub fn runtime_label(id: &str) -> String {
    id.rsplit('.').next().unwrap_or_default().replacen('-', " ", 1).replace('-', ".")
}

/// 按名字或 id 找运行时 / 机型时没找到的原因。
#[derive(Debug, PartialEq)]
pub enum ResolveError {
    /// 本机一个可用的 iOS 运行时都没有
    NoRuntime,
    /// 不认识这个系统版本
    UnknownRuntime(String),
    /// 不认识这个机型
    UnknownType(String),
    /// 机型认识,但指定的系统版本不支持它
    Unsupported { device_type: String, runtime: String },
}

fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}

fn runtime_matches(r: &Runtime, q: &str) -> bool {
    let q = norm(q);
    let bare = q.strip_prefix("ios").map(str::trim).unwrap_or(&q).to_string();
    norm(&r.id) == q || norm(&r.name) == q || r.version == bare || r.id.to_lowercase().ends_with(&format!(".ios-{}", bare.replace('.', "-")))
}

fn type_matches(t: &DeviceType, q: &str) -> bool {
    let q = norm(q);
    norm(&t.id) == q || norm(&t.name) == q || t.id.rsplit('.').next().is_some_and(|tail| norm(tail) == q)
}

/// 按 agent / 界面给的机型、系统找到具体的运行时和机型。都不给就是最新系统上的默认 iPhone;
/// 只给机型就用支持它的最新系统;只给系统就用那个系统上的默认 iPhone。
pub fn resolve<'a>(
    catalog: &'a [Runtime],
    device_type: Option<&str>,
    runtime: Option<&str>,
) -> std::result::Result<(&'a Runtime, &'a DeviceType), ResolveError> {
    if catalog.is_empty() {
        return Err(ResolveError::NoRuntime);
    }
    let runtimes: Vec<&Runtime> = match runtime {
        Some(q) => {
            let v: Vec<&Runtime> = catalog.iter().filter(|r| runtime_matches(r, q)).collect();
            if v.is_empty() {
                return Err(ResolveError::UnknownRuntime(q.to_string()));
            }
            v
        }
        None => catalog.iter().collect(),
    };
    match device_type {
        None => {
            let r = runtimes[0];
            r.default_type().map(|t| (r, t)).ok_or(ResolveError::UnknownType("iPhone".into()))
        }
        Some(q) => {
            for r in &runtimes {
                if let Some(t) = r.types.iter().find(|t| type_matches(t, q)) {
                    return Ok((r, t));
                }
            }
            if catalog.iter().any(|r| r.types.iter().any(|t| type_matches(t, q))) {
                Err(ResolveError::Unsupported { device_type: q.to_string(), runtime: runtime.unwrap_or_default().to_string() })
            } else {
                Err(ResolveError::UnknownType(q.to_string()))
            }
        }
    }
}

fn version_key(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn create(name: &str, device_type: &str, runtime: &str) -> Result<String> {
    Ok(simctl(&["create", name, device_type, runtime])?.trim().to_string())
}

/// 启动并等到可用(已经开着也直接返回)。
pub fn boot(udid: &str) -> Result<()> {
    if let Err(e) = simctl(&["boot", udid]) {
        if !e.to_string().contains("current state: Booted") {
            return Err(e);
        }
    }
    simctl(&["bootstatus", udid, "-b"]).map(|_| ())
}

pub fn shutdown(udid: &str) -> Result<()> {
    match simctl(&["shutdown", udid]) {
        Err(e) if e.to_string().contains("current state: Shutdown") => Ok(()),
        r => r.map(|_| ()),
    }
}

pub fn delete(udid: &str) -> Result<()> {
    simctl(&["delete", udid]).map(|_| ())
}

pub fn install(udid: &str, app: &str) -> Result<()> {
    simctl(&["install", udid, app]).map(|_| ())
}

/// 启动 App,返回进程号那一行(`<bundle>: <pid>`)。
///
/// stdout / stderr 都写进 gtree 自己的日志文件([`crate::applog::log_path`],上一次的轮转成 `.prev.log`),
/// `sim_logs` 从那里读 —— Swift 的 `print` 只走 stdout,统一日志里没有。两点实测:
/// - 输出重定向到文件时 stdout 是**全缓冲**的,`print` 攒满 4KB 才落盘;所以给 App 设 `NSUnbufferedIO=YES`
///   (`SIMCTL_CHILD_` 前缀的环境变量会传给 App,Xcode 跑 App 时也设这个)。
/// - simctl 以追加方式打开文件(同一个文件给 stdout 和 stderr 不会互相覆盖,但也不会清空),轮转由这里做。
pub fn launch(udid: &str, bundle_id: &str, args: &[String]) -> Result<String> {
    let log = crate::applog::log_path(udid, bundle_id);
    crate::applog::rotate(udid, &log);
    let redirect = format!("--stdout={}", log.display());
    let redirect_err = format!("--stderr={}", log.display());
    let mut a = vec!["launch", "--terminate-running-process", redirect.as_str(), redirect_err.as_str(), udid, bundle_id];
    a.extend(args.iter().map(|s| s.as_str()));
    let set = set_dir();
    let _ = std::fs::create_dir_all(&set);
    let out = Command::new("xcrun")
        .arg("simctl")
        .arg("--set")
        .arg(&set)
        .args(&a)
        .env("SIMCTL_CHILD_NSUnbufferedIO", "YES")
        .output()
        .context("xcrun simctl")?;
    if !out.status.success() {
        bail!("simctl launch: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let pid = line.rsplit(':').next().and_then(|p| p.trim().parse::<i64>().ok()).unwrap_or(0);
    crate::registry::note_launch(udid, bundle_id, pid);
    Ok(line)
}

/// App 的容器目录:`kind` 是 `app`(.app 包)/ `data`(数据容器:Documents、Library…)。
pub fn app_container(udid: &str, bundle_id: &str, kind: &str) -> Result<PathBuf> {
    Ok(PathBuf::from(simctl(&["get_app_container", udid, bundle_id, kind])?.trim()))
}

/// 在设备里跑一个命令(`simctl spawn`),返回 stdout。
pub fn spawn(udid: &str, args: &[&str]) -> Result<String> {
    let mut a = vec!["spawn", udid];
    a.extend_from_slice(args);
    simctl(&a)
}

/// 结束 App。是最近经 gtree 启动的那个的话,忘掉它的进程号 —— 不然之后会被当成「崩了」(`sim_crashes` 等报告、动作后的提示)。
pub fn terminate(udid: &str, bundle_id: &str) -> Result<()> {
    simctl(&["terminate", udid, bundle_id])?;
    crate::registry::forget_pid(udid, bundle_id);
    Ok(())
}

/// 写设备的剪贴板。
pub fn pbcopy(udid: &str, text: &str) -> Result<()> {
    use std::io::Write as _;
    let set = set_dir();
    let _ = std::fs::create_dir_all(&set);
    let mut child = Command::new("xcrun")
        .args(["simctl", "--set"])
        .arg(&set)
        .args(["pbcopy", udid])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .context("xcrun simctl pbcopy")?;
    child.stdin.take().context("stdin")?.write_all(text.as_bytes())?;
    if !child.wait()?.success() {
        bail!("simctl pbcopy failed");
    }
    Ok(())
}

pub fn open_url(udid: &str, url: &str) -> Result<()> {
    simctl(&["openurl", udid, url]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        let t = |n: &str, id: &str, f: &str| serde_json::json!({ "name": n, "identifier": format!("com.apple.CoreSimulator.SimDeviceType.{id}"), "productFamily": f });
        serde_json::json!({ "runtimes": [
            { "identifier": "com.apple.CoreSimulator.SimRuntime.iOS-17-5", "name": "iOS 17.5", "version": "17.5", "isAvailable": true, "platform": "iOS",
              "supportedDeviceTypes": [t("iPhone 15 Pro", "iPhone-15-Pro", "iPhone"), t("iPhone 15", "iPhone-15", "iPhone")] },
            { "identifier": "com.apple.CoreSimulator.SimRuntime.iOS-18-4", "name": "iOS 18.4", "version": "18.4", "isAvailable": true, "platform": "iOS",
              "supportedDeviceTypes": [
                t("iPhone 16 Pro", "iPhone-16-Pro", "iPhone"), t("iPhone 16e", "iPhone-16e", "iPhone"), t("iPhone 16", "iPhone-16", "iPhone"),
                t("iPad Pro 13-inch (M4)", "iPad-Pro-13-inch-M4-8GB", "iPad"), t("iPhone 15", "iPhone-15", "iPhone"),
                t("Apple Watch", "Watch", "Apple Watch") ] },
            { "identifier": "com.apple.CoreSimulator.SimRuntime.iOS-16-0", "name": "iOS 16.0", "version": "16.0", "isAvailable": false, "platform": "iOS", "supportedDeviceTypes": [] },
            { "identifier": "com.apple.CoreSimulator.SimRuntime.tvOS-18-4", "name": "tvOS 18.4", "version": "18.4", "isAvailable": true, "platform": "tvOS", "supportedDeviceTypes": [] }
        ]})
    }

    #[test]
    fn 运行时只列可用的_新的在前_机型手机在前() {
        let c = parse_catalog(&sample());
        assert_eq!(c.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["iOS 18.4", "iOS 17.5"]);
        let names: Vec<&str> = c[0].types.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["iPhone 16 Pro", "iPhone 16e", "iPhone 16", "iPhone 15", "iPad Pro 13-inch (M4)"]);
        assert_eq!(c[0].default_type().unwrap().name, "iPhone 16");
    }

    #[test]
    fn 按名字或id找机型和系统() {
        let c = parse_catalog(&sample());
        let (r, t) = resolve(&c, None, None).unwrap();
        assert_eq!((r.name.as_str(), t.name.as_str()), ("iOS 18.4", "iPhone 16"));
        let (r, t) = resolve(&c, Some("iphone 15 pro"), None).unwrap();
        assert_eq!((r.name.as_str(), t.name.as_str()), ("iOS 17.5", "iPhone 15 Pro"));
        let (r, t) = resolve(&c, Some("iPhone-15"), Some("17.5")).unwrap();
        assert_eq!((r.name.as_str(), t.name.as_str()), ("iOS 17.5", "iPhone 15"));
        let (_, t) = resolve(&c, Some("com.apple.CoreSimulator.SimDeviceType.iPad-Pro-13-inch-M4-8GB"), Some("iOS 18.4")).unwrap();
        assert_eq!(t.name, "iPad Pro 13-inch (M4)");
        let (r, _) = resolve(&c, None, Some("com.apple.CoreSimulator.SimRuntime.iOS-17-5")).unwrap();
        assert_eq!(r.name, "iOS 17.5");
        assert_eq!(resolve(&c, Some("iPhone 99"), None), Err(ResolveError::UnknownType("iPhone 99".into())));
        assert_eq!(resolve(&c, None, Some("iOS 12")), Err(ResolveError::UnknownRuntime("iOS 12".into())));
        assert!(matches!(resolve(&c, Some("iPhone 16"), Some("17.5")), Err(ResolveError::Unsupported { .. })));
        assert_eq!(resolve(&[], None, None), Err(ResolveError::NoRuntime));
    }

    #[test]
    fn 运行时名字() {
        assert_eq!(runtime_label("com.apple.CoreSimulator.SimRuntime.iOS-18-4"), "iOS 18.4");
    }

    #[test]
    fn 版本号按数字比() {
        assert!(super::version_key("18.10") > super::version_key("18.4"));
    }
}
