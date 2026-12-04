//! 侧栏底部的「移到应用程序」卡片。
//!
//! 从下载处直接双击打开的 .app 会被 macOS 转移到只读位置去跑(App Translocation),
//! 那样自更新必然失败。所以引导一结束就检测(`app::start_update_checks`),
//! 让用户趁早移一次,别等到想更新时才发现更新不了。复制与重启在 `crate::updater`。
use gpui::prelude::*;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex, ActiveTheme, Sizable};

use super::common::licon;

enum Phase {
    Ready,
    Moving,
    Failed(String),
}

#[derive(Default)]
pub(crate) struct MoveOffer {
    /// 正在运行的(被转移的)bundle;None = 不显示
    bundle: Option<std::path::PathBuf>,
    phase: Option<Phase>,
    /// 用户点了 × —— 只收起卡片,设置页里还能移
    card_hidden: bool,
}
impl Global for MoveOffer {}

pub(crate) fn show(bundle: std::path::PathBuf, cx: &mut App) {
    let state = cx.default_global::<MoveOffer>();
    state.bundle = Some(bundle);
    state.phase = Some(Phase::Ready);
    state.card_hidden = false;
    cx.refresh_windows();
}

/// 卡片高度上限的估计,给项目列表垫底(说明文字英文最长,约折四行)。
pub(crate) const CARD_RESERVE: Pixels = px(176.);

pub(crate) fn visible(cx: &App) -> bool {
    cx.try_global::<MoveOffer>().is_some_and(|s| s.bundle.is_some() && !s.card_hidden)
}

/// 正被 macOS 转移运行、需要移一次(卡片关了也算)。设置页的「版本更新」一行和设置按钮的提示看它。
/// `Some(busy)`:busy = 正在复制;`Err` 文案在卡片上看,这里只管能不能点。
pub(crate) fn needed(cx: &App) -> Option<bool> {
    let s = cx.try_global::<MoveOffer>()?;
    s.bundle.as_ref()?;
    Some(matches!(s.phase, Some(Phase::Moving)))
}

pub(crate) fn render(cx: &App) -> Option<AnyElement> {
    if !visible(cx) {
        return None;
    }
    let state = cx.try_global::<MoveOffer>()?;
    state.bundle.as_ref()?;
    let phase = state.phase.as_ref()?;
    let theme = cx.theme();
    let (fg, muted, primary, danger) =
        (theme.popover_foreground, theme.muted_foreground, theme.primary, theme.danger);
    let tr = &crate::i18n::t().cards;
    let closable = !matches!(phase, Phase::Moving);

    let header = h_flex()
        .gap_2()
        .items_center()
        .child(licon("package").size_4().flex_none().text_color(primary))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(tr.move_title),
        )
        .when(closable, |d| {
            d.child(
                div()
                    .id("move-dismiss")
                    .flex_none()
                    .p_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_color(muted)
                    .hover(move |s| s.text_color(fg))
                    .child(licon("x").size_3p5())
                    // 只收起卡片(设置页里还能移);下次启动还在转移运行就再弹
                    .on_click(|_, _, cx| {
                        cx.global_mut::<MoveOffer>().card_hidden = true;
                        cx.refresh_windows();
                    }),
            )
        });

    let action = |id: &'static str, label: &'static str, primary_btn: bool| {
        Button::new(id)
            .when(primary_btn, |b| b.primary())
            .small()
            .w_full()
            .label(label)
            .on_click(|_, _, cx| start_move(cx))
    };
    let body = match phase {
        Phase::Ready => v_flex()
            .gap_2()
            .child(div().text_xs().text_color(fg.opacity(0.85)).child(tr.move_body))
            .child(action("move-app", tr.move_action, true)),
        Phase::Moving => v_flex().child(
            h_flex()
                .gap_2()
                .items_center()
                .text_xs()
                .text_color(muted)
                .child(
                    licon("loader-circle").size_3p5().text_color(primary).with_animation(
                        "move-spin",
                        Animation::new(std::time::Duration::from_millis(900)).repeat(),
                        |svg, t| svg.transform(Transformation::rotate(percentage(t))),
                    ),
                )
                .child(tr.move_working),
        ),
        Phase::Failed(err) => v_flex()
            .gap_2()
            .child(div().text_xs().text_color(danger).line_clamp(3).child((tr.move_failed)(err)))
            .child(action("move-retry", tr.update_retry, false)),
    };

    Some(
        v_flex()
            .id("move-card")
            .absolute()
            .left_2()
            .right_2()
            .bottom_2()
            .p_3()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(theme.border.opacity(0.6))
            .bg(theme.popover.opacity(0.78))
            .shadow_lg()
            .text_color(fg)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .into_any_element(),
    )
}

/// 后台复制进应用程序文件夹,成功后从新位置重启;失败把原因写进卡片。
pub(crate) fn start_move(cx: &mut App) {
    let state = cx.global_mut::<MoveOffer>();
    let Some(bundle) = state.bundle.clone() else { return };
    if matches!(state.phase, Some(Phase::Moving)) {
        return;
    }
    state.phase = Some(Phase::Moving);
    cx.refresh_windows();

    cx.spawn(async move |cx| {
        let result = cx
            .background_executor()
            .spawn(async move {
                let target = crate::updater::move_to_applications(&bundle)?;
                crate::updater::relaunch_after_exit(&target)
            })
            .await;
        cx.update(|cx| match result {
            Ok(()) => cx.quit(),
            Err(e) => {
                cx.global_mut::<MoveOffer>().phase = Some(Phase::Failed(format!("{e:#}")));
                cx.refresh_windows();
            }
        });
    })
    .detach();
}
