//! 调试 / 截图实例「后台启动」:不激活应用、不抢焦点,窗口也不盖到用户正在用的窗口上面。
//!
//! 开发时 `scripts/dev.sh` 改一次代码就重启一次窗口、截图实例一会儿起一个 —— 以前每次都 `activate`
//! 到最前,用户在别的 App 里打字打到一半被打断(用户报过)。这几种启动方式一律后台:
//! - `GTREE_BACKGROUND=1`(`scripts/dev.sh` 默认设上;`GTREE_BACKGROUND=0` 反过来强制前台);
//! - `GTREE_DEV_DIR`(dev.sh 的常驻调试窗口);
//! - `--snapshot <png>` 一次性截图;
//! - 任何 `GTREE_DEBUG_*` 调试开关。
//!
//! 正式版 / gtree Dev 双击、`open`、自更新后重启都不带这些,照旧激活到前台。
//!
//! 窗口为什么不能干脆 `orderBack`:GPUI 在窗口被**完全**挡住时停掉 display link(不再画),截出来是旧图或白图。
//! 所以放在「用户当前最前面那个窗口」的正下方 —— 不挡用户,露出来的部分照常合成、照常画。

/// 这次启动要不要后台。
pub fn enabled() -> bool {
    decide(
        std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().unwrap_or_default()))),
        std::env::args(),
    )
}

/// 只管启动时建的第一个窗口:之后用户点 Dock 重新打开的窗口是他自己要的,照常到前台。
pub fn for_launch_window() -> bool {
    static TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    !TAKEN.swap(true, std::sync::atomic::Ordering::Relaxed) && enabled()
}

fn decide(vars: impl Iterator<Item = (String, String)>, mut args: impl Iterator<Item = String>) -> bool {
    let mut debug = false;
    for (k, v) in vars {
        match k.as_str() {
            "GTREE_BACKGROUND" => return !matches!(v.trim(), "0" | "false" | ""),
            "GTREE_DEV_DIR" => debug = true,
            _ if k.starts_with("GTREE_DEBUG_") => debug = true,
            _ => {}
        }
    }
    debug || args.any(|a| a == "--snapshot")
}

/// 把刚建好、还没上屏(`show: false`)的窗口放到别的 App 最前面那个普通窗口的正下方。
/// 找不到别人的窗口(桌面上什么都没开)就正常上屏 —— 反正挡不着谁。不激活应用。
#[cfg(target_os = "macos")]
pub fn order_in_behind_front_window() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSWindowOrderingMode};
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let below = front_window_of_other_apps();
    for w in app.windows().iter() {
        let f = w.frame();
        // 只动主窗口这种还没上屏的大窗,别碰菜单、提示这些小窗
        if w.isVisible() || f.size.width < 200. || f.size.height < 200. {
            continue;
        }
        match below {
            Some(n) => w.orderWindow_relativeTo(NSWindowOrderingMode::Below, n),
            None => w.orderFront(None),
        }
    }
}

/// 屏幕上最前面的那个别人的普通窗口(layer 0)的窗口号。窗口号、层级、进程号不需要「屏幕录制」权限(只有标题要)。
#[cfg(target_os = "macos")]
fn front_window_of_other_apps() -> Option<isize> {
    use std::ffi::c_void;
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *const c_void;
        static kCGWindowLayer: *const c_void;
        static kCGWindowOwnerPID: *const c_void;
        static kCGWindowNumber: *const c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFArrayGetCount(a: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(a: *const c_void, i: isize) -> *const c_void;
        fn CFDictionaryGetValue(d: *const c_void, key: *const c_void) -> *const c_void;
        fn CFNumberGetValue(n: *const c_void, ty: isize, out: *mut c_void) -> bool;
        fn CFRelease(cf: *const c_void);
    }
    const ON_SCREEN_ONLY: u32 = 1 << 0;
    const EXCLUDE_DESKTOP: u32 = 1 << 4;
    const SINT64: isize = 4;
    let num = |d: *const c_void, key: *const c_void| -> Option<i64> {
        let v = unsafe { CFDictionaryGetValue(d, key) };
        let mut out = 0i64;
        (!v.is_null() && unsafe { CFNumberGetValue(v, SINT64, &mut out as *mut i64 as *mut c_void) }).then_some(out)
    };
    let me = std::process::id() as i64;
    unsafe {
        let list = CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0);
        if list.is_null() {
            return None;
        }
        let mut found = None;
        // 列表按前后顺序排,第一个 layer 0、不是自己的就是用户眼前那个
        for i in 0..CFArrayGetCount(list) {
            let d = CFArrayGetValueAtIndex(list, i);
            if num(d, kCGWindowLayer) == Some(0) && num(d, kCGWindowOwnerPID).is_some_and(|p| p != me) {
                found = num(d, kCGWindowNumber).map(|n| n as isize);
                break;
            }
        }
        CFRelease(list);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::decide;

    fn run(vars: &[(&str, &str)], args: &[&str]) -> bool {
        decide(
            vars.iter().map(|(k, v)| (k.to_string(), v.to_string())),
            args.iter().map(|a| a.to_string()),
        )
    }

    #[test]
    fn normal_launch_is_foreground() {
        assert!(!run(&[("HOME", "/x")], &["gtree"]));
        assert!(!run(&[], &["gtree", "--repo", "/r"]));
    }

    #[test]
    fn debug_launches_are_background() {
        assert!(run(&[("GTREE_DEV_DIR", "/d")], &["gtree"]));
        assert!(run(&[("GTREE_DEBUG_CLICK", "1,2")], &["gtree"]));
        assert!(run(&[], &["gtree", "--snapshot", "/x.png"]));
        assert!(run(&[("GTREE_BACKGROUND", "1")], &["gtree"]));
    }

    #[test]
    fn explicit_switch_wins() {
        assert!(!run(&[("GTREE_DEV_DIR", "/d"), ("GTREE_BACKGROUND", "0")], &["gtree", "--snapshot", "/x.png"]));
        assert!(!run(&[("GTREE_BACKGROUND", "false")], &["gtree"]));
    }
}
