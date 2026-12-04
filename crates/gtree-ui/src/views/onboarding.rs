//! 首次启动引导:6 页「动图 + 标题 + 一句说明」的卡片,浮在冻结的毛玻璃背板上。
//!
//! 设计见 marketing/onboarding/design.md,结构见 docs/architecture.md「首次启动引导」。
//!
//! ## 状态放 Global
//! 引导属于整个 app、不属于某个仓库;设置面板、`start_update_checks`(没有 RootView 引用)
//! 都要能打开 / 查询它 —— 和 `SettingsPanel` / `PrivacyNotice` 同一个模式。
//!
//! ## 生命周期
//! 1. `init_first_run`(app 启动、建窗之前):判定要不要弹,要弹就先挂一个「待打开」的状态 ——
//!    这样 `start_update_checks` 一定看得见它,告知卡片会排到引导关闭之后。
//! 2. `start_pending`(窗口建好后):等主界面真正画上屏 → 截一次自己的窗口 → 后台缩小模糊 →
//!    有背板(或判定截图不能用、退回纯色)后开始进入动画。截图这段时间主界面照常渲染。
//! 3. 打开且进入动画收敛后,RootView **不再渲染主界面**,只画背板 + 卡片(`covers_main`)——
//!    播放器每帧 notify 会把祖先 RootView 一起标脏,此时它只建十几个元素,不是整个 app。
//! 4. `close`:写标记、开始退出动画;收敛到 0 后释放背板 / 播放器纹理,跑 `when_closed` 登记的回调
//!    (匿名统计告知卡片等着它)。
//!
//! 动画全按 CLAUDE.md 的阻尼插值:`progress += (target − progress) × 0.22`,16ms 一步,
//! 只在进行时跑,收敛即停。
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;

use gpui::prelude::*;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex, ActiveTheme};

use super::backdrop;
use super::chrome::CloseActive;
use super::clip_player::{ClipPlayer, PAGE_CLIPS};

pub(crate) const PAGES: usize = PAGE_CLIPS.len();
/// settings.json 里 `"onboarding"` 的值。引导内容大改时 +1,老用户会再看到一次。
/// 0 = 弹过但没看完(中途退出 app,下次还弹)。
pub(crate) const VERSION: i64 = 1;
const PREF_KEY: &str = "onboarding";

const DAMP: f32 = 0.22;
const EPS: f32 = 0.004;
/// 打开前等主界面画上屏再截图(首次启动时窗口刚建出来,太早截到的是空窗口)
const CAPTURE_DELAY: Duration = Duration::from_millis(250);

// ───────────────────────── 要不要弹 ─────────────────────────

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FirstRun {
    Show,
    /// 已经看过(标记 ≥ 当前版本)
    Seen,
    /// 老用户:升级到带引导的版本前就用过 gtree,不打扰,静默写标记
    Existing,
    /// `GTREE_NO_ONBOARDING=1` / `--snapshot` 截图模式
    Disabled,
}

/// 纯判定(好测)。`seen`:settings.json 里的标记;`existing_user`:启动时 `~/.gtree` 里已有使用痕迹。
pub(crate) fn decide(seen: Option<i64>, existing_user: bool, disabled: bool, forced: bool) -> FirstRun {
    if forced {
        return FirstRun::Show;
    }
    if disabled {
        return FirstRun::Disabled;
    }
    match seen {
        Some(v) if v >= VERSION => FirstRun::Seen,
        // 弹过没看完(0),或看的是旧版引导:再弹
        Some(_) => FirstRun::Show,
        None if existing_user => FirstRun::Existing,
        None => FirstRun::Show,
    }
}

/// 启动时 `~/.gtree` 里有没有用过 gtree 的痕迹:最近打开列表、统计告知标记。
/// **必须在建窗之前**取 —— 带 `--repo` 启动时,建窗那一刻就会写下 recent.json。
fn existing_user_traces(home: &std::path::Path) -> bool {
    let dir = home.join(".gtree");
    ["recent.json", "telemetry-notice-shown"].iter().any(|f| dir.join(f).exists())
}

fn env_on(key: &str) -> bool {
    std::env::var(key).is_ok_and(|v| !v.is_empty() && v != "0")
}

