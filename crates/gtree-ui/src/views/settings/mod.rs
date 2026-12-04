//! 设置面板(⌘, / 菜单「设置…」/ 侧栏左下角齿轮)。
//!
//! 全局一份、盖在当前窗口上的浮层 —— 设置属于整个 app,不属于哪个仓库。约 860×600(随窗口夹紧):
//! - 左栏 200 宽:顶上搜索框,下面是分类(通用 / Agent / 远程控制 / 插件 / 队友 / 隐私与数据),最底下「关于」。
//!   需要处理的分类挂红点(Claude Code 需要修复、有手机等确认);「关于」有新版本时挂灰色「新版本」。
//!   浮层窄于 700 时左栏收成图标,点搜索 / 搜索框拿到焦点时临时展开盖在内容上。
//! - 右侧一次只显示一个分类(`pages.rs`),超出时竖向滚动。
//! - 搜索(`search.rs`):按设置项名字 + 关键词找,三种语言都认;↑↓ 选、↩ 跳到那一类并把那一项滚进视野、
//!   短暂高亮;在「高级」里的先展开。
//! - 键盘:⌘, 开关、⌘F 聚焦搜索、空搜索时 ↑↓ 切分类、Esc 先清搜索再关;关掉时焦点还给根视图。
//!   这些键在 `init` 注册的按键拦截器里处理(在快捷键分发之前,输入框绑的 ↑↓ / ↩ 截得下)。
//! - 动画(开合、切分类、左栏指示条、各处展开收起)都是阻尼插值,一个共用的 16ms 循环只在有东西在动时跑。
//! - 记住上次看的分类(`~/.gtree/settings.json` 的 `settings_section`)。
pub(crate) mod pages;
pub(crate) mod search;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex, ActiveTheme, Sizable};

use super::common::licon;
use super::slide::{Reveal, Slide};
pub(crate) use pages::TeamRow;
use search::Hit;

/// 左栏的分类。顺序 = 左栏从上到下(「关于」单独放在最底下)。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Section {
    General = 0,
    /// Claude Code / Codex 的连接、启动参数、委派时不再问我
    Agent = 1,
    /// 手机怎么连到这台电脑、允许连接的手机
    Remote = 2,
    Plugins = 3,
    /// 按项目开关「和队友互相看到还在写的代码」、团队版
    Team = 4,
    /// 匿名统计、数据存在哪、删除 gtree
    Privacy = 5,
    /// 版本、检查更新、更新并重启
    About = 6,
}

impl Section {
    pub const ALL: [Section; crate::i18n::settings_nav::CAT_COUNT] =
        [Section::General, Section::Agent, Section::Remote, Section::Plugins, Section::Team, Section::Privacy, Section::About];

    pub fn name(self) -> &'static str {
        crate::i18n::t().settings_nav.cats[self as usize]
    }

    fn icon(self) -> &'static str {
        match self {
            Section::General => "sliders-horizontal",
            Section::Agent => "bot",
            Section::Remote => "smartphone",
            Section::Plugins => "puzzle",
            Section::Team => "users",
            Section::Privacy => "shield",
            Section::About => "info",
        }
    }

    /// 存进 prefs / `GTREE_OPEN_SETTINGS` 用的名字
    pub fn key(self) -> &'static str {
        match self {
            Section::General => "general",
            Section::Agent => "agent",
            Section::Remote => "remote",
            Section::Plugins => "plugins",
            Section::Team => "team",
            Section::Privacy => "privacy",
            Section::About => "about",
        }
    }

    pub fn from_key(k: &str) -> Option<Section> {
        Section::ALL.into_iter().find(|s| s.key() == k)
    }
}

/// 能搜到的设置项。顺序 = i18n `settings_nav.items` 的顺序。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Item {
    Language,
    Notify,
    Cli,
    ConfirmClose,
    ResumeBusy,
    Onboarding,
    Claude,
    Codex,
    InstallDir,
    Hooks,
    Mcp,
    AgentArgs,
    Trusted,
    RemoteMethod,
    Qr,
    RelayUrl,
    Devices,
    Markdown,
    Pdf,
    AgentPlugins,
    TeamShare,
    TeamPlan,
    Telemetry,
    DataDir,
    Uninstall,
    Update,
}

impl Item {
    pub const ALL: [Item; crate::i18n::settings_nav::ITEM_COUNT] = [
        Item::Language,
        Item::Notify,
        Item::Cli,
        Item::ConfirmClose,
        Item::ResumeBusy,
        Item::Onboarding,
        Item::Claude,
        Item::Codex,
        Item::InstallDir,
        Item::Hooks,
        Item::Mcp,
        Item::AgentArgs,
        Item::Trusted,
        Item::RemoteMethod,
        Item::Qr,
        Item::RelayUrl,
        Item::Devices,
        Item::Markdown,
        Item::Pdf,
        Item::AgentPlugins,
        Item::TeamShare,
        Item::TeamPlan,
        Item::Telemetry,
        Item::DataDir,
        Item::Uninstall,
        Item::Update,
    ];

