//! 发触摸、按键、按钮(SimulatorKit 的 Indigo HID)。坐标一律用「点」。
//!
//! 做法参考开源的 idb(FBSimulatorControl/HID,MIT):
//! - 消息由 SimulatorKit 导出的 C 函数 `IndigoHIDMessageFor*` 生成(malloc 的一块内存);
//! - 发送用 SimulatorKit 里的 Swift 类 `SimDeviceLegacyHIDClient`(运行时按改编名找),
//!   `-initWithDevice:error:` 建连接(4–15ms,每台设备缓存一个),
//!   `-sendWithMessage:freeWhenDone:completionQueue:completion:` 发(消息由它 free)。
//!
//! 消息布局(4 字节对齐打包,偏移相对整条消息;Xcode 16.3 上反汇编核对过):
//! ```text
//! 0x18 u32 innerSize   0x1C u8 eventType(1 按键,2 单指,3 多指)
//! 0x20 u32 eventKind(按键 2,触摸 0xB)   0x24 u64 mach_absolute_time
//! 0x30 触摸数据:0x3C f64 x 比例,0x44 f64 y 比例 …
//! ```
//! 坑:
//! - SimulatorKit 没有生成单指消息的函数,拿多指的触点数据自己包成 0x140 字节、两份 payload 的单指消息;
//! - 拖动类事件离上一条不到 ~16ms 会被它丢掉(返回 NULL),所以滑动的中间点也发「按下」;
//! - idb 记载 Xcode 27(CoreSimulator 1155.4)起这条通道的键盘消息不生效、触摸偶尔丢,到时要换通道。

use crate::objc::{self, Id};
use anyhow::{anyhow, bail, Result};
use std::collections::HashMap;
use std::ffi::{c_void, CStr};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Home,
    Lock,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    w: f64,
    h: f64,
}

/// (按钮来源, 方向 1 按下 / 2 抬起, target)
type MsgForButton = unsafe extern "C" fn(i32, i32, i32) -> *mut u8;
/// (HID 键盘页 usage, 方向)
type MsgForKeyboard = unsafe extern "C" fn(i32, i32) -> *mut u8;
/// (点 1, 点 2(NULL = 单指), target, NSEventType, 除数, 边缘手势)
type MsgForMouse = unsafe extern "C" fn(*mut CGPoint, *mut CGPoint, u32, usize, CGSize, u32) -> *mut u8;

const BUTTON_HOME: i32 = 0x0;
const BUTTON_LOCK: i32 = 0x1;
const BUTTON_TARGET_HARDWARE: i32 = 0x33;
const TOUCH_TARGET: u32 = 0x32;
const DOWN: i32 = 1;
const UP: i32 = 2;
const MESSAGE_SIZE: usize = 0xB0;
const PAYLOAD_SIZE: usize = 0x90;
const TOUCH_SIZE: usize = 0x70;
const KEY_SHIFT: u32 = 225;
const KEY_CMD: u32 = 227;

extern "C" {
    fn mach_absolute_time() -> u64;
}

struct Fns {
    button: MsgForButton,
    keyboard: MsgForKeyboard,
    mouse: MsgForMouse,
}

fn fns() -> Result<&'static Fns> {
    static F: OnceLock<Result<Fns, String>> = OnceLock::new();
    F.get_or_init(|| {
        crate::display::load_frameworks().map_err(|e| e.to_string())?;
        unsafe fn sym<T>(name: &CStr) -> Result<T, String> {
            let p = libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr());
            if p.is_null() {
                return Err(format!("SimulatorKit has no {name:?}"));
            }
            Ok(std::mem::transmute_copy(&p))
        }
        unsafe {
            Ok(Fns {
                button: sym(c"IndigoHIDMessageForButton")?,
                keyboard: sym(c"IndigoHIDMessageForKeyboardArbitrary")?,
                mouse: sym(c"IndigoHIDMessageForMouseNSEvent")?,
            })
        }
    })
    .as_ref()
    .map_err(|e| anyhow!("{e}"))
}

/// 一台设备的 HID 发送端。
struct Client {
    obj: Id,
    /// 屏幕大小(点),触摸坐标除以它得到 0..1 的比例
    screen: (f64, f64),
}

unsafe impl Send for Client {}