/// `GTREE_FORCE_ONBOARDING=1`:不管标记强制弹(截图验收用;不写任何标记)。
fn forced() -> bool {
    env_on("GTREE_FORCE_ONBOARDING")
}

/// `GTREE_ONBOARDING_PAGE=n`(1…6):强制弹时从第 n 页开始。
fn forced_page() -> usize {
    std::env::var("GTREE_ONBOARDING_PAGE")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|n| n.clamp(1, PAGES) - 1)
        .unwrap_or(0)
}

/// 系统「减少动态效果」。GPUI 有 `cx.reduce_motion()` 但 macOS 上没人去设它,自己读一次系统设置。
/// `GTREE_REDUCE_MOTION=1` 可强制(截图验收海报静帧用)。
fn reduce_motion(cx: &App) -> bool {
    if cx.reduce_motion() || env_on("GTREE_REDUCE_MOTION") {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        return NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    }
    #[allow(unreachable_code)]
    false
}

// ───────────────────────── 状态 ─────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// 决定要弹,等窗口建好
    Pending,
    /// 等主界面上屏 / 截图 / 模糊中(主界面照常渲染)
    Capturing,
    /// 打开中(含进入动画);`open == false` 时是退出动画
    Shown,
}

pub(crate) struct Onboarding {
    phase: Phase,
    open: bool,
    /// 目标页
    page: usize,
    /// 阻尼位置,趋向 `page`
    page_pos: f32,
    /// 正在显示文字 / 动图的那一页(离目标页不到半页时才换过去 —— 连按 → 不会为中间每页都建播放器)
    shown: usize,
    /// 进入 / 退出进度,趋向 `open`
    appear: f32,
    animating: bool,
    focus: FocusHandle,
    /// 冻结的模糊截图;None = 截图不能用,退回纯色遮罩
    backdrop: Option<Arc<RenderImage>>,
    /// 截背板时是不是深色 —— 引导开着时系统切了深浅色,旧截图就不对了,退回纯色遮罩
    backdrop_dark: bool,
    player: Option<Entity<ClipPlayer>>,
    still: bool,
    /// 关闭时写「看过了」(强制弹出的测试模式不写)
    write_marker: bool,
    on_closed: Vec<Box<dyn FnOnce(&mut App)>>,
}
impl Global for Onboarding {}

fn state(cx: &App) -> Option<&Onboarding> {
    cx.try_global::<Onboarding>()
}

fn state_mut(cx: &mut App) -> Option<&mut Onboarding> {
    if cx.has_global::<Onboarding>() {
        Some(cx.global_mut::<Onboarding>())
    } else {
        None
    }
}

/// 引导在不在(待打开、截图中、打开、退出动画中都算)。侧栏底部卡片据此让位。
pub(crate) fn active(cx: &App) -> bool {
    state(cx).is_some_and(|s| s.phase != Phase::Shown || s.open || s.appear > 0.)
}

/// 主界面此刻可以不渲染:引导完全盖住(进入动画已收敛、背板不透明)。
pub(crate) fn covers_main(cx: &App) -> bool {
    state(cx).is_some_and(|s| s.phase == Phase::Shown && s.open && !s.animating && s.appear >= 1.)
}

/// 等引导关闭后再做(没开着就立刻做)。匿名统计告知卡片用它排在引导之后。
pub(crate) fn when_closed(cx: &mut App, f: impl FnOnce(&mut App) + 'static) {
    if active(cx) {
        cx.global_mut::<Onboarding>().on_closed.push(Box::new(f));
    } else {
        f(cx);
    }
}

fn new_state(page: usize, write_marker: bool, cx: &mut App) -> Onboarding {
    Onboarding {
        phase: Phase::Pending,
        open: false,
        page,
        page_pos: page as f32,
        shown: page,
        appear: 0.,
        animating: false,
        focus: cx.focus_handle(),
        backdrop: None,
        backdrop_dark: false,
        player: None,
        still: false,
        write_marker,
        on_closed: Vec::new(),
    }
}