    pub fn section(self) -> Section {
        use Item::*;
        match self {
            Language | Notify | Cli | ConfirmClose | ResumeBusy | Onboarding => Section::General,
            Claude | Codex | InstallDir | Hooks | Mcp | AgentArgs | Trusted => Section::Agent,
            RemoteMethod | Qr | RelayUrl | Devices => Section::Remote,
            Markdown | Pdf | AgentPlugins => Section::Plugins,
            TeamShare | TeamPlan => Section::Team,
            Telemetry | DataDir | Uninstall => Section::Privacy,
            Update => Section::About,
        }
    }

    /// 收在 Agent 页「高级」里的(跳过去之前先展开)
    pub fn advanced(self) -> bool {
        matches!(self, Item::InstallDir | Item::Hooks | Item::Mcp)
    }

    pub fn title(self) -> &'static str {
        crate::i18n::t().settings_nav.items[self as usize].0
    }
}

/// 记上次看的分类
const LAST_SECTION_KEY: &str = "settings_section";
/// 跳转后的高亮持续多久
const FLASH: Duration = Duration::from_millis(1800);
/// 浮层的理想尺寸(随窗口夹紧)和左栏宽度;窄于 `COMPACT_W` 时左栏收成图标
const PANEL_W: f32 = 860.;
const PANEL_H: f32 = 600.;
const NAV_W: f32 = 200.;
const NAV_ICON_W: f32 = 56.;
const COMPACT_W: f32 = 700.;
const HEAD_H: f32 = 52.;
/// 左栏一行的高度 + 间距(指示条按它算位置)
const NAV_ROW_H: f32 = 30.;
const NAV_ROW_STEP: f32 = 32.;

pub(crate) struct SettingsPanel {
    open: bool,
    focus: FocusHandle,
    /// 打开面板时读一次磁盘,开关时同步改写 —— 渲染里不碰文件系统
    telemetry: bool,
    scroll: ScrollHandle,
    uninstall: UninstallUi,
    /// 「gtree 命令」装没装(打开面板时读一次,装 / 卸之后重读)
    cli: Option<crate::cli_install::Method>,
    cli_busy: bool,
    section: Section,
    /// 左栏的搜索框(要 Window 才建得出来:第一次渲染时建)
    search: Option<Entity<InputState>>,
    _search_sub: Option<Subscription>,
    query: String,
    /// 搜索结果里选中的那条
    sel: usize,
    /// 打开后把焦点给搜索框(窄的时候不给:左栏收着)
    focus_search: bool,
    /// 跳转后要滚进视野的那一项,和已经滚了几帧(内容第一帧可能还没排好,连着滚几帧)
    jump: Option<(Item, u8)>,
    flash: Option<(Item, Instant)>,
    /// 上一帧量到的浮层是不是窄的(左栏收成图标)
    compact: bool,
    // ── 动画 ──
    open_p: Slide,
    page_p: Slide,
    /// 窄的时候左栏临时展开
    nav_x: Slide,
    ind_y: f32,
    ind_to: f32,
    adv: Reveal,
    uninstall_r: Reveal,
    pending_r: Reveal,
    team_r: HashMap<PathBuf, Reveal>,
    animating: bool,
}

/// 「删除 gtree」的状态。点「删除 gtree…」才展开确认区,默认什么都不保留(彻底卸载)。
#[derive(Default)]
pub(crate) struct UninstallUi {
    confirming: bool,
    keep_data: bool,
    busy: bool,
    error: Option<String>,
}
impl Global for SettingsPanel {}

impl SettingsPanel {
    /// 所有动画走一步;都到位了返回 true。
    fn step(&mut self) -> bool {
        let mut done = true;
        for s in [&mut self.open_p, &mut self.page_p, &mut self.nav_x, &mut self.adv.slide, &mut self.uninstall_r.slide, &mut self.pending_r.slide] {
            done &= s.step();
        }
        for r in self.team_r.values_mut() {
            done &= r.slide.step();
        }
        let d = self.ind_to - self.ind_y;
        if d.abs() < 0.3 {
            self.ind_y = self.ind_to;
        } else {
            self.ind_y += d * 0.22;
            done = false;
        }
        if let Some((_, t)) = self.flash {
            if t.elapsed() < FLASH {
                done = false;
            } else {
                self.flash = None;
            }
        }
        done
    }
}

/// 驱动动画:多次触发只跑一个循环,收敛就停(静止时零开销)。
fn kick(cx: &mut App) {
    let Some(p) = cx.try_global::<SettingsPanel>() else { return };
    if p.animating {
        return;
    }
    cx.global_mut::<SettingsPanel>().animating = true;
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(Duration::from_millis(16)).await;
        let done = cx.update(|cx| {
            if cx.try_global::<SettingsPanel>().is_none() {
                return true;
            }
            let p = cx.global_mut::<SettingsPanel>();
            let done = p.step();
            if done {
                p.animating = false;
            }
            cx.refresh_windows();
            done
        });
        if done {
            break;
        }
    })
    .detach();
}