fn clients() -> &'static Mutex<HashMap<String, Client>> {
    static C: OnceLock<Mutex<HashMap<String, Client>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// 接住 ObjC 异常(设备已关机等),变成错误。
fn catch<T>(f: impl FnOnce() -> T) -> Result<T> {
    objc2::exception::catch(std::panic::AssertUnwindSafe(f)).map_err(|e| anyhow!("CoreSimulator exception: {e:?}"))
}

fn with_client<T>(udid: &str, f: impl FnOnce(&Client) -> Result<T>) -> Result<T> {
    let mut map = clients().lock().map_err(|_| anyhow!("hid lock poisoned"))?;
    if !map.contains_key(udid) {
        map.insert(udid.to_string(), new_client(udid)?);
    }
    let r = f(&map[udid]);
    if r.is_err() {
        // 设备重启过,旧连接可能失效:丢掉,下次重建
        if let Some(c) = map.remove(udid) {
            unsafe { objc::release(c.obj) };
        }
    }
    r
}

fn new_client(udid: &str) -> Result<Client> {
    fns()?;
    let device = crate::display::find_device(udid)?;
    let r = objc::autoreleasepool(|| unsafe {
        let cls = objc::class("_TtC12SimulatorKit24SimDeviceLegacyHIDClient")
            .ok_or_else(|| anyhow!("SimDeviceLegacyHIDClient missing in this Xcode"))?;
        let obj = catch(|| objc::send1_err(objc::send0(cls, "alloc"), "initWithDevice:error:", device))?
            .map_err(|e| anyhow!("HID client: {e}"))?;
        let ty = objc::send0(device, "deviceType");
        let size: unsafe extern "C" fn(Id, objc::Sel) -> CGSize = objc::msg_send_fn();
        let px = size(ty, objc::sel("mainScreenSize"));
        let scale = objc::send_f32(ty, "mainScreenScale").max(1.0) as f64;
        Ok(Client { obj, screen: (px.w / scale, px.h / scale) })
    });
    unsafe { objc::release(device) };
    r
}

impl Client {
    unsafe fn send(&self, msg: *mut u8) -> Result<()> {
        if msg.is_null() {
            bail!("HID message could not be built");
        }
        let f: unsafe extern "C" fn(Id, objc::Sel, *mut u8, i8, Id, Id) = objc::msg_send_fn();
        let obj = self.obj;
        catch(|| f(obj, objc::sel("sendWithMessage:freeWhenDone:completionQueue:completion:"), msg, 1, std::ptr::null_mut(), std::ptr::null_mut()))
    }

    /// 单指触摸消息。
    unsafe fn touch_msg(&self, x: f32, y: f32, down: bool) -> Result<*mut u8> {
        let f = fns()?;
        let mut p = CGPoint { x: x as f64 / self.screen.0, y: y as f64 / self.screen.1 };
        let src = (f.mouse)(&mut p, std::ptr::null_mut(), TOUCH_TARGET, if down { 1 } else { 2 }, CGSize { w: 1.0, h: 1.0 }, 0);
        if src.is_null() {
            return Ok(src);
        }
        (src.add(0x3C) as *mut f64).write_unaligned(p.x);
        (src.add(0x44) as *mut f64).write_unaligned(p.y);
        let m = libc::calloc(1, MESSAGE_SIZE + PAYLOAD_SIZE) as *mut u8;
        (m.add(0x18) as *mut u32).write_unaligned(PAYLOAD_SIZE as u32);
        *m.add(0x1C) = 2;
        (m.add(0x20) as *mut u32).write_unaligned(0xB);
        (m.add(0x24) as *mut u64).write_unaligned(mach_absolute_time());
        std::ptr::copy_nonoverlapping(src.add(0x30), m.add(0x30), TOUCH_SIZE);
        libc::free(src as *mut c_void);
        let second = m.add(0x20 + PAYLOAD_SIZE);
        std::ptr::copy_nonoverlapping(m.add(0x20), second, PAYLOAD_SIZE);
        (second.add(0x10) as *mut u32).write_unaligned(1);
        (second.add(0x14) as *mut u32).write_unaligned(2);
        Ok(m)
    }

    fn key(&self, usage: u32, down: bool) -> Result<()> {
        let f = fns()?;
        unsafe { self.send((f.keyboard)(usage as i32, if down { DOWN } else { UP })) }
    }
}

