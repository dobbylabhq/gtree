//! 侧边面板的横向开合(侧栏、文件面板、AI 历史对话栏)。
//!
//! 手感与 Graph 的 Stash 抽屉一致:阻尼插值(见 CLAUDE.md「动画实现准则」),
//! 只在动的时候重渲染,中途反向不跳变。
//!
//! 面板内容始终按完整宽度排版,外面套一层随进度变宽的裁剪框、内容贴着框的
//! 外侧边 —— 看起来是从边上滑进来。不让内容跟着窄宽度重排:那样每帧文字都要
//! 重新折行 / 截断,截断的文字还可能停在某次窄测量的「…」上。

use gpui::{div, prelude::*, px, AnyElement, Context, IntoElement};

use super::root::RootView;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Slide {
    /// 用户想要的状态(按钮高亮、⌘W 判断都看它)
    pub open: bool,
    progress: f32,
    target: f32,
    animating: bool,
}

impl Slide {
    pub fn new(open: bool) -> Self {
        let p = if open { 1.0 } else { 0.0 };
        Self { open, progress: p, target: p, animating: false }
    }

    /// 还要不要画(开着,或正在收起的路上)
    pub fn shown(&self) -> bool {
        self.open || self.progress > 0.001
    }

    pub fn progress(&self) -> f32 {
        self.progress.clamp(0.0, 1.0)
    }

    /// 只改目标、不驱动动画(由调用方的循环反复 `step`,见 `agent_rows.rs` 一组按 worktree 记的开合)。
    pub fn aim(&mut self, open: bool) {
        self.open = open;
        self.target = if open { 1.0 } else { 0.0 };
    }

    /// 阻尼插值走一步(~16ms 一次);到了返回 true。
    pub fn step(&mut self) -> bool {
        let d = self.target - self.progress;
        if d.abs() < 0.004 {
            self.progress = self.target;
            true
        } else {
            self.progress += d * 0.22;
            false
        }
    }

    /// 裁剪框:宽度 = `full × 进度`,内容按 `full` 排版、贴着外侧边。
    /// `from_left`:面板在左边(从左边滑出);否则在右边。
    pub fn clip(&self, full: f32, from_left: bool, content: AnyElement) -> AnyElement {
        let inner = div().absolute().top_0().bottom_0().w(px(full)).child(content);
        div()
            .relative()
            .flex_none()
            .h_full()
            .w(px(full * self.progress()))
            .overflow_hidden()
            .child(if from_left { inner.right_0() } else { inner.left_0() })
            .into_any_element()
    }
}

impl RootView {
    /// 改目标并驱动动画。`get` 取出要动的那个面板;多次触发只跑一个循环。
    pub(crate) fn slide_to(&mut self, get: fn(&mut RootView) -> &mut Slide, open: bool, cx: &mut Context<Self>) {
        let s = get(self);
        s.open = open;
        s.target = if open { 1.0 } else { 0.0 };
        cx.notify();
        if s.animating {
            return;
        }
        s.animating = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
            let done = this
                .update(cx, |this, cx| {
                    let s = get(this);
                    let done = s.step();
                    if done {
                        s.animating = false;
                    }
                    cx.notify();
                    done
                })
                .unwrap_or(true);
            if done {
                break;
            }
        })
        .detach();
    }

    pub(crate) fn toggle_slide(&mut self, get: fn(&mut RootView) -> &mut Slide, cx: &mut Context<Self>) {
        let open = !get(self).open;
        self.slide_to(get, open, cx);
    }
}

/// 竖向展开 / 收起的一块(侧栏折叠组、开始页的同改清单……):内容按自然高度排,外面套随进度变高的裁剪框,
/// 内容多高用透明 canvas 量(第一次展开那一帧量到,之后按它插值)。开合走 `Slide` 的阻尼动画。
#[derive(Clone, Default)]
pub(crate) struct Reveal {
    pub slide: Slide,
    h: std::rc::Rc<std::cell::Cell<f32>>,
}

impl Default for Slide {
    fn default() -> Self {
        Slide::new(false)
    }
}

impl Reveal {
    pub fn new(open: bool) -> Self {
        Self { slide: Slide::new(open), h: Default::default() }
    }

    /// 已经知道内容多高的(固定行高的一行):现在开着、马上收起。不用先量一帧 —— 新建的 `Reveal` 没量过高度,
    /// 直接收的话第一帧就按 0 高画,看起来是「一下就没了」。
    pub fn closing(h: f32) -> Self {
        let mut r = Self::new(true);
        r.h.set(h);
        r.slide.aim(false);
        r
    }

    /// 收着且动画走完了:内容不用建
    pub fn hidden(&self) -> bool {
        !self.slide.open && self.slide.progress() < 0.001
    }

    /// 一组行:除了外框变高,行还按顺序依次淡入、从上面轻轻滑下来(只靠外框裁,阻尼曲线前几帧走得快,
    /// 看起来像「一下就出来了」—— 用户报过)。收着时返回 None。
    pub fn wrap_rows(&self, rows: Vec<AnyElement>) -> Option<AnyElement> {
        if self.hidden() {
            return None;
        }
        let p = self.slide.progress();
        let n = rows.len().max(1) as f32;
        // 每行比上一行晚一点开始:前后错开的总量占整段进度的一半,行多时每行错得少
        let step = (0.5 / n).min(0.12);
        let span = 1. - step * (n - 1.);
        let body = gpui::div().flex().flex_col().w_full().gap_px().children(rows.into_iter().enumerate().map(|(i, row)| {
            let o = if p >= 0.999 { 1. } else { ((p - step * i as f32) / span).clamp(0., 1.) };
            div().relative().w_full().top(px(-6. * (1. - o))).opacity(o).child(row).into_any_element()
        }));
        self.wrap(body)
    }

    /// 把内容包进裁剪框(整块跟着淡入)。收着时返回 None(调用方什么都不放)。
    pub fn wrap(&self, content: impl IntoElement) -> Option<AnyElement> {
        if self.hidden() {
            return None;
        }
        let p = self.slide.progress();
        let measured = self.h.clone();
        let inner = div().relative().w_full().child(content).child(
            gpui::canvas(
                move |b, window, _cx| {
                    let h: f32 = b.size.height.into();
                    if (measured.get() - h).abs() > 0.5 {
                        measured.set(h);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        Some(
            div()
                .w_full()
                .flex_none()
                // 走完了(完全展开)不限高,内容变了也跟着变;动画途中按量到的高度 × 进度
                .when(p < 0.999, |d| d.h(px(self.h.get() * p)).overflow_hidden().opacity((p * 1.5).min(1.)))
                .child(inner)
                .into_any_element(),
        )
    }
}