/// 上次看的分类(没有 / 认不出就是「通用」)。
fn last_section() -> Section {
    crate::prefs::get_str(LAST_SECTION_KEY).and_then(|k| Section::from_key(&k)).unwrap_or(Section::General)
}

/// ⌘, / 菜单:开着就关,关着就打开到上次看的分类。
pub(crate) fn toggle(cx: &mut App) {
    if is_open(cx) {
        close(cx);
    } else {
        open(cx);
    }
}

pub(crate) fn is_open(cx: &App) -> bool {
    cx.try_global::<SettingsPanel>().is_some_and(|p| p.open)
}

/// 打开到上次看的分类。
pub(crate) fn open(cx: &mut App) {
    open_at(last_section(), cx);
}

/// 打开面板并直接到某个分类(工作台提示条的「去设置」、⌘⇧P「插件…」、`GTREE_OPEN_SETTINGS=agent`)。
/// 由菜单 / 全局动作调用时窗口正被占用,聚焦得 `defer` 到这一轮之后(见 CLAUDE.md「全局动作里别直接 update 窗口」)。
pub(crate) fn open_at(section: Section, cx: &mut App) {
    // 正在开合(或开着)时复用同一份:动画循环和开合进度接着用,不会两个循环一起跑
    let (open_p, animating) = match cx.try_global::<SettingsPanel>() {
        Some(p) => (p.open_p, p.animating),
        None => (Slide::new(false), false),
    };
    let focus = cx.focus_handle();
    let mut open_p = open_p;
    open_p.aim(true);
    let ind = nav_index(section).map(|i| i as f32 * NAV_ROW_STEP).unwrap_or(0.);
    let mut pending_r = Reveal::default();
    if !crate::remote::device_rows(cx).1.is_empty() {
        pending_r = Reveal::new(true);
    }
    cx.set_global(SettingsPanel {
        open: true,
        focus: focus.clone(),
        telemetry: crate::telemetry::enabled(),
        scroll: ScrollHandle::new(),
        uninstall: UninstallUi::default(),
        cli: crate::cli_install::refresh(),
        cli_busy: false,
        section,
        search: None,
        _search_sub: None,
        query: String::new(),
        sel: 0,
        focus_search: true,
        jump: None,
        flash: None,
        compact: false,
        open_p,
        page_p: Slide::new(true),
        nav_x: Slide::new(false),
        ind_y: ind,
        ind_to: ind,
        adv: Reveal::default(),
        uninstall_r: Reveal::default(),
        pending_r,
        team_r: HashMap::new(),
        animating,
    });
    crate::prefs::set_str(LAST_SECTION_KEY, section.key());
    // Claude Code 集成的状态:文件马上重读,MCP 后台查(要起 claude 子进程)
    super::claude_section::refresh(true, cx);
    // 通知权限可能在系统设置里改过:重查一次,回来了刷新
    crate::notify::refresh_permission();
    watch_permission(cx);
    cx.defer(move |cx| {
        if let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) {
            let _ = w.update(cx, |_, window, cx| window.focus(&focus, cx));
        }
        cx.refresh_windows();
    });
    kick(cx);
}

/// 打开并跳到某一项(滚进视野、短暂高亮;「删除 gtree」顺带展开确认区)。`GTREE_OPEN_SETTINGS=uninstall` 用。
pub(crate) fn open_item(item: Item, cx: &mut App) {
    open_at(item.section(), cx);
    reveal_item(item, cx);
}

/// 打开并在搜索框里填好一段(`GTREE_OPEN_SETTINGS=search:<词>`,截图验收搜索用)。
pub(crate) fn open_search(q: &str, cx: &mut App) {
    open(cx);
    cx.global_mut::<SettingsPanel>().query = q.to_string();
}

pub(crate) fn close(cx: &mut App) {
    let Some(p) = cx.try_global::<SettingsPanel>() else { return };
    if !p.open {
        return;
    }
    tracing::debug!("settings: close");
    let p = cx.global_mut::<SettingsPanel>();
    p.open = false;
    p.open_p.aim(false);
    p.nav_x.aim(false);
    // 焦点还给根视图:留在已经不画的元素上,快捷键就无处可派了(见 CLAUDE.md「浮层两件事」)
    cx.defer(|cx| {
        let Some(root) = crate::app::root_view(cx) else { return };
        let fh = root.read(cx).focus_handle.clone();
        if let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) {
            let _ = w.update(cx, |_, window, cx| window.focus(&fh, cx));
        }
    });
    cx.refresh_windows();
    kick(cx);
}

/// 左栏列表里的位置(「关于」在最底下单独放,不在列表里)。
fn nav_index(s: Section) -> Option<usize> {
    (s != Section::About).then_some(s as usize)
}

