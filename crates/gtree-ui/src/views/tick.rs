//! 低帧率的常驻小动画(侧栏 / 「待处理」里 agent 的转圈、铃铛)。
//!
//! 为什么不用 `with_animation`:它每帧 `request_animation_frame`,按屏幕刷新率(ProMotion 120Hz)
//! 把所在视图连同**所有祖先**标脏 —— gtree 的视图都挂在 RootView 下,等于整窗每秒重建、重排上百次。
//! GPU 只管画,重建元素树和排版都在 CPU 上:实测一个转圈约 21% 单核,三个转圈加一个铃铛约 28%。
//!
//! 这里:动画进度按全局时钟**量化成节拍**(每 `TICK` 一格),界面只在节拍上重画 —— 每秒 12.5 次,
//! 同一视图里有多少个转圈都只排一次重画。转圈一格转 30°,像系统的菊花一样一跳一跳,看不出卡。
//! 没有转圈 / 铃铛画出来时就不再排下一次,静止时零开销。
//!
//! **覆盖层(B14)**:侧栏、主内容区是缓存区块(`views/section.rs`)。要是转圈转一格就通知它所在的区块,
//! 整块(17 个项目的侧栏、分屏的标签栏)还是要每 80ms 重建重排一次 —— 实测占了 agent 干活时 gtree CPU 的一半多。
//! 所以区块里的转圈([`anim_icon`])自己不画,只在绘制时把「在哪、多大、什么颜色、裁剪框」登记下来;
//! 由挂在 RootView 外壳上的一个很小的覆盖层视图([`SpinOverlay`])按节拍把它们画出来、排下一拍。
//! 覆盖层被通知时只标脏它和 RootView(区块是它的兄弟,不是祖先),区块原样复用上一帧。
//! 区块重画时先清掉自己登记的([`clear_view`]),画到哪些再登记哪些,所以位置永远是这一帧的。
//! 区块里叠在滚动内容上面的东西(侧栏的吸顶标题)用 [`occluder`] 标出来,和它相交的转圈不画,免得画到它上面。
//! 不在区块里(没登记成宿主)的转圈照旧自己画、通知所在视图。
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::*;

/// 一个节拍。转圈 12 格一圈(960ms),铃铛 18 格一明一暗(1440ms)。
const TICK: Duration = Duration::from_millis(80);
const SPIN_STEPS: u64 = 12;
const PULSE_STEPS: u64 = 18;

fn elapsed_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn ticks() -> u64 {
    elapsed_ms() / TICK.as_millis() as u64
}

/// 转圈当前的角度。
pub(crate) fn spin_angle() -> Radians {
    radians((ticks() % SPIN_STEPS) as f32 / SPIN_STEPS as f32 * std::f32::consts::TAU)
}

/// 铃铛当前的不透明度(0.3 ↔ 1.0,正弦呼吸)。
pub(crate) fn pulse_opacity() -> f32 {
    let t = (ticks() % PULSE_STEPS) as f32 / PULSE_STEPS as f32;
    0.3 + 0.7 * (0.5 - 0.5 * (t * std::f32::consts::TAU).cos())
}

/// 已经排了下一拍重画的视图,同一视图只排一次。
#[derive(Default)]
struct Pending(HashSet<EntityId>);
impl Global for Pending {}

/// 动画图标的动法。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Anim {
    /// 转圈(在干活)
    Spin,
    /// 一明一暗(在等你)
    Pulse,
}

/// 一个登记下来、由覆盖层画的动画图标。
#[derive(Clone)]
struct Slot {
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    path: SharedString,
    color: Hsla,
    anim: Anim,
}

/// 一个窗口的覆盖层要画的东西:按「登记它的视图」(缓存区块 / RootView)分开存,那个视图重画时整份换掉。
#[derive(Default)]
struct WinOverlay {
    /// 这一帧放进界面里的宿主视图(RootView 每帧重设)。只有它们的转圈交给覆盖层画
    hosts: HashSet<EntityId>,
    slots: HashMap<EntityId, Vec<Slot>>,
    /// 叠在滚动内容上面、转圈不该画上去的区域(按视图)
    occluders: HashMap<EntityId, Vec<Bounds<Pixels>>>,
    /// 覆盖层视图(排下一拍时通知它)
    view: Option<EntityId>,
}

/// 按窗口分开(每个主窗口一个 RootView、一个覆盖层)。
#[derive(Default)]
struct Overlay(HashMap<WindowId, WinOverlay>);
impl Global for Overlay {}

fn win<'a>(window: &Window, cx: &'a mut App) -> &'a mut WinOverlay {
    let id = window.window_handle().window_id();
    cx.default_global::<Overlay>().0.entry(id).or_default()
}

/// RootView 每帧开头调:这一帧哪些视图是宿主(RootView 自己 + 放进去的缓存区块)。
/// RootView 自己每帧都重画,顺带清掉它自己登记的。
pub(crate) fn begin_frame(root: EntityId, sections: impl IntoIterator<Item = EntityId>, window: &Window, cx: &mut App) {
    let o = win(window, cx);
    o.hosts.clear();
    o.hosts.insert(root);
    o.hosts.extend(sections);
    o.slots.remove(&root);
    o.occluders.remove(&root);
}

