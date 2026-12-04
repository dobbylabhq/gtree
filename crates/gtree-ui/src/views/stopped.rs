//! agent 被迫停下(额度用完、断网、要重新登录……)在界面上怎么说、什么颜色、要不要打扰你(交接 P1)。
//!
//! 数据是 hook 写进状态文件的 [`gtree_core::Interruption`](`AgentState.interruption`),界面只读 agent_watch
//! 那份快照里的字段 —— 这里全是纯函数,render 里调用不碰 IO。时间按系统的 12 / 24 小时制。
//!
//! | 原因 | 颜色 | 进「待处理」 | 通知 |
//! |---|---|---|---|
//! | 额度用完 | 恢复前琥珀、到点转红 | 到点后才进 | 停下时一条,到点「额度恢复了」再一条 |
//! | 断网 | 琥珀 | 不进 | 不发(P1 不做网络恢复检测) |
//! | 其余 | 红 | 进 | 发 |

use gpui::*;
use gtree_core::{InterruptKind as K, Interruption};

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 标签上的短标记。限流和别的错误合并成「中途停了」。
pub(crate) fn tag(i: &Interruption) -> &'static str {
    let s = &crate::i18n::t().stop;
    match i.kind {
        K::UsageLimit => s.tag_usage,
        K::Network => s.tag_network,
        K::AuthExpired => s.tag_auth,
        K::AccountUnavailable => s.tag_account,
        K::ContextTooLong => s.tag_context,
        K::RateLimited | K::Other => s.tag_other,
    }
}

/// 侧栏 / 待处理 / 通知里的一句:「额度用完 · 5:00 恢复」「网断了,停在半路」。
pub(crate) fn subtitle(i: &Interruption, now: i64) -> String {
    let s = &crate::i18n::t().stop;
    match i.kind {
        K::UsageLimit => match i.resets_at.filter(|r| *r > now) {
            Some(r) => format!("{}{}{}", s.tag_usage, s.dot, back_phrase(r, now)),
            None => s.tag_usage.to_string(),
        },
        K::Network => s.sub_network.to_string(),
        K::AuthExpired => s.sub_auth.to_string(),
        K::AccountUnavailable => s.sub_account.to_string(),
        K::ContextTooLong => s.sub_context.to_string(),
        K::RateLimited | K::Other => s.sub_other.to_string(),
    }
}

/// 终端下方的「怎么办」。
pub(crate) fn advice(i: &Interruption) -> &'static str {
    let s = &crate::i18n::t().stop;
    match i.kind {
        K::UsageLimit => s.how_usage,
        K::Network => s.how_network,
        K::AuthExpired => s.how_auth,
        K::AccountUnavailable => s.how_account,
        K::ContextTooLong => s.how_context,
        K::RateLimited | K::Other => s.how_other,
    }
}

/// 额度用完、还没到恢复时间。
pub(crate) fn waiting_for_reset(i: &Interruption, now: i64) -> bool {
    i.kind == K::UsageLimit && i.resets_at.is_some_and(|r| r > now)
}

/// 要你处理:红色、进「待处理」。断网、额度还没到点的不算(琥珀)。
pub(crate) fn urgent(i: &Interruption, now: i64) -> bool {
    i.kind != K::Network && !waiting_for_reset(i, now)
}

/// 停下时发不发通知(额度用完的到点后另发一条「恢复了」,见 agent_watch)。
pub(crate) fn notifies(i: &Interruption) -> bool {
    i.kind != K::Network
}

/// 额度 / 账号类:几个会话同时撞上时合成一行、只发一条通知。
pub(crate) fn account_like(k: K) -> bool {
    matches!(k, K::UsageLimit | K::AuthExpired | K::AccountUnavailable)
}

pub(crate) fn color(i: &Interruption, now: i64) -> Hsla {
    if urgent(i, now) { super::tokens::danger() } else { super::tokens::warn() }
}

pub(crate) fn icon(i: &Interruption) -> &'static str {
    match i.kind {
        K::UsageLimit => "timer",
        K::Network => "cloud",
        K::AuthExpired => "lock",
        K::AccountUnavailable => "shield",
        K::ContextTooLong => "message-square-text",
        K::RateLimited | K::Other => "circle-alert",
    }
}

/// 状态图标(标签、侧栏行尾):停下的原因 + 颜色,悬停是那一句。静态图标,不动画。
pub(crate) fn status_icon(id: impl Into<ElementId>, i: &Interruption, now: i64, pad: bool) -> AnyElement {
    let tip: SharedString = subtitle(i, now).into();
    let wrap = if pad { super::common::hover_pad(div().id(id.into())) } else { div().id(id.into()) };
    wrap.flex_none()
        .child(super::common::licon(icon(i)).size_3p5().text_color(color(i, now)))
        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .into_any_element()
}

// ── 时间 ──────────────────────────────────────────────────────────────────

/// 本地时间的 (月, 日, 时, 分)。
fn local_parts(ts: i64) -> (u32, u32, u32, u32) {
    #[cfg(unix)]
    {
        let t = ts as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if !unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
            return ((tm.tm_mon + 1) as u32, tm.tm_mday as u32, tm.tm_hour as u32, tm.tm_min as u32);
        }
    }
    let s = ts.rem_euclid(86_400);
    (1, 1, (s / 3600) as u32, (s % 3600 / 60) as u32)
}

