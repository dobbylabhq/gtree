//! PDF 预览插件:用系统的 CoreGraphics 把页面画成位图,不带任何 PDF 库(包体积 +0)。
//!
//! - 只画**看得见的那几页**(外加下一页),一次只在后台画一页;
//! - 画好的页包成 `RenderImage` 自己管,最多留 `KEEP` 页,换下来的 `drop_image` 释放纹理 ——
//!   别交给 `img(path)`:那会进全局资源缓存、永不淘汰,几百页的 PDF 一翻就是几个 GB(见 CLAUDE.md 动图那条)。
//! - 页面高度用 `aspect_ratio` 跟着宽度走,`gpui::list` 换宽度时自己重量。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::*;

/// 同时留在内存里的页数。一屏顶多两三页,8 页够来回翻不闪
const KEEP: usize = 8;
/// 页面最宽显示多少(逻辑像素);位图按 2 倍画,Retina 上不糊
const PAGE_W: f32 = 860.;
const SCALE: f32 = 2.;

pub fn supported() -> bool {
    cfg!(target_os = "macos")
}

/// 一页的尺寸(点,已按页面旋转换好宽高)。
#[derive(Clone, Copy, Debug)]
pub struct PageSize {
    pub w: f32,
    pub h: f32,
}

pub struct PdfView {
    path: PathBuf,
    pages: Option<Result<Vec<PageSize>, String>>,
    list: ListState,
    images: HashMap<usize, Arc<RenderImage>>,
    /// 最近用到的顺序(末尾最新),淘汰从头开始
    lru: Vec<usize>,
    inflight: Option<usize>,
    /// 画失败的页不再重试
    failed: std::collections::HashSet<usize>,
    _task: Option<Task<()>>,
}

impl PdfView {
    pub fn new(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let p = path.clone();
        let task = cx.spawn(async move |this, cx| {
            let pages = cx.background_executor().spawn(async move { page_sizes(&p) }).await;
            let _ = this.update(cx, |v, cx| {
                if let Ok(ps) = &pages {
                    v.list.reset(ps.len());
                }
                v.pages = Some(pages);
                cx.notify();
            });
        });
        Self {
            path,
            pages: None,
            list: ListState::new(0, ListAlignment::Top, px(800.)),
            images: HashMap::new(),
            lru: Vec::new(),
            inflight: None,
            failed: Default::default(),
            _task: Some(task),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 页数(还没读出来 / 读失败是 None)
    pub fn page_count(&self) -> Option<usize> {
        self.pages.as_ref()?.as_ref().ok().map(Vec::len)
    }

    /// 放下所有页的纹理(换文件 / 关掉时调)。
    pub fn release(&mut self, window: &mut Window, cx: &mut App) {
        self._task = None;
        for (_, img) in self.images.drain() {
            cx.drop_image(img, Some(&mut *window));
        }
        self.lru.clear();
    }

    /// 眼前该画哪几页:滚动位置往下数一屏能放下的页数,再多备一页。
    fn wanted(&self, pages: &[PageSize]) -> Vec<usize> {
        let top = self.list.logical_scroll_top().item_ix;
        let view_h = f32::from(self.list.viewport_bounds().size.height).max(600.);
        let mut out = Vec::new();
        let mut h = 0.;
        let mut i = top;
        while i < pages.len() && (h < view_h || out.len() < 2) {
            out.push(i);
            h += PAGE_W * pages[i].h / pages[i].w.max(1.);
            i += 1;
        }
        if i < pages.len() {
            out.push(i);
        }
        out
    }

    fn schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(pages)) = &self.pages else { return };
        let wanted = self.wanted(pages);
        for &i in &wanted {
            if self.images.contains_key(&i) {
                self.lru.retain(|&x| x != i);
                self.lru.push(i);
            }
        }
        // 淘汰最久没看的,但眼前要的不动
        while self.lru.len() > KEEP {
            let Some(pos) = self.lru.iter().position(|i| !wanted.contains(i)) else { break };
            let old = self.lru.remove(pos);
            if let Some(img) = self.images.remove(&old) {
                cx.drop_image(img, Some(&mut *window));
            }
        }
        if self.inflight.is_some() {
            return;
        }
        let Some(&next) = wanted.iter().find(|i| !self.images.contains_key(i) && !self.failed.contains(i)) else {
            return;
        };
        self.inflight = Some(next);
        let path = self.path.clone();
        let width = (PAGE_W * SCALE) as usize;
        self._task = Some(cx.spawn(async move |this, cx| {
            let img = cx
                .background_executor()
                .spawn(async move { render_page(&path, next, width).and_then(|(px, w, h)| to_render_image(px, w, h)) })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.inflight = None;
                match img {
                    Some(img) => {
                        v.images.insert(next, img);
                        v.lru.push(next);
                    }
                    None => {
                        v.failed.insert(next);
                    }
                }
                cx.notify();
            });
        }));
    }
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_component::ActiveTheme;
        let (muted, secondary) = (cx.theme().muted_foreground, cx.theme().secondary);
        let p = &crate::i18n::t().plugins;
        let pages = match &self.pages {
            None => return div().size_full().bg(secondary).into_any_element(),
            Some(Err(e)) => {
                return div().size_full().p_4().text_color(muted).child((p.pdf_failed)(e)).into_any_element();
            }
            Some(Ok(pages)) => pages.clone(),
        };
        self.schedule(window, cx);
        let images = self.images.clone();
        let total = pages.len();
        div()
            .size_full()
            .bg(secondary)
            .child(
                list(self.list.clone(), move |i, _window, _cx| {
                    let s = pages[i];
                    let page = div()
                        .w_full()
                        .max_w(px(PAGE_W))
                        .aspect_ratio(s.w / s.h.max(1.))
                        // 纸是白的:深色主题下也按纸的样子显示
                        .bg(white())
                        .shadow_sm()
                        .when_some(images.get(&i).cloned(), |d, img| {
                            d.child(img_from(img).size_full().object_fit(ObjectFit::Contain))
                        });
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .px_6()
                        .pt_4()
                        .when(i + 1 == total, |d| d.pb_6())
                        .child(page)
                        .into_any_element()
                })
                .size_full(),
            )
            .into_any_element()
    }
}