/// 切到某个分类:内容淡入、轻轻上滑;滚动回到顶;指示条滑过去;记下来。
pub(crate) fn go(section: Section, cx: &mut App) {
    let Some(p) = cx.try_global::<SettingsPanel>() else { return };
    if p.section == section {
        return;
    }
    tracing::debug!(?section, "settings: go");
    let p = cx.global_mut::<SettingsPanel>();
    p.section = section;
    p.page_p = Slide::new(false);
    p.page_p.aim(true);
    p.scroll.set_offset(point(px(0.), px(0.)));
    if let Some(i) = nav_index(section) {
        p.ind_to = i as f32 * NAV_ROW_STEP;
    }
    crate::prefs::set_str(LAST_SECTION_KEY, section.key());
    cx.refresh_windows();
    kick(cx);
}

/// 空搜索时 ↑↓:按左栏顺序(含「关于」)循环切分类。
fn step_section(delta: isize, cx: &mut App) {
    let Some(p) = cx.try_global::<SettingsPanel>() else { return };
    let n = Section::ALL.len() as isize;
    let i = (p.section as isize + delta).rem_euclid(n) as usize;
    go(Section::ALL[i], cx);
}

/// 把某一项滚进视野、高亮;在「高级」里的先展开,「删除 gtree」展开确认区。
fn reveal_item(item: Item, cx: &mut App) {
    let p = cx.global_mut::<SettingsPanel>();
    if item.advanced() {
        p.adv.slide.aim(true);
    }
    p.jump = Some((item, 0));
    p.flash = Some((item, Instant::now()));
    if item == Item::Uninstall {
        uninstall_confirm(true, cx);
    }
    cx.refresh_windows();
    kick(cx);
}

/// 跳到搜索结果:清掉搜索、到那一类;是某一项的话滚过去、高亮。焦点回到面板(↑↓ 接着能切分类)。
fn jump(hit: Hit, window: &mut Window, cx: &mut App) {
    tracing::debug!(?hit, "settings: jump");
    clear_search(window, cx);
    go(hit.section(), cx);
    if let Hit::Item(item) = hit {
        reveal_item(item, cx);
    }
    let p = cx.global_mut::<SettingsPanel>();
    p.nav_x.aim(false);
    let focus = p.focus.clone();
    window.focus(&focus, cx);
    kick(cx);
}

fn clear_search(window: &mut Window, cx: &mut App) {
    let p = cx.global_mut::<SettingsPanel>();
    p.query.clear();
    p.sel = 0;
    if let Some(input) = p.search.clone() {
        // set_value 不发 Change(见 CLAUDE.md),query 上面已经清了
        input.update(cx, |i, cx| i.set_value("", window, cx));
    }
    cx.refresh_windows();
}

fn focus_search(window: &mut Window, cx: &mut App) {
    let p = cx.global_mut::<SettingsPanel>();
    p.nav_x.aim(true);
    if let Some(input) = p.search.clone() {
        let fh = input.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
    }
    kick(cx);
}

pub(super) fn toggle_advanced(cx: &mut App) {
    let p = cx.global_mut::<SettingsPanel>();
    let open = !p.adv.slide.open;
    p.adv.slide.aim(open);
    cx.refresh_windows();
    kick(cx);
}

pub(super) fn uninstall_confirm(on: bool, cx: &mut App) {
    let p = cx.global_mut::<SettingsPanel>();
    if on {
        p.uninstall.confirming = true;
        p.uninstall.error = None;
    } else {
        p.uninstall = UninstallUi::default();
    }
    p.uninstall_r.slide.aim(on);
    cx.refresh_windows();
    kick(cx);
}

pub(super) fn team_confirm(root: &Path, on: bool, cx: &mut App) {
    let p = cx.global_mut::<SettingsPanel>();
    p.team_r.entry(root.to_path_buf()).or_default().slide.aim(on);
    cx.refresh_windows();
    kick(cx);
}

