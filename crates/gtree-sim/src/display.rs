//! 读设备主屏的画面。
//!
//! 设备的 IO 端口里有一个能渲染成 IOSurface 的主屏端口(`descriptor.framebufferSurface`,
//! 老版本 Xcode 叫 `ioSurface`),画面就在这块共享内存里 —— 不截屏,所以不要屏幕录制权限。
//! 有新内容时 IOSurface 的 seed 会变,界面靠它判断「要不要换帧」,静止时不拷贝。

use crate::objc::{self, Id};
use crate::{Frame, Screen};
use anyhow::{anyhow, Result};
use std::ffi::c_void;
use std::sync::OnceLock;

#[link(name = "IOSurface", kind = "framework")]
extern "C" {
    fn IOSurfaceGetWidth(s: *const c_void) -> usize;
    fn IOSurfaceGetHeight(s: *const c_void) -> usize;
    fn IOSurfaceGetBytesPerRow(s: *const c_void) -> usize;
    fn IOSurfaceGetSeed(s: *const c_void) -> u32;
    fn IOSurfaceLock(s: *const c_void, opts: u32, seed: *mut u32) -> i32;
    fn IOSurfaceUnlock(s: *const c_void, opts: u32, seed: *mut u32) -> i32;
    fn IOSurfaceGetBaseAddress(s: *const c_void) -> *mut u8;
}

const LOCK_READ_ONLY: u32 = 1;

/// 加载 CoreSimulator 与 SimulatorKit(进程内一次)。
pub(crate) fn load_frameworks() -> Result<()> {
    static LOADED: OnceLock<Result<(), String>> = OnceLock::new();
    LOADED
        .get_or_init(|| {
            let dev = crate::developer_dir().ok_or("Xcode not found")?;
            objc::dlopen(crate::CORE_SIMULATOR)?;
            objc::dlopen(&format!("{dev}/{}", crate::SIMULATOR_KIT_REL))
        })
        .clone()
        .map_err(|e| anyhow!(e))
}

/// 按 UDID 找到 CoreSimulator 里的设备对象(已 retain,调用方负责 release)。
///
/// 先找 gtree 自己的设备组(`deviceSetWithPath:error:`,目录见 [`crate::simctl::set_dir`]),
/// 找不到再看 Xcode 的默认设备组 —— 迁移前建在那里的旧设备(还没第一次用到、没换成新的)照样能显示。
pub(crate) fn find_device(udid: &str) -> Result<Id> {
    load_frameworks()?;
    objc::autoreleasepool(|| unsafe {
        let dev_dir = crate::developer_dir().unwrap_or_default();
        let ctx_cls = objc::class("SimServiceContext").ok_or_else(|| anyhow!("SimServiceContext missing"))?;
        let ctx = objc::send1_err(ctx_cls, "sharedServiceContextForDeveloperDir:error:", objc::nsstring(&dev_dir))
            .map_err(|e| anyhow!(e))?;
        let mut sets = Vec::new();
        if objc::responds(ctx, "deviceSetWithPath:error:") {
            let path = crate::simctl::set_dir();
            let _ = std::fs::create_dir_all(&path);
            match objc::send1_err(ctx, "deviceSetWithPath:error:", objc::nsstring(&path.to_string_lossy())) {
                Ok(set) => sets.push(set),
                Err(e) => tracing::warn!("simulator: opening gtree's device set: {e}"),
            }
        } else {
            tracing::warn!("simulator: this Xcode's CoreSimulator has no deviceSetWithPath:error:");
        }
        if let Ok(set) = objc::send_err(ctx, "defaultDeviceSetWithError:") {
            sets.push(set);
        }
        for set in sets {
            for d in objc::array(objc::send0(set, "devices")) {
                let id = objc::string(objc::send0(objc::send0(d, "UDID"), "UUIDString"));
                if id.eq_ignore_ascii_case(udid) {
                    return Ok(objc::retain(d));
                }
            }
        }
        Err(anyhow!("device {udid} not found"))
    })
}

/// 一台设备的主屏。
pub struct Display {
    device: Id,
    surface: Id,
    pub screen: Screen,
}

// 持有的是 retain 过的 ObjC 对象和 IOSurface,跨线程只读访问是安全的
unsafe impl Send for Display {}
unsafe impl Sync for Display {}

impl Drop for Display {
    fn drop(&mut self) {
        unsafe {
            objc::release(self.surface);
            objc::release(self.device);
        }
    }
}

impl Display {
    /// 打开设备的主屏。设备要已经启动(没启动时没有屏幕端口)。
    pub fn open(udid: &str) -> Result<Self> {
        let device = find_device(udid)?;
        let scale = unsafe {
            let ty = objc::send0(device, "deviceType");
            if objc::responds(ty, "mainScreenScale") { objc::send_f32(ty, "mainScreenScale") } else { 0.0 }
        };
        let surface = match main_surface(device) {
            Ok(s) => s,
            Err(e) => {
                unsafe { objc::release(device) };
                return Err(e);
            }
        };
        let (w, h) = unsafe { (IOSurfaceGetWidth(surface) as u32, IOSurfaceGetHeight(surface) as u32) };
        let scale = if scale > 0.5 { scale } else { 3.0 };
        Ok(Self { device, surface, screen: Screen { px_w: w, px_h: h, scale } })
    }

    /// 重新取一次主屏的 IOSurface:设备重启、旋转后旧的那块不再更新。尺寸变了会更新 `screen`。
    pub fn refresh(&mut self) -> Result<()> {
        let s = main_surface(self.device)?;
        if s != self.surface {
            unsafe { objc::release(self.surface) };
            self.surface = s;
            unsafe {
                self.screen.px_w = IOSurfaceGetWidth(s) as u32;
                self.screen.px_h = IOSurfaceGetHeight(s) as u32;
            }
        } else {
            unsafe { objc::release(s) };
        }
        Ok(())
    }

