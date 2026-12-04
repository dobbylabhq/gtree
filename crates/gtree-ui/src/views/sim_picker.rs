//! 右面板模拟器的「切换机型」浮层:点工具条上的「iPhone 16 · iOS 18.4」弹出。
//!
//! 上面是这条 worktree 已有的设备(当前的打勾),下面按 iPhone / iPad 分组列可新建的机型(本机有几个 iOS 版本时,
//! 顶上多一排版本,←→ 切换;只有一个版本就不显示)。选中就切过去:没有就建、没开就开,旧的那台关机保留
//! (`gtree_net::sim_tools::switch_device`,和 agent 用 `sim_open` 带 `device_type` 是同一条路)。
//!
//! 纯键盘可用:↑↓ 选、↩ 切、←→ 换版本、esc / ⌘W 关;关掉时焦点还给根视图。机型有几十个,列表用
//! `uniform_list`,最多露出 [`MAX_VISIBLE`] 行,超出滚动。
//!
//! 最下面一组「需要升级才能用」:暂时用不了的机型(`gtree_sim::models`:缺运行时 / 本机 Xcode 不认识 / 运行时不可用),
//! 灰色、行尾写简短原因,选中(悬停 / ↑↓)时底部说明栏显示完整原因和按钮 ——「下载 iOS 运行时」(后台跑
//! `xcodebuild -downloadPlatform iOS`,显示进度、可取消,完成后刷新机型列表)或「在 App Store 打开 Xcode」;↩ 等于按那个按钮。

use std::path::PathBuf;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::button::ButtonVariants as _;
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gtree_sim::models::{Blocked, Host, RuntimeProblem, Unusable};
use gtree_sim::registry::DeviceRecord;
use gtree_sim::simctl::Runtime;
use std::time::{Duration, Instant};

use super::common::licon;
use super::root::RootView;
use crate::i18n::t;

/// 一行的高度(`uniform_list` 靠等高行定位,分组标题也是这个高)。
const ROW_H: f32 = 28.;
/// 最多同时露出几行,再多就滚动。
const MAX_VISIBLE: usize = 14;
const PANEL_W: f32 = 300.;
/// Mac App Store 里 Xcode 的页面
const XCODE_APP_STORE: &str = "macappstore://apps.apple.com/app/id497799835";
/// 下载进度多久刷新一次
const DOWNLOAD_POLL: Duration = Duration::from_millis(500);
/// 「已下载」的提示留多久
const DOWNLOAD_DONE_SHOWN: Duration = Duration::from_secs(5);

/// 后台下载 iOS 运行时到哪一步了(取消了就是 None)。
pub(crate) enum RuntimeDownload {
    Running(Arc<gtree_sim::download::Download>),
    Failed(String),
    Done(Instant),
}