/// app 启动、建窗之前调:判定要不要弹,要弹就挂上「待打开」。
pub(crate) fn init_first_run(cx: &mut App) {
    static DONE: OnceLock<()> = OnceLock::new();
    if DONE.set(()).is_err() {
        return;
    }
    let seen = crate::prefs::get_i64(PREF_KEY);
    let existing = std::env::var_os("HOME").is_some_and(|h| existing_user_traces(std::path::Path::new(&h)));
    let snapshot_mode = std::env::args().any(|a| a == "--snapshot");
    let disabled = env_on("GTREE_NO_ONBOARDING") || snapshot_mode;
    let forced = forced();
    match decide(seen, existing, disabled, forced) {
        FirstRun::Show => {
            if !forced && seen.is_none() {
                // 弹过的记号:中途退出 app 的新用户下次还弹(否则会被 recent.json 当成老用户)
                crate::prefs::set_i64(PREF_KEY, 0);
            }
            let page = if forced { forced_page() } else { 0 };
            let s = new_state(page, !forced, cx);
            cx.set_global(s);
        }
        FirstRun::Existing => crate::prefs::set_i64(PREF_KEY, VERSION),
        FirstRun::Seen | FirstRun::Disabled => {}
    }
}

/// 窗口建好后调:有「待打开」的就开始截图、打开。
pub(crate) fn start_pending(cx: &mut App) {
    if state(cx).is_some_and(|s| s.phase == Phase::Pending) {
        begin_capture(cx);
    }
}

/// 设置面板「重新查看」:从第 1 页打开(已开着就翻回第 1 页)。不改标记以外的东西。
pub(crate) fn open(page: usize, cx: &mut App) {
    if active(cx) {
        let s = cx.global_mut::<Onboarding>();
        if s.phase == Phase::Shown && s.open {
            go(page, cx);
        }
        return;
    }
    let s = new_state(page.min(PAGES - 1), true, cx);
    cx.set_global(s);
    begin_capture(cx);
}

/// 等主界面上屏 → 截图(主线程)→ 后台判定 + 模糊 → 打开。
fn begin_capture(cx: &mut App) {
    cx.global_mut::<Onboarding>().phase = Phase::Capturing;
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(CAPTURE_DELAY).await;
        let (shot, dark) = cx.update(|cx| {
            let theme = cx.theme();
            let dark = theme.is_dark();
            let bg = theme.background.to_rgb();
            let to8 = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
            // 窗口逻辑宽度的 1/4(Retina 截图是 2x,CoreGraphics 一步缩到位)
            let width = cx
                .active_window()
                .or_else(|| cx.windows().first().copied())
                .and_then(|w| w.update(cx, |_, window, _| f32::from(window.viewport_size().width)).ok())
                .unwrap_or(1280.);
            let target = (width / backdrop::DOWNSCALE).round().max(16.) as u32;
            (crate::capture::own_window_rgba(target, [to8(bg.r), to8(bg.g), to8(bg.b)]), dark)
        });
        let image = match shot {
            Ok(px) => {
                cx.background_executor()
                    .spawn(async move {
                        if backdrop::looks_usable(&px, dark) {
                            backdrop::blur(px)
                        } else {
                            tracing::info!("引导背板:截图不能用(锁屏 / 窗口未上屏),退回纯色遮罩");
                            None
                        }
                    })
                    .await
            }
            Err(e) => {
                tracing::info!("引导背板:截图失败({e}),退回纯色遮罩");
                None
            }
        };
        cx.update(|cx| {
            let still = reduce_motion(cx);
            let Some(s) = state_mut(cx) else { return };
            if s.phase != Phase::Capturing {
                return;
            }
            s.backdrop = image;
            s.backdrop_dark = dark;
            s.still = still;
            s.phase = Phase::Shown;
            s.open = true;
            let focus = s.focus.clone();
            if let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) {
                let _ = w.update(cx, |_, window, cx| window.focus(&focus, cx));
            }
            start_anim(cx);
        });
    })
    .detach();
}

fn go(page: usize, cx: &mut App) {
    let Some(s) = state_mut(cx) else { return };
    if !s.open {
        return;
    }
    let page = page.min(PAGES - 1);
    if page != s.page {
        s.page = page;
        start_anim(cx);
    }
}

fn next(cx: &mut App) {
    let Some(s) = state(cx) else { return };
    if s.page + 1 >= PAGES {
        close(cx);
    } else {
        go(s.page + 1, cx);
    }
}

