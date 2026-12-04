//! 侧栏底部的「有新版本」卡片。
//!
//! 半透明、浮在项目列表上 —— 不占列表的位置,也不像右上角的 toast 那样被系统通知挡住、
//! 几秒后自己消失。检查逻辑在 `app::start_update_checks`,下载替换在 `crate::updater`。
use gpui::prelude::*;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex, ActiveTheme, Sizable};

use super::common::licon;
use crate::updater::Manifest;

enum Phase {
    Ready,
    Downloading,
    Failed(String),
}

struct Offer {
    manifest: Manifest,
    bundle: std::path::PathBuf,
    phase: Phase,
}

/// 设置页「检查更新」按钮的结果
enum ManualCheck {
    Checking,
    UpToDate,
    Failed(String),
}

/// 全局只有一份:更新属于整个 app,不属于哪个窗口 / 仓库。
#[derive(Default)]
pub(crate) struct UpdateState {
    /// 能自更新的 bundle(启动时由 `app::start_update_checks` 设);None = Dev 版 / `cargo run`,设置页不显示更新
    bundle: Option<std::path::PathBuf>,
    offer: Option<Offer>,
    /// 用户点了 × —— 卡片收起,但这个版本仍待装:设置页里能装,设置按钮上有提示。
    /// 更新的版本出来时重新弹卡片
    card_hidden: bool,
    manual: Option<ManualCheck>,
}
impl Global for UpdateState {}

/// 记下能自更新的 bundle,设置页据此显示「版本更新」一行。
pub(crate) fn set_bundle(bundle: std::path::PathBuf, cx: &mut App) {
    cx.default_global::<UpdateState>().bundle = Some(bundle);
}

/// 检查到新版本时调用。同一版本重复检查到不会打断正在进行的下载,也不会把收起的卡片又弹出来。
pub(crate) fn offer(manifest: Manifest, bundle: std::path::PathBuf, cx: &mut App) {
    let state = cx.default_global::<UpdateState>();
    if state.offer.as_ref().is_some_and(|o| o.manifest.version == manifest.version) {
        return;
    }
    state.offer = Some(Offer { manifest, bundle, phase: Phase::Ready });
    state.card_hidden = false;
    cx.refresh_windows();
}

/// 设置页里「版本更新」那一行要显示的状态。
pub(crate) enum Status {
    /// 有新版本(版本号);`busy` = 正在下载替换;`error` = 上次失败的原因
    Available { version: String, busy: bool, error: Option<String> },
    Checking,
    UpToDate,
    CheckFailed(String),
    /// 还没查过 / 没结果
    Idle,
}

/// None = 这个版本不自更新(Dev 版 / `cargo run` / `GTREE_NO_UPDATE`)。
pub(crate) fn status(cx: &App) -> Option<Status> {
    let state = cx.try_global::<UpdateState>()?;
    state.bundle.as_ref()?;
    if let Some(o) = &state.offer {
        let (busy, error) = match &o.phase {
            Phase::Ready => (false, None),
            Phase::Downloading => (true, None),
            Phase::Failed(e) => (false, Some(e.clone())),
        };
        return Some(Status::Available { version: o.manifest.version.clone(), busy, error });
    }
    Some(match &state.manual {
        Some(ManualCheck::Checking) => Status::Checking,
        Some(ManualCheck::UpToDate) => Status::UpToDate,
        Some(ManualCheck::Failed(e)) => Status::CheckFailed(e.clone()),
        None => Status::Idle,
    })
}

/// 有待安装的新版本(卡片收起了也算)—— 设置按钮上的提示看它。
pub(crate) fn pending(cx: &App) -> bool {
    cx.try_global::<UpdateState>().is_some_and(|s| s.offer.is_some())
}

/// 设置页「检查更新」:马上查一次,有新版本就挂卡片(卡片和设置页同时变成「可以更新」)。
pub(crate) fn check_now(cx: &mut App) {
    let state = cx.default_global::<UpdateState>();
    let Some(bundle) = state.bundle.clone() else { return };
    if matches!(state.manual, Some(ManualCheck::Checking)) {
        return;
    }
    state.manual = Some(ManualCheck::Checking);
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let checked = cx.background_executor().spawn(async { crate::updater::check() }).await;
        cx.update(|cx| {
            let manual = match checked {
                Ok(Some(m)) => {
                    offer(m, bundle, cx);
                    None
                }
                Ok(None) => Some(ManualCheck::UpToDate),
                Err(e) => Some(ManualCheck::Failed(format!("{e:#}"))),
            };
            cx.global_mut::<UpdateState>().manual = manual;
            cx.refresh_windows();
        });
    })
    .detach();
}

/// 卡片高度上限的估计,给项目列表垫底 —— 否则最后几行被卡片盖住、滚不出来。
/// 按最长的英文文案估(英文说明比中文多折一行):标题可能折两行、说明最多三行、再加一行「查看完整更新说明」。
pub(crate) const CARD_RESERVE: Pixels = px(214.);

/// 官网上这个版本的更新说明(按界面语言):卡片里只放得下几行,完整的去官网看。
fn release_notes_url(version: &str) -> String {
    let prefix = match crate::i18n::lang() {
        crate::i18n::Lang::En => "",
        crate::i18n::Lang::Ja => "ja/",
        crate::i18n::Lang::Zh => "zh/",
    };
    format!("https://gtree.dobbylab.com/{prefix}release-notes/#v{version}")
}