/// 宿主视图重画时调:清掉它上一帧登记的(这一帧画到哪些再登记哪些)。
pub(crate) fn clear_view(view: EntityId, window: &Window, cx: &mut App) {
    let o = win(window, cx);
    o.slots.remove(&view);
    o.occluders.remove(&view);
}

/// 会动的图标(`svg_path` 同 `licon` 的路径,如 `lucide/loader-circle.svg`)。在宿主视图里只占位、登记,由覆盖层画;
/// 不在宿主里时自己画、自己排下一拍(旧做法)。
pub(crate) fn anim_icon(svg_path: SharedString, size: Pixels, color: Hsla, anim: Anim) -> AnimIcon {
    AnimIcon { path: svg_path, size, color, anim }
}

pub(crate) struct AnimIcon {
    path: SharedString,
    size: Pixels,
    color: Hsla,
    anim: Anim,
}

impl IntoElement for AnimIcon {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

/// 按动法算这一拍的绘制参数(变换、颜色)。
fn frame_params(bounds: Bounds<Pixels>, color: Hsla, anim: Anim, scale: f32) -> (TransformationMatrix, Hsla) {
    match anim {
        Anim::Spin => {
            let c = bounds.center();
            let m = TransformationMatrix::unit()
                .translate(c.scale(scale))
                .rotate(spin_angle())
                .translate(c.scale(-scale));
            (m, color)
        }
        Anim::Pulse => (TransformationMatrix::unit(), color.opacity(pulse_opacity())),
    }
}

impl Element for AnimIcon {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size = size(self.size.into(), self.size.into());
        style.flex_shrink = 0.;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let view = window.current_view();
        let mask = window.content_mask();
        let o = win(window, cx);
        if o.hosts.contains(&view) && o.view.is_some() {
            o.slots.entry(view).or_default().push(Slot { bounds, mask, path: self.path.clone(), color: self.color, anim: self.anim });
            return;
        }
        // 不在宿主里:自己画、自己排下一拍
        let (m, color) = frame_params(bounds, self.color, self.anim, window.scale_factor());
        let _ = window.paint_svg(bounds, self.path.clone(), None, m, color, cx);
        schedule(view, window, cx);
    }
}

/// 给 `view` 排下一拍的重画(同一视图只排一次)。
fn schedule(view: EntityId, window: &mut Window, cx: &mut App) {
    if !cx.default_global::<Pending>().0.insert(view) {
        return;
    }
    // 到下一拍的边界再重画,所有转圈同步跳
    let wait = TICK - Duration::from_millis(elapsed_ms() % TICK.as_millis() as u64);
    let timer = cx.background_executor().timer(wait);
    window
        .spawn(cx, async move |cx| {
            timer.await;
            let _ = cx.update(|_, cx| {
                cx.default_global::<Pending>().0.remove(&view);
                cx.notify(view);
            });
        })
        .detach();
}

/// 标出「叠在滚动内容上面」的一块(放在它里面、铺满):和它相交的转圈覆盖层不画。
pub(crate) fn occluder() -> Occluder {
    Occluder
}

pub(crate) struct Occluder;

impl IntoElement for Occluder {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Occluder {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.position = Position::Absolute;
        style.inset = Edges { top: px(0.).into(), right: px(0.).into(), bottom: px(0.).into(), left: px(0.).into() };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let view = window.current_view();
        win(window, cx).occluders.entry(view).or_default().push(bounds);
    }
}

/// 覆盖层视图:挂在 RootView 外壳上(在主体之后、浮层之前),把宿主登记的动画图标按这一拍画出来。
pub(crate) struct SpinOverlay;

impl SpinOverlay {
    pub(crate) fn new(window: &Window, cx: &mut Context<Self>) -> Self {
        win(window, cx).view = Some(cx.entity_id());
        Self
    }
}

impl Render for SpinOverlay {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            |_, _, window, cx| {
                let o = win(window, cx);
                let mut todo: Vec<Slot> = Vec::new();
                for (view, slots) in &o.slots {
                    if !o.hosts.contains(view) {
                        continue;
                    }
                    let occ = o.occluders.get(view);
                    todo.extend(slots.iter().filter(|s| !occ.is_some_and(|v| v.iter().any(|b| b.intersects(&s.bounds)))).cloned());
                }
                let me = o.view;
                if todo.is_empty() {
                    return;
                }
                let scale = window.scale_factor();
                for s in &todo {
                    let (m, color) = frame_params(s.bounds, s.color, s.anim, scale);
                    window.with_content_mask(Some(s.mask.clone()), |window| {
                        let _ = window.paint_svg(s.bounds, s.path.clone(), None, m, color, cx);
                    });
                }
                if let Some(me) = me {
                    schedule(me, window, cx);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}