fn back(cx: &mut App) {
    let Some(s) = state(cx) else { return };
    if s.page > 0 {
        go(s.page - 1, cx);
    }
}

/// 跳过 / 看完 / Esc / ⌘W:写标记,开始退出动画。
pub(crate) fn close(cx: &mut App) {
    let Some(s) = state_mut(cx) else { return };
    if !s.open {
        return;
    }
    s.open = false;
    if s.write_marker {
        crate::prefs::set_i64(PREF_KEY, VERSION);
    }
    start_anim(cx);
}

/// 阻尼动画循环。已在跑就只靠改 target 复用它。
fn start_anim(cx: &mut App) {
    let Some(s) = state_mut(cx) else { return };
    if s.animating {
        return;
    }
    s.animating = true;
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(Duration::from_millis(16)).await;
        let done = cx.update(|cx| {
            let (settled, closed) = {
                let Some(s) = state_mut(cx) else { return true };
                let (tp, ta) = (s.page as f32, if s.open { 1. } else { 0. });
                s.page_pos += (tp - s.page_pos) * DAMP;
                s.appear += (ta - s.appear) * DAMP;
                let settled = (tp - s.page_pos).abs() < EPS && (ta - s.appear).abs() < EPS;
                if settled {
                    s.page_pos = tp;
                    s.appear = ta;
                    s.animating = false;
                }
                (settled, settled && !s.open)
            };
            if closed {
                teardown(cx);
            }
            cx.refresh_windows();
            settled
        });
        if done {
            break;
        }
    })
    .detach();
}

/// 退出动画收敛:释放背板和播放器的纹理,焦点还给主界面,跑等着的回调。
fn teardown(cx: &mut App) {
    if !cx.has_global::<Onboarding>() {
        return;
    }
    let mut s = cx.remove_global::<Onboarding>();
    if let Some(player) = s.player.take() {
        player.update(cx, |p, cx| p.release(None, cx));
    }
    if let Some(img) = s.backdrop.take() {
        cx.drop_image(img, None);
    }
    if let Some(root) = crate::app::root_view(cx) {
        let focus = root.read(cx).focus_handle.clone();
        if let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) {
            let _ = w.update(cx, |_, window, cx| window.focus(&focus, cx));
        }
    }
    for f in s.on_closed.drain(..) {
        f(cx);
    }
    cx.refresh_windows();
}

// ───────────────────────── 渲染 ─────────────────────────

/// 整层浮层:背板 + 遮罩 + 卡片。RootView 在 `active` 且已开始显示时叠在最上面。
pub(crate) fn render(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let s = state(cx)?;
    if s.phase != Phase::Shown {
        return None;
    }
    let dark = cx.theme().is_dark();

    // 离目标页不到半页时,文字和动图换到目标页
    let (page, page_pos) = (s.page, s.page_pos);
    if (page_pos - page as f32).abs() < 0.5 && s.shown != page {
        cx.global_mut::<Onboarding>().shown = page;
    }
    let s = state(cx)?;
    let shown = s.shown;

    // 播放器:页或主题变了就换一个(旧的先释放纹理)
    let need_new = s.player.as_ref().is_none_or(|p| {
        let p = p.read(cx);
        p.page != shown || p.dark != dark
    });
    let still = s.still;
    if need_new {
        if let Some(old) = cx.global_mut::<Onboarding>().player.take() {
            old.update(cx, |p, cx| p.release(Some(&mut *window), cx));
        }
        let player = cx.new(|cx| ClipPlayer::new(shown, dark, still, window, cx));
        cx.global_mut::<Onboarding>().player = Some(player);
    }

    // 卡片里有焦点才收得到 ←/→/↩/Esc。设置面板关掉后焦点会落空,这里接回来
    let s = state(cx)?;
    if window.focused(cx).is_none() {
        let f = s.focus.clone();
        window.focus(&f, cx);
    }
    let s = state(cx)?;
    Some(card_layer(s, window, cx))
}