/// 注册设置面板的按键(在快捷键分发之前跑,输入框自己绑的 ↑↓ / ↩ 也截得下 —— 见 CLAUDE.md)。
/// 只在面板开着、焦点在面板里时起作用。
pub(crate) fn init(cx: &mut App) {
    cx.intercept_keystrokes(|ev, window, cx| {
        let Some(p) = cx.try_global::<SettingsPanel>() else { return };
        if !p.open || !p.focus.contains_focused(window, cx) {
            return;
        }
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        let plain = !m.platform && !m.control && !m.alt && !m.shift;
        let in_search = p.search.as_ref().is_some_and(|s| s.read(cx).focus_handle(cx).is_focused(window));
        let on_panel = p.focus.is_focused(window);
        let has_query = !p.query.trim().is_empty();
        let sel = p.sel;
        tracing::debug!(key = %ks.key, in_search, on_panel, has_query, sel, "settings: key");
        match ks.key.as_str() {
            "f" if m.platform && !m.shift && !m.alt && !m.control => {
                focus_search(window, cx);
                cx.stop_propagation();
            }
            "escape" if plain => {
                if has_query {
                    clear_search(window, cx);
                } else if !on_panel && !in_search {
                    // 在别的输入框里(中继地址、启动参数):先离开它
                    let f = p.focus.clone();
                    window.focus(&f, cx);
                } else {
                    close(cx);
                }
                cx.stop_propagation();
            }
            "up" | "down" if plain => {
                let d = if ks.key == "up" { -1 } else { 1 };
                if in_search && has_query {
                    let n = search::search(&p.query).len();
                    if n > 0 {
                        cx.global_mut::<SettingsPanel>().sel = (sel as isize + d).clamp(0, n as isize - 1) as usize;
                        cx.refresh_windows();
                    }
                    cx.stop_propagation();
                } else if in_search || on_panel {
                    step_section(d, cx);
                    cx.stop_propagation();
                }
            }
            "enter" if plain && in_search && has_query => {
                if let Some(hit) = search::search(&p.query).get(sel).copied() {
                    jump(hit, window, cx);
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    })
    .detach();
}

/// 渲染浮层(开着或正在收起时)。`team` 是各打开项目的「队友」状态(RootView 给,见 `TeamRow`)。
pub(crate) fn render(team: Vec<TeamRow>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let p = cx.try_global::<SettingsPanel>()?;
    if !p.open && !p.open_p.shown() {
        return None;
    }
    ensure_search(window, cx);
    sync_targets(cx);

    let vp = window.viewport_size();
    let (vw, vh): (f32, f32) = (vp.width.into(), vp.height.into());
    let panel_w = PANEL_W.min(vw - 32.).max(320.);
    let panel_h = PANEL_H.min(vh - 32.).max(240.);
    let compact = panel_w < COMPACT_W;
    if cx.global::<SettingsPanel>().compact != compact {
        let p = cx.global_mut::<SettingsPanel>();
        p.compact = compact;
        p.nav_x = Slide::new(false);
        tracing::debug!(compact, panel_w, panel_h, "settings: 左栏{}", if compact { "收成图标" } else { "完整" });
    }
    // 打开后把焦点给搜索框(窄的时候左栏收着,不给)
    if cx.global::<SettingsPanel>().focus_search {
        let p = cx.global_mut::<SettingsPanel>();
        p.focus_search = false;
        if !compact {
            if let Some(input) = p.search.clone() {
                window.defer(cx, move |window, cx| {
                    let fh = input.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                });
            }
        }
    }

    let blocks = pages::page(cx.global::<SettingsPanel>().section, &team, cx);
    // 跳转:内容第一帧可能还没排好(状态是后台读的),连着滚几帧
    if let Some((item, n)) = cx.global::<SettingsPanel>().jump {
        let p = cx.global_mut::<SettingsPanel>();
        if let Some(ix) = blocks.iter().position(|b| b.items.contains(&item)) {
            p.scroll.scroll_to_item(ix);
        }
        p.jump = (n < 20).then_some((item, n + 1));
    }

    let p = cx.global::<SettingsPanel>();
    let theme = cx.theme();
    let (fg, muted, border) = (theme.popover_foreground, theme.muted_foreground, theme.border);
    let op = p.open_p.progress();
    let page_p = p.page_p.progress();
    let flash = p.flash.map(|(item, t)| (item, flash_alpha(t.elapsed().as_secs_f32())));

    // ── 右侧:标题 + 滚动区 ──
    let content_h = panel_h - HEAD_H;
    let scroll_children = blocks.into_iter().map(|b| {
        let a = flash.filter(|(it, _)| b.items.contains(it)).map(|(_, a)| a).unwrap_or(0.);
        div().relative().child(b.el).when(a > 0.01, |d| {
            d.child(div().absolute().inset_0().rounded_md().border_2().border_color(fg.opacity(0.55 * a)).bg(fg.opacity(0.05 * a)))
        })
    });
    let content = v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .when(compact, |d| d.ml(px(NAV_ICON_W)))
        .child(
            h_flex()
                .flex_none()
                .h(px(HEAD_H))
                .pl(px(if compact { 20. } else { 28. }))
                .pr_4()
                .gap_2()
                .items_center()
                .child(div().flex_1().min_w_0().truncate().text_base().font_weight(FontWeight::SEMIBOLD).child(p.section.name()))
                .child(
                    div()
                        .id("settings-close")
                        .flex_none()
                        .p_1()
                        .rounded_md()
                        .cursor_pointer()
                        .text_color(muted)
                        .hover(move |s| s.text_color(fg).bg(theme.accent))
                        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(crate::i18n::t().settings_nav.close_tip).build(window, cx))
                        .child(licon("x").size_4())
                        .on_click(|_, _, cx| close(cx)),
                ),
        )
        // 滚动段:外层给死高度占位,内容 absolute 铺满(别用 flex_1 —— 见 CLAUDE.md 设置面板那条)
        .child(
            div().relative().flex_none().h(px(content_h)).overflow_hidden().child(
                div()
                    .id("settings-scroll")
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(8. * (1. - page_p)))
                    .h(px(content_h))
                    .opacity(page_p)
                    .overflow_y_scroll()
                    .track_scroll(&p.scroll)
                    .px(px(if compact { 20. } else { 28. }))
                    .pb_7()
                    .children(scroll_children),
            ),
        );

    let nav = render_nav(compact, panel_h, cx);

    Some(
        div()
            .id("settings-backdrop")
            .key_context("Settings")
            .track_focus(&p.focus)
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .opacity(op)
            .bg(rgba(0x00000066))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| close(cx))
            .child(
                h_flex()
                    .id("settings-panel")
                    .relative()
                    .top(px(10. * (1. - op)))
                    .w(px(panel_w))
                    .h(px(panel_h))
                    .items_stretch()
                    .overflow_hidden()
                    .bg(theme.popover)
                    .text_color(fg)
                    .rounded_xl()
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    // 点面板本身别关(也别漏到下面的遮罩上)
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(nav)
                    .child(content),
            )
            .into_any_element(),
    )
}

