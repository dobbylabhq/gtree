//! 首次启动引导里的动图播放器。
//!
//! 为什么不直接 `img(动画 webp)`:GPUI 的 `img()` 会把**所有帧一次解成 BGRA 常驻**
//! (1200×672 的 6 秒动图 ≈ 400MB,还进全局资源缓存不淘汰),而且靠
//! `window.request_animation_frame()` 换帧 —— 那会把所在视图连同**所有祖先视图**一起标脏,
//! gtree 的视图都挂在 RootView 下,等于整窗按屏幕刷新率重画(CPU 100%+)。
//!
//! 这里:
//! - `image_webp::WebPDecoder::read_frame` **一次只解一帧**,在后台线程解,到尾 `reset_animation` 循环;
//! - 解出的帧包成 `RenderImage` 画;换下来的帧下一次换帧时 `drop_image` 释放纹理 —— 同时最多三帧在内存;
//! - 自己是一个独立 Entity,定时器只在「窗口激活 + 播放器还活着」时跑,停了就是零开销;
//! - 要播就从第 0 帧直接播,不先垫海报(海报是高潮画面,先垫它会「闪一下再跳回开头」);窗口没激活时停在第 0 帧;
//!   海报只给系统开了「减少动态效果」、或动图解不出来时用。
//!
//! 资源由 build.rs 扫 `assets/onboarding/` 内嵌(`onboarding_clip`),不走 `AssetSource`,
//! 也就没有「找不到资源静默不显示」的问题;齐不齐由下面的测试兜底。
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::*;
use image_webp::{DecodingError, WebPDecoder};

include!(concat!(env!("OUT_DIR"), "/onboarding_clips.rs"));

/// 每页动图的文件名主干(按页序)。实际文件是 `<主干>-<light|dark>[-poster].webp`。
pub(crate) const PAGE_CLIPS: [&str; 6] =
    ["01-welcome", "02-waiting", "03-overlap", "04-timeline", "05-network", "06-finish"];

/// 某页某主题的资源名,`poster` 为海报静帧。
pub(crate) fn clip_name(page: usize, dark: bool, poster: bool) -> String {
    let stem = PAGE_CLIPS[page.min(PAGE_CLIPS.len() - 1)];
    format!("{stem}-{}{}", if dark { "dark" } else { "light" }, if poster { "-poster" } else { "" })
}

/// RGBA / RGB 像素 → GPUI 要的 BGRA `RenderImage`。
fn to_render_image(px: &[u8], width: u32, height: u32, has_alpha: bool) -> Option<Arc<RenderImage>> {
    let mut bgra = Vec::with_capacity(width as usize * height as usize * 4);
    if has_alpha {
        for p in px.chunks_exact(4) {
            bgra.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    } else {
        for p in px.chunks_exact(3) {
            bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
        }
    }
    let buf = image::RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buf)])))
}

/// 解一张静态 WebP(海报)。
fn decode_still(bytes: &'static [u8]) -> Option<Arc<RenderImage>> {
    let mut dec = WebPDecoder::new(Cursor::new(bytes)).ok()?;
    let (w, h) = dec.dimensions();
    let mut buf = vec![0; dec.output_buffer_size()?];
    dec.read_image(&mut buf).ok()?;
    to_render_image(&buf, w, h, dec.has_alpha())
}

/// 动画的解码状态:解码器 + 一帧大小的输出缓冲(复用,不每帧分配)。
struct Stream {
    dec: WebPDecoder<Cursor<&'static [u8]>>,
    buf: Vec<u8>,
}

impl Stream {
    fn open(bytes: &'static [u8]) -> Option<Stream> {
        let dec = WebPDecoder::new(Cursor::new(bytes)).ok()?;
        if !dec.is_animated() {
            return None;
        }
        let buf = vec![0; dec.output_buffer_size()?];
        Some(Stream { dec, buf })
    }

