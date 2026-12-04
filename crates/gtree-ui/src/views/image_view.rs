//! 文件页看图:默认「适应窗口」(等比缩小到放得下,小图不放大),可放大看细节、拖动 / 滚动平移。
//!
//! 以前是 `img(..).size_full().object_fit(ScaleDown)`:预览区是弹性子项、高度对图片来说不确定,
//! 竖长图按原尺寸排、上下都被裁掉(用户报过)。现在预览区的大小用 canvas 量出来,图片原始像素尺寸从
//! GPUI 的图片缓存里拿(和 `img(path)` 同一份,不多解一次),显示的像素宽高自己算 —— 见 CLAUDE.md
//! 「img(..).object_fit(ScaleDown) 要给它确定的像素宽高」。
//!
//! 操作:⌘0 适应窗口、⌘1 实际大小、⌘= / ⌘- 缩放(只在看图区域有焦点时 —— 点一下图就有;
//! 平时这几个键是侧栏切换 / 关系图缩放),捏合 / ⌘+滚轮以指针为中心缩放,双击在「适应 ↔ 100%」之间切换,
//! 放大后按住拖动或滚动平移。「宽 × 高 · 比例」和缩放按钮在这一块的头部右侧(`RootView::render_file_actions`,
//! 窄块收进「…」),不再浮在图上。
//!
//! 样子照 VS Code / 预览:底色就是编辑器的底色(主题背景),图在块里水平垂直都居中、四周留 [`PAD`];
//! 透明图底下铺淡棋盘格(只在图片范围内,两种灰由主题前景色按透明度调出来,深浅主题各自合适)。

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::*;
use gpui_component::scroll::{ScrollableElement, ScrollbarAxis};
use gpui_component::ActiveTheme;

actions!(image_view, [ImageFit, ImageActual, ImageZoomIn, ImageZoomOut]);

/// 图片四周留的空白(逻辑像素)
const PAD: f32 = 24.;
/// 透明图底下棋盘格一格的边长(逻辑像素)
const CHECKER: f32 = 8.;
const ZOOM_MIN: f32 = 0.02;
const ZOOM_MAX: f32 = 16.;
/// ⌘= / ⌘- 走的档位(同「预览」:落在整齐的比例上,来回按能回到原处)
const STOPS: [f32; 15] = [0.05, 0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 1., 1.25, 1.5, 2., 3., 4., 6., 8.];

/// 适应窗口的比例:宽、高都放得下,小图不放大。
pub(crate) fn fit_scale(img: (f32, f32), area: (f32, f32)) -> f32 {
    let (iw, ih) = (img.0.max(1.), img.1.max(1.));
    let (aw, ah) = ((area.0 - 2. * PAD).max(1.), (area.1 - 2. * PAD).max(1.));
    (aw / iw).min(ah / ih).min(1.)
}

/// 从 `cur` 往上 / 往下走一档。
pub(crate) fn step_zoom(cur: f32, up: bool) -> f32 {
    let next = if up {
        STOPS.iter().copied().find(|s| *s > cur * 1.001).unwrap_or(cur * 1.25)
    } else {
        STOPS.iter().rev().copied().find(|s| *s < cur * 0.999).unwrap_or(cur / 1.25)
    };
    next.clamp(ZOOM_MIN, ZOOM_MAX)
}

pub(crate) struct ImageView {
    path: PathBuf,
    /// svg 由 GPUI 按 2 倍栅格化,像素尺寸要除回去
    svg: bool,
    /// None = 适应窗口(随窗口大小变);Some = 用户定的比例
    zoom: Option<f32>,
    /// 上一帧实际显示的比例(放大缩小从它起步、缩放锚点也用它)
    shown: f32,
    /// 图片原始尺寸(逻辑像素),载入后才有
    natural: Option<(f32, f32)>,
    /// 预览区(视口)在窗口里的位置大小,canvas 量出来
    viewport: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    /// 拖动平移:按下时的鼠标位置、滚动偏移
    pan: Option<(Point<Pixels>, Point<Pixels>)>,
    /// 图片读不出来
    failed: bool,
}