fn img_from(img: Arc<RenderImage>) -> Img {
    gpui::img(ImageSource::Render(img))
}

/// 画出来的 RGBA(底已是白的)→ GPUI 要的 BGRA。
fn to_render_image(mut px: Vec<u8>, w: usize, h: usize) -> Option<Arc<RenderImage>> {
    for p in px.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    let buf = image::RgbaImage::from_raw(w as u32, h as u32, px)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buf)])))
}

#[cfg(target_os = "macos")]
pub use mac::{page_sizes, render_page};

#[cfg(not(target_os = "macos"))]
pub fn page_sizes(_: &Path) -> Result<Vec<PageSize>, String> {
    Err(crate::i18n::t().plugins.pdf_unsupported.to_string())
}

#[cfg(not(target_os = "macos"))]
pub fn render_page(_: &Path, _: usize, _: usize) -> Option<(Vec<u8>, usize, usize)> {
    None
}

/// CoreGraphics 的 PDF 接口:纯 C、线程安全,后台线程直接调。gpui 本来就链接了这个框架。
#[cfg(target_os = "macos")]
mod mac {
    use super::PageSize;
    use std::ffi::{c_void, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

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
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGAffineTransform {
        a: f64,
        b: f64,
        c: f64,
        d: f64,
        tx: f64,
        ty: f64,
    }
    type Ref = *mut c_void;
    /// kCGPDFCropBox:页面实际显示的区域(和「预览」一致)
    const CROP_BOX: i32 = 1;
    /// kCGImageAlphaPremultipliedLast:内存里是 RGBA
    const RGBA: u32 = 1;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGDataProviderCreateWithFilename(name: *const std::ffi::c_char) -> Ref;
        fn CGDataProviderRelease(p: Ref);
        fn CGPDFDocumentCreateWithProvider(p: Ref) -> Ref;
        fn CGPDFDocumentRelease(d: Ref);
        fn CGPDFDocumentIsUnlocked(d: Ref) -> bool;
        fn CGPDFDocumentGetNumberOfPages(d: Ref) -> usize;
        fn CGPDFDocumentGetPage(d: Ref, n: usize) -> Ref;
        fn CGPDFPageGetBoxRect(p: Ref, b: i32) -> CGRect;
        fn CGPDFPageGetRotationAngle(p: Ref) -> i32;
        fn CGPDFPageGetDrawingTransform(p: Ref, b: i32, rect: CGRect, rotate: i32, keep_aspect: bool) -> CGAffineTransform;
        fn CGColorSpaceCreateDeviceRGB() -> Ref;
        fn CGColorSpaceRelease(c: Ref);
        fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bpc: usize, bpr: usize, cs: Ref, info: u32) -> Ref;
        fn CGContextRelease(c: Ref);
        fn CGContextSetRGBFillColor(c: Ref, r: f64, g: f64, b: f64, a: f64);
        fn CGContextFillRect(c: Ref, r: CGRect);
        fn CGContextScaleCTM(c: Ref, sx: f64, sy: f64);
        fn CGContextConcatCTM(c: Ref, t: CGAffineTransform);
        fn CGContextDrawPDFPage(c: Ref, p: Ref);
    }

    /// 打开的文档,离开作用域自动释放。
    struct Doc(Ref);
    impl Drop for Doc {
        fn drop(&mut self) {
            unsafe { CGPDFDocumentRelease(self.0) }
        }
    }

    fn open(path: &Path) -> Result<Doc, String> {
        let t = &crate::i18n::t().plugins;
        let c = CString::new(path.as_os_str().as_bytes()).map_err(|_| t.pdf_unreadable.to_string())?;
        unsafe {
            let prov = CGDataProviderCreateWithFilename(c.as_ptr());
            if prov.is_null() {
                return Err(t.pdf_unreadable.to_string());
            }
            let doc = CGPDFDocumentCreateWithProvider(prov);
            CGDataProviderRelease(prov);
            if doc.is_null() {
                return Err(t.pdf_unreadable.to_string());
            }
            let doc = Doc(doc);
            if !CGPDFDocumentIsUnlocked(doc.0) {
                return Err(t.pdf_locked.to_string());
            }
            Ok(doc)
        }
    }

    /// (宽, 高),按页面的旋转角换好
    unsafe fn size_of(page: Ref) -> (f64, f64) {
        let r = CGPDFPageGetBoxRect(page, CROP_BOX);
        let (w, h) = (r.size.w.abs(), r.size.h.abs());
        if CGPDFPageGetRotationAngle(page).rem_euclid(180) == 90 { (h, w) } else { (w, h) }
    }

    pub fn page_sizes(path: &Path) -> Result<Vec<PageSize>, String> {
        let doc = open(path)?;
        unsafe {
            let n = CGPDFDocumentGetNumberOfPages(doc.0);
            Ok((1..=n)
                .map(|i| {
                    let p = CGPDFDocumentGetPage(doc.0, i);
                    let (w, h) = if p.is_null() { (612., 792.) } else { size_of(p) };
                    PageSize { w: w.max(1.) as f32, h: h.max(1.) as f32 }
                })
                .collect())
        }
    }

    /// 把第 `index` 页(从 0 数)画成 `width` 像素宽的 RGBA,白底。
    pub fn render_page(path: &Path, index: usize, width: usize) -> Option<(Vec<u8>, usize, usize)> {
        let doc = open(path).ok()?;
        unsafe {
            let page = CGPDFDocumentGetPage(doc.0, index + 1);
            if page.is_null() {
                return None;
            }
            let (pw, ph) = size_of(page);
            let scale = width as f64 / pw.max(1.);
            // 细长的怪页别画出几万像素高
            let h = ((ph * scale).round() as usize).clamp(1, 6000);
            let w = width.max(1);
            let mut buf = vec![0u8; w * h * 4];
            let cs = CGColorSpaceCreateDeviceRGB();
            let ctx = CGBitmapContextCreate(buf.as_mut_ptr().cast(), w, h, 8, w * 4, cs, RGBA);
            CGColorSpaceRelease(cs);
            if ctx.is_null() {
                return None;
            }
            let full = CGRect { origin: CGPoint { x: 0., y: 0. }, size: CGSize { w: w as f64, h: h as f64 } };
            CGContextSetRGBFillColor(ctx, 1., 1., 1., 1.);
            CGContextFillRect(ctx, full);
            // 先放大到目标像素,再按「页面框 → 同尺寸矩形」的变换画:
            // GetDrawingTransform 只缩小不放大,所以矩形给页面原尺寸,放大交给 CTM;旋转也由它处理
            CGContextScaleCTM(ctx, scale, scale);
            let rect = CGRect { origin: CGPoint { x: 0., y: 0. }, size: CGSize { w: pw, h: ph } };
            CGContextConcatCTM(ctx, CGPDFPageGetDrawingTransform(page, CROP_BOX, rect, 0, true));
            CGContextDrawPDFPage(ctx, page);
            CGContextRelease(ctx);
            Some((buf, w, h))
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn 画得出系统自带的_pdf() {
            // 随便找一个系统里一定有的 PDF 不现实;自己用 CoreGraphics 没法简单造,所以用 cupsfilter 造一个
            let dir = std::env::temp_dir().join(format!("gtree-pdf-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let txt = dir.join("a.txt");
            std::fs::write(&txt, "hello\n").unwrap();
            let out = std::process::Command::new("/usr/sbin/cupsfilter").arg(&txt).output();
            let Ok(out) = out else { return };
            if !out.status.success() || out.stdout.is_empty() {
                return;
            }
            let pdf = dir.join("a.pdf");
            std::fs::write(&pdf, &out.stdout).unwrap();
            let sizes = super::page_sizes(&pdf).unwrap();
            assert!(!sizes.is_empty());
            let (px, w, h) = super::render_page(&pdf, 0, 400).unwrap();
            assert_eq!(w, 400);
            assert_eq!(px.len(), w * h * 4);
            // 有字:不是一整张白
            assert!(px.chunks_exact(4).any(|p| p[0] < 128));
            assert!(super::page_sizes(&txt).is_err(), "不是 PDF 要报错,不能崩");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }
}
