//! 从设备读无障碍树(macOS 专用,私有框架 AccessibilityPlatformTranslation + CoreSimulator)。
//!
//! 做法参考开源的 idb(FBSimulatorControl 的 Accessibility,MIT),也是 Xcode 自带的模拟器读无障碍信息的路:
//! - `AXPTranslator`(进程内单例)把设备里 App 的无障碍元素翻译成 macOS 风格的 `AXPMacPlatformElement`,
//!   属性(角色、文字、frame、子元素…)是**懒取**的:每读一个属性,它就同步回调我们的「桥接代理」要一次数据;
//! - 代理(运行时建的类 `GtreeAXBridgeDelegate`)把请求交给 `-[SimDevice sendAccessibilityRequestAsync:completionQueue:completionHandler:]`,
//!   设备里的 CoreSimulatorBridge 去问 App,异步回来 —— 代理在这里**阻塞等**(最多 [`REQUEST_TIMEOUT`]),所以绝不能在主线程上读;
//! - 翻译器是单例、内部不加锁,所有读取都在 [`AX_LOCK`] 里串行做。
//!
//! 每个元素对象都要带 token(`translation.bridgeDelegateToken`),回调靠它知道是哪台设备 —— 我们直接用 UDID 当 token。

use crate::ax::{Element, Rect};
use crate::objc::{self, Id};
use anyhow::{anyhow, bail, Result};
use block2::{ManualBlockEncoding, RcBlock};
use objc2::encode::{Encode, Encoding};
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, Sel};
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::Duration;

const APT: &str = "/System/Library/PrivateFrameworks/AccessibilityPlatformTranslation.framework/AccessibilityPlatformTranslation";
/// 单个属性请求最多等多久。App 卡住(断点、主线程忙)时不答,超时后当作「没有值」。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
/// 树的上限:防止病态的界面把一次读取拖死。
const MAX_DEPTH: usize = 40;
const MAX_NODES: usize = 1500;

/// 翻译器是进程内单例、不加锁,一次只让一个读取用它。
static AX_LOCK: Mutex<()> = Mutex::new(());

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CGPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CGSize {
    w: f64,
    h: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CGRect {
    origin: CGPoint,
    size: CGSize,
}
// SAFETY: 与 CoreGraphics 的同名结构体布局一致(两个 / 四个 f64)
unsafe impl Encode for CGPoint {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for CGSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl Encode for CGRect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[CGPoint::ENCODING, CGSize::ENCODING]);
}

type Obj = *mut AnyObject;

/// 代理回调返回的 block:`AXPTranslatorResponse *(^)(AXPTranslatorRequest *)`。
struct CallbackEncoding;
// SAFETY: 编码与参数 / 返回类型一致(对象指针)
unsafe impl ManualBlockEncoding for CallbackEncoding {
    type Arguments = (Obj,);
    type Return = Obj;
    const ENCODING_CSTR: &'static CStr = c"@16@?0@8";
}

/// `sendAccessibilityRequestAsync:` 的完成回调:`void (^)(AXPTranslatorResponse *)`。
struct CompletionEncoding;
// SAFETY: 同上
unsafe impl ManualBlockEncoding for CompletionEncoding {
    type Arguments = (Obj,);
    type Return = ();
    const ENCODING_CSTR: &'static CStr = c"v16@?0@8";
}

extern "C" {
    fn dispatch_queue_create(label: *const c_char, attr: *mut c_void) -> *mut c_void;
    fn objc_autorelease(obj: Id) -> Id;
}

/// UDID → 设备对象(retain 着,进程内一直留着;设备重启后对象不变)。
fn devices() -> &'static Mutex<HashMap<String, usize>> {
    static D: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    D.get_or_init(Default::default)
}

fn device_for(udid: &str) -> Result<Id> {
    let mut map = devices().lock().map_err(|_| anyhow!("ax lock poisoned"))?;
    if let Some(d) = map.get(udid) {
        return Ok(*d as Id);
    }
    let d = crate::display::find_device(udid)?;
    unsafe {
        if !objc::responds(d, "sendAccessibilityRequestAsync:completionQueue:completionHandler:") {
            objc::release(d);
            bail!("this Xcode's CoreSimulator has no accessibility requests");
        }
    }
    map.insert(udid.to_string(), d as usize);
    Ok(d)
}

