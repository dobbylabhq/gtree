//! 直接调 `objc_msgSend` 的几个小工具。
//!
//! 为什么不用 objc2 的 `msg_send!`:设备的 IO 端口是跨进程代理对象(方法靠转发实现),
//! objc2 在 debug 构建里会先查方法签名,查不到就 panic;而它的全局开关会连 gtree 其余部分的检查一起关掉。
//! 这里的调用很少,手写转型最直接。所有调用前都先 `responds` 兜底 —— 私有框架随 Xcode 升级会变。

use std::ffi::{c_char, c_void, CStr, CString};

pub type Id = *mut c_void;
pub type Sel = *const c_void;

#[link(name = "objc")]
extern "C" {
    fn objc_msgSend();
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_getClass(name: *const c_char) -> Id;
}

pub fn sel(name: &str) -> Sel {
    let c = CString::new(name).unwrap();
    unsafe { sel_registerName(c.as_ptr()) }
}

pub fn class(name: &str) -> Option<Id> {
    let c = CString::new(name).unwrap();
    let p = unsafe { objc_getClass(c.as_ptr()) };
    (!p.is_null()).then_some(p)
}

/// 把 `objc_msgSend` 转成指定签名的函数指针(参数 / 返回值特殊的调用自己转)。
pub unsafe fn msg_send_fn<F: Copy>() -> F {
    let p = objc_msgSend as *const ();
    std::mem::transmute_copy(&p)
}

/// `[obj sel]`,返回对象。
pub unsafe fn send0(obj: Id, s: &str) -> Id {
    let f: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s))
}

/// `[obj sel:a error:&err]` 这类「最后一个参数是 NSError**」的调用。
pub unsafe fn send1_err(obj: Id, s: &str, a: Id) -> Result<Id, String> {
    let f: unsafe extern "C" fn(Id, Sel, Id, *mut Id) -> Id = std::mem::transmute(objc_msgSend as *const ());
    let mut err: Id = std::ptr::null_mut();
    let r = f(obj, sel(s), a, &mut err);
    if r.is_null() { Err(describe(err)) } else { Ok(r) }
}

/// `[obj selWithError:&err]`。
pub unsafe fn send_err(obj: Id, s: &str) -> Result<Id, String> {
    let f: unsafe extern "C" fn(Id, Sel, *mut Id) -> Id = std::mem::transmute(objc_msgSend as *const ());
    let mut err: Id = std::ptr::null_mut();
    let r = f(obj, sel(s), &mut err);
    if r.is_null() { Err(describe(err)) } else { Ok(r) }
}

/// 返回整数(NSUInteger / unsigned short 等都按 u64 取低位)。
pub unsafe fn send_u64(obj: Id, s: &str) -> u64 {
    let f: unsafe extern "C" fn(Id, Sel) -> u64 = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s))
}

pub unsafe fn send_f32(obj: Id, s: &str) -> f32 {
    let f: unsafe extern "C" fn(Id, Sel) -> f32 = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel(s))
}

/// 持有一个对象(`retain`);配对的 [`release`] 在持有者 Drop 时调。
pub unsafe fn retain(obj: Id) -> Id {
    if obj.is_null() { obj } else { send0(obj, "retain") }
}

pub unsafe fn release(obj: Id) {
    if !obj.is_null() {
        send0(obj, "release");
    }
}

pub unsafe fn responds(obj: Id, s: &str) -> bool {
    if obj.is_null() {
        return false;
    }
    let f: unsafe extern "C" fn(Id, Sel, Sel) -> i8 = std::mem::transmute(objc_msgSend as *const ());
    f(obj, sel("respondsToSelector:"), sel(s)) != 0
}

/// NSArray → Vec。
pub unsafe fn array(arr: Id) -> Vec<Id> {
    if arr.is_null() {
        return Vec::new();
    }
    let n = send_u64(arr, "count");
    let f: unsafe extern "C" fn(Id, Sel, u64) -> Id = std::mem::transmute(objc_msgSend as *const ());
    (0..n).map(|i| f(arr, sel("objectAtIndex:"), i)).collect()
}

pub unsafe fn nsstring(s: &str) -> Id {
    let c = CString::new(s).unwrap();
    let f: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id = std::mem::transmute(objc_msgSend as *const ());
    f(class("NSString").unwrap(), sel("stringWithUTF8String:"), c.as_ptr())
}

pub unsafe fn string(obj: Id) -> String {
    if obj.is_null() {
        return String::new();
    }
    let p = send0(obj, "UTF8String") as *const c_char;
    if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
}

unsafe fn describe(err: Id) -> String {
    if err.is_null() { "unknown error".into() } else { string(send0(err, "localizedDescription")) }
}

/// dlopen 一次;失败返回 dlerror 的内容。
pub fn dlopen(path: &str) -> Result<(), String> {
    let c = CString::new(path).unwrap();
    let h = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
    if h.is_null() {
        let e = unsafe { libc::dlerror() };
        let msg = if e.is_null() { String::new() } else { unsafe { CStr::from_ptr(e) }.to_string_lossy().into_owned() };
        Err(format!("dlopen {path}: {msg}"))
    } else {
        Ok(())
    }
}

/// 用 autorelease pool 包一段调用 —— 在后台线程里反复调 ObjC,不包的话临时对象一直不释放。
pub fn autoreleasepool<T>(f: impl FnOnce() -> T) -> T {
    extern "C" {
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(p: *mut c_void);
    }
    unsafe {
        let p = objc_autoreleasePoolPush();
        let r = f();
        objc_autoreleasePoolPop(p);
        r
    }
}