/// 高亮的透明度:快速亮起、停一会儿、慢慢褪掉。
fn flash_alpha(t: f32) -> f32 {
    if t < 0.15 {
        t / 0.15
    } else if t < 1.1 {
        1.
    } else {
        (1. - (t - 1.1) / 0.7).max(0.)
    }
}

/// 搜索框第一次渲染时建(要 Window)。输入变了重算结果、选回第一条;窄的时候拿到焦点就临时展开左栏。
fn ensure_search(window: &mut Window, cx: &mut App) {
    if cx.global::<SettingsPanel>().search.is_some() {
        return;
    }
    let q = cx.global::<SettingsPanel>().query.clone();
    let ph = crate::i18n::t().settings_nav.search_ph;
    let input = cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(ph);
        if !q.is_empty() {
            s.set_value(q, window, cx);
        }
        s
    });
    let sub = cx.subscribe(&input, |input, ev: &InputEvent, cx| {
        if cx.try_global::<SettingsPanel>().is_none() {
            return;
        }
        match ev {
            InputEvent::Change => {
                let q = input.read(cx).value().to_string();
                let p = cx.global_mut::<SettingsPanel>();
                p.query = q;
                p.sel = 0;
            }
            InputEvent::Focus => cx.global_mut::<SettingsPanel>().nav_x.aim(true),
            InputEvent::Blur => {
                let p = cx.global_mut::<SettingsPanel>();
                if p.query.trim().is_empty() {
                    p.nav_x.aim(false);
                }
            }
            _ => return,
        }
        cx.refresh_windows();
        kick(cx);
    });
    let p = cx.global_mut::<SettingsPanel>();
    p.search = Some(input);
    p._search_sub = Some(sub);
}

/// 按这一帧的数据对一遍展开目标(有手机在等 → 页顶卡片展开;队友确认区里的项目开了 → 收起)。
fn sync_targets(cx: &mut App) {
    let waiting = !crate::remote::device_rows(cx).1.is_empty();
    let p = cx.global_mut::<SettingsPanel>();
    if p.pending_r.slide.open != waiting {
        p.pending_r.slide.aim(waiting);
        kick(cx);
    }
}