    /// 内容一变就变的计数,不加锁,很便宜。
    pub fn seed(&self) -> u32 {
        unsafe { IOSurfaceGetSeed(self.surface) }
    }

    /// 读一帧,按整数倍盒式缩小到宽度**不小于** `min_w` 的最小尺寸(`min_w == 0` 表示原尺寸)。
    pub fn read(&self, min_w: u32) -> Frame {
        let s = self.surface as *const c_void;
        // 模拟器写画面时不一定加锁:拷贝期间 seed 变了说明拿到的是半新半旧(画面撕裂、残影)。
        // 先把原始像素整块拷出来(一次 memcpy,约 1ms),拷贝前后 seed 一致才算数,再在拷贝上缩小 ——
        // 别在锁里边缩小边读,重读的代价会翻几倍。最多试三次,还在变就用最后一次的
        let mut raw = Vec::new();
        let (mut w, mut h, mut bpr, mut seed) = (0, 0, 0, 0);
        for _ in 0..3 {
            unsafe {
                IOSurfaceLock(s, LOCK_READ_ONLY, std::ptr::null_mut());
                let before = IOSurfaceGetSeed(s);
                (w, h, bpr) = (IOSurfaceGetWidth(s), IOSurfaceGetHeight(s), IOSurfaceGetBytesPerRow(s));
                let src = std::slice::from_raw_parts(IOSurfaceGetBaseAddress(s), bpr * h);
                raw.clear();
                raw.extend_from_slice(src);
                seed = IOSurfaceGetSeed(s);
                IOSurfaceUnlock(s, LOCK_READ_ONLY, std::ptr::null_mut());
                if before == seed {
                    break;
                }
            }
        }
        let k = if min_w == 0 { 1 } else { (w / min_w as usize).max(1) };
        Frame { seed, ..downsample(&raw, w, h, bpr, k) }
    }

    /// 按「点」的分辨率截一张 PNG:截图上的像素坐标就是点击用的坐标。
    pub fn png_at_points(&self) -> Result<(Vec<u8>, u32, u32)> {
        let target = self.screen.pt_w().round() as u32;
        let f = self.read(target);
        Ok((f.to_png()?, f.w, f.h))
    }
}

/// 整数倍盒式缩小(`k == 1` 原样拷贝,去掉每行末尾的填充)。
fn downsample(src: &[u8], w: usize, h: usize, bpr: usize, k: usize) -> Frame {
    let (ow, oh) = (w / k, h / k);
    let mut out = vec![0u8; ow * oh * 4];
    if k == 1 {
        for y in 0..oh {
            out[y * ow * 4..][..ow * 4].copy_from_slice(&src[y * bpr..][..ow * 4]);
        }
    } else {
        let n = (k * k) as u32;
        for oy in 0..oh {
            for ox in 0..ow {
                let mut acc = [0u32; 4];
                for dy in 0..k {
                    let row = &src[(oy * k + dy) * bpr + ox * k * 4..][..k * 4];
                    for p in row.chunks_exact(4) {
                        for c in 0..4 {
                            acc[c] += p[c] as u32;
                        }
                    }
                }
                let o = &mut out[(oy * ow + ox) * 4..][..4];
                for c in 0..4 {
                    o[c] = (acc[c] / n) as u8;
                }
            }
        }
    }
    Frame { w: ow as u32, h: oh as u32, bgra: out, seed: 0 }
}

/// 设备主屏的 IOSurface(已 retain)。
fn main_surface(device: Id) -> Result<Id> {
    objc::autoreleasepool(|| unsafe {
        if !objc::responds(device, "io") {
            return Err(anyhow!("this Xcode's CoreSimulator has no device io"));
        }
        let io = objc::send0(device, "io");
        let ports = objc::array(objc::send0(io, "ioPorts"));
        for port in ports {
            if !objc::responds(port, "descriptor") {
                continue;
            }
            let desc = objc::send0(port, "descriptor");
            let getter = if objc::responds(desc, "framebufferSurface") {
                "framebufferSurface"
            } else if objc::responds(desc, "ioSurface") {
                "ioSurface"
            } else {
                continue;
            };
            if objc::responds(desc, "state") {
                let st = objc::send0(desc, "state");
                // 只要主屏(displayClass 0);外接屏、CarPlay 等跳过
                if objc::responds(st, "displayClass") && (objc::send_u64(st, "displayClass") & 0xffff) != 0 {
                    continue;
                }
            }
            let surf = objc::send0(desc, getter);
            if !surf.is_null() {
                return Ok(objc::retain(surf));
            }
        }
        Err(anyhow!("device has no screen yet (not booted?)"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 缩小按盒式平均且去掉行尾填充() {
        // 4x2,每行 20 字节(4 字节填充)
        let mut src = vec![0u8; 40];
        for y in 0..2 {
            for x in 0..4 {
                let v = (y * 4 + x) as u8 * 10;
                src[y * 20 + x * 4..][..4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let f = downsample(&src, 4, 2, 20, 1);
        assert_eq!((f.w, f.h, f.bgra.len()), (4, 2, 32));
        assert_eq!(f.bgra[16], 40);
        let f = downsample(&src, 4, 2, 20, 2);
        assert_eq!((f.w, f.h), (2, 1));
        assert_eq!(f.bgra[0], (0 + 10 + 40 + 50) / 4);
    }
}
