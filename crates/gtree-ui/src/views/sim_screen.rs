//! 模拟器的实时画面(右面板「模拟器」标签里那块手机屏幕)。
//!
//! 独立 Entity,照 `clip_player` 的写法:后台读设备主屏的 IOSurface,内容变了(seed 变)才拷一帧、
//! 换上新帧,换下来的纹理下一次换帧时 `drop_image`。静止时不拷贝、不重画;一段时间没变化就放慢查询。
//! 标签不显示时整个 Entity 扔掉,任务随之停止。
//!
//! 鼠标在画面上按下 / 拖动 / 松开 = 手指触摸,坐标换算成设备的「点」,按顺序交给一个专门的线程发出去。
//!
//! 点一下画面它就拿到键盘焦点(点别处还给根视图):方向键、退格、回车这些在 `on_key_down` 里转成 HID 按键;
//! 普通字符和输入法上屏的文字走文字输入通道(`EntityInputHandler`,同 gpui-term 的终端),ASCII 逐键发,
//! 中文等非 ASCII 走设备剪贴板 + ⌘V;⌘V 把 Mac 剪贴板的文字粘进去,其余 ⌘ 组合照常交给 gtree。
//! 触摸、按键、文字共用一个发送线程,先后顺序不乱。

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::ActiveTheme as _;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 画面读多宽(像素):右面板 300 宽 × Retina 2 倍,留点余量。
const READ_MIN_W: u32 = 560;
/// 有变化时查新帧的间隔(约 60fps,和模拟器自己的刷新一致);2 秒没变化后放慢到 10Hz。
const FAST: Duration = Duration::from_millis(16);
const SLOW: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq)]
enum TouchPhase {
    Down,
    Move,
    Up,
}

/// 交给发送线程的一条输入。
#[derive(Clone, Debug, PartialEq)]
enum Cmd {
    Touch(TouchPhase, f32, f32),
    /// (HID 键盘页 usage, Shift)
    Key(u32, bool),
    /// 走设备剪贴板 + ⌘V 的文字
    Text(String),
}

/// 功能键 → HID usage(键盘页)。普通字符不在这里,走文字输入通道。
fn special_key_usage(key: &str) -> Option<u32> {
    Some(match key {
        "enter" => 40,
        "escape" => 41,
        "backspace" => 42,
        "tab" => 43,
        "home" => 74,
        "pageup" => 75,
        "delete" => 76,
        "end" => 77,
        "pagedown" => 78,
        "right" => 79,
        "left" => 80,
        "down" => 81,
        "up" => 82,
        _ => return None,
    })
}

/// 上屏的一段文字 → 发送顺序:能按键打的 ASCII 逐键,其余(中文、emoji…)连成一段走剪贴板。
fn text_cmds(text: &str) -> Vec<Cmd> {
    let mut out = Vec::new();
    let mut run = String::new();
    for c in text.chars() {
        match gtree_sim::hid::key_usage(c) {
            Some((usage, shift)) => {
                if !run.is_empty() {
                    out.push(Cmd::Text(std::mem::take(&mut run)));
                }
                out.push(Cmd::Key(usage, shift));
            }
            None => run.push(c),
        }
    }
    if !run.is_empty() {
        out.push(Cmd::Text(run));
    }
    out
}

/// 发送线程每次取出的一批:拖动只留最新的一个(发得比鼠标来得慢时不排队、不越拖越落后),
/// 其余(按下 / 松开 / 按键 / 文字)一个不丢、顺序不变,遇到时先把攒着的拖动发掉。
fn coalesce(batch: Vec<Cmd>) -> Vec<Cmd> {
    let mut out = Vec::with_capacity(batch.len());
    let mut pending_move = None;
    for c in batch {
        if let Cmd::Touch(TouchPhase::Move, ..) = c {
            pending_move = Some(c);
            continue;
        }
        out.extend(pending_move.take());
        out.push(c);
    }
    out.extend(pending_move);
    out
}