/// 左栏:搜索框 + 分类(或搜索结果)+ 最底下「关于」。窄的时候只露图标,搜索时临时展开、盖在内容上。
fn render_nav(compact: bool, panel_h: f32, cx: &App) -> AnyElement {
    let p = cx.global::<SettingsPanel>();
    let theme = cx.theme();
    let (fg, muted, border) = (theme.popover_foreground, theme.muted_foreground, theme.border);
    let (hover, side_bg) = (theme.accent, theme.sidebar);
    let danger = super::tokens::danger();
    let nav_t = &crate::i18n::t().settings_nav;
    let collapsed = compact && p.nav_x.progress() < 0.5;
    let query = p.query.trim().to_string();

    let badge = |s: Section| -> Option<AnyElement> {
        match s {
            Section::Agent if super::claude_section::needs_fix(cx) => Some(dot(danger, collapsed)),
            Section::Remote if !crate::remote::device_rows(cx).1.is_empty() => Some(dot(danger, collapsed)),
            Section::About if update_pending(cx) && !collapsed => Some(new_version_pill(cx).into_any_element()),
            Section::About if update_pending(cx) => Some(dot(muted, true)),
            _ => None,
        }
    };
    let nav_row = |s: Section, selected: bool, own_bg: bool| {
        h_flex()
            .id(SharedString::from(format!("settings-nav-{}", s.key())))
            .relative()
            .flex_none()
            .h(px(NAV_ROW_H))
            .px(px(12.))
            .gap(px(9.))
            .items_center()
            .rounded(px(7.))
            .cursor_pointer()
            .text_sm()
            .text_color(if selected { fg } else { muted })
            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
            .when(own_bg && selected, |d| d.bg(hover))
            .hover(move |st| st.text_color(fg))
            .child(licon(s.icon()).size_4().flex_none())
            .child(div().flex_1().min_w_0().truncate().child(s.name()))
            .children(badge(s))
            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(s.name()).build(window, cx))
            .on_click(move |_, _, cx| {
                go(s, cx);
                cx.global_mut::<SettingsPanel>().nav_x.aim(false);
                kick(cx);
            })
    };

    let search_box = div().px(px(10.)).pt_3().pb_2().children(p.search.as_ref().map(|s| Input::new(s).small().prefix(licon("search").size_3p5().text_color(muted))));

    let body: AnyElement = if query.is_empty() {
        let list = div()
            .relative()
            .px_2()
            // 选中项的底色:一条滑动的指示条(「关于」在底下,用自己的底色)
            .when(p.section != Section::About, |d| {
                d.child(div().absolute().left(px(8.)).right(px(8.)).top(px(p.ind_y)).h(px(NAV_ROW_H)).rounded(px(7.)).bg(hover))
            })
            .child(
                v_flex()
                    .gap(px(NAV_ROW_STEP - NAV_ROW_H))
                    .children(Section::ALL.into_iter().filter(|s| *s != Section::About).map(|s| nav_row(s, s == p.section, false))),
            );
        v_flex()
            .flex_1()
            .min_h_0()
            .child(div().flex_1().min_h_0().child(list))
            .child(div().px_2().pb_2p5().child(div().mx_2().mb_1p5().h(px(1.)).bg(border)).child(nav_row(Section::About, p.section == Section::About, true)))
            .into_any_element()
    } else {
        let hits = search::search(&query);
        let mut col = v_flex().id("settings-results").flex_1().min_h_0().overflow_y_scroll().px_2().pb_2().gap_px();
        if hits.is_empty() {
            col = col.child(div().px_2().py_2p5().text_xs().text_color(muted).child((nav_t.search_empty)(&query)));
        }
        for (i, hit) in hits.iter().copied().enumerate() {
            let (title, sub) = match hit {
                Hit::Cat(s) => (s.name(), nav_t.search_is_cat),
                Hit::Item(it) => (it.title(), it.section().name()),
            };
            let title_el = match search::highlight(title, &query) {
                Some(range) => StyledText::new(title.to_string())
                    .with_highlights([(range, HighlightStyle { font_weight: Some(FontWeight::BOLD), underline: Some(UnderlineStyle { thickness: px(1.), ..Default::default() }), ..Default::default() })])
                    .into_any_element(),
                None => title.into_any_element(),
            };
            col = col.child(
                v_flex()
                    .id(("settings-hit", i))
                    .flex_none()
                    .px_2()
                    .py_1p5()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .when(i == p.sel, |d| d.bg(hover))
                    .hover(move |s| s.bg(hover))
                    .child(div().text_sm().text_color(fg).truncate().child(title_el))
                    .child(div().text_xs().text_color(muted).truncate().child(sub))
                    .on_click(move |_, window, cx| jump(hit, window, cx)),
            );
        }
        col.into_any_element()
    };

    let inner = v_flex().w(px(NAV_W)).h(px(panel_h)).bg(side_bg).border_r_1().border_color(border).child(search_box).child(body);
    if !compact {
        return div().flex_none().w(px(NAV_W)).h_full().child(inner).into_any_element();
    }
    // 窄:按完整宽度排版、外面一个随进度变宽的裁剪框(同 `Slide::clip`),盖在内容上
    let w = NAV_ICON_W + (NAV_W - NAV_ICON_W) * p.nav_x.progress();
    div()
        .id("settings-nav-compact")
        .absolute()
        .top_0()
        .left_0()
        .h(px(panel_h))
        .w(px(w))
        .overflow_hidden()
        .when(p.nav_x.progress() > 0.01, |d| d.shadow_lg())
        // 收着时点搜索框那块:展开并聚焦
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            if cx.global::<SettingsPanel>().nav_x.progress() < 0.5 {
                focus_search(window, cx);
            }
        })
        .child(inner)
        .into_any_element()
}

/// 有新版本待装(卡片关掉了也算)或得先移到应用程序。
pub(crate) fn update_pending(cx: &App) -> bool {
    super::update_card::pending(cx) || super::move_card::needed(cx).is_some()
}

/// 灰色「新版本」小标签:设置「关于」、侧栏齿轮后面都用它(统一成同一种提示)。
pub(crate) fn new_version_pill(cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .flex_none()
        .px_1()
        .rounded_sm()
        .border_1()
        .border_color(theme.border)
        .text_xs()
        .line_height(px(16.))
        .text_color(theme.muted_foreground)
        .whitespace_nowrap()
        .child(crate::i18n::t().settings_nav.new_version)
}

/// 需要处理的红点。左栏收成图标时挂在图标右上角。
fn dot(color: Hsla, on_icon: bool) -> AnyElement {
    let d = div().flex_none().size(px(7.)).rounded_full().bg(color);
    if on_icon {
        d.absolute().top(px(6.)).left(px(25.)).into_any_element()
    } else {
        d.into_any_element()
    }
}

