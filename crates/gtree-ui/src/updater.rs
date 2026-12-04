//! 自动更新(仅 macOS 正式版)。
//!
//! 发布端(`scripts/publish-macos.sh`)把打好的 .app 压成 zip,和一份 `latest.json`
//! 一起发到公开仓库 `dobbylabhq/gtree-releases` 的 GitHub Release。这里定期拉那份清单,
//! 版本比自己新就提示;用户点「更新并重启」后下载、校验、原地替换 .app、重启。
//!
//! 原生程序没法在运行中换代码,所以「热更新」= 后台下好 → 换掉磁盘上的 bundle → 重启。
//! 换 bundle 时正在跑的进程不受影响(它持有的是旧 inode),重启后才是新版。
//!
//! 全部走系统自带工具(curl / shasum / ditto / plutil),不引入 HTTP / TLS / zip 依赖;
//! 这些函数都是阻塞的,调用方放 `background_executor` 里跑。

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;

use crate::i18n::t;

/// 只有这个 bundle id 的 .app 才自更新 —— 预发布版(`.dev`)由开发者自己打包,
/// 不该被线上版本覆盖。
const RELEASE_BUNDLE_ID: &str = "com.dobbylab.gtree";

/// 最新版本清单。走我们自己的下载中转(`infra/dl-worker/`,Cloudflare Worker):
/// 它转发 GitHub Release、把安装包地址改写到本域名,顺路记一次匿名的「检查更新」= 日活。
const MANIFEST_URL: &str = "https://gtree-dl.dobbylab.com/latest.json";
/// 中转不可用时直连 GitHub。`releases/latest/download/` 会 302 到最新 Release 的同名附件。
const FALLBACK_MANIFEST_URL: &str =
    "https://github.com/dobbylabhq/gtree-releases/releases/latest/download/latest.json";

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    /// 清单里还有 `build`(源码短 hash),方便人工排查,程序用不到
    pub version: String,
    #[serde(default)]
    pub notes: String,
    /// 按 CPU 架构(`std::env::consts::ARCH`:aarch64 / x86_64)分的安装包
    pub assets: std::collections::HashMap<String, Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
}

impl Manifest {
    pub fn asset_for_this_machine(&self) -> Option<&Asset> {
        self.assets.get(std::env::consts::ARCH)
    }
}

/// 当前进程所在的 .app(`…/gtree.app/Contents/MacOS/gtree` 往上三级)。
/// 不是从 .app 里跑的(`cargo run`)返回 None。
fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let bundle = exe.parent()?.parent()?.parent()?;
    (bundle.extension()? == "app").then(|| bundle.to_path_buf())
}

/// 可以自更新的 bundle:正式版、从 .app 启动、没被 `GTREE_NO_UPDATE` 关掉。
pub fn updatable_bundle() -> Option<PathBuf> {
    if std::env::var_os("GTREE_NO_UPDATE").is_some() {
        return None;
    }
    release_bundle()
}

/// 当前进程是正式版的 .app(bundle id 对得上)。Dev 版、`cargo run` 返回 None。
pub fn release_bundle() -> Option<PathBuf> {
    let bundle = bundle_of(&std::env::current_exe().ok()?)?;
    (plist_value(&bundle, "CFBundleIdentifier").ok()? == RELEASE_BUNDLE_ID).then_some(bundle)
}

/// App Translocation:带隔离属性的 .app 在下载处直接打开时,macOS 把它挂到
/// `/private/var/folders/…/AppTranslocation/<UUID>/` 下的只读位置去跑。
/// 运行中挪动原 .app 也不会改变这个进程的路径 —— 只有退出后从 Finder 挪过的位置重开才行。
pub fn is_translocated(bundle: &Path) -> bool {
    bundle.components().any(|c| c.as_os_str() == "AppTranslocation")
}