pub(crate) struct SimPicker {
    /// 打开时的 worktree(选中后切的就是它的设备)
    wd: PathBuf,
    /// 选中的行(`rows` 的下标,只落在能选的行上)
    sel: usize,
    /// 新建机型用哪个系统版本(`catalog` 的下标)
    rt: usize,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

/// 浮层里的一行。
#[derive(Clone)]
enum Row {
    Head(&'static str),
    /// 这条 worktree 已有的设备
    Mine { udid: String, label: String, current: bool },
    /// 可新建的机型(在选中的系统版本上)
    Make { ty_id: String, rt_id: String, label: String, name: String },
    /// 暂时用不了的机型(`unusable` 的下标),行尾是简短原因
    Blocked { ix: usize, name: String, short: String },
    /// 还在读机型 / 读不到
    Note(&'static str),
}

impl Row {
    fn selectable(&self) -> bool {
        matches!(self, Row::Mine { .. } | Row::Make { .. } | Row::Blocked { .. })
    }
}

/// 行尾的简短原因。
pub(crate) fn short_reason(b: &Blocked) -> String {
    let s = &t().sim;
    match b {
        Blocked::NeedRuntime => s.blk_short_runtime.into(),
        Blocked::NeedOldRuntime { max_major } => (s.blk_short_old)(*max_major),
        Blocked::BrokenRuntime { .. } => s.blk_short_broken.into(),
        Blocked::NeedXcode { min_xcode, .. } => (s.blk_short_xcode)(min_xcode.as_deref()),
    }
}

/// 「需要 Xcode 27.1(要求 macOS 26.6)· 本机是 Xcode 16.3 / macOS 15.3」;本机 macOS 已经够就只说 Xcode。
pub(crate) fn xcode_reason(min_xcode: Option<&str>, min_macos: Option<&str>, host: &Host) -> String {
    let s = &t().sim;
    let macos_short = min_macos.filter(|m| !host.macos_ok(m));
    let need = match min_xcode {
        Some(x) => (s.need_xcode_ver)(x, macos_short),
        None => s.need_xcode_newer.into(),
    };
    let mut here = Vec::new();
    if let Some(x) = &host.xcode {
        here.push(format!("Xcode {x}"));
    }
    if let (Some(_), Some(m)) = (macos_short, &host.macos) {
        here.push(format!("macOS {m}"));
    }
    if here.is_empty() {
        need
    } else {
        (s.with_host)(&need, &here.join(" / "))
    }
}

/// 说明栏里的完整原因。
pub(crate) fn full_reason(u: &Unusable, host: &Host) -> String {
    let s = &t().sim;
    match &u.blocked {
        Blocked::NeedRuntime => s.blk_need_runtime.into(),
        Blocked::NeedOldRuntime { max_major } => (s.blk_old_runtime)(*max_major),
        Blocked::BrokenRuntime { runtime, problem } => {
            let why = match problem {
                RuntimeProblem::XcodeMismatch => s.rt_mismatch.to_string(),
                RuntimeProblem::MountFailed => s.rt_mount.to_string(),
                RuntimeProblem::NeedsNewerMacos => s.rt_macos.to_string(),
                RuntimeProblem::Other(e) => (s.rt_other)(e),
            };
            (s.blk_broken)(runtime, &why)
        }
        Blocked::NeedXcode { min_xcode, min_macos } => {
            format!("{}{}{}", xcode_reason(min_xcode.as_deref(), min_macos.as_deref(), host), if crate::i18n::lang() == crate::i18n::Lang::En { ". " } else { "。" }, s.blk_xcode_tail)
        }
    }
}

/// 「1:23」
fn elapsed_label(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

/// 设备的「机型 · 系统」。
fn device_label(r: &DeviceRecord) -> String {
    format!("{} · {}", r.model, r.runtime)
}

/// 按「已有的 + 新建 iPhone + 新建 iPad + 需要升级才能用」排出所有行。已有同款(同机型同系统)的不再列进「新建」。
fn build_rows(mine: &[&DeviceRecord], catalog: Option<&[Runtime]>, rt: usize, unusable: &[Unusable]) -> Vec<Row> {
    let s = &t().sim;
    let mut rows = Vec::new();
    if !mine.is_empty() {
        rows.push(Row::Head(s.picker_mine));
        for (i, r) in mine.iter().enumerate() {
            rows.push(Row::Mine { udid: r.udid.clone(), label: device_label(r), current: i == 0 });
        }
    }
    match catalog {
        None => rows.push(Row::Note(s.picker_loading)),
        Some([]) => rows.push(Row::Note(s.picker_none)),
        Some(c) => {
            let runtime = &c[rt.min(c.len() - 1)];
            for (fam, head) in [("iPhone", s.picker_new_iphone), ("iPad", s.picker_new_ipad)] {
                let types: Vec<_> = runtime
                    .types
                    .iter()
                    .filter(|ty| ty.family == fam)
                    .filter(|ty| !mine.iter().any(|r| r.model == ty.name && r.runtime == runtime.name))
                    .collect();
                if types.is_empty() {
                    continue;
                }
                rows.push(Row::Head(head));
                rows.extend(types.into_iter().map(|ty| Row::Make {
                    ty_id: ty.id.clone(),
                    rt_id: runtime.id.clone(),
                    label: format!("{} · {}", ty.name, runtime.name),
                    name: ty.name.clone(),
                }));
            }
        }
    }
    // 暂时用不了的机型:不跟着系统版本走(它们恰恰是本机没有的)
    if catalog.is_some() && !unusable.is_empty() {
        rows.push(Row::Head(s.picker_blocked));
        rows.extend(unusable.iter().enumerate().map(|(ix, u)| Row::Blocked { ix, name: u.name.clone(), short: short_reason(&u.blocked) }));
    }
    rows
}

/// 从 `from` 起往 `dir` 方向找下一个能选的行(到头绕回)。
fn step(rows: &[Row], from: usize, dir: isize) -> usize {
    let n = rows.len() as isize;
    if n == 0 {
        return 0;
    }
    let mut i = from as isize;
    for _ in 0..n {
        i = (i + dir).rem_euclid(n);
        if rows[i as usize].selectable() {
            return i as usize;
        }
    }
    from
}

fn first_selectable(rows: &[Row]) -> usize {
    rows.iter().position(Row::selectable).unwrap_or(0)
}

impl RootView {
    fn sim_picker_rows(&self) -> Vec<Row> {
        let Some(p) = self.sim.picker.as_ref() else { return Vec::new() };
        let mine = gtree_sim::registry::sorted_for(&self.sim.records, &p.wd);
        build_rows(&mine, self.sim.catalog.as_deref().map(|v| v.as_slice()), p.rt, &self.sim.unusable)
    }

    /// 后台读本机的机型(可用的 + 暂时用不了的)。读完把浮层的选中行落到能选的行上。
    pub(crate) fn load_sim_lineup(&mut self, cx: &mut Context<Self>) {
        if self.sim.catalog_loading {
            return;
        }
        self.sim.catalog = None;
        self.sim.catalog_loading = true;
        cx.spawn(async move |this, cx| {
            let c = cx.background_executor().spawn(async { gtree_sim::models::lineup() }).await;
            let _ = this.update(cx, |v, cx| {
                v.sim.catalog_loading = false;
                match c {
                    Ok(l) => {
                        let cur_rt = v.sim_record(cx).map(|r| r.runtime.clone()).unwrap_or_default();
                        let rt = l.runtimes.iter().position(|r| r.name == cur_rt).unwrap_or(0);
                        v.sim.catalog = Some(Arc::new(l.runtimes));
                        v.sim.unusable = Arc::new(l.unusable);
                        v.sim.host = l.host;
                        if let Some(p) = v.sim.picker.as_mut() {
                            p.rt = rt;
                        }
                        // 读到之前列表里只有已有设备(或一行「正在读取」):没有能选的行时落到第一个能选的
                        let rows = v.sim_picker_rows();
                        if let Some(p) = v.sim.picker.as_mut() {
                            if !rows.get(p.sel).is_some_and(Row::selectable) {
                                p.sel = first_selectable(&rows);
                            }
                        }
                    }
                    // 读不到就当没有可用的系统(浮层显示一行说明);空的不算缓存,下次打开再读
                    Err(e) => {
                        tracing::warn!("simulator: reading device types: {e:#}");
                        v.sim.catalog = Some(Arc::new(Vec::new()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 开始后台下载 iOS 运行时(已经在下就不再开)。每 500ms 刷新进度,完成后重读机型。
    pub(crate) fn sim_start_download(&mut self, cx: &mut Context<Self>) {
        if matches!(self.sim.download, Some(RuntimeDownload::Running(_))) {
            return;
        }
        let dl = match gtree_sim::download::start() {
            Ok(d) => Arc::new(d),
            Err(e) => {
                self.sim.download = Some(RuntimeDownload::Failed(format!("{e:#}")));
                cx.notify();
                return;
            }
        };
        self.sim.download = Some(RuntimeDownload::Running(dl.clone()));
        cx.notify();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(DOWNLOAD_POLL).await;
            let p = dl.progress();
            let still = this
                .update(cx, |v, cx| {
                    // 取消后又开了一个新的:这个循环不再管
                    let mine = matches!(&v.sim.download, Some(RuntimeDownload::Running(d)) if Arc::ptr_eq(d, &dl));
                    if !mine {
                        return false;
                    }
                    match p.done {
                        None => {
                            cx.notify();
                            return true;
                        }
                        Some(Ok(())) => {
                            v.sim.download = Some(RuntimeDownload::Done(Instant::now()));
                            v.load_sim_lineup(cx);
                            // 提示按时收起
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(DOWNLOAD_DONE_SHOWN).await;
                                let _ = this.update(cx, |v, cx| {
                                    if matches!(v.sim.download, Some(RuntimeDownload::Done(t)) if t.elapsed() >= DOWNLOAD_DONE_SHOWN) {
                                        v.sim.download = None;
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                        }
                        Some(Err(_)) if p.cancelled => v.sim.download = None,
                        Some(Err(e)) => v.sim.download = Some(RuntimeDownload::Failed(e)),
                    }
                    cx.notify();
                    false
                })
                .unwrap_or(false);
            if !still {
                break;
            }
        })
        .detach();
    }

    pub(crate) fn sim_cancel_download(&mut self, cx: &mut Context<Self>) {
        match &self.sim.download {
            Some(RuntimeDownload::Running(d)) => d.cancel(),
            Some(_) => self.sim.download = None,
            None => {}
        }
        cx.notify();
    }

    /// 「下载 iOS 运行时」/「在 App Store 打开 Xcode」:用不了的机型选中时按 ↩ 或点按钮。
    fn sim_blocked_action(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(u) = self.sim.unusable.get(ix).cloned() else { return };
        if u.blocked.downloadable() {
            self.sim_start_download(cx);
        } else if u.blocked.needs_xcode() {
            cx.open_url(XCODE_APP_STORE);
        }
    }

    /// 面板里(工具条下面)的下载状态:下载中 / 失败 / 已下载。没有就 None。
    pub(crate) fn render_sim_download_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = &t().sim;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (text, color, btn) = match self.sim.download.as_ref()? {
            RuntimeDownload::Running(d) => ((s.downloading)(d.progress().percent, &elapsed_label(d.elapsed())), muted, Some(s.btn_cancel)),
            RuntimeDownload::Failed(e) => ((s.download_failed)(&super::common::one_line(e)), super::tokens::danger(), None),
            RuntimeDownload::Done(_) => (s.download_done.to_string(), muted, None),
        };
        Some(
            h_flex()
                .flex_none()
                .mx_3()
                .mb_1()
                .gap_1()
                .items_center()
                .text_xs()
                .text_color(color)
                .child(div().flex_1().min_w_0().truncate().child(text))
                .map(|d| match btn {
                    Some(label) => d.child(
                        gpui_component::button::Button::new("sim-dl-cancel")
                            .label(label)
                            .xsmall()
                            .on_click(cx.listener(|this, _, _w, cx| this.sim_cancel_download(cx))),
                    ),
                    None => d.child(super::common::panel_btn("sim-dl-close", "x", Some(s.dismiss_tip), cx).on_click(cx.listener(
                        |this, _, _w, cx| {
                            this.sim.download = None;
                            cx.notify();
                        },
                    ))),
                })
                .into_any_element(),
        )
    }

    /// 点工具条上的机型按钮:打开浮层(第一次在后台读本机的机型)。
    pub(crate) fn open_sim_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wd) = self.active_workdir(cx) else { return };
        if self.sim.opening.is_some() || self.sim.picker.is_some() {
            return;
        }
        // 默认停在「当前」设备的系统版本上
        let cur_rt = self.sim_record(cx).map(|r| r.runtime.clone()).unwrap_or_default();
        let rt = self.sim.catalog.as_ref().and_then(|c| c.iter().position(|r| r.name == cur_rt)).unwrap_or(0);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.sim.open_error = None;
        self.sim.picker = Some(SimPicker { wd, sel: 0, rt, focus, scroll: UniformListScrollHandle::new() });
        let rows = self.sim_picker_rows();
        if let Some(p) = self.sim.picker.as_mut() {
            p.sel = first_selectable(&rows);
        }
        if self.sim.catalog.as_ref().is_none_or(|c| c.is_empty()) && !self.sim.catalog_loading {
            self.load_sim_lineup(cx);
        }
        cx.notify();
    }

    pub(crate) fn close_sim_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sim.picker.take().is_some() {
            // 焦点还给根视图,快捷键才有地方派
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    fn sim_picker_move(&mut self, dir: isize, cx: &mut Context<Self>) {
        let rows = self.sim_picker_rows();
        let Some(p) = self.sim.picker.as_mut() else { return };
        p.sel = step(&rows, p.sel, dir);
        p.scroll.scroll_to_item(p.sel, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// ←→ 换新建机型用的系统版本(只有一个版本时没有这一排)。
    fn sim_picker_runtime(&mut self, dir: isize, cx: &mut Context<Self>) {
        let n = self.sim.catalog.as_ref().map_or(0, |c| c.len());
        if n < 2 {
            return;
        }
        if let Some(p) = self.sim.picker.as_mut() {
            p.rt = (p.rt as isize + dir).rem_euclid(n as isize) as usize;
        }
        self.sim_picker_keep_sel(cx);
    }

    fn sim_picker_set_runtime(&mut self, rt: usize, cx: &mut Context<Self>) {
        if let Some(p) = self.sim.picker.as_mut() {
            p.rt = rt;
        }
        self.sim_picker_keep_sel(cx);
    }

    /// 换了版本后列表变了:选中的行不再能选就落到第一个能选的。
    fn sim_picker_keep_sel(&mut self, cx: &mut Context<Self>) {
        let rows = self.sim_picker_rows();
        if let Some(p) = self.sim.picker.as_mut() {
            if !rows.get(p.sel).is_some_and(Row::selectable) {
                p.sel = first_selectable(&rows);
            }
            p.scroll.scroll_to_item(p.sel, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// 选中一行:切过去。已经是当前那台、画面开着就只关浮层。
    fn sim_picker_confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.sim_picker_rows();
        let Some(wd) = self.sim.picker.as_ref().map(|p| p.wd.clone()) else { return };
        let Some(row) = rows.get(ix).cloned() else { return };
        // 用不了的机型:不关浮层,做说明栏里那个按钮的事(下载运行时 / 打开 App Store)
        if let Row::Blocked { ix, .. } = row {
            self.sim_blocked_action(ix, cx);
            return;
        }
        let live = self.sim.screen.as_ref().is_some_and(|s| s.read(cx).has_frame());
        self.close_sim_picker(window, cx);
        #[cfg(target_os = "macos")]
        {
            use gtree_net::sim_tools::SimWant;
            let (want, label) = match row {
                Row::Mine { current: true, .. } if live => return,
                Row::Mine { udid, label, .. } => (SimWant::Existing(udid), label),
                Row::Make { ty_id, rt_id, label, .. } => (SimWant::Make { device_type: ty_id, runtime: rt_id }, label),
                _ => return,
            };
            self.sim_switch(wd, want, label, cx);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (wd, row, live);
    }

    /// 后台切换设备(没有就建、没开就开,旧的关机保留),期间工具条显示要切到的那台、画面区显示「正在启动」。
    #[cfg(target_os = "macos")]
    fn sim_switch(&mut self, wd: PathBuf, want: gtree_net::sim_tools::SimWant, label: String, cx: &mut Context<Self>) {
        if self.sim.opening.is_some() {
            return;
        }
        tracing::info!(%label, "simulator: switching device");
        self.sim.opening = Some(wd.clone());
        self.sim.switch_label = Some(label);
        self.sim.open_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let w = wd.clone();
            let r = cx
                .background_executor()
                .spawn(async move { gtree_net::sim_tools::switch_device(&w, want).map(|_| ()).map_err(|e| format!("{e:#}")) })
                .await;
            let records = cx.background_executor().spawn(async { gtree_sim::registry::list() }).await;
            let _ = this.update(cx, |v, cx| {
                v.sim.opening = None;
                v.sim.switch_label = None;
                if let Err(e) = r {
                    tracing::warn!("simulator: switching device: {e}");
                    v.sim.open_error = Some((wd, e));
                }
                v.sim.records = records;
                v.sync_sim_screen(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// 工具条左边的机型按钮:「iPhone 16 · iOS 18.4 ⌄」,点开选择浮层。切换中显示要切到的那台,点不动。
    pub(crate) fn render_sim_device_button(&self, record: &DeviceRecord, opening: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.secondary);
        let label = match (&self.sim.switch_label, opening) {
            (Some(l), true) => l.clone(),
            _ => device_label(record),
        };
        let slot = self.sim.device_btn.clone();
        let open = self.sim.picker.is_some();
        h_flex()
            .id("sim-device")
            .relative()
            .max_w_full()
            .flex_initial()
            .min_w_0()
            .h(px(24.))
            .px_1p5()
            .gap_1()
            .items_center()
            .rounded_md()
            .text_xs()
            .text_color(muted)
            .when(open, |d| d.bg(hover))
            .when(!opening, |d| d.cursor_pointer().hover(|s| s.bg(hover)))
            .child(div().flex_initial().min_w_0().truncate().child(label))
            .when(!opening, |d| d.child(licon("chevron-down").size_3().flex_none()))
            .child(canvas(move |b, _, _| slot.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
            .when(!opening, |d| {
                d.tooltip({
                    let tip = t().sim.device_tip;
                    move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| this.open_sim_picker(window, cx)))
            })
            .into_any_element()
    }

    /// 说明栏:完整原因 + 按钮。能下载运行时的,下载中显示进度和「取消」,失败显示原因和重试。
    fn render_sim_blocked_info(&self, ix: usize, u: &Unusable, cx: &mut Context<Self>) -> AnyElement {
        let s = &t().sim;
        let theme = cx.theme();
        let (fg, muted, border) = (theme.foreground, theme.muted_foreground, theme.border);
        let action = |label: &'static str, cx: &mut Context<Self>| {
            gpui_component::button::Button::new("sim-blk-action")
                .label(label)
                .small()
                .primary()
                .on_click(cx.listener(move |this, _, _w, cx| this.sim_blocked_action(ix, cx)))
                .into_any_element()
        };
        let status: Option<AnyElement> = if u.blocked.downloadable() {
            Some(match &self.sim.download {
                Some(RuntimeDownload::Running(d)) => h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child((s.downloading)(d.progress().percent, &elapsed_label(d.elapsed()))))
                    .child(
                        gpui_component::button::Button::new("sim-blk-cancel")
                            .label(s.btn_cancel)
                            .small()
                            .on_click(cx.listener(|this, _, _w, cx| this.sim_cancel_download(cx))),
                    )
                    .into_any_element(),
                Some(RuntimeDownload::Failed(e)) => v_flex()
                    .gap_1()
                    .child(div().text_xs().text_color(super::tokens::danger()).child((s.download_failed)(&super::common::one_line(e))))
                    .child(h_flex().child(action(s.btn_download_rt, cx)))
                    .into_any_element(),
                Some(RuntimeDownload::Done(_)) => div().text_xs().text_color(muted).child(s.download_done).into_any_element(),
                None => h_flex().child(action(s.btn_download_rt, cx)).into_any_element(),
            })
        } else if u.blocked.needs_xcode() {
            Some(h_flex().child(action(s.btn_app_store, cx)).into_any_element())
        } else {
            None
        };
        v_flex()
            .id("sim-blk-info")
            .flex_none()
            .px_2()
            .pt_1p5()
            .pb_1()
            .gap_1p5()
            .border_t_1()
            .border_color(border)
            .child(div().text_sm().text_color(fg).child(u.name.clone()))
            .child(div().text_xs().text_color(muted).child(full_reason(u, &self.sim.host)))
            .children(status)
            .into_any_element()
    }

    pub(crate) fn render_sim_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = self.sim.picker.as_ref() else { return div().into_any_element() };
        let theme = cx.theme();
        let (fg, muted, border, bg, accent, secondary) =
            (theme.foreground, theme.muted_foreground, theme.border, theme.popover, theme.accent, theme.secondary);
        let s = &t().sim;
        let rows: Arc<Vec<Row>> = Arc::new(self.sim_picker_rows());
        let catalog = self.sim.catalog.clone();
        let multi_rt = catalog.as_ref().is_some_and(|c| c.len() > 1);
        let sel = p.sel;
        let list_h = rows.len().clamp(1, MAX_VISIBLE) as f32 * ROW_H;
        let view = cx.entity();

        let list = uniform_list("sim-picker-list", rows.len(), {
            let rows = rows.clone();
            move |range, _window, _cx| {
                range
                    .filter_map(|i| rows.get(i).map(|r| (i, r.clone())))
                    .map(|(i, row)| {
                        let base = h_flex().id(("sim-pick", i)).w_full().h(px(ROW_H)).px_2().gap_2().items_center().rounded_md();
                        match row {
                            Row::Head(h) => base.text_xs().text_color(muted).pt_1().child(h).into_any_element(),
                            Row::Note(n) => base.text_xs().text_color(muted).child(div().min_w_0().truncate().child(n)).into_any_element(),
                            // 暂时用不了:灰色,行尾简短原因;点了 / 悬停只是选中(底部说明栏显示完整原因和按钮)
                            Row::Blocked { name, short, .. } => {
                                let view = view.clone();
                                base.cursor_pointer()
                                    .text_sm()
                                    .text_color(muted)
                                    .when(i == sel, |d| d.bg(accent))
                                    .child(div().w(px(14.)).flex_none())
                                    .child(div().flex_1().min_w_0().truncate().child(name))
                                    .child(div().flex_none().max_w(px(130.)).truncate().text_xs().child(short))
                                    // 鼠标真的移动了才改选中:↑↓ 滚动列表时停着的鼠标下面换了行,不能把选中抢走
                                    .on_mouse_move(super::common::when_pointer_moved({
                                        let view = view.clone();
                                        move |_, _w, cx| {
                                            view.update(cx, |this, cx| {
                                                if let Some(p) = this.sim.picker.as_mut() {
                                                    if p.sel != i {
                                                        p.sel = i;
                                                        cx.notify();
                                                    }
                                                }
                                            });
                                        }
                                    }))
                                    .on_click(move |_, _window, cx| {
                                        view.update(cx, |this, cx| {
                                            if let Some(p) = this.sim.picker.as_mut() {
                                                p.sel = i;
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .into_any_element()
                            }
                            row => {
                                let (text, current) = match &row {
                                    Row::Mine { label, current, .. } => (label.clone(), *current),
                                    Row::Make { name, .. } => (name.clone(), false),
                                    _ => unreachable!(),
                                };
                                let view = view.clone();
                                base.cursor_pointer()
                                    .text_sm()
                                    .text_color(fg)
                                    .when(i == sel, |d| d.bg(accent))
                                    .child(
                                        div()
                                            .w(px(14.))
                                            .flex_none()
                                            .when(current, |d| d.child(licon("check").size_3p5().text_color(fg))),
                                    )
                                    .child(div().flex_1().min_w_0().truncate().child(text))
                                    // 鼠标真的移动了才改选中:↑↓ 滚动列表时停着的鼠标下面换了行,不能把选中抢走
                                    .on_mouse_move(super::common::when_pointer_moved({
                                        let view = view.clone();
                                        move |_, _w, cx| {
                                            view.update(cx, |this, cx| {
                                                if let Some(p) = this.sim.picker.as_mut() {
                                                    if p.sel != i {
                                                        p.sel = i;
                                                        cx.notify();
                                                    }
                                                }
                                            });
                                        }
                                    }))
                                    .on_click(move |_, window, cx| {
                                        view.update(cx, |this, cx| this.sim_picker_confirm(i, window, cx));
                                    })
                                    .into_any_element()
                            }
                        }
                    })
                    .collect::<Vec<_>>()
            }
        })
        .track_scroll(&p.scroll)
        .size_full();

        // 本机有几个 iOS 版本时:顶上一排版本(新的在左),点或 ←→ 切换
        let runtimes = multi_rt.then(|| {
            let c = catalog.clone().unwrap_or_default();
            h_flex()
                .flex_none()
                .flex_wrap()
                .px_1()
                .pb_1()
                .gap_1()
                .border_b_1()
                .border_color(border)
                .children(c.iter().enumerate().map(|(i, r)| {
                    let on = i == p.rt;
                    div()
                        .id(("sim-pick-rt", i))
                        .px_2()
                        .h(px(22.))
                        .flex()
                        .items_center()
                        .rounded_md()
                        .text_xs()
                        .cursor_pointer()
                        .text_color(if on { fg } else { muted })
                        .when(on, |d| d.bg(secondary))
                        .hover(|d| d.bg(secondary))
                        .child(r.name.clone())
                        .on_click(cx.listener(move |this, _, _w, cx| this.sim_picker_set_runtime(i, cx)))
                }))
        });

        // 选中的是暂时用不了的机型:底部说明栏换成完整原因 + 按钮(下载运行时 / 在 App Store 打开 Xcode)
        let blocked = match rows.get(sel) {
            Some(Row::Blocked { ix, .. }) => self.sim.unusable.get(*ix).map(|u| self.render_sim_blocked_info(*ix, u, cx)),
            _ => None,
        };

        let panel = v_flex()
            .id("sim-picker-panel")
            .occlude()
            .w(px(PANEL_W))
            .p_1()
            .gap_0p5()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(bg)
            .shadow_lg()
            .children(runtimes)
            .child(div().relative().w_full().h(px(list_h)).child(list).vertical_scrollbar(&p.scroll))
            .child(match blocked {
                Some(info) => info,
                None => div()
                    .flex_none()
                    .px_2()
                    .pt_1()
                    .pb_0p5()
                    .border_t_1()
                    .border_color(border)
                    .text_xs()
                    .text_color(muted)
                    .child(if multi_rt { s.picker_hint_rt } else { s.picker_hint })
                    .into_any_element(),
            });

        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .track_focus(&p.focus)
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    match ev.keystroke.key.as_str() {
                        "up" => this.sim_picker_move(-1, cx),
                        "down" | "tab" => this.sim_picker_move(1, cx),
                        "left" => this.sim_picker_runtime(-1, cx),
                        "right" => this.sim_picker_runtime(1, cx),
                        "enter" => {
                            if let Some(i) = this.sim.picker.as_ref().map(|p| p.sel) {
                                this.sim_picker_confirm(i, window, cx);
                            }
                        }
                        "escape" => this.close_sim_picker(window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                // 点空白处关掉
                .child(
                    div()
                        .id("sim-picker-scrim")
                        .absolute()
                        .size_full()
                        .on_click(cx.listener(|this, _, window, cx| this.close_sim_picker(window, cx))),
                )
                // 贴着机型按钮的下沿弹出,靠窗口边时收回窗口里
                .child(match self.sim.device_btn.get() {
                    Some(b) => anchored()
                        .position(point(b.left(), b.bottom() + px(4.)))
                        .snap_to_window_with_margin(px(8.))
                        .child(panel)
                        .into_any_element(),
                    None => div().absolute().top(px(80.)).right(px(16.)).child(panel).into_any_element(),
                }),
        )
        .with_priority(1)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{build_rows, first_selectable, step, Row};
    use gtree_sim::registry::DeviceRecord;
    use gtree_sim::simctl::{DeviceType, Runtime};

    fn rt(name: &str, types: &[(&str, &str)]) -> Runtime {
        Runtime {
            id: format!("rt.{name}"),
            name: name.into(),
            version: name.trim_start_matches("iOS ").into(),
            types: types.iter().map(|(n, f)| DeviceType { id: format!("ty.{n}"), name: (*n).into(), family: (*f).into() }).collect(),
        }
    }

    #[test]
    fn 已有的在上_同款不再列进新建_按手机平板分组() {
        let mine = DeviceRecord { udid: "U".into(), model: "iPhone 16".into(), runtime: "iOS 18.4".into(), ..Default::default() };
        let c = vec![rt("iOS 18.4", &[("iPhone 16 Pro", "iPhone"), ("iPhone 16", "iPhone"), ("iPad Air", "iPad")])];
        let rows = build_rows(&[&mine], Some(&c), 0, &[]);
        let kinds: Vec<String> = rows
            .iter()
            .map(|r| match r {
                Row::Head(_) => "head".into(),
                Row::Mine { label, current, .. } => format!("mine {label} {current}"),
                Row::Make { name, .. } => format!("make {name}"),
                Row::Note(_) => "note".into(),
                Row::Blocked { name, short, .. } => format!("blocked {name} {short}"),
            })
            .collect();
        assert_eq!(kinds, ["head", "mine iPhone 16 · iOS 18.4 true", "head", "make iPhone 16 Pro", "head", "make iPad Air"]);
        assert_eq!(first_selectable(&rows), 1);
        // ↓ 跳过分组标题,到底绕回
        assert_eq!(step(&rows, 1, 1), 3);
        assert_eq!(step(&rows, 3, 1), 5);
        assert_eq!(step(&rows, 5, 1), 1);
        assert_eq!(step(&rows, 1, -1), 5);
    }

    #[test]
    fn 用不了的机型在最下面一组_能选中() {
        use gtree_sim::models::{Blocked, Unusable};
        let c = vec![rt("iOS 18.4", &[("iPhone 16", "iPhone")])];
        let un = vec![
            Unusable { name: "iPhone Duo".into(), family: "iPhone".into(), id: None, blocked: Blocked::NeedXcode { min_xcode: Some("27.1".into()), min_macos: Some("26.6".into()) } },
            Unusable { name: "iPhone 16e".into(), family: "iPhone".into(), id: Some("x".into()), blocked: Blocked::NeedRuntime },
        ];
        let rows = build_rows(&[], Some(&c), 0, &un);
        let s = &crate::i18n::t().sim;
        assert!(matches!(&rows[2], Row::Head(h) if *h == s.picker_blocked));
        assert!(matches!(&rows[3], Row::Blocked { ix: 0, name, short } if name == "iPhone Duo" && *short == (s.blk_short_xcode)(Some("27.1"))));
        assert!(matches!(&rows[4], Row::Blocked { ix: 1, short, .. } if short == s.blk_short_runtime));
        assert_eq!(step(&rows, 1, 1), 3);
        // 还没读到机型时不列(读到之前不知道缺什么)
        assert!(build_rows(&[], None, 0, &un).iter().all(|r| !matches!(r, Row::Blocked { .. })));
    }

    #[test]
    fn 升级xcode的原因按本机版本拼() {
        use gtree_sim::models::Host;
        let s = &crate::i18n::t().sim;
        let old = Host { xcode: Some("16.3".into()), macos: Some("15.3.1".into()) };
        assert_eq!(super::xcode_reason(Some("27.1"), Some("26.6"), &old), (s.with_host)(&(s.need_xcode_ver)("27.1", Some("26.6")), "Xcode 16.3 / macOS 15.3.1"));
        // macOS 已经够:只说 Xcode
        let new_os = Host { xcode: Some("26.2".into()), macos: Some("26.6".into()) };
        assert_eq!(super::xcode_reason(Some("27.1"), Some("26.6"), &new_os), (s.with_host)(&(s.need_xcode_ver)("27.1", None), "Xcode 26.2"));
        assert_eq!(super::xcode_reason(None, None, &Host::default()), s.need_xcode_newer);
        assert_eq!(super::elapsed_label(std::time::Duration::from_secs(83)), "1:23");
    }

    #[test]
    fn 中文原因的标点() {
        let zh = &crate::i18n::sim::ZH;
        assert_eq!((zh.with_host)(&(zh.need_xcode_ver)("27", Some("26")), "Xcode 16.3 / macOS 15.3"), "需要 Xcode 27(要求 macOS 26)· 本机是 Xcode 16.3 / macOS 15.3");
        assert_eq!((zh.with_host)(&(zh.need_xcode_ver)("27", None), "Xcode 16.3"), "需要 Xcode 27 · 本机是 Xcode 16.3");
    }

    #[test]
    fn 还没读到机型时只有已有的和一行说明() {
        let rows = build_rows(&[], None, 0, &[]);
        assert!(matches!(rows.as_slice(), [Row::Note(_)]));
        assert_eq!(step(&rows, 0, 1), 0);
    }
}
