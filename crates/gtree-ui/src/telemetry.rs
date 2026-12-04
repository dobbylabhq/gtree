//! 匿名使用统计:只随「检查更新」带上几个请求头,不另发请求。
//!
//! 带的是:随机设备 id(`~/.gtree/device-id`,首次生成,和人、机器都对不上)、版本、架构、
//! macOS 版本。服务端(`infra/dl-worker/`)据此算日活、新增、版本分布。
//! **不带**代码、路径、仓库名、提问、git 配置里的任何东西。
//!
//! 关掉:环境变量 `GTREE_NO_TELEMETRY=1`,或建一个空文件 `~/.gtree/telemetry-off`
//! (设置面板 ⌘, 里的开关就是改这个文件;首次启动的告知卡片只有「知道了」,不放关闭按钮)。关掉后照常检查更新,只是不带这些头。
//!
//! **先告知、后上报**:告知卡片显示过(`~/.gtree/telemetry-notice-shown`)之前一个头都不带。

use std::path::PathBuf;
use std::process::Command;

fn gtree_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".gtree"))
}

fn notice_marker() -> Option<PathBuf> {
    Some(gtree_dir()?.join("telemetry-notice-shown"))
}

/// 还没给用户看过告知卡片(且统计没被关掉)。
pub fn notice_pending() -> bool {
    enabled() && notice_marker().is_some_and(|p| !p.exists())
}

/// 卡片已经显示 —— 从此可以上报。
pub fn mark_notice_shown() {
    if let Some(p) = notice_marker() {
        let _ = p.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(p, "");
    }
}

/// 设置面板的开关。打开时顺带记下「已告知」—— 用户都在设置里主动打开了,不必再弹卡片。
pub fn set_enabled(on: bool) {
    let Some(dir) = gtree_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let off = dir.join("telemetry-off");
    if on {
        let _ = std::fs::remove_file(off);
        mark_notice_shown();
    } else {
        let _ = std::fs::write(off, "");
    }
}

pub fn enabled() -> bool {
    std::env::var_os("GTREE_NO_TELEMETRY").is_none()
        && gtree_dir().is_some_and(|d| !d.join("telemetry-off").exists())
}

/// 读设备 id,没有就生成一个(16 字节随机数的十六进制)。失败返回 None —— 统计是可有可无的。
fn device_id() -> Option<String> {
    let path = gtree_dir()?.join("device-id");
    if let Ok(id) = std::fs::read_to_string(&path) {
        let id = id.trim();
        if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(id.to_string());
        }
    }
    let mut buf = [0u8; 16];
    use std::io::Read;
    std::fs::File::open("/dev/urandom").ok()?.read_exact(&mut buf).ok()?;
    let id: String = buf.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(&path, &id).ok()?;
    Some(id)
}

fn os_version() -> Option<String> {
    let out = Command::new("sw_vers").arg("-productVersion").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// 给 curl 的 `-H` 参数。关了统计或拿不到设备 id 时为空。
pub fn update_check_headers() -> Vec<String> {
    if !enabled() || notice_marker().is_none_or(|p| !p.exists()) {
        return Vec::new();
    }
    let Some(id) = device_id() else { return Vec::new() };
    let mut h = vec![
        format!("X-Gtree-Device: {id}"),
        format!("X-Gtree-Version: {}", crate::updater::CURRENT_VERSION),
        format!("X-Gtree-Arch: {}", std::env::consts::ARCH),
    ];
    if let Some(os) = os_version() {
        h.push(format!("X-Gtree-Os: {os}"));
    }
    h
}
