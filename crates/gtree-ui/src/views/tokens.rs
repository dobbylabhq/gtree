//! 颜色的「意思」。全 app 只用这几种语义色,其余一律用主题的前景色 / 灰色,主色只表示「选中」:
//!
//! | 色 | 意思 | 用在 |
//! |---|---|---|
//! | [`danger`] 红 | **需要你、会卡住** | 等授权、出错、合并冲突 |
//! | [`warn`] 琥珀 | **有风险** | 未提交、和别的 worktree 同时在改 |
//! | [`ai`] 深青 | **AI 在干活** | 思考中、执行中 |
//! | [`ok`] 绿 | git 自己的绿:「已暂存」、Diff 里新增的行 / 文件 | 文件状态点、`A`、`+` |
//!
//! 新加的界面别再写 `rgb(0x…)`:先想它属于哪种意思;哪种都不是,就该是灰的。
//! 深浅色各一套 —— 浅色上够深、深色上够亮,对比度都过得去。
//!
//! AI 色**不用紫**:violet / indigo 是 AI 产品的默认配色,一眼就是模板味。用 logo 的深青,和官网(`--agent`)同一个颜色。
//!
//! **按钮的实心底色不用这里的颜色**,照组件库(gpui-component)的规矩来:主操作 `theme.primary` /
//! `primary_foreground`,删除这类不可逆的 `theme.danger` / `danger_foreground`,其余 `secondary`。
//! 这里的颜色是「状态」,不是「按钮」—— 一个实心彩色按钮会抢走整屏的注意力。
//!
//! 不要 `cx`:列表的渲染闭包里也要用。深浅由 `app::sync_theme` 每次换主题时记下([`set_dark`])。
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{rgb, Hsla};

static DARK: AtomicBool = AtomicBool::new(false);

/// 主题换了深浅色时调用。
pub(crate) fn set_dark(dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
}

fn pick(light: u32, dark: u32) -> Hsla {
    rgb(if DARK.load(Ordering::Relaxed) { dark } else { light }).into()
}

/// 红:需要你、会卡住。
pub(crate) fn danger() -> Hsla {
    pick(0xdc2626, 0xf87171)
}

/// 琥珀:有风险(未提交、同时在改)。
pub(crate) fn warn() -> Hsla {
    pick(0xb45309, 0xfbbf24)
}

/// 深青:AI 在干活(logo 的颜色)。
pub(crate) fn ai() -> Hsla {
    pick(0x2f5d67, 0x8cc3cc)
}

/// 绿:git 的「已暂存」。
pub(crate) fn ok() -> Hsla {
    pick(0x15803d, 0x4ade80)
}

/// 提交图的泳道色(循环取,同一列同色)。降过饱和:相邻色相分得开,但不是一整片彩虹;
/// 不含紫 / 靛蓝(理由同 [`ai`])。深色主题一套更亮的。
pub(crate) fn lane(idx: usize) -> Hsla {
    const LIGHT: [u32; 8] = [0x3f6c9e, 0x2f7d78, 0xa8742a, 0xa9533f, 0x677a35, 0x8c5a6e, 0x5a6f80, 0x3d7f55];
    const DARK: [u32; 8] = [0x7ea3cf, 0x6fb8b1, 0xd4a65c, 0xd68a74, 0xa3b56e, 0xc48ea3, 0x97aabb, 0x77b88e];
    pick(LIGHT[idx % LIGHT.len()], DARK[idx % DARK.len()])
}

/// 语义色的浅底(徽标、横幅背景用)。
pub(crate) fn tint(c: Hsla) -> Hsla {
    c.opacity(0.12)
}
