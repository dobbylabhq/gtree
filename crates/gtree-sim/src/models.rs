//! 「暂时用不了」的机型:本机缺什么、要升级什么。
//!
//! 机型能不能用由三样东西决定,一样不配套就用不了,而且**没法绕开**:
//! - 机型定义(`simctl list devicetypes`)随 Xcode 发 —— 本机 Xcode 不认识的新机型(如 iPhone Duo)只能升级 Xcode;
//! - 运行时(`simctl list runtimes`)要和 Xcode 配套 —— Xcode 认识、但本机没有支持它的运行时,下载一个就行
//!   (`xcodebuild -downloadPlatform iOS`,见 [`crate::download`]);下载了但和 Xcode 不配套的运行时是「不可用」;
//! - 新 Xcode 对 macOS 有最低版本要求。
//!
//! [`lineup`] 读一次 simctl,把机型分成「可用」([`Lineup::runtimes`],和 [`simctl::catalog`] 一样)和
//! 「用不了 + 原因」([`Lineup::unusable`])。文字由界面(三语)和 MCP(中英)各自按 [`Blocked`] 拼。

use crate::simctl::{self, Runtime};
use anyhow::Result;
use serde_json::Value;
use std::cmp::Ordering;

/// 本机 Xcode 不认识的新机型。
///
/// **维护**:Apple 每发一款新 iPhone / iPad、或每出一个新 Xcode 时更新这张表。每条必须附来源(Apple 官方的
/// 发布说明 / 系统要求页 / 新闻稿),Xcode / macOS 版本查不到 Apple 的确切说法就写 `None`(界面只说「需要更新版本的 Xcode」),
/// 不许凭印象写。本机 Xcode 已经认识的(devicetypes 里有)自动不列,所以老条目留着无害。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NewerModel {
    /// 给人看的名字
    pub name: &'static str,
    /// "iPhone" / "iPad"
    pub family: &'static str,
    /// 本机 devicetypes 里出现这些名字(忽略大小写、空格和标点)之一就算认识
    pub exact: &'static [&'static str],
    /// 或者名字里同时含这些片段(同上归一化后)—— 同一代 iPad 的模拟器常分 11 / 13 英寸两种,名字带芯片
    pub tokens: &'static [&'static str],
    /// 从哪个 Xcode 开始有这个机型
    pub min_xcode: Option<&'static str>,
    /// 那个 Xcode 要求的最低 macOS
    pub min_macos: Option<&'static str>,
}

/// 见 [`NewerModel`] 的维护说明。来源核对于 2026-11。
pub const NEWER_MODELS: &[NewerModel] = &[
    // Xcode 27.1 起支持 iPhone Duo:https://developer.apple.com/news/?id=kkphp5qo
    //   (「Recompile existing apps with Xcode 27.1, which adds development support for iPhone Duo」),
    //   Xcode 27.1 发布说明的 Simulator 一节列了 iPhone Duo Simulator runtime 的已知问题:
    //   https://developer.apple.com/documentation/xcode-release-notes/xcode-27_1-release-notes
    // Xcode 27.1 要求 macOS Tahoe 26.6:https://developer.apple.com/xcode/system-requirements/
    NewerModel { name: "iPhone Duo", family: "iPhone", exact: &["iPhone Duo"], tokens: &[], min_xcode: Some("27.1"), min_macos: Some("26.6") },
    // iPhone 18 Pro / Pro Max(2026-09):https://www.apple.com/newsroom/2026/09/the-latest-iphone-apple-watch-and-airpods-lineups-arrive-in-stores-worldwide/
    //   Apple 没有写明从哪个 Xcode 起有它们的模拟器,不写版本
    NewerModel { name: "iPhone 18 Pro", family: "iPhone", exact: &["iPhone 18 Pro"], tokens: &[], min_xcode: None, min_macos: None },
    NewerModel { name: "iPhone 18 Pro Max", family: "iPhone", exact: &["iPhone 18 Pro Max"], tokens: &[], min_xcode: None, min_macos: None },
    // iPhone 17e(2026-03-02):https://www.apple.com/newsroom/archive/iphone/(「Apple introduces iPhone 17e」),版本未查到
    NewerModel { name: "iPhone 17e", family: "iPhone", exact: &["iPhone 17e"], tokens: &[], min_xcode: None, min_macos: None },
    // iPhone 17 / 17 Pro / 17 Pro Max / iPhone Air(2025-09-09):https://www.apple.com/newsroom/archive/iphone/
    //   (「Introducing iPhone Air…」等),Apple 的 Xcode 26 发布说明没有点名机型,不写版本
    NewerModel { name: "iPhone 17 Pro", family: "iPhone", exact: &["iPhone 17 Pro"], tokens: &[], min_xcode: None, min_macos: None },
    NewerModel { name: "iPhone 17 Pro Max", family: "iPhone", exact: &["iPhone 17 Pro Max"], tokens: &[], min_xcode: None, min_macos: None },
    NewerModel { name: "iPhone 17", family: "iPhone", exact: &["iPhone 17"], tokens: &[], min_xcode: None, min_macos: None },
    NewerModel { name: "iPhone Air", family: "iPhone", exact: &["iPhone Air"], tokens: &[], min_xcode: None, min_macos: None },
    // iPad mini(A20 Pro,2026-10-26):https://www.apple.com/newsroom/2026/10/apple-gives-ipad-mini-its-biggest-update-ever/,版本未查到
    NewerModel { name: "iPad mini (A20 Pro)", family: "iPad", exact: &[], tokens: &["ipadmini", "a20"], min_xcode: None, min_macos: None },
    // iPad Air(M4,2026-03-02):https://www.apple.com/newsroom/2026/03/apple-introduces-the-new-ipad-air-powered-by-m4/,版本未查到
    NewerModel { name: "iPad Air (M4)", family: "iPad", exact: &[], tokens: &["ipadair", "m4"], min_xcode: None, min_macos: None },
    // iPad Pro(M5,2025-10-15):https://www.apple.com/newsroom/2025/10/apple-introduces-the-powerful-new-ipad-pro-with-the-m5-chip/,版本未查到
    NewerModel { name: "iPad Pro (M5)", family: "iPad", exact: &[], tokens: &["ipadpro", "m5"], min_xcode: None, min_macos: None },
];