    /// 下一帧和它该停留的时长。到尾自动从头来。
    fn next_frame(&mut self) -> Option<(Arc<RenderImage>, Duration)> {
        let ms = match self.dec.read_frame(&mut self.buf) {
            Ok(ms) => ms,
            Err(DecodingError::NoMoreFrames) => {
                self.dec.reset_animation();
                self.dec.read_frame(&mut self.buf).ok()?
            }
            Err(_) => return None,
        };
        let (w, h) = self.dec.dimensions();
        // 帧时长 0 的(有的编码器这么写)按 20fps 算,别让循环空转
        let ms = if ms == 0 { 50 } else { ms.max(16) };
        Some((to_render_image(&self.buf, w, h, self.dec.has_alpha())?, Duration::from_millis(ms as u64)))
    }
}

pub(crate) struct ClipPlayer {
    /// 播的是哪一页(引导用它判断要不要换播放器)
    pub page: usize,
    pub dark: bool,
    /// 只画海报(系统「减少动态效果」)
    pub still: bool,
    stream: Option<Arc<Mutex<Stream>>>,
    frame: Option<Arc<RenderImage>>,
    /// 换下来的帧:再换一次帧时释放(多留一帧,免得纹理在还可能被画时就没了)
    retired: Vec<Arc<RenderImage>>,
    playing: bool,
    window_active: bool,
    _task: Option<Task<()>>,
    _poster: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl ClipPlayer {
    pub fn new(page: usize, dark: bool, still: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let stream = if still {
            None
        } else {
            onboarding_clip(&clip_name(page, dark, false)).and_then(Stream::open).map(|s| Arc::new(Mutex::new(s)))
        };
        // 窗口激活 / 失焦时开停(失焦后不再解码、不再重画)
        let sub = cx.observe_window_activation(window, |this, window, cx| {
            this.window_active = window.is_window_active();
            if this.window_active {
                this.play(cx);
            }
        });
        let mut player = ClipPlayer {
            page,
            dark,
            still,
            stream,
            frame: None,
            retired: Vec::new(),
            playing: false,
            window_active: window.is_window_active(),
            _task: None,
            _poster: None,
            _subs: vec![sub],
        };
        // 要播动图就直接从第 0 帧播,**不先垫海报**:海报取的是每页最能说明问题的高潮时刻,先垫它的话
        // 每次翻页都是「闪一下高潮画面 → 跳回开头」,看着像混进了别页的内容(2026-10-10 用户反馈)。
        // 海报只给「减少动态效果」和动图解不出来时用。
        if player.stream.is_some() {
            player.play(cx);
            if !player.playing {
                // 窗口没激活不播:至少把第 0 帧画上,别空着
                player.show_next_frame(cx);
            }
            return player;
        }
        let poster = onboarding_clip(&clip_name(page, dark, true));
        player._poster = Some(cx.spawn(async move |this, cx| {
            let Some(bytes) = poster else { return };
            let img = cx.background_executor().spawn(async move { decode_still(bytes) }).await;
            let _ = this.update(cx, |p, cx| {
                if p.frame.is_none() {
                    if let Some(img) = img {
                        p.frame = Some(img);
                        cx.notify();
                    }
                }
            });
        }));
        player
    }

    /// 开始播放(已在播 / 只画海报 / 窗口没激活时什么也不做)。
    fn play(&mut self, cx: &mut Context<Self>) {
        if self.playing || self.still || !self.window_active {
            return;
        }
        let Some(stream) = self.stream.clone() else { return };
        self.playing = true;
        self._task = Some(cx.spawn(async move |this, cx| {
            loop {
                let started = Instant::now();
                let s = stream.clone();
                let next = cx
                    .background_executor()
                    .spawn(async move { s.lock().ok().and_then(|mut s| s.next_frame()) })
                    .await;
                let Some((img, delay)) = next else { break };
                let keep = this
                    .update(cx, |p, cx| {
                        p.swap(img, cx);
                        p.window_active
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
                cx.background_executor().timer(delay.saturating_sub(started.elapsed())).await;
            }
            let _ = this.update(cx, |p, _| p.playing = false);
        }));
    }

    /// 不播放时只解出下一帧画上(窗口没激活时的第 0 帧)。
    fn show_next_frame(&mut self, cx: &mut Context<Self>) {
        let Some(stream) = self.stream.clone() else { return };
        self._poster = Some(cx.spawn(async move |this, cx| {
            let next = cx
                .background_executor()
                .spawn(async move { stream.lock().ok().and_then(|mut s| s.next_frame()) })
                .await;
            if let Some((img, _)) = next {
                let _ = this.update(cx, |p, cx| {
                    if p.frame.is_none() {
                        p.swap(img, cx);
                    }
                });
            }
        }));
    }

    fn swap(&mut self, img: Arc<RenderImage>, cx: &mut Context<Self>) {
        for old in self.retired.drain(..) {
            cx.drop_image(old, None);
        }
        if let Some(old) = self.frame.replace(img) {
            self.retired.push(old);
        }
        cx.notify();
    }

    /// 释放所有帧的纹理。换页 / 关闭引导时调(之后这个播放器就扔掉了)。
    /// 在窗口的 update 里调要把那个窗口传进来(它那时不在 App 的窗口表里)。
    pub fn release(&mut self, window: Option<&mut Window>, cx: &mut App) {
        self._task = None;
        self.playing = false;
        self.stream = None;
        let mut imgs: Vec<Arc<RenderImage>> = self.retired.drain(..).collect();
        imgs.extend(self.frame.take());
        match window {
            Some(w) => {
                for img in imgs {
                    cx.drop_image(img, Some(&mut *w));
                }
            }
            None => {
                for img in imgs {
                    cx.drop_image(img, None);
                }
            }
        }
    }
}

impl Render for ClipPlayer {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match &self.frame {
            Some(f) => img(ImageSource::Render(f.clone())).size_full().rounded(px(11.)).object_fit(ObjectFit::Cover).into_any_element(),
            None => div().size_full().into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    // 别 `use super::*`:会把 gpui 的 `test` 属性宏带进来盖掉 `#[test]`(见 CLAUDE.md)
    use super::{clip_name, onboarding_clip, PAGE_CLIPS};
    use image_webp::WebPDecoder;
    use std::io::Cursor;

    #[test]
    fn 六页深浅动图和海报全都在() {
        let mut missing = Vec::new();
        for page in 0..PAGE_CLIPS.len() {
            for dark in [false, true] {
                for poster in [false, true] {
                    let name = clip_name(page, dark, poster);
                    if onboarding_clip(&name).is_none() {
                        missing.push(name);
                    }
                }
            }
        }
        assert!(missing.is_empty(), "assets/onboarding 缺资源:{missing:?}");
    }

    #[test]
    fn 动图能解且尺寸一致() {
        for page in 0..PAGE_CLIPS.len() {
            for dark in [false, true] {
                let clip = onboarding_clip(&clip_name(page, dark, false)).unwrap();
                let mut dec = WebPDecoder::new(Cursor::new(clip)).unwrap();
                assert!(dec.is_animated(), "{} 不是动图", clip_name(page, dark, false));
                assert_eq!(dec.dimensions(), (1200, 672));
                let mut buf = vec![0; dec.output_buffer_size().unwrap()];
                assert!(dec.read_frame(&mut buf).is_ok());

                let poster = onboarding_clip(&clip_name(page, dark, true)).unwrap();
                let dec = WebPDecoder::new(Cursor::new(poster)).unwrap();
                assert_eq!(dec.dimensions(), (1200, 672));
            }
        }
    }

    #[test]
    fn 播放到尾会从头再来() {
        let clip = onboarding_clip(&clip_name(5, false, false)).unwrap();
        let mut s = super::Stream::open(clip).unwrap();
        let n = s.dec.num_frames() as usize;
        // 解过尾巴也不该失败
        for _ in 0..(n + 2) {
            assert!(s.next_frame().is_some());
        }
    }
}