pub(crate) struct SimScreen {
    pub udid: String,
    frame: Option<Arc<RenderImage>>,
    retired: Vec<Arc<RenderImage>>,
    /// 设备屏幕大小(点);拿到第一帧前按 iPhone 的比例占位
    pt: (f32, f32),
    /// 读不到画面的原因(还没启动完 / 已关机)。有画面就清掉
    pub error: Option<String>,
    /// 画面画在窗口里的哪块(鼠标坐标换算用)
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// 外层可用空间(布局后量出来,下一帧按它排画面)
    avail: Rc<Cell<(f32, f32)>>,
    tx: std::sync::mpsc::Sender<Cmd>,
    /// 键盘焦点:有它时按键转进设备
    focus: FocusHandle,
    /// 点到画面外时焦点还给谁(根视图,快捷键才有地方派)
    root_focus: FocusHandle,
    /// 上一次渲染时有没有焦点(Entity 扔掉前判断要不要把焦点还给根视图)
    pub focused: bool,
    /// 输入法正在拼写的文字(还没上屏)
    marked: Option<String>,
    /// 最近一次触摸:触摸后立刻回到快速取帧(慢速时第一帧要等 200ms,拖起来像没反应)
    touched: Arc<std::sync::Mutex<Instant>>,
    pressed: bool,
    last_move: Instant,
    _task: Task<()>,
}

/// 后台读帧的结果。
enum Read {
    Frame(Arc<RenderImage>, (f32, f32)),
    Same,
    Err(String),
}