/// 名字归一化:小写,只留字母数字。
fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

impl NewerModel {
    /// 本机的这个机型名是不是它。
    pub fn is(&self, name: &str) -> bool {
        let n = squash(name);
        self.exact.iter().any(|e| squash(e) == n) || (!self.tokens.is_empty() && self.tokens.iter().all(|t| n.contains(t)))
    }
}

/// 下载了但用不了的运行时,`availabilityError` 大致是哪种情况。
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeProblem {
    /// 和本机 Xcode 不配套(「runtime profile not found」之类):换和 Xcode 配套的运行时,或换 Xcode
    XcodeMismatch,
    /// 磁盘映像挂载失败:重启 Mac 往往就好,不行删掉重新下载
    MountFailed,
    /// 要更新的 macOS
    NeedsNewerMacos,
    /// 认不出来,原样给
    Other(String),
}

impl RuntimeProblem {
    pub fn from_error(e: &str) -> Self {
        let l = e.to_lowercase();
        if l.contains("profile not found") || l.contains("xcode") || l.contains("not compatible") {
            RuntimeProblem::XcodeMismatch
        } else if l.contains("mount") || l.contains("disk image") {
            RuntimeProblem::MountFailed
        } else if l.contains("macos") || l.contains("operating system") {
            RuntimeProblem::NeedsNewerMacos
        } else {
            RuntimeProblem::Other(e.trim().to_string())
        }
    }
}

/// 机型为什么用不了。
#[derive(Clone, Debug, PartialEq)]
pub enum Blocked {
    /// Xcode 认识,但本机没有支持它的 iOS 运行时 —— 下载本机 Xcode 配套的最新运行时就行
    NeedRuntime,
    /// 只有旧版 iOS 支持它(最高到 iOS `max_major`),本机 Xcode 配套的新运行时不支持;要自己在 Xcode 里装旧版运行时
    NeedOldRuntime { max_major: u32 },
    /// 支持它的运行时下载了但不可用
    BrokenRuntime { runtime: String, problem: RuntimeProblem },
    /// 本机 Xcode 不认识这个机型(更新的机型)
    NeedXcode { min_xcode: Option<String>, min_macos: Option<String> },
}

impl Blocked {
    /// 能不能一键补上(下载运行时)。
    pub fn downloadable(&self) -> bool {
        matches!(self, Blocked::NeedRuntime)
    }
    /// 要不要升级 Xcode。
    pub fn needs_xcode(&self) -> bool {
        matches!(self, Blocked::NeedXcode { .. })
    }
}