impl ImageView {
    pub fn new(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        Self {
            path,
            svg,
            zoom: None,
            shown: 1.,
            natural: None,
            viewport: Rc::new(Cell::new(Bounds::default())),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            pan: None,
            failed: false,
        }
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    fn area(&self) -> (f32, f32) {
        let s = self.viewport.get().size;
        (s.width.into(), s.height.into())
    }

    /// 内容(图片 + 四周空白)的大小:不足视口的按视口算(图片居中)
    fn content(&self, scale: f32) -> (f32, f32) {
        let (iw, ih) = self.natural.unwrap_or((0., 0.));
        let (aw, ah) = self.area();
        ((iw * scale + 2. * PAD).max(aw), (ih * scale + 2. * PAD).max(ah))
    }

    /// 头部显示用:(宽, 高, 百分比);没载完 / 读不出来时 None。
    pub fn info(&self) -> Option<(u32, u32, u32)> {
        let (iw, ih) = self.natural.filter(|_| !self.failed)?;
        Some((iw.round() as u32, ih.round() as u32, (self.shown * 100.).round() as u32))
    }

    /// 1:1(实际大小,以视口中心为锚)
    pub fn actual(&mut self, cx: &mut Context<Self>) {
        self.zoom_at(1., None, cx);
    }

    pub fn fit(&mut self, cx: &mut Context<Self>) {
        self.zoom = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// 缩放到 `next`,让 `anchor`(窗口坐标;None = 视口中心)底下那一点不动。
    fn zoom_at(&mut self, next: f32, anchor: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let Some((iw, ih)) = self.natural else { return };
        let (z0, z1) = (self.shown, next.clamp(ZOOM_MIN, ZOOM_MAX));
        let vp = self.viewport.get();
        let p = anchor.map_or(point(vp.size.width / 2., vp.size.height / 2.), |a| a - vp.origin);
        let (p, off) = ((f32::from(p.x), f32::from(p.y)), self.scroll.offset());
        let off = (f32::from(off.x), f32::from(off.y));
        // 内容坐标 c = p - offset;图片左上角在内容里的位置 o = (内容 - 图) / 2
        let ((cw0, ch0), (cw1, ch1)) = (self.content(z0), self.content(z1));
        let (ox0, oy0) = ((cw0 - iw * z0) / 2., (ch0 - ih * z0) / 2.);
        let (ox1, oy1) = ((cw1 - iw * z1) / 2., (ch1 - ih * z1) / 2.);
        // 指针底下是图片上的哪一点(图片像素)
        let (u, v) = ((p.0 - off.0 - ox0) / z0, (p.1 - off.1 - oy0) / z0);
        let (aw, ah) = self.area();
        let nx = (p.0 - ox1 - u * z1).clamp(-(cw1 - aw).max(0.), 0.);
        let ny = (p.1 - oy1 - v * z1).clamp(-(ch1 - ah).max(0.), 0.);
        self.scroll.set_offset(point(px(nx), px(ny)));
        self.zoom = Some(z1);
        self.shown = z1;
        cx.notify();
    }

    pub fn step(&mut self, up: bool, cx: &mut Context<Self>) {
        let next = step_zoom(self.shown, up);
        self.zoom_at(next, None, cx);
    }

    /// 比视口大(能平移)
    fn pannable(&self) -> bool {
        let (cw, ch) = self.content(self.shown);
        let (aw, ah) = self.area();
        cw > aw + 0.5 || ch > ah + 0.5
    }
}

impl Render for ImageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // 底色 = 编辑器的底色(编辑器自己不画底,露出的就是块的主题背景),不再是一块中灰
        let (muted, bg, fg) = (theme.muted_foreground, theme.background, theme.foreground);
        let t = &crate::i18n::t().file;
        // 和 `img(path)` 同一份缓存:这里拿尺寸,不会再解一遍;没载完时返回 None,载完会重画这个视图
        let source = Resource::Path(self.path.clone().into());
        let loaded = window.use_asset::<ImgResourceLoader>(&source, cx);
        let info_before = self.info();
        self.failed = false;
        match &loaded {
            Some(Ok(image)) => {
                let s = image.size(0);
                let k = if self.svg { 2. } else { 1. };
                self.natural = Some((s.width.0 as f32 / k, s.height.0 as f32 / k));
            }
            Some(Err(_)) => self.failed = true,
            None => {}
        }
        let failed = self.failed;
        let area = self.area();
        let measured = area.0 > 0. && area.1 > 0.;
        let scale = match (self.zoom, self.natural) {
            (Some(z), _) => z,
            (None, Some(n)) if measured => fit_scale(n, area),
            _ => self.shown,
        };
        self.shown = scale;
        // 尺寸 / 比例在这里才定(载完才知道尺寸,适应窗口跟着块大小变):变了的话下一帧再画一次,
        // 头部的「宽 × 高 · 27%」才跟得上(头部由 RootView 先画,读到的是上一帧的)
        if self.info() != info_before {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let (cw, ch) = self.content(scale);

        // 量视口;大小变了重画一次(适应窗口的比例跟着变)。⌘+滚轮 = 缩放,要在捕获阶段截下,
        // 不然里层的滚动容器先把它当滚动吃掉了(同关系图)
        let view = cx.entity();
        let vp = self.viewport.clone();
        let measure = canvas(
            move |b, window, _| {
                let old = vp.get();
                if (old.size.width - b.size.width).abs() > px(0.5) || (old.size.height - b.size.height).abs() > px(0.5) {
                    window.refresh();
                }
                vp.set(b);
            },
            move |bounds, _, window, _| {
                let view = view.clone();
                window.on_mouse_event(move |e: &ScrollWheelEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !e.modifiers.platform || !bounds.contains(&e.position) {
                        return;
                    }
                    let dy = f32::from(e.delta.pixel_delta(px(16.)).y);
                    view.update(cx, |this, cx| {
                        let next = this.shown * (1. + dy * 0.004);
                        this.zoom_at(next, Some(e.position), cx);
                    });
                    window.refresh();
                    cx.stop_propagation();
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let picture = match (failed, self.natural) {
            (true, _) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(muted)
                .child(t.img_unreadable)
                .into_any_element(),
            // 没量到 / 没载完:先空着,免得按错的尺寸闪一下
            (false, Some((iw, ih))) if measured => {
                let (w, h) = (px(iw * scale), px(ih * scale));
                // 棋盘格:只铺在图片范围内(透明的地方看得出来,不透明的图盖住看不见)。
                // 着色器按设备像素算格子,乘缩放系数让一格总是 8 个逻辑像素
                let cell = CHECKER * window.scale_factor();
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(cw))
                    .h(px(ch))
                    .child(
                        div()
                            .flex_none()
                            .relative()
                            .w(w)
                            .h(h)
                            .bg(bg)
                            .child(div().absolute().top_0().left_0().size_full().bg(checkerboard(fg.opacity(0.07), cell)))
                            .child(img(self.path.clone()).absolute().top_0().left_0().w(w).h(h).object_fit(ObjectFit::Fill)),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        };

        let pannable = self.pannable();
        let panning = self.pan.is_some();

        div()
            .id("file-image")
            .key_context("ImageViewer")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(bg)
            .on_action(cx.listener(|this, _: &ImageFit, _w, cx| this.fit(cx)))
            .on_action(cx.listener(|this, _: &ImageActual, _w, cx| this.zoom_at(1., None, cx)))
            .on_action(cx.listener(|this, _: &ImageZoomIn, _w, cx| this.step(true, cx)))
            .on_action(cx.listener(|this, _: &ImageZoomOut, _w, cx| this.step(false, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if e.click_count >= 2 {
                        // 双击:适应 ↔ 100%(以点的位置为中心放大)
                        if this.zoom.is_some() {
                            this.fit(cx);
                        } else {
                            this.zoom_at(1., Some(e.position), cx);
                        }
                    } else if this.pannable() {
                        this.pan = Some((e.position, this.scroll.offset()));
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                let Some((start, from)) = this.pan else { return };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.pan = None;
                    cx.notify();
                    return;
                }
                let max = this.scroll.max_offset();
                let next = from + (e.position - start);
                this.scroll.set_offset(point(next.x.clamp(-max.x, px(0.)), next.y.clamp(-max.y, px(0.))));
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _w, cx| {
                    if this.pan.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_pinch(cx.listener(|this, e: &PinchEvent, _w, cx| {
                let next = this.shown * (1. + e.delta);
                this.zoom_at(next, Some(e.position), cx);
            }))
            .child(measure)
            .child(
                div()
                    .id("file-image-scroll")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .when(pannable, |d| d.cursor(if panning { CursorStyle::ClosedHand } else { CursorStyle::OpenHand }))
                    .child(picture),
            )
            .scrollbar(&self.scroll, ScrollbarAxis::Both)
    }
}

#[cfg(test)]
mod tests {
    use super::{fit_scale, step_zoom, PAD};

    #[test]
    fn 适应窗口_等比缩到放得下_小图不放大() {
        let area = (800. + 2. * PAD, 600. + 2. * PAD);
        // 竖长图按高缩
        assert!((fit_scale((1000., 3000.), area) - 0.2).abs() < 1e-4);
        // 横长图按宽缩
        assert!((fit_scale((3000., 800.), area) - 800. / 3000.).abs() < 1e-4);
        // 小图保持原尺寸
        assert_eq!(fit_scale((64., 64.), area), 1.);
    }

    #[test]
    fn 缩放档位_来回按能回到原处() {
        assert_eq!(step_zoom(1., true), 1.25);
        assert_eq!(step_zoom(1.25, false), 1.);
        // 不在档位上的(适应窗口算出来的 47%)走到相邻的档
        assert_eq!(step_zoom(0.47, true), 0.5);
        assert_eq!(step_zoom(0.47, false), 0.33);
        assert_eq!(step_zoom(8., true), 10.);
        assert!(step_zoom(0.05, false) >= 0.02);
    }
}