fn completion_queue() -> usize {
    static Q: OnceLock<usize> = OnceLock::new();
    *Q.get_or_init(|| unsafe { dispatch_queue_create(c"gtree.sim.ax".as_ptr(), std::ptr::null_mut()) as usize })
}

fn empty_response() -> Obj {
    unsafe {
        match objc::class("AXPTranslatorResponse") {
            Some(c) if objc::responds(c, "emptyResponse") => objc::send0(c, "emptyResponse") as Obj,
            _ => std::ptr::null_mut(),
        }
    }
}

/// 把一个翻译请求发给设备,等它答。没答(超时、设备不认)返回空响应,翻译器会当作「没有值」。
fn forward(udid: &str, req: Obj) -> Obj {
    let Ok(device) = device_for(udid) else { return empty_response() };
    let (tx, rx) = mpsc::channel::<usize>();
    let done = RcBlock::with_encoding::<_, _, _, CompletionEncoding>(move |resp: Obj| {
        // 回调结束后对方不再持有它:先 retain,等的那边负责 autorelease
        let _ = tx.send(unsafe { objc::retain(resp as Id) } as usize);
    });
    let f: unsafe extern "C" fn(Id, objc::Sel, Obj, *mut c_void, *mut c_void) = unsafe { objc::msg_send_fn() };
    let sent = objc2::exception::catch(std::panic::AssertUnwindSafe(|| unsafe {
        f(
            device,
            objc::sel("sendAccessibilityRequestAsync:completionQueue:completionHandler:"),
            req,
            completion_queue() as *mut c_void,
            RcBlock::as_ptr(&done) as *mut c_void,
        )
    }));
    if sent.is_err() {
        return empty_response();
    }
    match rx.recv_timeout(REQUEST_TIMEOUT) {
        Ok(p) if p != 0 => unsafe { objc_autorelease(p as Id) as Obj },
        _ => {
            tracing::debug!("ax request timed out");
            empty_response()
        }
    }
}

/// 桥接代理的三个方法(`AXPTranslationTokenDelegateHelper` 协议)。
unsafe extern "C-unwind" fn delegate_callback(_this: Obj, _cmd: Sel, token: Obj) -> Obj {
    let udid = objc::string(token as Id);
    let block = RcBlock::with_encoding::<_, _, _, CallbackEncoding>(move |req: Obj| {
        if req.is_null() { empty_response() } else { forward(&udid, req) }
    });
    // 方法返回的对象按惯例是 autorelease 的
    objc_autorelease(RcBlock::into_raw(block) as Id) as Obj
}

unsafe extern "C-unwind" fn delegate_convert_frame(_this: Obj, _cmd: Sel, rect: CGRect, _token: Obj) -> CGRect {
    // 不换坐标系:翻译器给的就是设备屏幕上的「点」(左上角为原点),和截图、点击同一套
    rect
}

unsafe extern "C-unwind" fn delegate_root_parent(_this: Obj, _cmd: Sel, _token: Obj) -> Obj {
    std::ptr::null_mut()
}

/// 加载框架、建代理类、配好翻译器(进程内一次)。返回翻译器。
fn translator() -> Result<Id> {
    static T: OnceLock<Result<usize, String>> = OnceLock::new();
    T.get_or_init(|| {
        crate::display::load_frameworks().map_err(|e| e.to_string())?;
        objc::dlopen(APT)?;
        unsafe {
            let cls = objc::class("AXPTranslator").ok_or("AXPTranslator missing")?;
            if !objc::responds(cls, "sharedInstance") {
                return Err("AXPTranslator has no sharedInstance".into());
            }
            let t = objc::send0(cls, "sharedInstance");
            for s in ["setBridgeTokenDelegate:", "setSupportsDelegateTokens:", "frontmostApplicationWithDisplayId:bridgeDelegateToken:", "macPlatformElementFromTranslation:"] {
                if !objc::responds(t, s) {
                    return Err(format!("AXPTranslator has no {s}"));
                }
            }
            let delegate_cls = delegate_class()?;
            let delegate = objc::send0(objc::send0(delegate_cls as *const AnyClass as Id, "alloc"), "init");
            // 翻译器对代理是弱引用:这个对象永远不释放
            let set_obj: unsafe extern "C" fn(Id, objc::Sel, Id) = objc::msg_send_fn();
            let set_bool: unsafe extern "C" fn(Id, objc::Sel, i8) = objc::msg_send_fn();
            set_obj(t, objc::sel("setBridgeTokenDelegate:"), delegate);
            set_bool(t, objc::sel("setSupportsDelegateTokens:"), 1);
            if objc::responds(t, "setAccessibilityEnabled:") {
                set_bool(t, objc::sel("setAccessibilityEnabled:"), 1);
            }
            Ok(t as usize)
        }
    })
    .clone()
    .map(|t| t as Id)
    .map_err(|e| anyhow!(e))
}

