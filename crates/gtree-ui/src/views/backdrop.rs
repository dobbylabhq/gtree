//! 首次启动引导的毛玻璃背板:截一次自己的窗口 → 缩小 → 模糊 → 提一点饱和度。
//!
//! GPUI 没有 backdrop blur(`Style` 里没有 backdrop-filter,`blur_radius` 只给阴影用),
//! 窗口级的 `Blurred` 模糊的是窗口**后面的桌面**、不是 app 自己。所以用「冻结的模糊截图」:
//! 打开引导时截一次(截自己的窗口不需要任何权限,见 `crate::capture`),之后零开销。
//!
//! 截图可能不能用:锁屏时是一张白图、窗口还没画出来时是空的 / 透明的 —— `looks_usable`
//! 把这些挡掉,调用方退回纯色遮罩,**绝不拿一张白图当背板**。
use std::sync::Arc;

use gpui::RenderImage;

use crate::capture::Rgba;

/// 截图缩到窗口逻辑宽度的 1/4 再模糊(σ=8 相当于原尺寸 ~32px 的模糊,和 macOS 毛玻璃差不多)。
pub(crate) const DOWNSCALE: f32 = 4.0;
const SIGMA: f32 = 8.0;
const SATURATION: f32 = 1.25;

fn luma(p: &[u8]) -> f32 {
    0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32
}

/// 这张截图能不能当背板。不能的情况:
/// - 太小(窗口还没出来);
/// - 几乎是纯色 —— 锁屏 / 屏幕关着时截到的白图、没画出来的空窗口(底下垫的底色);
/// - 深色主题下却整体发白(截到的不是现在的界面)。
pub(crate) fn looks_usable(img: &Rgba, dark: bool) -> bool {
    let (w, h) = (img.width as usize, img.height as usize);
    if w < 16 || h < 16 || img.data.len() < w * h * 4 {
        return false;
    }
    let n = (w * h) as f32;
    let (mut sum, mut sq) = (0f32, 0f32);
    for p in img.data.chunks_exact(4).take(w * h) {
        let l = luma(p);
        sum += l;
        sq += l * l;
    }
    let mean = sum / n;
    let std = (sq / n - mean * mean).max(0.).sqrt();
    if std < 2.5 {
        return false;
    }
    if dark && mean > 190. {
        return false;
    }
    true
}

/// 模糊 + 提饱和度 + 转 BGRA。在后台线程跑(320×200 量级,几毫秒)。
pub(crate) fn blur(img: Rgba) -> Option<Arc<RenderImage>> {
    let buf = image::RgbaImage::from_raw(img.width, img.height, img.data)?;
    let mut out = image::imageops::fast_blur(&buf, SIGMA);
    for p in out.pixels_mut() {
        let l = luma(&p.0);
        let sat = |c: u8| (l + (c as f32 - l) * SATURATION).clamp(0., 255.) as u8;
        let (r, g, b) = (sat(p.0[0]), sat(p.0[1]), sat(p.0[2]));
        // GPUI 的 RenderImage 是 BGRA;背板不透明
        p.0 = [b, g, r, 255];
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(out)])))
}

#[cfg(test)]
mod tests {
    use super::{blur, looks_usable};
    use crate::capture::Rgba;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> Rgba {
        Rgba { width: w, height: h, data: c.iter().copied().cycle().take((w * h * 4) as usize).collect() }
    }

    /// 像一个界面:深底上有几块浅色「文字」和卡片
    fn ui_like(w: u32, h: u32, bg: u8, fg: u8) -> Rgba {
        let mut img = solid(w, h, [bg, bg, bg, 255]);
        for y in 0..h {
            for x in 0..w {
                if (y / 6) % 3 == 0 && (x / 10) % 2 == 0 {
                    let i = ((y * w + x) * 4) as usize;
                    img.data[i..i + 3].copy_from_slice(&[fg, fg, fg]);
                }
            }
        }
        img
    }

    #[test]
    fn 白图和纯色不能当背板() {
        assert!(!looks_usable(&solid(320, 200, [255, 255, 255, 255]), false));
        assert!(!looks_usable(&solid(320, 200, [255, 255, 255, 255]), true));
        assert!(!looks_usable(&solid(320, 200, [30, 30, 30, 255]), true));
        assert!(!looks_usable(&solid(320, 200, [0, 0, 0, 0]), false));
    }

    #[test]
    fn 太小或数据不够不能当背板() {
        assert!(!looks_usable(&ui_like(8, 8, 20, 220), true));
        let mut img = ui_like(320, 200, 20, 220);
        img.data.truncate(100);
        assert!(!looks_usable(&img, true));
    }

    #[test]
    fn 正常界面可以当背板() {
        assert!(looks_usable(&ui_like(320, 200, 24, 200), true));
        assert!(looks_usable(&ui_like(320, 200, 255, 60), false));
    }

    #[test]
    fn 深色主题下整体发白的截图不要() {
        assert!(!looks_usable(&ui_like(320, 200, 255, 200), true));
    }

    #[test]
    fn 模糊后尺寸不变() {
        let img = blur(ui_like(64, 40, 24, 200)).unwrap();
        assert_eq!(img.size(0).width.0, 64);
        assert_eq!(img.size(0).height.0, 40);
    }
}