impl SimScreen {
    pub fn new(udid: String, root_focus: FocusHandle, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<Cmd>();
        let id = udid.clone();
        // 触摸、按键都是跨进程调用,必须按顺序发(按下 → 拖动 → 松开、一个个字母),一个线程串行处理,
        // 不占主线程;Entity 扔掉后发送端没了,线程自己结束
        std::thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut batch = vec![first];
                batch.extend(rx.try_iter());
                for c in coalesce(batch) {
                    send_cmd(&id, c);
                }
            }
        });
        let touched = Arc::new(std::sync::Mutex::new(Instant::now()));
        let task = Self::start(udid.clone(), touched.clone(), cx);
        Self {
            udid,
            frame: None,
            retired: Vec::new(),
            pt: (393., 852.),
            error: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
            avail: Rc::new(Cell::new((0., 0.))),
            tx,
            focus: cx.focus_handle(),
            root_focus,
            focused: false,
            marked: None,
            touched,
            pressed: false,
            last_move: Instant::now(),
            _task: task,
        }
    }

    #[cfg(target_os = "macos")]
    fn start(udid: String, touched: Arc<std::sync::Mutex<Instant>>, cx: &mut Context<Self>) -> Task<()> {
        use gtree_sim::display::Display;
        use std::sync::Mutex;
        let display: Arc<Mutex<Option<(Display, u32, Instant)>>> = Arc::new(Mutex::new(None));
        cx.spawn(async move |this, cx| {
            let mut last_change = Instant::now();
            // 调试日志:每秒换了几帧、读一帧平均多久
            let (mut stat_at, mut stat_n, mut stat_ms) = (Instant::now(), 0u32, 0f32);
            loop {
                let started = Instant::now();
                let (d, id) = (display.clone(), udid.clone());
                let r = cx
                    .background_executor()
                    .spawn(async move {
                        let mut g = d.lock().unwrap();
                        if g.is_none() {
                            match Display::open(&id) {
                                Ok(disp) => *g = Some((disp, u32::MAX, Instant::now())),
                                Err(e) => return Read::Err(format!("{e:#}")),
                            }
                        }
                        let (disp, seen, refreshed) = g.as_mut().unwrap();
                        // 每秒重取一次 surface:设备重启后旧的那块不再更新
                        if refreshed.elapsed() > Duration::from_secs(1) {
                            if disp.refresh().is_err() {
                                *g = None;
                                return Read::Err("device screen went away".into());
                            }
                            *refreshed = Instant::now();
                        }
                        if disp.seed() == *seen {
                            return Read::Same;
                        }
                        let f = disp.read(READ_MIN_W);
                        *seen = f.seed;
                        let pt = (disp.screen.pt_w(), disp.screen.pt_h());
                        match image::RgbaImage::from_raw(f.w, f.h, f.bgra) {
                            // RenderImage 要的就是 BGRA,像素原样交过去
                            Some(buf) => Read::Frame(Arc::new(RenderImage::new([image::Frame::new(buf)])), pt),
                            None => Read::Same,
                        }
                    })
                    .await;
                let delay = match r {
                    Read::Frame(img, pt) => {
                        last_change = Instant::now();
                        stat_n += 1;
                        stat_ms += started.elapsed().as_secs_f32() * 1000.;
                        if stat_at.elapsed() >= Duration::from_secs(1) {
                            tracing::debug!(fps = stat_n, read_ms = stat_ms / stat_n as f32, "simulator: frames");
                            (stat_at, stat_n, stat_ms) = (Instant::now(), 0, 0.);
                        }
                        if this.update(cx, |s, cx| s.swap(img, pt, cx)).is_err() {
                            return;
                        }
                        FAST
                    }
                    Read::Same => {
                        let idle = last_change.elapsed().min(touched.lock().map(|t| t.elapsed()).unwrap_or_default());
                        if idle > Duration::from_secs(2) { SLOW } else { FAST }
                    }
                    Read::Err(e) => {
                        let gone = this
                            .update(cx, |s, cx| {
                                if s.error.as_deref() != Some(&e) {
                                    s.error = Some(e);
                                    cx.notify();
                                }
                            })
                            .is_err();
                        if gone {
                            return;
                        }
                        Duration::from_secs(1)
                    }
                };
                // 按节拍走:读帧用掉的时间算在间隔里(否则 60fps 的间隔实际只有 30fps)
                cx.background_executor().timer(delay.saturating_sub(started.elapsed())).await;
            }
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn start(_udid: String, _touched: Arc<std::sync::Mutex<Instant>>, _cx: &mut Context<Self>) -> Task<()> {
        Task::ready(())
    }

    fn swap(&mut self, img: Arc<RenderImage>, pt: (f32, f32), cx: &mut Context<Self>) {
        for old in self.retired.drain(..) {
            cx.drop_image(old, None);
        }
        if let Some(old) = self.frame.replace(img) {
            self.retired.push(old);
        }
        self.pt = pt;
        self.error = None;
        cx.notify();
    }

    /// 有没有画面(没有时面板显示「正在启动」/「已关闭」)。
    pub fn has_frame(&self) -> bool {
        self.frame.is_some() && self.error.is_none()
    }

    /// 释放纹理(Entity 扔掉前调)。
    pub fn release(&mut self, cx: &mut App) {
        for img in self.retired.drain(..).chain(self.frame.take()) {
            cx.drop_image(img, None);
        }
    }

    /// 窗口坐标 → 设备的点。
    fn to_point(&self, pos: Point<Pixels>) -> (f32, f32) {
        let b = self.bounds.get();
        let (bw, bh): (f32, f32) = (b.size.width.into(), b.size.height.into());
        let (ox, oy): (f32, f32) = (b.origin.x.into(), b.origin.y.into());
        let (px, py): (f32, f32) = (pos.x.into(), pos.y.into());
        let fx = ((px - ox) / bw.max(1.)).clamp(0., 1.);
        let fy = ((py - oy) / bh.max(1.)).clamp(0., 1.);
        (fx * self.pt.0, fy * self.pt.1)
    }

    fn touch(&mut self, phase: TouchPhase, pos: Point<Pixels>) {
        let (x, y) = self.to_point(pos);
        if let Ok(mut t) = self.touched.lock() {
            *t = Instant::now();
        }
        if matches!(phase, TouchPhase::Move) {
            tracing::trace!(x, y, "simulator: mouse → touch");
        } else {
            tracing::debug!(x, y, "simulator: mouse down / up → touch");
        }
        let _ = self.tx.send(Cmd::Touch(phase, x, y));
    }

    fn send(&self, c: Cmd) {
        if let Ok(mut t) = self.touched.lock() {
            *t = Instant::now();
        }
        let _ = self.tx.send(c);
    }

    /// 功能键(方向、退格、回车…)和 ⌘V。普通字符不在这里截,交给文字输入通道 —— 输入法才能工作。
    fn key_down(&mut self, e: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        let m = &ks.modifiers;
        if self.marked.is_some() {
            return;
        }
        if m.platform {
            // ⌘V:Mac 剪贴板的文字粘进设备;其余 ⌘ 组合是 gtree 的快捷键,不截
            if ks.key == "v" && !m.shift && !m.alt && !m.control {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()).filter(|t| !t.is_empty()) {
                    self.send(Cmd::Text(text));
                }
                cx.stop_propagation();
            }
            return;
        }
        if m.control {
            return;
        }
        if let Some(usage) = special_key_usage(&ks.key) {
            tracing::debug!(key = %ks.key, "simulator: key");
            self.send(Cmd::Key(usage, m.shift));
            cx.stop_propagation();
        }
    }

    /// 输入法上屏 / 普通字符。
    fn commit_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.marked = None;
        tracing::debug!(chars = text.chars().count(), "simulator: text input");
        for c in text_cmds(text) {
            self.send(c);
        }
        cx.notify();
    }
}