pub(crate) fn visible(cx: &App) -> bool {
    cx.try_global::<UpdateState>().is_some_and(|s| s.offer.is_some() && !s.card_hidden)
}

pub(crate) fn render(cx: &App) -> Option<AnyElement> {
    if !visible(cx) {
        return None;
    }
    let offer = cx.try_global::<UpdateState>()?.offer.as_ref()?;
    let theme = cx.theme();
    let (fg, muted, primary, danger) =
        (theme.popover_foreground, theme.muted_foreground, theme.primary, theme.danger);
    let notes = offer.manifest.notes.trim().to_string();
    let notes_url = release_notes_url(&offer.manifest.version);
    let closable = !matches!(offer.phase, Phase::Downloading);

    let header = h_flex()
        .gap_2()
        .items_center()
        .child(licon("cloud-download").size_4().flex_none().text_color(primary))
        .child(
            // 侧栏窄,「gtree 0.3.18 可以更新了」一行放不下:允许折行,别截成「可以更…」
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child((crate::i18n::t().cards.update_available)(&offer.manifest.version)),
        )
        .when(closable, |d| {
            d.child(
                div()
                    .id("update-dismiss")
                    .flex_none()
                    .p_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_color(muted)
                    .hover(move |s| s.text_color(fg))
                    .child(licon("x").size_3p5())
                    .on_click(|_, _, cx| {
                        cx.global_mut::<UpdateState>().card_hidden = true;
                        cx.refresh_windows();
                    }),
            )
        });

    let body = match &offer.phase {
        Phase::Ready => v_flex()
            .gap_2()
            // 说明最多三行(超出省略号),点它或下面的链接去官网看这个版本的完整说明
            .when(!notes.is_empty(), |d| {
                let url = notes_url.clone();
                d.child(
                    div()
                        .id("update-notes")
                        .text_xs()
                        .text_color(fg.opacity(0.85))
                        .line_clamp(3)
                        .text_ellipsis()
                        .cursor_pointer()
                        .child(notes)
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
            .child({
                let url = notes_url.clone();
                h_flex()
                    .id("update-notes-link")
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(primary)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(crate::i18n::t().cards.update_notes_link)
                    .child(licon("external-link").size_3())
                    .on_click(move |_, _, cx| cx.open_url(&url))
            })
            .child(div().text_xs().text_color(muted).child((crate::i18n::t().cards.update_current)(
                crate::updater::CURRENT_VERSION,
            )))
            .child(
                Button::new("update-install")
                    .primary()
                    .small()
                    .w_full()
                    .label(crate::i18n::t().cards.update_install)
                    .on_click(|_, _, cx| install(cx)),
            ),
        Phase::Downloading => v_flex().child(
            h_flex()
                .gap_2()
                .items_center()
                .text_xs()
                .text_color(muted)
                .child(
                    licon("loader-circle").size_3p5().text_color(primary).with_animation(
                        "update-spin",
                        Animation::new(std::time::Duration::from_millis(900)).repeat(),
                        |svg, t| svg.transform(Transformation::rotate(percentage(t))),
                    ),
                )
                .child(crate::i18n::t().cards.update_downloading),
        ),
        Phase::Failed(err) => v_flex()
            .gap_2()
            .child(div().text_xs().text_color(danger).line_clamp(3).child((crate::i18n::t().cards.update_failed)(err)))
            .child(
                Button::new("update-retry")
                    .small()
                    .w_full()
                    .label(crate::i18n::t().cards.update_retry)
                    .on_click(|_, _, cx| install(cx)),
            ),
    };

    Some(
        v_flex()
            .id("update-card")
            .absolute()
            .left_2()
            .right_2()
            .bottom_2()
            .p_3()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            // 不透明:以前做成半透明想提示「浮在列表上」,结果底下的项目名透出来叠在说明文字上,看着像坏了(用户报过)
            .bg(theme.popover)
            .shadow_lg()
            .text_color(fg)
            // 别让点击穿透到下面的 worktree 行
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .into_any_element(),
    )
}

/// 后台下载并替换 .app,成功后重启;失败把原因写进卡片,旧版本保持不动。
pub(crate) fn install(cx: &mut App) {
    let state = cx.global_mut::<UpdateState>();
    let Some(offer) = state.offer.as_mut() else { return };
    if matches!(offer.phase, Phase::Downloading) {
        return;
    }
    offer.phase = Phase::Downloading;
    let (manifest, bundle) = (offer.manifest.clone(), offer.bundle.clone());
    cx.refresh_windows();

    cx.spawn(async move |cx| {
        let result = cx
            .background_executor()
            .spawn(async move {
                crate::updater::install(&manifest, &bundle)?;
                crate::updater::relaunch_after_exit(&bundle)
            })
            .await;
        cx.update(|cx| match result {
            Ok(()) => cx.quit(),
            Err(e) => {
                if let Some(offer) = cx.global_mut::<UpdateState>().offer.as_mut() {
                    offer.phase = Phase::Failed(format!("{e:#}"));
                }
                cx.refresh_windows();
            }
        });
    })
    .detach();
}