/// 系统设置是不是 24 小时制(macOS 按「语言与地区」的设置;读一次记住)。
fn uses_24h() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            use objc2_foundation::{NSDateFormatter, NSLocale, NSString};
            let tmpl = NSString::from_str("j");
            let locale = NSLocale::currentLocale();
            let f = NSDateFormatter::dateFormatFromTemplate_options_locale(&tmpl, 0, Some(&locale));
            // 12 小时制的格式里有 a(上午 / 下午)
            f.is_none_or(|f| !f.to_string().contains('a'))
        }
        #[cfg(not(target_os = "macos"))]
        {
            true
        }
    })
}

/// 钟点:「5:00」「17:40」,12 小时制时「上午5:00」「5:40 PM」。
pub(crate) fn clock(ts: i64) -> String {
    let (_, _, h, m) = local_parts(ts);
    fmt_clock(h, m, uses_24h())
}

fn fmt_clock(h: u32, m: u32, h24: bool) -> String {
    if h24 {
        format!("{h}:{m:02}")
    } else {
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        (crate::i18n::t().stop.clock12)(h12, m, h >= 12)
    }
}

/// 「5:00 恢复」/「明天 5:00 恢复」/「11月22日 5:00 恢复」。
pub(crate) fn back_phrase(at: i64, now: i64) -> String {
    let s = &crate::i18n::t().stop;
    let c = clock(at);
    match super::common::local_day(at) - super::common::local_day(now) {
        d if d <= 0 => (s.back_at)(&c),
        1 => (s.back_tomorrow)(&c),
        _ => {
            let (mo, d, _, _) = local_parts(at);
            (s.back_on)(mo, d, &c)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{fmt_clock, subtitle, urgent, waiting_for_reset};
    use gtree_core::{InterruptKind as K, Interruption};

    fn i(kind: K, resets_at: Option<i64>) -> Interruption {
        Interruption { kind, message: String::new(), resets_at, at: 0 }
    }

    #[test]
    fn 颜色和进不进待处理() {
        let now = 1_000;
        assert!(waiting_for_reset(&i(K::UsageLimit, Some(2_000)), now));
        assert!(!urgent(&i(K::UsageLimit, Some(2_000)), now), "额度没到点:琥珀、不进待处理");
        assert!(urgent(&i(K::UsageLimit, Some(500)), now), "到点了:转红");
        assert!(urgent(&i(K::UsageLimit, None), now), "不知道几点恢复:红");
        assert!(!urgent(&i(K::Network, None), now), "断网:琥珀");
        for k in [K::AuthExpired, K::AccountUnavailable, K::ContextTooLong, K::RateLimited, K::Other] {
            assert!(urgent(&i(k, None), now), "{k:?}");
        }
    }

    #[test]
    fn 钟点按_12_24_小时制() {
        assert_eq!(fmt_clock(5, 0, true), "5:00");
        assert_eq!(fmt_clock(17, 40, true), "17:40");
        let pm = fmt_clock(17, 40, false);
        assert!(pm.contains("5:40"), "{pm}");
        assert!(fmt_clock(0, 5, false).contains("12:05"));
    }

    #[test]
    fn 一句话按当前语言_额度的带恢复时间() {
        let now = 1_795_773_164; // 随便一个时刻
        let s = subtitle(&i(K::UsageLimit, Some(now + 3600)), now);
        assert!(s.contains(':') && s.starts_with(crate::i18n::t().stop.tag_usage), "{s}");
        // 到点后没有后半句
        assert_eq!(subtitle(&i(K::UsageLimit, Some(now - 1)), now), crate::i18n::t().stop.tag_usage);
        // 限流和别的错误同一句
        assert_eq!(subtitle(&i(K::RateLimited, None), now), subtitle(&i(K::Other, None), now));
    }

    #[test]
    fn 恢复时间三语() {
        use crate::i18n::stop::{EN, JA, ZH};
        assert_eq!((ZH.back_at)("5:00"), "5:00 恢复");
        assert_eq!((ZH.back_tomorrow)("5:00"), "明天 5:00 恢复");
        assert_eq!((ZH.back_on)(11, 22, "5:00"), "11月22日 5:00 恢复");
        assert_eq!((EN.back_at)("5:00"), "back at 5:00");
        assert_eq!((EN.back_tomorrow)("5:00"), "back tomorrow 5:00");
        assert_eq!((EN.back_on)(11, 22, "5:00"), "back Nov 22, 5:00");
        assert_eq!((JA.back_at)("5:00"), "5:00 に回復");
        assert_eq!((JA.back_tomorrow)("5:00"), "明日 5:00 に回復");
        assert_eq!((JA.back_on)(11, 22, "5:00"), "11月22日 5:00 に回復");
        assert_eq!((ZH.merged)(3, "额度用完 · 5:00 恢复"), "3 个 agent 额度用完 · 5:00 恢复");
    }
}