fn delegate_class() -> Result<&'static AnyClass, String> {
    let name = c"GtreeAXBridgeDelegate";
    if let Some(c) = AnyClass::get(name) {
        return Ok(c);
    }
    let superclass = AnyClass::get(c"NSObject").ok_or("NSObject missing")?;
    let mut b = ClassBuilder::new(name, superclass).ok_or("could not declare delegate class")?;
    unsafe {
        b.add_method(
            Sel::register(c"accessibilityTranslationDelegateBridgeCallbackWithToken:"),
            delegate_callback as unsafe extern "C-unwind" fn(Obj, Sel, Obj) -> Obj,
        );
        b.add_method(
            Sel::register(c"accessibilityTranslationConvertPlatformFrameToSystem:withToken:"),
            delegate_convert_frame as unsafe extern "C-unwind" fn(Obj, Sel, CGRect, Obj) -> CGRect,
        );
        b.add_method(
            Sel::register(c"accessibilityTranslationRootParentWithToken:"),
            delegate_root_parent as unsafe extern "C-unwind" fn(Obj, Sel, Obj) -> Obj,
        );
    }
    Ok(b.register())
}

/// 接住 ObjC 异常(设备关机、翻译器内部出错),变成错误。
fn catch<T>(f: impl FnOnce() -> T) -> Result<T> {
    objc2::exception::catch(std::panic::AssertUnwindSafe(f)).map_err(|e| anyhow!("accessibility exception: {e:?}"))
}

unsafe fn set_token(translation: Id, token: Id) {
    if objc::responds(translation, "setBridgeDelegateToken:") {
        let f: unsafe extern "C" fn(Id, objc::Sel, Id) = objc::msg_send_fn();
        f(translation, objc::sel("setBridgeDelegateToken:"), token);
    }
}

/// 翻译对象 → 平台元素(带上 token)。
unsafe fn platform_element(t: Id, translation: Id, token: Id) -> Id {
    if translation.is_null() {
        return translation;
    }
    set_token(translation, token);
    let f: unsafe extern "C" fn(Id, objc::Sel, Id) -> Id = objc::msg_send_fn();
    let el = f(t, objc::sel("macPlatformElementFromTranslation:"), translation);
    if !el.is_null() && objc::responds(el, "translation") {
        set_token(objc::send0(el, "translation"), token);
    }
    el
}

unsafe fn str_attr(el: Id, s: &str) -> String {
    if !objc::responds(el, s) {
        return String::new();
    }
    let v = objc::send0(el, s);
    if v.is_null() {
        return String::new();
    }
    // value 可能是 NSNumber(开关、滑块)或富文本:一律取 description
    let is_str: unsafe extern "C" fn(Id, objc::Sel, Id) -> i8 = objc::msg_send_fn();
    let ns_string = objc::class("NSString").unwrap_or(std::ptr::null_mut());
    if is_str(v, objc::sel("isKindOfClass:"), ns_string) != 0 {
        objc::string(v)
    } else if objc::responds(v, "string") {
        objc::string(objc::send0(v, "string"))
    } else {
        objc::string(objc::send0(v, "description"))
    }
}

