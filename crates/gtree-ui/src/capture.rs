//! 截 gtree **自己的**窗口。
//!
//! 两个用处:`--snapshot <png>` / 开发模式的截图请求(存成 PNG),和首次启动引导的
//! 毛玻璃背板(取缩小后的像素,见 `views/backdrop.rs`)。
//!
//! 为什么不用 `screencapture`:它要「屏幕录制」权限,没有时只拍得到壁纸和菜单栏;
//! 而**进程截自己的窗口**不需要任何权限。走 CoreGraphics + ImageIO 的 C 接口,不加依赖。
//! 注意锁屏时截出来是一张白图(不报错)—— 用像素的人自己判断能不能用(`backdrop::looks_usable`)。

/// 截下来的像素:RGBA8,行优先、无行尾填充。
pub(crate) struct Rgba {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::path::Path;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint { x: f64, y: f64 }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGSize { width: f64, height: f64 }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGRect { origin: CGPoint, size: CGSize }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCreateImage(rect: CGRect, list: u32, window: u32, image: u32) -> *mut c_void;
        fn CGImageGetWidth(image: *mut c_void) -> usize;
        fn CGImageGetHeight(image: *mut c_void) -> usize;
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
        ) -> *mut c_void;
        fn CGContextSetInterpolationQuality(ctx: *mut c_void, quality: i32);
        fn CGContextSetRGBFillColor(ctx: *mut c_void, r: f64, g: f64, b: f64, a: f64);
        fn CGContextFillRect(ctx: *mut c_void, rect: CGRect);
        fn CGContextDrawImage(ctx: *mut c_void, rect: CGRect, image: *mut c_void);
    }
    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        fn CGImageDestinationCreateWithURL(url: *const c_void, ty: *const c_void, count: usize, opts: *const c_void) -> *mut c_void;
        fn CGImageDestinationAddImage(dest: *mut c_void, image: *mut c_void, props: *const c_void);
        fn CGImageDestinationFinalize(dest: *mut c_void) -> bool;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(alloc: *const c_void, buf: *const u8, len: isize, is_dir: bool) -> *const c_void;
        fn CFStringCreateWithCString(alloc: *const c_void, s: *const std::ffi::c_char, encoding: u32) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    const LIST_INCLUDING_WINDOW: u32 = 1 << 3;
    const IMAGE_IGNORE_FRAMING: u32 = 1 << 0;
    const IMAGE_BEST_RESOLUTION: u32 = 1 << 3;
    const UTF8: u32 = 0x0800_0100;
    /// kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big:内存里按 R G B A 排
    const RGBA_BIG: u32 = 1 | (4 << 12);
    const INTERPOLATION_HIGH: i32 = 3;

    /// 主窗口的 CGImage(调用方负责 CFRelease)。取最大的那个可见窗口,不取菜单、浮层这类小窗。
    fn own_window_image() -> Result<*mut c_void, String> {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSApplication;
        let mtm = MainThreadMarker::new().ok_or("不在主线程")?;
        let app = NSApplication::sharedApplication(mtm);
        let mut best: Option<(isize, f64)> = None;
        // 调试:`GTREE_SNAPSHOT_WINDOW=smallest` 截最小的那个可见窗口(验「在新窗口打开」的文件窗口)
        let smallest = cfg!(debug_assertions) && std::env::var("GTREE_SNAPSHOT_WINDOW").is_ok_and(|v| v == "smallest");
        for w in app.windows().iter() {
            if !w.isVisible() {
                continue;
            }
            let f = w.frame();
            let area = f.size.width * f.size.height;
            // 太小的(菜单、提示)不算
            if area < 200. * 200. {
                continue;
            }
            if best.is_none_or(|(_, a)| if smallest { area < a } else { area > a }) {
                best = Some((w.windowNumber(), area));
            }
        }
        let (number, _) = best.ok_or("没有可见窗口")?;
        let null = CGRect { origin: CGPoint { x: f64::INFINITY, y: f64::INFINITY }, size: CGSize { width: 0., height: 0. } };
        let image = unsafe {
            CGWindowListCreateImage(null, LIST_INCLUDING_WINDOW, number as u32, IMAGE_IGNORE_FRAMING | IMAGE_BEST_RESOLUTION)
        };
        if image.is_null() {
            return Err("CGWindowListCreateImage 返回空".into());
        }
        Ok(image)
    }

    pub fn own_window_png(path: &Path) -> Result<(), String> {
        let image = own_window_image()?;
        let bytes = path.as_os_str().as_encoded_bytes();
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, false);
            let ty = CFStringCreateWithCString(std::ptr::null(), c"public.png".as_ptr(), UTF8);
            let dest = CGImageDestinationCreateWithURL(url, ty, 1, std::ptr::null());
            let ok = !dest.is_null() && {
                CGImageDestinationAddImage(dest, image, std::ptr::null());
                CGImageDestinationFinalize(dest)
            };
            if !dest.is_null() {
                CFRelease(dest);
            }
            CFRelease(ty);
            CFRelease(url);
            CFRelease(image);
            if ok { Ok(()) } else { Err("写 PNG 失败".into()) }
        }
    }

    pub fn own_window_rgba(target_width: u32, bg: [u8; 3]) -> Result<super::Rgba, String> {
        let image = own_window_image()?;
        unsafe {
            let (iw, ih) = (CGImageGetWidth(image), CGImageGetHeight(image));
            if iw == 0 || ih == 0 {
                CFRelease(image);
                return Err("截到的是空图".into());
            }
            let w = (target_width as usize).clamp(1, iw);
            let h = ((ih as f64 * w as f64 / iw as f64).round() as usize).max(1);
            let mut data = vec![0u8; w * h * 4];
            let space = CGColorSpaceCreateDeviceRGB();
            let ctx = CGBitmapContextCreate(data.as_mut_ptr().cast(), w, h, 8, w * 4, space, RGBA_BIG);
            if ctx.is_null() {
                CFRelease(space);
                CFRelease(image);
                return Err("CGBitmapContextCreate 失败".into());
            }
            let rect = CGRect { origin: CGPoint { x: 0., y: 0. }, size: CGSize { width: w as f64, height: h as f64 } };
            // 先铺一层窗口底色:截图四角是圆角外的透明像素,不垫底的话模糊后角上会晕出黑边
            CGContextSetRGBFillColor(ctx, bg[0] as f64 / 255., bg[1] as f64 / 255., bg[2] as f64 / 255., 1.);
            CGContextFillRect(ctx, rect);
            // 缩小交给 CoreGraphics 做(高质量插值),省掉一张全尺寸的中间图
            CGContextSetInterpolationQuality(ctx, INTERPOLATION_HIGH);
            CGContextDrawImage(ctx, rect, image);
            CFRelease(ctx);
            CFRelease(space);
            CFRelease(image);
            Ok(super::Rgba { width: w as u32, height: h as u32, data })
        }
    }
}

/// 截下主窗口存成 PNG(`--snapshot` / 开发模式截图请求)。
pub(crate) fn own_window_png(path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return mac::own_window_png(path);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Err("只支持 macOS".into())
    }
}

/// 截下主窗口并缩到 `target_width` 像素宽(高按比例),底下垫 `bg` 色。必须在主线程调。
pub(crate) fn own_window_rgba(target_width: u32, bg: [u8; 3]) -> Result<Rgba, String> {
    #[cfg(target_os = "macos")]
    return mac::own_window_rgba(target_width, bg);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (target_width, bg);
        Err("只支持 macOS".into())
    }
}