/// 屏幕大小(点)。
pub fn screen_points(udid: &str) -> Result<(f64, f64)> {
    with_client(udid, |c| Ok(c.screen))
}

/// 一次触摸事件。拖动(Move)也按「按下」发:拖动类型会被节流丢掉。
pub fn touch(udid: &str, phase: Phase, x: f32, y: f32) -> Result<()> {
    with_client(udid, |c| unsafe { c.send(c.touch_msg(x, y, phase != Phase::Up)?) })
}

pub fn tap(udid: &str, x: f32, y: f32) -> Result<()> {
    touch(udid, Phase::Down, x, y)?;
    std::thread::sleep(Duration::from_millis(30));
    touch(udid, Phase::Up, x, y)
}

/// 每 10 点一个采样点,最后在终点再按一次再抬起(不留惯性)。
pub fn swipe(udid: &str, from: (f32, f32), to: (f32, f32), ms: u64) -> Result<()> {
    let dist = ((to.0 - from.0).powi(2) + (to.1 - from.1).powi(2)).sqrt();
    let steps = ((dist / 10.0) as u32).max(1);
    let delay = Duration::from_millis(ms) / (steps + 2);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        touch(udid, Phase::Move, from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)?;
        std::thread::sleep(delay);
    }
    touch(udid, Phase::Move, to.0, to.1)?;
    std::thread::sleep(delay);
    touch(udid, Phase::Up, to.0, to.1)
}

pub fn button(udid: &str, b: Button) -> Result<()> {
    let f = fns()?;
    let src = match b {
        Button::Home => BUTTON_HOME,
        Button::Lock => BUTTON_LOCK,
    };
    with_client(udid, |c| unsafe {
        c.send((f.button)(src, DOWN, BUTTON_TARGET_HARDWARE))?;
        std::thread::sleep(Duration::from_millis(50));
        c.send((f.button)(src, UP, BUTTON_TARGET_HARDWARE))
    })
}

/// 按一个键(HID 键盘页 usage),可带 Shift / ⌘。
pub fn key(udid: &str, usage: u32, shift: bool, cmd: bool) -> Result<()> {
    with_client(udid, |c| {
        let mods: Vec<u32> = [(shift, KEY_SHIFT), (cmd, KEY_CMD)].iter().filter(|m| m.0).map(|m| m.1).collect();
        for m in &mods {
            c.key(*m, true)?;
        }
        c.key(usage, true)?;
        c.key(usage, false)?;
        for m in mods.iter().rev() {
            c.key(*m, false)?;
        }
        Ok(())
    })
}

/// 输入文字:写进设备的剪贴板再按 ⌘V。逐键输入会被中文等输入法截成「组字」状态,也打不出非 ASCII 字符。
pub fn type_text(udid: &str, text: &str) -> Result<()> {
    crate::simctl::pbcopy(udid, text)?;
    key(udid, 25 /* v */, false, true)
}

/// 字符 → (HID 键盘页 usage, 要不要 Shift),美式键位。界面里把键盘输入转进设备时用。
pub fn key_usage(c: char) -> Option<(u32, bool)> {
    Some(match c {
        'a'..='z' => (4 + (c as u32 - 'a' as u32), false),
        'A'..='Z' => (4 + (c as u32 - 'A' as u32), true),
        '1'..='9' => (30 + (c as u32 - '1' as u32), false),
        '0' => (39, false),
        '\n' => (40, false),
        ' ' => (44, false),
        '-' => (45, false),
        '=' => (46, false),
        '[' => (47, false),
        ']' => (48, false),
        '\\' => (49, false),
        ';' => (51, false),
        '\'' => (52, false),
        '`' => (53, false),
        ',' => (54, false),
        '.' => (55, false),
        '/' => (56, false),
        '!' => (30, true),
        '@' => (31, true),
        '#' => (32, true),
        '$' => (33, true),
        '%' => (34, true),
        '^' => (35, true),
        '&' => (36, true),
        '*' => (37, true),
        '(' => (38, true),
        ')' => (39, true),
        '_' => (45, true),
        '+' => (46, true),
        '{' => (47, true),
        '}' => (48, true),
        '|' => (49, true),
        ':' => (51, true),
        '"' => (52, true),
        '~' => (53, true),
        '<' => (54, true),
        '>' => (55, true),
        '?' => (56, true),
        _ => return None,
    })
}