unsafe fn frame_of(el: Id) -> Rect {
    if !objc::responds(el, "accessibilityFrame") {
        return Rect::default();
    }
    #[cfg(target_arch = "aarch64")]
    let r = {
        let f: unsafe extern "C" fn(Id, objc::Sel) -> CGRect = objc::msg_send_fn();
        f(el, objc::sel("accessibilityFrame"))
    };
    #[cfg(not(target_arch = "aarch64"))]
    let r = {
        // x86_64 上大于 16 字节的结构体返回值走 objc_msgSend_stret
        extern "C" {
            fn objc_msgSend_stret();
        }
        let f: unsafe extern "C" fn(Id, objc::Sel) -> CGRect = std::mem::transmute(objc_msgSend_stret as *const ());
        f(el, objc::sel("accessibilityFrame"))
    };
    Rect { x: r.origin.x as f32, y: r.origin.y as f32, w: r.size.w as f32, h: r.size.h as f32 }
}

unsafe fn bool_attr(el: Id, s: &str, default: bool) -> bool {
    if !objc::responds(el, s) {
        return default;
    }
    let f: unsafe extern "C" fn(Id, objc::Sel) -> i8 = objc::msg_send_fn();
    f(el, objc::sel(s)) != 0
}

unsafe fn read_one(el: Id, depth: usize) -> Element {
    Element {
        role: str_attr(el, "accessibilityRole"),
        subrole: str_attr(el, "accessibilitySubrole"),
        label: str_attr(el, "accessibilityLabel"),
        value: str_attr(el, "accessibilityValue"),
        identifier: str_attr(el, "accessibilityIdentifier"),
        frame: frame_of(el),
        enabled: bool_attr(el, "isAccessibilityEnabled", true),
        depth,
    }
}

unsafe fn walk(el: Id, token: Id, depth: usize, out: &mut Vec<Element>) {
    if el.is_null() || out.len() >= MAX_NODES {
        return;
    }
    out.push(read_one(el, depth));
    if depth >= MAX_DEPTH || !objc::responds(el, "accessibilityChildren") {
        return;
    }
    for child in objc::array(objc::send0(el, "accessibilityChildren")) {
        if objc::responds(child, "translation") {
            set_token(objc::send0(child, "translation"), token);
        }
        walk(child, token, depth + 1, out);
    }
}

/// 前台 App 的整棵无障碍树,先序遍历(第一个是 App 本身,`depth` 0)。设备要已启动。
/// 会阻塞(每个属性一次往返设备,一屏几十个元素约几十到几百毫秒),别在主线程调。
pub fn describe(udid: &str) -> Result<Vec<Element>> {
    let _g = AX_LOCK.lock().map_err(|_| anyhow!("ax lock poisoned"))?;
    let t = translator()?;
    device_for(udid)?;
    objc::autoreleasepool(|| unsafe {
        let token = objc::nsstring(udid);
        catch(|| {
            let f: unsafe extern "C" fn(Id, objc::Sel, u32, Id) -> Id = objc::msg_send_fn();
            let app = f(t, objc::sel("frontmostApplicationWithDisplayId:bridgeDelegateToken:"), 0, token);
            if app.is_null() {
                bail!("no frontmost application (simulator still booting?)");
            }
            let el = platform_element(t, app, token);
            if el.is_null() {
                bail!("could not translate the frontmost application");
            }
            let mut out = Vec::new();
            walk(el, token, 0, &mut out);
            Ok(out)
        })?
    })
}

/// 屏幕上某一点(点)的元素:设备里的命中测试,拿到的是最里层的那个元素。
pub fn at_point(udid: &str, x: f32, y: f32) -> Result<Option<Element>> {
    let _g = AX_LOCK.lock().map_err(|_| anyhow!("ax lock poisoned"))?;
    let t = translator()?;
    device_for(udid)?;
    objc::autoreleasepool(|| unsafe {
        let token = objc::nsstring(udid);
        if !objc::responds(t, "objectAtPoint:displayId:bridgeDelegateToken:") {
            bail!("AXPTranslator has no objectAtPoint:displayId:bridgeDelegateToken:");
        }
        catch(|| {
            let f: unsafe extern "C" fn(Id, objc::Sel, CGPoint, u32, Id) -> Id = objc::msg_send_fn();
            let hit = f(t, objc::sel("objectAtPoint:displayId:bridgeDelegateToken:"), CGPoint { x: x as f64, y: y as f64 }, 0, token);
            let el = platform_element(t, hit, token);
            Ok((!el.is_null()).then(|| read_one(el, 0)))
        })?
    })
}