/// 卸 Claude Code 集成、清仓库数据(后台,要起子进程)→ 起「退出后删其余部分」的脚本 → 退出。
/// 第一步失败(比如 settings.json 是坏 JSON)就停在原地报错,什么都不删。
pub(super) fn start_uninstall(cx: &mut App) {
    let keep = {
        let u = &mut cx.global_mut::<SettingsPanel>().uninstall;
        u.busy = true;
        u.error = None;
        u.keep_data
    };
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let result = cx.background_executor().spawn(async move { crate::uninstall::run(keep) }).await;
        cx.update(|cx| {
            let result = result.and_then(|n| {
                tracing::info!(repos = n, keep, "uninstall: claude integration and repo data removed");
                crate::uninstall::finish_after_exit(keep, &crate::uninstall::plan())
            });
            match result {
                // 不走 ⌘Q 的「还有 claude 在跑」确认:确认区里已经说过会一起结束
                Ok(()) => cx.quit(),
                Err(e) => {
                    let u = &mut cx.global_mut::<SettingsPanel>().uninstall;
                    u.busy = false;
                    u.error = Some(format!("{e:#}"));
                    cx.refresh_windows();
                }
            }
        });
    })
    .detach();
}

/// 系统授权框 / 系统设置的结果是异步回来的:盯一阵,变了就刷新界面(最多一分钟,去系统设置里改要点时间)。
pub(crate) fn watch_permission(cx: &mut App) {
    let before = crate::notify::permission();
    cx.spawn(async move |cx| {
        for i in 0..120 {
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            // 去系统设置里改的,得重查才知道
            if i % 4 == 3 {
                crate::notify::refresh_permission();
            }
            if crate::notify::permission() != before {
                cx.update(|cx| cx.refresh_windows());
                return;
            }
        }
    })
    .detach();
}

/// 装 / 卸「gtree 命令」(设置里的按钮、⌘⇧P 的两条命令都走这里)。在后台做,完了通知一句、刷新面板。
pub(crate) fn set_cli(install: bool, cx: &mut App) {
    if let Some(p) = cx.try_global::<SettingsPanel>() {
        if p.cli_busy {
            return;
        }
        cx.global_mut::<SettingsPanel>().cli_busy = true;
        cx.refresh_windows();
    }
    cx.spawn(async move |cx| {
        let res = cx
            .background_executor()
            .spawn(async move {
                let env = crate::cli_install::Env::current().ok_or_else(|| std::io::Error::other("HOME"))?;
                let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                let r = if install { crate::cli_install::install(&env, &exe).map(|_| ()) } else { crate::cli_install::uninstall(&env) };
                // 用户自己动过:首次启动的自动安装不再插手(卸了就别装回去)
                crate::cli_install::mark_handled(&env);
                tracing::info!(install, ok = r.is_ok(), "gtree command {}", if install { "install" } else { "uninstall" });
                r
            })
            .await;
        let now = cx.background_executor().spawn(async { crate::cli_install::refresh() }).await;
        cx.update(|cx| {
            if cx.try_global::<SettingsPanel>().is_some() {
                let p = cx.global_mut::<SettingsPanel>();
                p.cli = now;
                p.cli_busy = false;
            }
            let s = &crate::i18n::t().settings;
            let note = match &res {
                Ok(()) => gpui_component::notification::Notification::new().message(if install { s.cli_installed_note } else { s.cli_uninstalled_note }),
                Err(e) => gpui_component::notification::Notification::new()
                    .with_type(gpui_component::notification::NotificationType::Error)
                    .message((s.cli_failed)(&e.to_string())),
            };
            // 推通知要读窗口的 Root:用 AnyWindowHandle,别用 WindowHandle<Root>::update(见 CLAUDE.md)
            if let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) {
                let _ = cx.update_window(w, |_, window, cx| {
                    use gpui_component::WindowExt as _;
                    window.push_notification(note, cx);
                });
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// 首次启动自动装好「gtree 命令」后的一次性提示(`app.rs` 调;引导关掉之后、有窗口时)。
pub(crate) fn notify_cli_auto(m: &crate::cli_install::Method, cx: &mut App) {
    let s = &crate::i18n::t().settings;
    let msg = match m {
        crate::cli_install::Method::Symlink(_) => s.cli_auto_note,
        crate::cli_install::Method::Profile(_) => s.cli_auto_note_profile,
    };
    if cx.try_global::<SettingsPanel>().is_some() {
        cx.global_mut::<SettingsPanel>().cli = Some(m.clone());
    }
    let note = gpui_component::notification::Notification::new().message(msg);
    // 推通知要读窗口的 Root:用 AnyWindowHandle,别用 WindowHandle<Root>::update(见 CLAUDE.md)
    if let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) {
        let _ = cx.update_window(w, |_, window, cx| {
            use gpui_component::WindowExt as _;
            window.push_notification(note, cx);
        });
    }
    cx.refresh_windows();
}