/// 一个暂时用不了的机型。
#[derive(Clone, Debug, PartialEq)]
pub struct Unusable {
    pub name: String,
    /// "iPhone" / "iPad"
    pub family: String,
    /// devicetype id(本机 Xcode 认识的才有)
    pub id: Option<String>,
    pub blocked: Blocked,
}

impl Unusable {
    /// 按名字或 id 认(和 `simctl::resolve` 一样宽松)。
    pub fn matches(&self, q: &str) -> bool {
        let q2 = squash(q);
        squash(&self.name) == q2
            || self.id.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(q.trim()) || id.rsplit('.').next().is_some_and(|t| squash(t) == q2))
    }
}

/// 下载了但不可用的运行时。
#[derive(Clone, Debug, PartialEq)]
pub struct BrokenRuntime {
    pub name: String,
    pub problem: RuntimeProblem,
}

/// 本机的 Xcode 和 macOS 版本(读不到是 None)。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Host {
    /// 「16.3」
    pub xcode: Option<String>,
    /// 「15.3.1」
    pub macos: Option<String>,
}

impl Host {
    /// 本机 macOS 够不够 `min`(读不到本机版本时当不够,原因里照样写出要求)。
    pub fn macos_ok(&self, min: &str) -> bool {
        self.macos.as_deref().is_some_and(|m| cmp_version(m, min) != Ordering::Less)
    }
}

/// 读本机的 Xcode(`xcodebuild -version`)和 macOS(`sw_vers -productVersion`)版本;读一次缓存。
pub fn host() -> Host {
    static H: std::sync::OnceLock<Host> = std::sync::OnceLock::new();
    H.get_or_init(|| {
        let run = |cmd: &str, args: &[&str]| {
            std::process::Command::new(cmd)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        };
        Host {
            xcode: run("xcodebuild", &["-version"]).and_then(|s| parse_xcode_version(&s)),
            macos: run("sw_vers", &["-productVersion"]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        }
    })
    .clone()
}

/// `xcodebuild -version` 的第一行「Xcode 16.3」→「16.3」。
pub fn parse_xcode_version(out: &str) -> Option<String> {
    out.lines().find_map(|l| l.trim().strip_prefix("Xcode ").map(|v| v.trim().to_string())).filter(|v| !v.is_empty())
}

/// 按数字逐段比版本号(「18.10」>「18.4」,「26.6」==「26.6.0」)。
pub fn cmp_version(a: &str, b: &str) -> Ordering {
    let key = |v: &str| -> Vec<u32> {
        let mut k: Vec<u32> = v.trim().split('.').map(|p| p.trim().parse().unwrap_or(0)).collect();
        while k.last() == Some(&0) {
            k.pop();
        }
        k
    };
    key(a).cmp(&key(b))
}

/// 可用的运行时 + 用不了的机型。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lineup {
    /// 和 [`simctl::catalog`] 一样:可用的 iOS 运行时和它们支持的机型,新的在前
    pub runtimes: Vec<Runtime>,
    /// 用不了的机型,依次:要升级 Xcode 的、能一键下载运行时的、运行时坏了的、只有旧系统支持的
    pub unusable: Vec<Unusable>,
    /// 下载了但不可用的 iOS 运行时
    pub broken: Vec<BrokenRuntime>,
    pub host: Host,
}

impl Lineup {
    pub fn find_unusable(&self, q: &str) -> Option<&Unusable> {
        self.unusable.iter().find(|u| u.matches(q))
    }
}

/// 读本机的运行时、机型、Xcode / macOS 版本,分好类。会阻塞(几次子进程),放后台。
pub fn lineup() -> Result<Lineup> {
    let mut runtimes = simctl::list_json(&["list", "runtimes", "-j"])?;
    // 调试版:用一份构造的运行时表代替本机的(验「缺运行时」「运行时不可用」的界面,不用真去删 / 下载运行时)
    #[cfg(debug_assertions)]
    if let Ok(p) = std::env::var("GTREE_DEBUG_SIM_RUNTIMES") {
        runtimes = serde_json::from_str(&std::fs::read_to_string(&p)?)?;
        tracing::info!(%p, "simulator: using debug runtimes table");
    }
    // 机型表读不到也不要紧:只是少了「用不了」那一组
    let types = simctl::list_json(&["list", "devicetypes", "-j"]).unwrap_or_else(|e| {
        tracing::warn!("simulator: reading device types: {e:#}");
        Value::Null
    });
    Ok(classify(&runtimes, &types, host()))
}

