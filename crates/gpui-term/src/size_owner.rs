//! 终端尺寸归谁:电脑和手机。
//!
//! 一个 PTY 只有一个尺寸(同 tmux)。**默认是电脑的**:手机看终端不影响电脑(手机按宽度缩放显示电脑尺寸的画面)。
//! 手机上显式打开「用手机尺寸」才按手机的行列;之后电脑上点这个终端、在里面按键、把它切到前台 → 立刻换回电脑的
//! (手机那头的开关跟着关掉);手机放手(关掉开关、离开终端页、锁屏、切后台、断开)→ 还给电脑。
//!
//! **防抖**:两端来回抢时,每换一次尺寸 Claude Code 就整屏重画一次。凡是「换主人」或手机改尺寸引起的改动,
//! 两次之间至少隔 [`SWITCH_GAP`]:第一次立刻生效,间隔内再来的只记下目标,到点按**那时**的目标改一次
//! (中间来回抢了几次都只改一次;到点时目标又回到当前尺寸就不改)。电脑自己窗口 / 分屏变大小不受它限制
//! (那是拖分隔条的「按住」管的,见 `Terminal::hold_resize`)。
//!
//! 这里只有状态和规则(纯数据,可单测);真正改终端在 `Terminal` 里。

use std::time::{Duration, Instant};

/// 两端换尺寸的最小间隔。
pub const SWITCH_GAP: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Desktop,
    Phone,
}

/// [`SizeOwner::decide`] 的结论。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// 已经是该有的尺寸(或不知道该是多少)
    Keep,
    /// 现在就改成这个(列, 行)
    Apply((usize, usize)),
    /// 离上次换太近:到这个时刻再 decide 一次
    Wait(Instant),
}

#[derive(Debug, Default)]
pub struct SizeOwner {
    /// 电脑视图最近一次要的(列, 行)
    desktop: Option<(usize, usize)>,
    /// 手机要的(列, 行);手机放手后清掉。电脑收回时留着,手机再用一下就能接回去
    phone: Option<(usize, usize)>,
    phone_owns: bool,
    /// 上一次因为换主人 / 手机改尺寸而真的改了尺寸的时间(防抖用)
    last_switch: Option<Instant>,
}

impl SizeOwner {
    pub fn owner(&self) -> Owner {
        if self.phone_owns && self.phone.is_some() { Owner::Phone } else { Owner::Desktop }
    }

    /// 手机要过尺寸、还没放手(不管现在归谁)。
    pub fn phone_attached(&self) -> bool {
        self.phone.is_some()
    }

    pub fn desktop(&self) -> Option<(usize, usize)> {
        self.desktop
    }

    pub fn phone(&self) -> Option<(usize, usize)> {
        self.phone
    }

    /// 电脑视图布局时报的尺寸。
    pub fn set_desktop(&mut self, size: (usize, usize)) {
        self.desktop = Some(size);
    }

    /// 电脑视图还没画过(后台窗口 / 标签没显示)时,拿当前尺寸垫上「电脑的」,手机放手时才有得恢复。
    pub fn default_desktop(&mut self, size: (usize, usize)) {
        self.desktop.get_or_insert(size);
    }

    /// 手机要用自己的尺寸(打开了「用手机尺寸」/ 开着时量出新尺寸)。返回目标尺寸有没有变。
    pub fn phone_use(&mut self, size: (usize, usize)) -> bool {
        let before = self.target();
        self.phone = Some(size);
        self.phone_owns = true;
        self.target() != before
    }

    /// 电脑在用(点了、按键了、切到前台了)。返回目标尺寸有没有变。手机要的尺寸留着(手机那头按 `own` 关掉开关)。
    pub fn desktop_use(&mut self) -> bool {
        let before = self.target();
        self.phone_owns = false;
        self.target() != before
    }

    /// 手机放手(关掉开关、离开终端页、锁屏 / 切后台、断开):还给电脑,也忘掉手机的尺寸。
    pub fn phone_leave(&mut self) -> bool {
        let before = self.target();
        self.phone = None;
        self.phone_owns = false;
        self.target() != before
    }

    /// 现在应当是的(列, 行):主人的尺寸;都不知道时为 None(保持原样)。
    pub fn target(&self) -> Option<(usize, usize)> {
        match self.owner() {
            Owner::Phone => self.phone,
            Owner::Desktop => self.desktop,
        }
    }

    /// 换主人 / 手机改尺寸之后该怎么做:`current` = 终端现在的(列, 行)。
    pub fn decide(&mut self, current: (usize, usize), now: Instant) -> Decision {
        match self.target() {
            None => Decision::Keep,
            Some(t) if t == current => Decision::Keep,
            Some(t) => match self.gate(now) {
                None => Decision::Apply(t),
                Some(at) => Decision::Wait(at),
            },
        }
    }

