//! 第一次启动正式版时,侧栏底部的「匿名统计」告知卡片。
//!
//! 和更新卡片同一个位置、同一套样式(更新卡片优先)。只出现一次:`app::start_update_checks`
//! 显示它的同时写下 `~/.gtree/telemetry-notice-shown`,在那之前不上报任何统计(见 `crate::telemetry`)。
use gpui::prelude::*;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex, ActiveTheme, Sizable};

use super::common::licon;

#[derive(Default)]
pub(crate) struct PrivacyNotice {
    open: bool,
}
impl Global for PrivacyNotice {}

pub(crate) fn show(cx: &mut App) {
    cx.default_global::<PrivacyNotice>().open = true;
    cx.refresh_windows();
}

/// 卡片高度上限的估计,给项目列表垫底(比更新卡片高:多一段说明和一行脚注)。
pub(crate) const CARD_RESERVE: Pixels = px(204.);

pub(crate) fn visible(cx: &App) -> bool {
    cx.try_global::<PrivacyNotice>().is_some_and(|s| s.open)
}

fn close(cx: &mut App) {
    cx.global_mut::<PrivacyNotice>().open = false;
    cx.refresh_windows();
}

pub(crate) fn render(cx: &App) -> Option<AnyElement> {
    if !visible(cx) {
        return None;
    }
    let theme = cx.theme();
    let (fg, muted, primary) = (theme.popover_foreground, theme.muted_foreground, theme.primary);

    let header = h_flex()
        .gap_2()
        .items_center()
        .child(licon("lock").size_4().flex_none().text_color(primary))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(crate::i18n::t().cards.privacy_title),
        );

    Some(
        v_flex()
            .id("privacy-card")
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
            .child(div().text_xs().text_color(fg.opacity(0.85)).child(crate::i18n::t().cards.privacy_body))
            // 只给「知道了」,不在这里放「关闭统计」—— 关掉的入口在设置面板,脚注里指过去。
            .child(
                Button::new("privacy-ok")
                    .primary()
                    .small()
                    .w_full()
                    .label(crate::i18n::t().cards.privacy_ok)
                    .on_click(|_, _, cx| close(cx)),
            )
            .child(div().text_xs().text_color(muted).child(crate::i18n::t().cards.privacy_hint)),
    )
    .map(|card| card.into_any_element())
}