/// 版本串的主版本号;`65535.255.255` 这种「没有上限」的哨兵返回 None。
fn bounded_major(v: &str) -> Option<u32> {
    let m: u32 = v.split('.').next()?.trim().parse().ok()?;
    (m < 1000).then_some(m)
}

/// 分类(纯函数,单元测试用构造的 simctl JSON)。
pub fn classify(runtimes: &Value, devicetypes: &Value, host: Host) -> Lineup {
    let available = simctl::parse_catalog(runtimes);
    let ios = |r: &&Value| r["platform"].as_str() == Some("iOS");
    let broken_rt: Vec<(&Value, BrokenRuntime)> = runtimes["runtimes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(ios)
        .filter(|r| !r["isAvailable"].as_bool().unwrap_or(false))
        .map(|r| {
            let id = r["identifier"].as_str().unwrap_or_default();
            let name = r["name"].as_str().map(String::from).unwrap_or_else(|| simctl::runtime_label(id));
            let err = r["availabilityError"].as_str().unwrap_or_default();
            (r, BrokenRuntime { name, problem: RuntimeProblem::from_error(err) })
        })
        .collect();

    let supported = |id: &str| available.iter().any(|r| r.types.iter().any(|t| t.id == id));
    let types: Vec<&Value> = devicetypes["devicetypes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| matches!(t["productFamily"].as_str(), Some("iPhone" | "iPad")))
        .collect();

    let (mut need_rt, mut broken, mut old) = (Vec::new(), Vec::new(), Vec::new());
    for t in &types {
        let id = t["identifier"].as_str().unwrap_or_default();
        if id.is_empty() || supported(id) {
            continue;
        }
        let min = t["minRuntimeVersionString"].as_str().unwrap_or("0");
        let max = t["maxRuntimeVersionString"].as_str().unwrap_or("65535");
        let u = |blocked| Unusable {
            name: t["name"].as_str().unwrap_or_default().into(),
            family: t["productFamily"].as_str().unwrap_or_default().into(),
            id: Some(id.into()),
            blocked,
        };
        // 下载了、版本落在它支持范围里、但不可用的运行时(取最新的)
        let fits = |r: &Value| {
            let v = r["version"].as_str().unwrap_or("0");
            cmp_version(v, min) != Ordering::Less && cmp_version(v, max) != Ordering::Greater
        };
        let in_rt = |r: &Value| r["supportedDeviceTypes"].as_array().into_iter().flatten().any(|x| x["identifier"].as_str() == Some(id));
        let hit = broken_rt
            .iter()
            .filter(|(r, _)| in_rt(r) || fits(r))
            .max_by(|(a, _), (b, _)| cmp_version(a["version"].as_str().unwrap_or("0"), b["version"].as_str().unwrap_or("0")));
        if let Some((_, b)) = hit {
            broken.push(u(Blocked::BrokenRuntime { runtime: b.name.clone(), problem: b.problem.clone() }));
        } else if let Some(m) = bounded_major(max) {
            // 有上限的是被新系统淘汰的老机型:下载新运行时也没用
            old.push(u(Blocked::NeedOldRuntime { max_major: m }));
        } else {
            need_rt.push(u(Blocked::NeedRuntime));
        }
    }
    // iPhone 在 iPad 前(稳定排序,保留 simctl 给的新到旧)
    for v in [&mut need_rt, &mut broken, &mut old] {
        v.sort_by_key(|u| u.family != "iPhone");
    }

    // 本机 Xcode 不认识的新机型;机型表读不到时不猜(全当「认识」)
    let mut newer: Vec<Unusable> = if types.is_empty() {
        Vec::new()
    } else {
        NEWER_MODELS
            .iter()
            .filter(|m| !types.iter().any(|t| m.is(t["name"].as_str().unwrap_or_default())))
            // 本机 Xcode 已经到了要求的版本还不认识:表写错了或名字对不上,别误导用户去升级
            .filter(|m| !(m.min_xcode.is_some_and(|x| host.xcode.as_deref().is_some_and(|h| cmp_version(h, x) != Ordering::Less))))
            .map(|m| Unusable {
                name: m.name.into(),
                family: m.family.into(),
                id: None,
                blocked: Blocked::NeedXcode { min_xcode: m.min_xcode.map(String::from), min_macos: m.min_macos.map(String::from) },
            })
            .collect()
    };
    newer.sort_by_key(|u| u.family != "iPhone");

    let mut unusable = newer;
    unusable.extend(need_rt);
    unusable.extend(broken);
    unusable.extend(old);
    Lineup { runtimes: available, unusable, broken: broken_rt.into_iter().map(|(_, b)| b).collect(), host }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ty(name: &str, fam: &str, min: &str, max: &str) -> Value {
        json!({ "name": name, "identifier": format!("com.apple.CoreSimulator.SimDeviceType.{}", name.replace(' ', "-")),
                "productFamily": fam, "minRuntimeVersionString": min, "maxRuntimeVersionString": max })
    }
    fn sup(name: &str, fam: &str) -> Value {
        json!({ "name": name, "identifier": format!("com.apple.CoreSimulator.SimDeviceType.{}", name.replace(' ', "-")), "productFamily": fam })
    }
    fn host() -> Host {
        Host { xcode: Some("16.3".into()), macos: Some("15.3.1".into()) }
    }

    fn sample() -> (Value, Value) {
        let runtimes = json!({ "runtimes": [
            { "identifier": "com.apple.CoreSimulator.SimRuntime.iOS-18-2", "name": "iOS 18.2", "version": "18.2", "isAvailable": true, "platform": "iOS",
              "supportedDeviceTypes": [sup("iPhone 16", "iPhone"), sup("iPad Air 11-inch (M2)", "iPad")] },
            { "identifier": "com.apple.CoreSimulator.SimRuntime.iOS-17-0", "name": "iOS 17.0", "version": "17.0", "isAvailable": false, "platform": "iOS",
              "availabilityError": "runtime profile not found using \"System\" match policy", "supportedDeviceTypes": [] }
        ]});
        let types = json!({ "devicetypes": [
            ty("iPhone 16", "iPhone", "18.0.0", "65535.255.255"),
            ty("iPhone 16e", "iPhone", "18.3.0", "65535.255.255"),
            ty("iPad (A16)", "iPad", "18.3.0", "65535.255.255"),
            ty("iPad Air 11-inch (M2)", "iPad", "17.4.0", "65535.255.255"),
            // 只到 iOS 17.x 的老机型,17.0 运行时下载了但坏了
            ty("iPad (6th generation)", "iPad", "11.3.0", "17.99.0"),
            // 只到 iOS 16 的老机型
            ty("iPhone 8", "iPhone", "11.0.0", "16.9.0"),
            ty("Apple Watch Series 10 (46mm)", "Apple Watch", "11.0.0", "65535.255.255"),
        ]});
        (runtimes, types)
    }

    #[test]
    fn 用不了的分四类_顺序是升级xcode_下载运行时_运行时坏了_旧系统() {
        let (r, t) = sample();
        let l = classify(&r, &t, host());
        assert_eq!(l.runtimes.len(), 1);
        let got: Vec<(String, &Blocked)> = l.unusable.iter().map(|u| (u.name.clone(), &u.blocked)).collect();
        let names: Vec<&str> = got.iter().map(|(n, _)| n.as_str()).collect();
        // 新机型在前(iPhone 在 iPad 前),其余按类
        assert_eq!(names[0], "iPhone Duo");
        assert!(names.contains(&"iPad Pro (M5)"));
        let at = |n: &str| got.iter().find(|(x, _)| x == n).map(|(_, b)| (*b).clone()).unwrap();
        assert_eq!(at("iPhone 16e"), Blocked::NeedRuntime);
        assert_eq!(at("iPad (A16)"), Blocked::NeedRuntime);
        assert_eq!(at("iPad (6th generation)"), Blocked::BrokenRuntime { runtime: "iOS 17.0".into(), problem: RuntimeProblem::XcodeMismatch });
        assert_eq!(at("iPhone 8"), Blocked::NeedOldRuntime { max_major: 16 });
        assert_eq!(at("iPhone Duo"), Blocked::NeedXcode { min_xcode: Some("27.1".into()), min_macos: Some("26.6".into()) });
        assert_eq!(at("iPhone 17"), Blocked::NeedXcode { min_xcode: None, min_macos: None });
        // 可用的、手表不列
        assert!(!names.contains(&"iPhone 16") && !names.iter().any(|n| n.contains("Watch")));
        let pos = |n: &str| names.iter().position(|x| *x == n).unwrap();
        assert!(pos("iPad Pro (M5)") < pos("iPhone 16e"));
        assert!(pos("iPhone 16e") < pos("iPad (A16)"));
        assert!(pos("iPad (A16)") < pos("iPad (6th generation)"));
        assert!(pos("iPad (6th generation)") < pos("iPhone 8"));
        assert_eq!(l.broken, vec![BrokenRuntime { name: "iOS 17.0".into(), problem: RuntimeProblem::XcodeMismatch }]);
    }

    #[test]
    fn 本机xcode认识的新机型不列() {
        let (r, mut t) = sample();
        t["devicetypes"].as_array_mut().unwrap().push(ty("iPhone Duo", "iPhone", "27.1.0", "65535.255.255"));
        t["devicetypes"].as_array_mut().unwrap().push(ty("iPad Pro 13-inch (M5)", "iPad", "26.0.0", "65535.255.255"));
        let l = classify(&r, &t, host());
        let duo = l.find_unusable("iPhone Duo").unwrap();
        // 认识了但没有运行时:变成「需要下载运行时」
        assert_eq!(duo.blocked, Blocked::NeedRuntime);
        assert!(l.find_unusable("iPad Pro (M5)").is_none());
        assert!(l.find_unusable("iPad Pro 13-inch (M5)").is_some_and(|u| u.blocked == Blocked::NeedRuntime));
    }

    #[test]
    fn 机型表读不到时不猜新机型() {
        let (r, _) = sample();
        let l = classify(&r, &Value::Null, host());
        assert!(l.unusable.is_empty());
        assert_eq!(l.runtimes.len(), 1);
    }

    #[test]
    fn 本机xcode已够新还不认识的条目不列() {
        let (r, t) = sample();
        let l = classify(&r, &t, Host { xcode: Some("27.1".into()), macos: Some("26.6".into()) });
        assert!(l.find_unusable("iPhone Duo").is_none());
    }

    #[test]
    fn 按名字或id认用不了的机型() {
        let (r, t) = sample();
        let l = classify(&r, &t, host());
        assert!(l.find_unusable("iphone duo").is_some());
        assert!(l.find_unusable("iPhone-16e").is_some());
        assert!(l.find_unusable("com.apple.CoreSimulator.SimDeviceType.iPhone-16e").is_some());
        assert!(l.find_unusable("iPhone 16").is_none());
    }

    #[test]
    fn 版本比较() {
        assert_eq!(cmp_version("18.10", "18.4"), Ordering::Greater);
        assert_eq!(cmp_version("26.6", "26.6.0"), Ordering::Equal);
        assert_eq!(cmp_version("15.3.1", "26.6"), Ordering::Less);
        assert!(host().macos_ok("15.3"));
        assert!(!host().macos_ok("26.6"));
        assert!(!Host::default().macos_ok("1.0"));
        assert_eq!(parse_xcode_version("Xcode 16.3\nBuild version 16E140\n"), Some("16.3".into()));
        assert_eq!(parse_xcode_version("garbage"), None);
    }

    #[test]
    fn 运行时不可用的原因() {
        assert_eq!(RuntimeProblem::from_error("runtime profile not found using \"System\" match policy"), RuntimeProblem::XcodeMismatch);
        assert_eq!(RuntimeProblem::from_error("Failed to mount the disk image"), RuntimeProblem::MountFailed);
        assert_eq!(RuntimeProblem::from_error("requires a newer version of macOS"), RuntimeProblem::NeedsNewerMacos);
        assert_eq!(RuntimeProblem::from_error(" weird "), RuntimeProblem::Other("weird".into()));
    }

    #[test]
    fn 新机型表的名字能认出本机的叫法() {
        let duo = NEWER_MODELS.iter().find(|m| m.name == "iPhone Duo").unwrap();
        assert!(duo.is("iPhone Duo") && duo.is("iphone-duo") && !duo.is("iPhone 16"));
        let pro = NEWER_MODELS.iter().find(|m| m.name == "iPad Pro (M5)").unwrap();
        assert!(pro.is("iPad Pro 11-inch (M5)") && !pro.is("iPad Pro 11-inch (M4)"));
        let p17 = NEWER_MODELS.iter().find(|m| m.name == "iPhone 17").unwrap();
        assert!(!p17.is("iPhone 17 Pro"));
        // 每条要么版本都有、要么都没有(只有 Xcode 没有 macOS 时原因说不全)
        assert!(NEWER_MODELS.iter().all(|m| m.min_xcode.is_some() == m.min_macos.is_some()));
    }
}