    /// 要因为换主人 / 手机改尺寸而改尺寸了:能立刻改返回 None(并记下这次的时间);
    /// 离上次太近返回该等到的时刻(到点再调一次)。
    pub fn gate(&mut self, now: Instant) -> Option<Instant> {
        if let Some(t) = self.last_switch {
            let due = t + SWITCH_GAP;
            if now < due {
                return Some(due);
            }
        }
        self.last_switch = Some(now);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESK: (usize, usize) = (160, 45);
    const PHONE: (usize, usize) = (44, 30);

    fn owned_by_phone() -> SizeOwner {
        let mut o = SizeOwner::default();
        o.set_desktop(DESK);
        assert!(o.phone_use(PHONE));
        o
    }

    #[test]
    fn 手机打开就按手机_电脑一用立刻换回() {
        let mut o = owned_by_phone();
        assert_eq!((o.owner(), o.target()), (Owner::Phone, Some(PHONE)));
        // 电脑上点了终端 / 按了键
        assert!(o.desktop_use());
        assert_eq!((o.owner(), o.target()), (Owner::Desktop, Some(DESK)));
        // 手机还连着、尺寸还记着
        assert!(o.phone_attached());
        // 再用一次电脑:没变化
        assert!(!o.desktop_use());
    }

    #[test]
    fn 电脑收回后要再打开开关才接回() {
        let mut o = owned_by_phone();
        o.desktop_use();
        assert_eq!(o.owner(), Owner::Desktop);
        assert!(o.phone_use(PHONE));
        assert_eq!(o.target(), Some(PHONE));
        // 已经是手机的:再报同样的尺寸不算变化
        assert!(!o.phone_use(PHONE));
    }

    #[test]
    fn 手机放手还给电脑_之后输入也接不回() {
        let mut o = owned_by_phone();
        assert!(o.phone_leave());
        assert_eq!((o.owner(), o.target()), (Owner::Desktop, Some(DESK)));
        assert!(!o.phone_attached());
    }

    #[test]
    fn 电脑窗口变大小只在电脑是主人时生效() {
        let mut o = owned_by_phone();
        o.set_desktop((120, 40));
        assert_eq!(o.target(), Some(PHONE));
        o.desktop_use();
        assert_eq!(o.target(), Some((120, 40)));
    }

    #[test]
    fn 电脑没画过时垫上当前尺寸() {
        let mut o = SizeOwner::default();
        o.default_desktop((80, 24));
        o.phone_use(PHONE);
        o.default_desktop((1, 1)); // 已有就不改
        o.phone_leave();
        assert_eq!(o.target(), Some((80, 24)));
    }

    #[test]
    fn 防抖_第一次立刻_间隔内的等到点() {
        let mut o = SizeOwner::default();
        let t0 = Instant::now();
        assert_eq!(o.gate(t0), None);
        let t1 = t0 + Duration::from_millis(200);
        assert_eq!(o.gate(t1), Some(t0 + SWITCH_GAP));
        // 到点了:可以改,并从这次重新计时
        let t2 = t0 + SWITCH_GAP;
        assert_eq!(o.gate(t2), None);
        assert_eq!(o.gate(t2 + Duration::from_millis(10)), Some(t2 + SWITCH_GAP));
    }

    #[test]
    fn 来回抢只按到点时的目标改一次() {
        let mut o = owned_by_phone();
        let t0 = Instant::now();
        // 手机打开:立刻按手机
        assert_eq!(o.decide(DESK, t0), Decision::Apply(PHONE));
        // 0.1 秒后电脑点了:要等
        o.desktop_use();
        let at = t0 + SWITCH_GAP;
        assert_eq!(o.decide(PHONE, t0 + Duration::from_millis(100)), Decision::Wait(at));
        // 0.3 秒手机又点了「用手机尺寸」:目标回到手机 = 当前尺寸,什么都不用改
        o.phone_use(PHONE);
        assert_eq!(o.decide(PHONE, t0 + Duration::from_millis(300)), Decision::Keep);
        // 0.5 秒电脑又点了:还在间隔内
        o.desktop_use();
        assert_eq!(o.decide(PHONE, t0 + Duration::from_millis(500)), Decision::Wait(at));
        // 到点:按那时的目标(电脑)改一次
        assert_eq!(o.decide(PHONE, at), Decision::Apply(DESK));
    }

    #[test]
    fn 不知道电脑尺寸时保持原样() {
        let mut o = SizeOwner::default();
        o.phone_use(PHONE);
        o.phone_leave();
        assert_eq!(o.decide(PHONE, Instant::now()), Decision::Keep);
    }

    #[test]
    fn 两个终端各算各的() {
        // 手机只在看 A:B 的归属不受影响
        let mut a = owned_by_phone();
        let mut b = SizeOwner::default();
        b.set_desktop(DESK);
        assert_eq!(b.owner(), Owner::Desktop);
        a.desktop_use();
        a.phone_use(PHONE);
        assert_eq!((a.owner(), b.owner()), (Owner::Phone, Owner::Desktop));
        assert_eq!(b.target(), Some(DESK));
    }
}