impl EntityInputHandler for SimScreen {
    fn text_for_range(&mut self, _: std::ops::Range<usize>, _: &mut Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        // 这里没有可编辑的文本(文本在设备里):告诉系统光标在 0、没有选中
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        self.marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.commit_text(text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!text.is_empty()).then(|| text.to_string());
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: std::ops::Range<usize>, element_bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        // 候选框贴在画面下半截(设备的键盘大致在那儿),不挡住上面的输入框
        let b = element_bounds;
        Some(Bounds::new(point(b.origin.x + px(12.), b.origin.y + b.size.height * 0.6), size(px(2.), px(18.))))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

#[cfg(target_os = "macos")]
fn send_cmd(udid: &str, c: Cmd) {
    use gtree_sim::hid;
    match c {
        Cmd::Touch(phase, x, y) => send_touch(udid, phase, x, y),
        Cmd::Key(usage, shift) => {
            if let Err(e) = hid::key(udid, usage, shift, false) {
                tracing::warn!("simulator key: {e:#}");
            }
        }
        Cmd::Text(text) => {
            if let Err(e) = hid::type_text(udid, &text) {
                tracing::warn!("simulator text: {e:#}");
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn send_cmd(_udid: &str, _c: Cmd) {}

#[cfg(target_os = "macos")]
fn send_touch(udid: &str, phase: TouchPhase, x: f32, y: f32) {
    use gtree_sim::hid::{self, Phase};
    let p = match phase {
        TouchPhase::Down => Phase::Down,
        TouchPhase::Move => Phase::Move,
        TouchPhase::Up => Phase::Up,
    };
    let t = std::time::Instant::now();
    match hid::touch(udid, p, x, y) {
        Ok(()) => tracing::trace!(ms = t.elapsed().as_millis() as u64, "simulator: touch sent"),
        Err(e) => tracing::warn!("simulator touch: {e:#}"),
    }
}

/// 画面下方给「键盘输入会发给模拟器」留的高度(一直留着,拿到 / 失去焦点时手机不上下跳)。
const HINT_H: f32 = 18.;
/// 机身边框约为屏幕宽的 3.5%。
const BEZEL_K: f32 = 0.035;

/// 可用空间 (宽, 高) 里按设备比例能放下的屏幕宽度(点 → 像素):宽、高两个方向都要放得下(含机身边框)。
fn fit_screen_width(avail: (f32, f32), aspect: f32) -> f32 {
    let (aw, ah) = avail;
    (aw / (1. + 2. * BEZEL_K)).min(ah / (aspect + 2. * BEZEL_K)).max(80.)
}

impl Render for SimScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 机身:用主题的前景色(浅色主题下是黑色机身,深色下是浅色机身),只是个轮廓,不表达状态
        let body = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let focused = self.focus.is_focused(window);
        self.focused = focused;
        let aspect = self.pt.1 / self.pt.0.max(1.);
        let (aw, ah) = self.avail.get();
        // 还没量到(第一帧):按右面板的宽度估
        let (aw, ah) = if aw > 0. { (aw, ah) } else { (268., 600.) };
        let w = fit_screen_width((aw, (ah - HINT_H).max(0.)), aspect);
        let h = w * aspect;
        let bezel = w * BEZEL_K;
        // 屏幕圆角约 13%(iPhone 的比例)
        let radius = w * 0.13;
        let avail = self.avail.clone();
        let bounds = self.bounds.clone();
        let (focus, root_focus, entity) = (self.focus.clone(), self.root_focus.clone(), cx.entity());
        div()
            .size_full()
            .relative()
            .child(
                canvas(
                    move |b, window, _| {
                        let s: (f32, f32) = (b.size.width.into(), b.size.height.into());
                        if (s.0 - avail.get().0).abs() > 0.5 || (s.1 - avail.get().1).abs() > 0.5 {
                            avail.set(s);
                            window.refresh();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                div().absolute().top_0().left_0().right_0().bottom(px(HINT_H)).flex().items_center().justify_center().child(
                    div()
                        .flex_none()
                        .p(px(bezel))
                        .rounded(px(radius + bezel))
                        .bg(body)
                        .shadow_md()
                        .child(
                            div()
                                .id("sim-screen")
                                .key_context("SimScreen")
                                .track_focus(&self.focus)
                                .relative()
                                .w(px(w))
                                .h(px(h))
                                .rounded(px(radius))
                                .bg(gpui::black())
                                // 圆角要给图片本身:外层 overflow_hidden 裁不出圆角
                                .when_some(self.frame.clone(), |d, f| {
                                    d.child(img(ImageSource::Render(f)).w(px(w)).h(px(h)).rounded(px(radius)).object_fit(ObjectFit::Fill))
                                })
                                // absolute 不写 top / left 的话会排在图片后面(静态位置),量出来的原点整整低一个屏幕高。
                                // 顺便挂文字输入通道(输入法上屏、普通字符从这里进来)
                                .child(
                                    canvas(
                                        move |b, _, _| bounds.set(b),
                                        move |b, _, window, cx| {
                                            window.handle_input(&focus, ElementInputHandler::new(b, entity), cx);
                                        },
                                    )
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full(),
                                )
                                .on_key_down(cx.listener(Self::key_down))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                        window.focus(&this.focus, cx);
                                        this.pressed = true;
                                        this.last_move = Instant::now();
                                        this.touch(TouchPhase::Down, ev.position);
                                    }),
                                )
                                // 点到画面外:焦点还给根视图。推迟到这次点击处理完 —— 点的是终端、输入框这类自己会拿焦点的,
                                // 它已经拿走了,就别再抢回来
                                .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                    if this.focus.is_focused(window) {
                                        let (mine, root) = (this.focus.clone(), root_focus.clone());
                                        window.defer(cx, move |window, cx| {
                                            if mine.is_focused(window) {
                                                window.focus(&root, cx);
                                            }
                                        });
                                    }
                                }))
                                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, _cx| {
                                    // 拖动按 ~60Hz 合并
                                    if this.pressed && this.last_move.elapsed() >= Duration::from_millis(16) {
                                        this.last_move = Instant::now();
                                        this.touch(TouchPhase::Move, ev.position);
                                    }
                                }))
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &MouseUpEvent, _w, _cx| {
                                        if std::mem::take(&mut this.pressed) {
                                            this.touch(TouchPhase::Up, ev.position);
                                        }
                                    }),
                                )
                                .on_mouse_up_out(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &MouseUpEvent, _w, _cx| {
                                        if std::mem::take(&mut this.pressed) {
                                            this.touch(TouchPhase::Up, ev.position);
                                        }
                                    }),
                                ),
                        ),
                ),
            )
            // 有焦点时画面下方一行灰字:键盘输入去了模拟器(不用彩色框,免得像「选中」或报错)
            .when(focused, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(HINT_H))
                        .flex()
                        .items_end()
                        .justify_center()
                        .text_xs()
                        .text_color(muted)
                        .child(div().min_w_0().truncate().child(crate::i18n::t().sim.keyboard_hint)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{coalesce, fit_screen_width, special_key_usage, text_cmds, Cmd, TouchPhase, BEZEL_K};

    #[test]
    fn text_splits_ascii_keys_and_other_runs() {
        assert_eq!(
            text_cmds("aB 中文!"),
            vec![
                Cmd::Key(4, false),
                Cmd::Key(5, true),
                Cmd::Key(44, false),
                Cmd::Text("中文".into()),
                Cmd::Key(30, true),
            ]
        );
        assert_eq!(text_cmds("日本語"), vec![Cmd::Text("日本語".into())]);
        assert!(text_cmds("").is_empty());
    }

    #[test]
    fn special_keys_map_to_hid_usages() {
        assert_eq!(special_key_usage("backspace"), Some(42));
        assert_eq!(special_key_usage("enter"), Some(40));
        assert_eq!(special_key_usage("delete"), Some(76));
        assert_eq!(special_key_usage("left"), Some(80));
        assert_eq!(special_key_usage("a"), None);
    }

    #[test]
    fn coalesce_keeps_order_and_drops_only_stale_moves() {
        let mv = |x| Cmd::Touch(TouchPhase::Move, x, 0.);
        let out = coalesce(vec![
            Cmd::Touch(TouchPhase::Down, 0., 0.),
            mv(1.),
            mv(2.),
            Cmd::Touch(TouchPhase::Up, 2., 0.),
            Cmd::Key(4, false),
            Cmd::Text("中".into()),
            Cmd::Key(5, false),
        ]);
        assert_eq!(
            out,
            vec![
                Cmd::Touch(TouchPhase::Down, 0., 0.),
                mv(2.),
                Cmd::Touch(TouchPhase::Up, 2., 0.),
                Cmd::Key(4, false),
                Cmd::Text("中".into()),
                Cmd::Key(5, false),
            ]
        );
    }

    #[test]
    fn phone_fits_inside_available_space() {
        let aspect = 852. / 393.;
        for avail in [(268., 600.), (268., 400.), (500., 900.), (180., 1200.)] {
            let w = fit_screen_width(avail, aspect);
            let bezel = w * BEZEL_K;
            assert!(w + 2. * bezel <= avail.0 + 0.01, "{avail:?}");
            assert!(w * aspect + 2. * bezel <= avail.1 + 0.01, "{avail:?}");
        }
    }
}