fn card_layer(s: &Onboarding, window: &Window, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let dark = theme.is_dark();
    let t = &crate::i18n::t().onboarding;
    let appear = s.appear.clamp(0., 1.);
    let motion = !s.still;
    let backdrop_img = s.backdrop.clone().filter(|_| s.backdrop_dark == dark);
    let has_backdrop = backdrop_img.is_some();

    // ── 尺寸(design.md §3.2)
    let vp = window.viewport_size();
    let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
    let card_w = 640f32.min(vw - 64.).max(320.);
    let clip_w_full = card_w - 40.;
    let clip_h = (clip_w_full * 14. / 25.).min(vh - 270.).max(120.);
    let clip_w = (clip_h * 25. / 14.).min(clip_w_full);

    // ── 颜色(design.md §3.3)
    let mask = black().opacity(if !has_backdrop { 0.35 } else if dark { 0.42 } else { 0.18 });
    let card_bg = theme.popover.opacity(if !has_backdrop { 0.94 } else if dark { 0.66 } else { 0.72 });
    let card_border = if dark { white().opacity(0.10) } else { black().opacity(0.08) };
    let highlight = if dark { white().opacity(0.08) } else { white().opacity(0.70) };
    let drop = black().opacity(if dark { 0.50 } else { 0.28 });
    let (fg, muted) = (theme.popover_foreground, theme.muted_foreground);

    // ── 翻页:旧页向翻页方向滑出淡出,新页从反方向滑入淡入
    let off = s.page_pos - s.shown as f32;
    let content_alpha = (1. - 2. * off.abs()).clamp(0., 1.);
    let slide = if motion { (-off * 24.).clamp(-12., 12.) } else { 0. };

    // ── 背板:冻结的模糊截图;截图不能用时是窗口底色(主界面这时不渲染,底色兜住)+ 遮罩
    let backdrop_layer = div()
        .absolute()
        .inset_0()
        .opacity(appear)
        .bg(theme.background)
        .children(backdrop_img.map(|img_src| {
            img(ImageSource::Render(img_src)).absolute().inset_0().size_full().object_fit(ObjectFit::Fill)
        }))
        .child(div().absolute().inset_0().bg(mask));

    let clip = div()
        .flex_none()
        .w(px(clip_w))
        .h(px(clip_h))
        .mx_auto()
        .rounded(px(12.))
        .border_1()
        .border_color(card_border)
        .bg(theme.muted.opacity(0.5))
        .overflow_hidden()
        .child(
            div()
                .size_full()
                .opacity(content_alpha)
                .children(s.player.clone()),
        );

    let page = &t.pages[s.shown.min(PAGES - 1)];
    let text = v_flex()
        .flex_none()
        .w_full()
        .relative()
        .left(px(slide))
        .opacity(content_alpha)
        .child(
            div()
                .mt(px(18.))
                .text_size(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .child(page.title),
        )
        .child(
            // 固定三行高:翻页时按钮不上下跳
            div()
                .mt(px(6.))
                .h(px(13. * 1.5 * 3.))
                .text_size(px(13.))
                .line_height(px(13. * 1.5))
                .text_color(muted)
                .child(page.body),
        );

    // ── 页码点:当前页拉长成胶囊,宽度跟着 page_pos 过渡;可点击跳页
    let dots = h_flex().flex_none().gap(px(0.)).children((0..PAGES).map(|i| {
        let near = (1. - (s.page_pos - i as f32).abs()).clamp(0., 1.);
        let w = 6. + 12. * near;
        let color = if near > 0.5 { theme.primary } else { muted.opacity(0.45) };
        div()
            .id(SharedString::from(format!("onboarding-dot-{i}")))
            .flex_none()
            .p(px(3.))
            .cursor_pointer()
            .on_click(move |_, _, cx| go(i, cx))
            .child(div().w(px(w)).h(px(6.)).rounded_full().bg(color))
    }));

    let first = s.page == 0;
    let last = s.page + 1 >= PAGES;
    // 最后一页 = 连上 Claude Code:没连上时主按钮「连上并开始」,左边换成「以后再说」;
    // 已经连上(老用户重看引导)就照旧只有「开始使用」
    let offer_connect = last && !super::claude_section::connected(cx);
    // 按钮位置固定:不出现的那个留空(invisible)不挪
    let buttons = h_flex()
        .flex_none()
        .gap_2()
        .child(
            Button::new("onboarding-skip")
                .ghost()
                .label(if offer_connect { t.later } else { t.skip })
                .when(last && !offer_connect, |b| b.invisible())
                .when(!last || offer_connect, |b| b.on_click(|_, _, cx| close(cx))),
        )
        .child(
            Button::new("onboarding-back")
                .label(t.back)
                .when(first, |b| b.invisible())
                .when(!first, |b| b.on_click(|_, _, cx| back(cx))),
        )
        .child(
            Button::new("onboarding-next")
                .primary()
                .label(if offer_connect { t.connect_done } else if last { t.done } else { t.next })
                .on_click(move |_, _, cx| {
                    if offer_connect {
                        // 后台装,结果用 toast 说(引导这时已经关了)
                        super::claude_section::connect(cx);
                        // 通知权限前置在这里问:连上了才有「AI 在等你」可通知,别等第一次要发时突然弹框
                        crate::notify::request_permission();
                    }
                    next(cx)
                }),
        );

    let footer = h_flex()
        .flex_none()
        .w_full()
        .mt(px(14.))
        .items_center()
        .child(dots)
        .child(div().flex_1())
        .child(buttons);

    let card = v_flex()
        .id("onboarding-card")
        .w(px(card_w))
        .p(px(20.))
        .relative()
        .top(px(if motion { 8. * (1. - appear) } else { 0. }))
        .opacity(appear)
        .rounded(px(18.))
        .border_1()
        .border_color(card_border)
        .bg(card_bg)
        .shadow(vec![
            BoxShadow { color: drop, offset: point(px(0.), px(24.)), blur_radius: px(70.), spread_radius: px(0.), inset: false },
            // 内高光:顶边 1px
            BoxShadow { color: highlight, offset: point(px(0.), px(1.)), blur_radius: px(0.), spread_radius: px(0.), inset: true },
        ])
        .text_color(fg)
        // 点卡片本身别冒泡到遮罩
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(clip)
        .child(text)
        .child(footer);

    div()
        .id("onboarding")
        .track_focus(&s.focus)
        .key_context("Onboarding")
        .absolute()
        .inset_0()
        .occlude()
        .on_key_down(|ev: &KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
            "right" | "enter" => next(cx),
            "left" => back(cx),
            "escape" => close(cx),
            _ => {}
        })
        // ⌘W「一次关一层」:引导是最上面那层
        .on_action(|_: &CloseActive, _, cx| close(cx))
        .child(backdrop_layer)
        // 点卡片外面不关(防误触)—— 遮罩上什么都不挂
        .child(div().absolute().inset_0().flex().items_center().justify_center().child(card))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{decide, existing_user_traces, FirstRun, VERSION};

    #[test]
    fn 新用户弹() {
        assert_eq!(decide(None, false, false, false), FirstRun::Show);
    }

    #[test]
    fn 老用户不弹() {
        assert_eq!(decide(None, true, false, false), FirstRun::Existing);
    }

    #[test]
    fn 看过的不再弹() {
        assert_eq!(decide(Some(VERSION), false, false, false), FirstRun::Seen);
        assert_eq!(decide(Some(VERSION), true, false, false), FirstRun::Seen);
    }

    #[test]
    fn 弹过没看完的下次还弹_哪怕已经留下使用痕迹() {
        assert_eq!(decide(Some(0), true, false, false), FirstRun::Show);
    }

    #[test]
    fn 关掉或截图模式不弹_强制时总弹() {
        assert_eq!(decide(None, false, true, false), FirstRun::Disabled);
        assert_eq!(decide(Some(VERSION), true, true, true), FirstRun::Show);
    }

    #[test]
    fn 按目录里的文件认老用户() {
        let dir = std::env::temp_dir().join(format!("gtree-onboarding-test-{}", std::process::id()));
        let gtree = dir.join(".gtree");
        std::fs::create_dir_all(&gtree).unwrap();
        assert!(!existing_user_traces(&dir));
        // settings.json(比如只选过语言)不算使用痕迹
        std::fs::write(gtree.join("settings.json"), "{}").unwrap();
        assert!(!existing_user_traces(&dir));
        std::fs::write(gtree.join("recent.json"), "[]").unwrap();
        assert!(existing_user_traces(&dir));
        std::fs::remove_file(gtree.join("recent.json")).unwrap();
        std::fs::write(gtree.join("telemetry-notice-shown"), "").unwrap();
        assert!(existing_user_traces(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
