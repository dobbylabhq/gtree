//! 远程访问开着时别让电脑睡着(B13「电脑别睡」)。
//!
//! 人在手机上看 / 指挥 agent 时,Mac 常常放在一边没人碰 —— 系统空闲睡眠一来,远程连接断了,agent 也停了。
//! 做法同 `caffeinate -i`:IOKit 的电源断言 `PreventUserIdleSystemSleep`(只挡**空闲**睡眠:合盖、手动睡眠、
//! 电量过低照常睡;屏幕照常熄灭)。不需要任何额外权限。
//!
//! 什么时候挡:远程服务开着,**并且**有手机连着、或者有 agent 正在干活(在干活 / 跑工具)。都没有就立刻放开 ——
//! 平时开着远程访问也不影响电脑正常睡眠。判断搭 `agent_watch` 每 2 秒那一轮扫描,不另起循环。

use std::sync::Mutex;

/// 现在持有的断言 id(None = 没挡)。
static HELD: Mutex<Option<u32>> = Mutex::new(None);

/// 按需持有 / 放开断言。重复调用同一个值不做事。
pub(crate) fn set(on: bool) {
    let Ok(mut held) = HELD.lock() else { return };
    match (on, *held) {
        (true, None) => {
            if let Some(id) = imp::create() {
                tracing::info!("keep-awake: preventing idle sleep");
                *held = Some(id);
            }
        }
        (false, Some(id)) => {
            imp::release(id);
            tracing::info!("keep-awake: released");
            *held = None;
        }
        _ => {}
    }
}

/// 是不是正挡着(设置里显示用)。
#[allow(dead_code)]
pub(crate) fn active() -> bool {
    HELD.lock().map(|h| h.is_some()).unwrap_or(false)
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{c_char, c_void, CString};

    type CFStringRef = *const c_void;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    /// kIOPMAssertionLevelOn
    const LEVEL_ON: u32 = 255;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> CFStringRef;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPMAssertionCreateWithName(kind: CFStringRef, level: u32, name: CFStringRef, id: *mut u32) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    fn cfstr(s: &str) -> Option<CFStringRef> {
        let c = CString::new(s).ok()?;
        // SAFETY: c 是以 NUL 结尾的 UTF-8;返回的 CFString 由调用方 CFRelease
        let r = unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), K_CF_STRING_ENCODING_UTF8) };
        (!r.is_null()).then_some(r)
    }

    pub(super) fn create() -> Option<u32> {
        let kind = cfstr("PreventUserIdleSystemSleep")?;
        // 活动监视器 / `pmset -g assertions` 里显示的原因
        let Some(name) = cfstr("gtree: remote access is in use (phone connected or an agent is working)") else {
            // SAFETY: kind 是上面建的 CFString
            unsafe { CFRelease(kind) };
            return None;
        };
        let mut id: u32 = 0;
        // SAFETY: 两个 CFString 有效,id 是可写的 u32;用完各自 CFRelease
        let r = unsafe { IOPMAssertionCreateWithName(kind, LEVEL_ON, name, &mut id) };
        unsafe {
            CFRelease(kind);
            CFRelease(name);
        }
        (r == 0).then_some(id)
    }

    pub(super) fn release(id: u32) {
        // SAFETY: id 来自 IOPMAssertionCreateWithName
        unsafe {
            IOPMAssertionRelease(id);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    pub(super) fn create() -> Option<u32> {
        None
    }
    pub(super) fn release(_id: u32) {}
}

#[cfg(test)]
mod tests {
    #[test]
    fn hold_and_release() {
        super::set(true);
        #[cfg(target_os = "macos")]
        assert!(super::active(), "macOS 上应当拿得到断言");
        super::set(true); // 重复不再建
        super::set(false);
        assert!(!super::active());
    }
}