fn plist_value(bundle: &Path, key: &str) -> Result<String> {
    let out = Command::new("plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(bundle.join("Contents/Info.plist"))
        .output()?;
    if !out.status.success() {
        bail!((t().cards.err_plist)(key));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `x.y.z` → 可比较的元组;带预发布后缀(`-beta`)或格式不对的返回 None,不参与更新。
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v.trim().trim_start_matches('v').split('.');
    let parsed = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    it.next().is_none().then_some(parsed)
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn curl(args: &[&str]) -> Result<Vec<u8>> {
    // -f:HTTP 错误码当失败;-L:跟随 GitHub 的 302;超时防止断网时挂住后台线程
    let out = Command::new("curl")
        .args(["-fsSL", "--connect-timeout", "10", "--max-time", "600"])
        .args(args)
        .output()
        .context(t().cards.err_curl)?;
    if !out.status.success() {
        bail!((t().cards.err_download)(String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

/// 拉最新清单;比当前版本新且有本机架构的包才返回。
pub fn check() -> Result<Option<Manifest>> {
    let manifest = match std::env::var("GTREE_UPDATE_URL") {
        Ok(url) => fetch_manifest(&url, &[])?,
        Err(_) => {
            let headers = crate::telemetry::update_check_headers();
            fetch_manifest(MANIFEST_URL, &headers).or_else(|e| {
                tracing::debug!("下载中转不可用,改走 GitHub: {e:#}");
                fetch_manifest(FALLBACK_MANIFEST_URL, &[])
            })?
        }
    };
    Ok((is_newer(&manifest.version, CURRENT_VERSION) && manifest.asset_for_this_machine().is_some())
        .then_some(manifest))
}

fn fetch_manifest(url: &str, headers: &[String]) -> Result<Manifest> {
    let mut args: Vec<&str> = Vec::new();
    for h in headers {
        args.extend(["-H", h.as_str()]);
    }
    args.push(url);
    serde_json::from_slice(&curl(&args)?).context(t().cards.err_manifest)
}

fn sha256_of(file: &Path) -> Result<String> {
    let out = Command::new("shasum").args(["-a", "256"]).arg(file).output()?;
    if !out.status.success() {
        bail!(t().cards.err_checksum_calc);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.split_whitespace().next().unwrap_or_default().to_string())
}

/// 下载、校验、替换 `bundle`。成功后磁盘上已是新版,调用方负责重启。
///
/// 临时目录建在 bundle 的同级目录里 —— 保证和它在同一个卷上,最后两步 `rename`
/// 才是原子的;放 /tmp 可能跨卷,rename 会失败。
pub fn install(manifest: &Manifest, bundle: &Path) -> Result<()> {
    let asset = manifest
        .asset_for_this_machine()
        .ok_or_else(|| anyhow!((t().cards.err_no_asset)(std::env::consts::ARCH)))?;
    // 被 macOS 转移出去的副本是只读挂载,写不了;不先拦下就会白下一遍安装包再报「不可写」
    if is_translocated(bundle) {
        bail!(t().cards.err_translocated);
    }
    let parent = bundle.parent().ok_or_else(|| anyhow!(t().cards.err_bundle_path))?;
    let staging = parent.join(format!(".gtree-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).with_context(|| {
        (t().cards.err_not_writable)(&parent.display().to_string())
    })?;
    let result = install_in(asset, &manifest.version, bundle, &staging);
    let _ = std::fs::remove_dir_all(&staging);
    result
}

fn install_in(asset: &Asset, version: &str, bundle: &Path, staging: &Path) -> Result<()> {
    let zip = staging.join("gtree.zip");
    // 告诉下载中转这是「已装的在更新」,别算进新下载(只是一个标记,不带设备 id 等任何信息)
    curl(&[&asset.url, "-H", "X-Gtree-Update: 1", "-o", &zip.to_string_lossy()])?;
    if !sha256_of(&zip)?.eq_ignore_ascii_case(&asset.sha256) {
        bail!(t().cards.err_checksum_mismatch);
    }

    // ditto 解压能保住 bundle 里的符号链接、权限和扩展属性(unzip 不行)
    let unpacked = staging.join("unpacked");
    let st = Command::new("ditto").arg("-x").arg("-k").arg(&zip).arg(&unpacked).status()?;
    if !st.success() {
        bail!(t().cards.err_unzip);
    }
    let new_app = std::fs::read_dir(&unpacked)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .ok_or_else(|| anyhow!(t().cards.err_no_app))?;
    // 防止发错包:id 和版本号都得对得上清单
    if plist_value(&new_app, "CFBundleIdentifier")? != RELEASE_BUNDLE_ID
        || plist_value(&new_app, "CFBundleShortVersionString")? != version
    {
        bail!(t().cards.err_manifest_mismatch);
    }

    swap_in(&new_app, bundle, staging)
}

/// 把 `new_app` 放到 `bundle` 的位置;原来那份(有的话)先挪进 `staging`,放不进去就还原。
/// `new_app`、`staging` 都要和 `bundle` 在同一个卷上,两步 `rename` 才是原子的。
fn swap_in(new_app: &Path, bundle: &Path, staging: &Path) -> Result<()> {
    let old = staging.join("old.app");
    let had_old = bundle.exists();
    if had_old {
        std::fs::rename(bundle, &old).context(t().cards.err_move_old)?;
    }
    if let Err(e) = std::fs::rename(new_app, bundle) {
        if had_old {
            let _ = std::fs::rename(&old, bundle);
        }
        return Err(e).context(t().cards.err_place_new);
    }
    Ok(())
}

/// 「移到应用程序」放到哪:已经装过正式版的地方优先(否则两份并存,Spotlight 里出现两个 gtree),
/// 其次 /Applications(管理员账户可写),最后 ~/Applications(安装脚本也装这里)。
fn applications_target() -> PathBuf {
    let home_apps = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Applications"));
    let candidates: Vec<PathBuf> =
        [Some(PathBuf::from("/Applications")), home_apps.clone()].into_iter().flatten().collect();
    if let Some(dir) = candidates.iter().find(|d| {
        plist_value(&d.join("gtree.app"), "CFBundleIdentifier").is_ok_and(|id| id == RELEASE_BUNDLE_ID)
    }) {
        return dir.join("gtree.app");
    }
    let writable = |d: &Path| {
        let probe = d.join(format!(".gtree-probe-{}", std::process::id()));
        let ok = std::fs::create_dir(&probe).is_ok();
        let _ = std::fs::remove_dir(&probe);
        ok
    };
    let dir = if writable(Path::new("/Applications")) {
        PathBuf::from("/Applications")
    } else {
        home_apps.unwrap_or_else(|| PathBuf::from("/Applications"))
    };
    dir.join("gtree.app")
}

/// 把(被 macOS 转移出去运行的)`bundle` 复制进应用程序文件夹,返回新位置;调用方负责从那里重启。
///
/// 下载处那份原件不动 —— 删它得访问「下载」文件夹,会弹系统权限框。
pub fn move_to_applications(bundle: &Path) -> Result<PathBuf> {
    let target = applications_target();
    let parent = target.parent().ok_or_else(|| anyhow!(t().cards.err_bundle_path))?;
    std::fs::create_dir_all(parent)
        .with_context(|| (t().cards.err_not_writable)(&parent.display().to_string()))?;
    let staging = parent.join(format!(".gtree-move-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)
        .with_context(|| (t().cards.err_not_writable)(&parent.display().to_string()))?;
    let result = (|| {
        let copy = staging.join("gtree.app");
        if !Command::new("ditto").arg(bundle).arg(&copy).status()?.success() {
            bail!(t().cards.err_copy_app);
        }
        // 复制保留了隔离属性,不去掉的话从新位置打开还会被转移。首次打开时 Gatekeeper 已经放行过它
        let _ = Command::new("xattr").args(["-dr", "com.apple.quarantine"]).arg(&copy).status();
        swap_in(&copy, &target, &staging)
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result.map(|()| target)
}

/// 等当前进程退出后重新打开 `bundle`。调用后应立刻退出应用。
pub fn relaunch_after_exit(bundle: &Path) -> Result<()> {
    Command::new("/bin/sh")
        .args([
            "-c",
            r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; open "$2""#,
            "sh",
            &std::process::id().to_string(),
        ])
        .arg(bundle)
        .spawn()
        .context(t().cards.err_relaunch)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order() {
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("v1.0.0", "0.99.99"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        // 格式不认识的一律不更新,宁可不升也别乱升
        assert!(!is_newer("0.2.0-beta", "0.1.0"));
        assert!(!is_newer("0.2", "0.1.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }

    #[test]
    fn bundle_from_exe() {
        assert_eq!(
            bundle_of(Path::new("/Users/a/Applications/gtree.app/Contents/MacOS/gtree")),
            Some(PathBuf::from("/Users/a/Applications/gtree.app"))
        );
        assert_eq!(bundle_of(Path::new("/repo/target/release/gtree")), None);
    }

    #[test]
    fn translocated_bundle() {
        assert!(is_translocated(Path::new(
            "/private/var/folders/z7/g3w5/T/AppTranslocation/8253A4C9-4E1F/d/gtree.app"
        )));
        assert!(!is_translocated(Path::new("/Applications/gtree.app")));
    }

    /// 端到端走一遍 install:做一个假的新版 .app、压包、写清单(file:// 地址),
    /// 替换掉假的旧版。只在 macOS 上跑(要 ditto / plutil)。
    #[cfg(target_os = "macos")]
    #[test]
    fn install_replaces_bundle() {
        let root = std::env::temp_dir().join(format!("gtree-updater-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let make_app = |dir: &Path, version: &str| {
            let contents = dir.join("gtree.app/Contents");
            std::fs::create_dir_all(contents.join("MacOS")).unwrap();
            std::fs::write(contents.join("MacOS/gtree"), version).unwrap();
            std::fs::write(
                contents.join("Info.plist"),
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{RELEASE_BUNDLE_ID}</string>
<key>CFBundleShortVersionString</key><string>{version}</string>
</dict></plist>"#
                ),
            )
            .unwrap();
        };
        let installed = root.join("Applications");
        let build = root.join("build");
        make_app(&installed, "0.1.0");
        make_app(&build, "9.9.9");

        let zip = root.join("gtree.zip");
        assert!(Command::new("ditto")
            .args(["-c", "-k", "--keepParent"])
            .arg(build.join("gtree.app"))
            .arg(&zip)
            .status()
            .unwrap()
            .success());
        let asset = Asset {
            url: format!("file://{}", zip.display()),
            sha256: sha256_of(&zip).unwrap(),
        };
        let manifest = Manifest {
            version: "9.9.9".into(),
            notes: String::new(),
            assets: [(std::env::consts::ARCH.to_string(), asset.clone())].into(),
        };

        // 校验和不对:拒绝,旧版原样保留
        let bad = Manifest {
            assets: [(
                std::env::consts::ARCH.to_string(),
                Asset { sha256: "00".into(), ..asset },
            )]
            .into(),
            ..manifest.clone()
        };
        let bundle = installed.join("gtree.app");
        assert!(install(&bad, &bundle).is_err());
        assert_eq!(std::fs::read_to_string(bundle.join("Contents/MacOS/gtree")).unwrap(), "0.1.0");

        install(&manifest, &bundle).unwrap();
        assert_eq!(std::fs::read_to_string(bundle.join("Contents/MacOS/gtree")).unwrap(), "9.9.9");
        // 临时目录收拾干净,不在 Applications 里留垃圾
        let leftovers: Vec<_> = std::fs::read_dir(&installed).unwrap().collect();
        assert_eq!(leftovers.len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }
}
