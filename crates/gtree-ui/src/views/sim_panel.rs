//! 右面板「模拟器」标签:这条 worktree 的 iOS 模拟器。
//!
//! 设备由 agent 调 MCP 的 `sim_open` / `sim_launch` 打开(或用户点「打开 iPhone 模拟器」),登记在
//! `~/.gtree/sim/`(见 `gtree_sim::registry`)。有开着的设备 / 面板开着时每 700ms 读一次登记表,
//! 空闲时只在登记目录变了时读(见 [`sim_poll_plan`]):
//! - agent 请求「给用户看」(`show_at` 变新)且来自当前选中的 worktree → 右面板切到这个标签(用户 5 秒内亲手切过标签就不抢);
//! - 标签显示着 → 持有这台设备的 [`SimScreen`](实时画面);不显示就扔掉,读帧的任务随之停止。

use super::root::{RightTab, RootView};
use super::sim_screen::SimScreen;
use crate::i18n::t;
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gtree_sim::registry::DeviceRecord;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// 登记表多久读一次。
const POLL: Duration = Duration::from_millis(700);
/// agent 的动作在状态条上留多久(侧栏那条线第二行的深青动作也用它)。
pub(crate) const ACTION_SHOWN_MS: i64 = 3000;
/// 设备开没开机多久查一次(登记表里没有,要跑一次 simctl);只在有登记设备时查。
const BOOT_POLL: Duration = Duration::from_secs(5);
/// 空闲时(一台都没开、模拟器面板也没在看)多久看一眼登记目录:只 stat,变了才读。
const IDLE_POLL: Duration = Duration::from_secs(2);
/// 空闲时多久查一次开机状态。
const IDLE_BOOT_POLL: Duration = Duration::from_secs(60);

/// 这一拍的节奏:(拍子, 开机状态多久查一次, 每拍都读登记表吗)。
///
/// 有开着的设备、或者用户正看着模拟器面板:照常 0.7 秒一拍、5 秒查一次开机(状态条上 agent 的动作要跟得上)。
/// 都没有:2 秒看一眼登记目录(变了才读)、60 秒才查一次开机 —— 登记过几台关着的设备时,以前每 5 秒一次
/// `xcrun simctl list` + 每 0.7 秒读一遍登记,常驻约 1% CPU。登记一变(agent 开设备、请求给你看)照样马上查。
pub(crate) fn sim_poll_plan(any_booted: bool, showing: bool) -> (Duration, Duration, bool) {
    if any_booted || showing {
        (POLL, BOOT_POLL, true)
    } else {
        (IDLE_POLL, IDLE_BOOT_POLL, false)
    }
}

/// 登记目录的签名:各文件的名字、修改时间、大小(只 stat,不读内容)。
fn registry_sig() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Ok(rd) = std::fs::read_dir(gtree_sim::registry::dir()) {
        let mut v: Vec<(std::ffi::OsString, Option<std::time::SystemTime>, u64)> = rd
            .flatten()
            .map(|e| {
                let m = e.metadata().ok();
                (e.file_name(), m.as_ref().and_then(|m| m.modified().ok()), m.map(|m| m.len()).unwrap_or(0))
            })
            .collect();
        v.sort();
        v.hash(&mut h);
    }
    h.finish()
}

/// 侧栏一条线第二行跟在分支名后面的「模拟器」那一段;这条线没有开着的设备时没有。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SimBadge {
    /// 「iPhone 16」/「iPhone 16 +1」
    pub label: String,
    /// 开着的全部机型(悬停说明用)
    pub models: String,
    /// Agent 3 秒内做过的动作(压成一行、截短);有它时这一段是深青、显示动作
    pub acting: Option<String>,
}

/// 每条线(按登记的工作目录;同时按规范化后的路径登一份)开着的设备 → 第二行显示什么。
pub(crate) fn line_badges(records: &[DeviceRecord], booted: &HashSet<String>, now: i64) -> HashMap<PathBuf, SimBadge> {
    let mut dirs: Vec<&PathBuf> = Vec::new();
    for r in records {
        if !dirs.contains(&&r.workdir) {
            dirs.push(&r.workdir);
        }
    }
    let mut out = HashMap::new();
    for wd in dirs {
        // 当前的在前(同 `registry::sorted_for`),只看开着的
        let mut on: Vec<&DeviceRecord> =
            records.iter().filter(|r| &r.workdir == wd && booted.contains(&r.udid.to_ascii_lowercase())).collect();
        if on.is_empty() {
            continue;
        }
        on.sort_by_key(|r| std::cmp::Reverse((r.selected_at, r.last_used, r.created_at)));
        let model = |r: &DeviceRecord| if r.model.is_empty() { r.name.clone() } else { r.model.clone() };
        let acting = on
            .iter()
            .filter(|r| !r.last_action.is_empty() && r.last_action != "shutdown" && now - r.last_used < ACTION_SHOWN_MS)
            .max_by_key(|r| r.last_used)
            .map(|r| super::overview::clip(&r.last_action, 24));
        let badge = SimBadge {
            label: (t().sidebar.sim_model)(&model(on[0]), on.len() - 1),
            models: on.iter().map(|r| model(r)).collect::<Vec<_>>().join(", "),
            acting,
        };
        if let Ok(c) = wd.canonicalize() {
            out.insert(c, badge.clone());
        }
        out.insert(wd.clone(), badge);
    }
    out
}

#[derive(Default)]
pub(crate) struct SimState {
    /// 本机能不能用(装了 Xcode 的 macOS);启动时查一次
    pub supported: bool,
    pub records: Vec<DeviceRecord>,
    /// 每台设备处理过的「给用户看」请求
    seen_show: HashMap<String, i64>,
    pub screen: Option<Entity<SimScreen>>,
    /// 正在打开(用户点了按钮)的 worktree
    pub opening: Option<PathBuf>,
    pub open_error: Option<(PathBuf, String)>,
    /// worktree 是不是 iOS 项目(有 .xcodeproj / .xcworkspace / Package.swift):是的话没设备也显示这个标签
    ios_project: HashMap<PathBuf, bool>,
    /// 用户最近一次亲手切右面板标签的时间(这之后 5 秒内 agent 不抢)
    pub manual_tab_at: Option<Instant>,
    /// 机型选择浮层(点工具条上的「iPhone 16 · iOS 18.4」),见 `sim_picker`
    pub picker: Option<super::sim_picker::SimPicker>,
    /// 本机可选的机型 / 系统;第一次打开浮层时在后台读,之后复用
    pub catalog: Option<std::sync::Arc<Vec<gtree_sim::simctl::Runtime>>>,
    pub catalog_loading: bool,
    /// 暂时用不了的机型(缺运行时 / 本机 Xcode 不认识 / 运行时不可用)和本机版本;和 `catalog` 一起读
    pub unusable: std::sync::Arc<Vec<gtree_sim::models::Unusable>>,
    pub host: gtree_sim::models::Host,
    /// 后台下载 iOS 运行时(选择浮层里点「下载 iOS 运行时」),见 `sim_picker`
    pub download: Option<super::sim_picker::RuntimeDownload>,
    /// 正在切换到的设备(「iPad Pro 13-inch (M4) · iOS 18.4」),切换期间工具条显示它
    pub switch_label: Option<String>,
    /// 工具条上机型按钮的位置(浮层贴着它的下沿弹出)
    pub device_btn: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// 拖进来的 .app 装到哪一步了(见 `sim_drop`)
    pub drop: Option<super::sim_drop::DropInstall>,
    /// 开着的 gtree 设备(小写 UDID);每 [`BOOT_POLL`] 查一次,登记有变(新设备、打开、关机)时提前查
    booted: HashSet<String>,
    /// 下一拍立刻重查开机状态(用户点了关机)
    boot_rescan: bool,
    /// 侧栏每条线第二行的模拟器那一段(见 [`line_badges`]);只在它变了时重画
    pub badges: HashMap<PathBuf, SimBadge>,
    /// 3 秒内动过的设备:右面板状态条和侧栏只在这个集合变了(动作出现 / 到点收起)时重画
    acting: HashSet<String>,
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

fn looks_like_ios_project(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    rd.flatten().any(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        n.ends_with(".xcodeproj") || n.ends_with(".xcworkspace") || n == "Package.swift"
    })
}

impl RootView {
    /// 启动时调:查本机能不能用模拟器,能用就开始轮询登记表。
    pub(crate) fn start_sim_watch(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let supported = cx.background_executor().spawn(async { gtree_sim::supported() }).await;
            if !supported {
                return;
            }
            if this.update(cx, |v, _| v.sim.supported = true).is_err() {
                return;
            }
            // 开机状态:低频查;登记里「哪几台、打开 / 选中 / 关机」变了就提前查。节奏见 `sim_poll_plan`
            let mut boot_at: Option<Instant> = None;
            let mut boot_sig: Vec<(String, i64, i64, bool)> = Vec::new();
            let mut reg_sig: Option<u64> = None;
            let mut records: Vec<DeviceRecord> = Vec::new();
            loop {
                let Ok((forced, any_booted, showing)) =
                    this.update(cx, |v, cx| (std::mem::take(&mut v.sim.boot_rescan), !v.sim.booted.is_empty(), v.sim_showing(cx)))
                else {
                    return;
                };
                let (tick, boot_poll, every_tick) = sim_poll_plan(any_booted, showing);
                // 登记表:忙的时候每拍读;空闲时登记目录签名变了才读
                let (sig_now, fresh) = cx
                    .background_executor()
                    .spawn(async move {
                        let sig = registry_sig();
                        let read = every_tick || forced || reg_sig != Some(sig);
                        (sig, read.then(gtree_sim::registry::list))
                    })
                    .await;
                reg_sig = Some(sig_now);
                if let Some(r) = fresh {
                    records = r;
                }
                let sig: Vec<(String, i64, i64, bool)> =
                    records.iter().map(|r| (r.udid.clone(), r.show_at, r.selected_at, r.last_action == "shutdown")).collect();
                let due = forced || sig != boot_sig || boot_at.is_none_or(|t| t.elapsed() >= boot_poll);
                let booted = if records.is_empty() {
                    Some(HashSet::new())
                } else if due {
                    boot_at = Some(Instant::now());
                    boot_sig = sig;
                    cx.background_executor()
                        .spawn(async {
                            gtree_sim::simctl::devices().ok().map(|ds| {
                                ds.into_iter()
                                    .filter(|d| d.booted() || d.state == "Booting")
                                    .map(|d| d.udid.to_ascii_lowercase())
                                    .collect::<HashSet<_>>()
                            })
                        })
                        .await
                } else {
                    None
                };
                let recs = records.clone();
                if this.update(cx, |v, cx| v.on_sim_scanned(recs, booted, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(tick).await;
            }
        })
        .detach();
    }

    pub(crate) fn active_workdir(&self, cx: &App) -> Option<PathBuf> {
        self.workspace.read(cx).active_worktree_info().map(|w| w.path.clone())
    }

    /// 当前 worktree 的「当前」设备(一个 worktree 可以有多台,见 `gtree_sim::registry`)。
    pub(crate) fn sim_record(&self, cx: &App) -> Option<&DeviceRecord> {
        let wd = self.active_workdir(cx)?;
        gtree_sim::registry::current_of(&self.sim.records, &wd)
    }

    /// 右面板要不要有「模拟器」标签:本机能用,并且这条 worktree 有设备、或者是 iOS 项目。
    pub(crate) fn sim_tab_applies(&self, cx: &App) -> bool {
        if !self.sim.supported {
            return false;
        }
        let Some(wd) = self.active_workdir(cx) else { return false };
        self.sim_record(cx).is_some() || self.sim.ios_project.get(&wd).copied().unwrap_or(false)
    }

    /// 右面板现在显示的是不是模拟器。
    pub(crate) fn sim_showing(&self, cx: &App) -> bool {
        self.right_tab == RightTab::Sim && self.files_panel.open && self.files_panel_applies() && self.sim_tab_applies(cx)
    }

    fn on_sim_scanned(&mut self, records: Vec<DeviceRecord>, booted: Option<HashSet<String>>, cx: &mut Context<Self>) {
        let wd = self.active_workdir(cx);
        if let Some(wd) = &wd {
            if !self.sim.ios_project.contains_key(wd) {
                let v = looks_like_ios_project(wd);
                self.sim.ios_project.insert(wd.clone(), v);
            }
        }
        // agent 请求给用户看:只认第一次见到之后变新的(启动时已有的旧请求不算)
        let mut show_here = false;
        for r in &records {
            let first_sight = !self.sim.seen_show.contains_key(&r.udid);
            let seen = self.sim.seen_show.entry(r.udid.clone()).or_insert(r.show_at);
            if !first_sight && r.show_at > *seen {
                *seen = r.show_at;
                if wd.as_ref().is_some_and(|w| same_dir(&r.workdir, w)) {
                    show_here = true;
                }
            }
        }
        // 只在看得见的东西变了时重画(这里每 700ms 一拍,别每拍都把整窗标脏):登记内容、
        // 3 秒内动过的设备(状态条到点收起)、侧栏每条线的模拟器那一段
        let now = gtree_sim::registry::now();
        let acting: HashSet<String> = records
            .iter()
            .filter(|r| !r.last_action.is_empty() && now - r.last_used < ACTION_SHOWN_MS)
            .map(|r| r.udid.clone())
            .collect();
        if let Some(b) = booted {
            self.sim.booted = b;
        }
        let badges = line_badges(&records, &self.sim.booted, now);
        let changed = records != self.sim.records || acting != self.sim.acting || badges != self.sim.badges;
        self.sim.acting = acting;
        self.sim.badges = badges;
        self.sim.records = records;
        let recently_manual = self.sim.manual_tab_at.is_some_and(|t| t.elapsed() < Duration::from_secs(5));
        if show_here {
            tracing::debug!(applies = self.files_panel_applies(), recently_manual, "simulator: agent asked to show it");
        }
        if show_here && self.files_panel_applies() && !(recently_manual && self.files_panel.open) {
            self.show_right_tab(RightTab::Sim, cx);
        }
        self.sync_sim_screen(cx);
        if changed {
            cx.notify();
        }
    }

    /// 让实时画面跟着「显示哪台、显不显示」走。
    pub(crate) fn sync_sim_screen(&mut self, cx: &mut Context<Self>) {
        let want = if self.sim_showing(cx) { self.sim_record(cx).map(|r| r.udid.clone()) } else { None };
        let have = self.sim.screen.as_ref().map(|s| s.read(cx).udid.clone());
        if want == have {
            return;
        }
        if let Some(old) = self.sim.screen.take() {
            let had_focus = old.update(cx, |s, cx| {
                s.release(cx);
                s.focused
            });
            // 键盘焦点在画面上时画面没了(切 worktree / 标签):焦点还给根视图,不然快捷键无处可派。
            // 推迟到这一轮之后,别在更新窗口的途中再去动它
            if had_focus {
                let root = self.focus_handle.clone();
                if let Some(win) = cx.active_window() {
                    cx.defer(move |cx| {
                        let _ = cx.update_window(win, |_, window, cx| window.focus(&root, cx));
                    });
                }
            }
        }
        if let Some(udid) = want {
            let root = self.focus_handle.clone();
            self.sim.screen = Some(cx.new(|cx| SimScreen::new(udid, root, cx)));
        }
        cx.notify();
    }

    /// 用户点「打开 iPhone 模拟器」/「重新打开」:后台建 / 开设备,开好后登记表会请求显示。
    fn sim_open_clicked(&mut self, cx: &mut Context<Self>) {
        let Some(wd) = self.active_workdir(cx) else { return };
        if self.sim.opening.is_some() {
            return;
        }
        self.sim.opening = Some(wd.clone());
        self.sim.open_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let w = wd.clone();
            let r = cx
                .background_executor()
                .spawn(async move {
                    #[cfg(target_os = "macos")]
                    {
                        gtree_net::sim_tools::open_device(&w).map(|_| ()).map_err(|e| format!("{e:#}"))
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        let _ = w;
                        Err::<(), String>("unsupported".into())
                    }
                })
                .await;
            let records = cx.background_executor().spawn(async { gtree_sim::registry::list() }).await;
            let _ = this.update(cx, |v, cx| {
                v.sim.opening = None;
                if let Err(e) = r {
                    v.sim.open_error = Some((wd, e));
                }
                v.sim.records = records;
                v.sync_sim_screen(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn sim_shutdown_clicked(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.sim_record(cx).cloned() else { return };
        // 关完立刻重查开机状态(侧栏那条线的模拟器那一段随之消失),不等下一次低频查
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move {
                    let _ = gtree_sim::simctl::shutdown(&r.udid);
                })
                .await;
            let _ = this.update(cx, |v, _| v.sim.boot_rescan = true);
        })
        .detach();
    }

    fn sim_home_clicked(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.sim_record(cx).cloned() else { return };
        cx.background_executor()
            .spawn(async move {
                #[cfg(target_os = "macos")]
                if let Err(e) = gtree_sim::hid::button(&r.udid, gtree_sim::hid::Button::Home) {
                    tracing::warn!("simulator home: {e:#}");
                }
                #[cfg(not(target_os = "macos"))]
                let _ = r;
            })
            .detach();
    }

    /// 标签内容。
    pub(crate) fn render_sim_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = &t().sim;
        let theme = cx.theme();
        let (muted, fg) = (theme.muted_foreground, theme.foreground);
        let wd = self.active_workdir(cx);
        let opening = self.sim.opening.is_some() && self.sim.opening == wd;
        let error = self.sim.open_error.as_ref().filter(|(w, _)| Some(w) == wd.as_ref()).map(|(_, e)| e.clone());
        let record = self.sim_record(cx).cloned();
        let screen = self.sim.screen.clone().filter(|sc| record.as_ref().is_some_and(|r| sc.read(cx).udid == r.udid));
        let live = screen.as_ref().is_some_and(|sc| sc.read(cx).has_frame());

        // 居中的一块说明 + 一个按钮(空状态 / 启动中 / 已关闭 / 出错),按钮下可再有一行灰字
        let notice_foot = |title: String, body: Option<String>, button: Option<(&'static str, bool)>, foot: Option<&'static str>, cx: &mut Context<Self>| {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .px_6()
                .child(super::common::licon("smartphone").size_8().text_color(muted))
                .child(div().text_sm().text_color(fg).text_center().child(title))
                .when_some(body, |d, b| d.child(div().text_xs().text_color(muted).text_center().child(b)))
                .when_some(button, |d, (label, primary)| {
                    d.child(
                        div().pt_2().child(
                            Button::new("sim-open")
                                .label(label)
                                .small()
                                .when(primary, |b| b.primary())
                                .on_click(cx.listener(|this, _, _w, cx| this.sim_open_clicked(cx))),
                        ),
                    )
                })
                .when_some(foot, |d, f| d.child(div().pt_1().text_xs().text_color(muted).text_center().child(f)))
                .into_any_element()
        };
        let notice = |title: String, body: Option<String>, button: Option<(&'static str, bool)>, cx: &mut Context<Self>| {
            notice_foot(title, body, button, None, cx)
        };

        let Some(record) = record else {
            if opening {
                return notice(s.booting.into(), None, None, cx);
            }
            if let Some(e) = error {
                return notice((s.failed)(&e), None, Some((s.reopen, true)), cx);
            }
            return v_flex()
                .size_full()
                .child(notice_foot(s.empty_title.into(), Some(s.empty_body.into()), Some((s.open, true)), Some(s.own_device), cx))
                .into_any_element();
        };

        // 顶部一行:机型 · 系统,右边 主屏幕 / 关机
        let toolbar = h_flex()
            .flex_none()
            .h(px(32.))
            .px_3()
            .gap_1()
            .items_center()
            // 机型按钮:点开选择浮层换机型 / 系统(切换中显示要切到的那台,点不动)
            .child(h_flex().flex_1().min_w_0().child(self.render_sim_device_button(&record, opening, cx)))
            .when(live && !opening, |d| {
                d.child(
                    super::common::panel_btn("sim-home", "house", Some(s.home_tip), cx)
                        .on_click(cx.listener(|this, _, _w, cx| this.sim_home_clicked(cx))),
                )
                .child(
                    super::common::panel_btn("sim-shutdown", "power", Some(s.shutdown_tip), cx)
                        .on_click(cx.listener(|this, _, _w, cx| this.sim_shutdown_clicked(cx))),
                )
            });

        // agent 刚做过的动作(3 秒内):一条深青浅底的状态
        let now = gtree_sim::registry::now();
        let acting = (!record.last_action.is_empty() && now - record.last_used < ACTION_SHOWN_MS).then(|| record.last_action.clone());
        // 叠在画面上方,不占位置:出现 / 收起时手机画面不跟着上下跳
        let status = acting.map(|a| {
            let ai = super::tokens::ai();
            h_flex()
                .absolute()
                .top_0()
                .left_3()
                .right_3()
                .px_2()
                .h(px(24.))
                .gap_1p5()
                .items_center()
                .rounded_md()
                .bg(super::tokens::tint(ai))
                .text_xs()
                .text_color(ai)
                .child(div().size(px(6.)).rounded_full().bg(ai))
                .child(div().min_w_0().truncate().child((s.agent_acting)(&a)))
        });
        // 换机型失败(旧的那台还开着):红色一条叠在画面上,点一下收起
        let status = match error.clone() {
            Some(e) if live => {
                let red = super::tokens::danger();
                Some(
                    h_flex()
                        .id("sim-switch-error")
                        .absolute()
                        .top_0()
                        .left_3()
                        .right_3()
                        .px_2()
                        .h(px(24.))
                        .items_center()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(super::tokens::tint(red))
                        .text_xs()
                        .text_color(red)
                        .child(div().min_w_0().truncate().child((s.failed)(&super::common::one_line(&e))))
                        .on_click(cx.listener(|this, _, _w, cx| {
                            this.sim.open_error = None;
                            cx.notify();
                        }))
                        .into_any_element(),
                )
            }
            _ => status.map(|d| d.into_any_element()),
        };

        let body = match (&screen, live) {
            // 正在打开 / 切换机型:旧那台的画面别留着,免得以为没切过去
            _ if opening => notice(s.booting.into(), None, None, cx),
            _ if error.is_some() && !live => notice((s.failed)(error.as_deref().unwrap_or_default()), None, Some((s.reopen, true)), cx),
            // 画面上能拖 .app 进来装(sim_drop.rs)。
            // 画面放在「relative 占位 + absolute 内缩」里:直接把 size_full 的画面放进带 padding 的块,
            // 它的 100% 按含 padding 的整块算,整台手机往右下多出一截、右边被面板裁掉(用户报过「画面和机身错位」)
            (Some(sc), true) => self
                .sim_drop_zone(
                    div()
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .overflow_hidden()
                        .child(div().absolute().top_8().left_4().right_4().bottom_2().child(sc.clone()))
                        .children(status),
                    &record.udid,
                    cx,
                )
                .into_any_element(),
            (Some(sc), false) if sc.read(cx).error.is_none() => notice(s.booting.into(), None, None, cx),
            _ => notice(s.closed.into(), None, Some((s.reopen, true)), cx),
        };
        // 早期建在 Xcode 默认设备组的那台换成了新设备:提一句旧的还在 Xcode 里,点 × 收起(清掉登记里的标记)
        let replaced = (!record.replaced.is_empty()).then(|| {
            let udid = record.udid.clone();
            h_flex()
                .flex_none()
                .mx_3()
                .mb_1()
                .gap_1()
                .items_start()
                .text_xs()
                .text_color(muted)
                .child(div().flex_1().min_w_0().child((s.replaced_note)(&record.replaced)))
                .child(super::common::panel_btn("sim-replaced-close", "x", Some(s.dismiss_tip), cx).on_click(cx.listener(
                    move |this, _, _w, cx| {
                        // 一个小文件,同步写:异步的话下一次轮询可能先读到旧的,提示又闪回来
                        gtree_sim::registry::clear_replaced(&udid);
                        if let Some(r) = this.sim.records.iter_mut().find(|r| r.udid == udid) {
                            r.replaced.clear();
                        }
                        cx.notify();
                    },
                )))
        });
        // 后台下载 iOS 运行时的进度(选择浮层里点的「下载 iOS 运行时」):关了浮层也看得到、能取消
        let download = self.render_sim_download_row(cx);
        v_flex().size_full().child(toolbar).children(replaced).children(download).child(body).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{line_badges, sim_poll_plan, ACTION_SHOWN_MS, BOOT_POLL, IDLE_BOOT_POLL, POLL};
    use gtree_sim::registry::DeviceRecord;
    use std::collections::HashSet;
    use std::path::PathBuf;

    #[test]
    fn poll_slows_down_only_when_nothing_is_on() {
        // 有开着的设备 / 面板开着:照常
        assert_eq!(sim_poll_plan(true, false), (POLL, BOOT_POLL, true));
        assert_eq!(sim_poll_plan(false, true), (POLL, BOOT_POLL, true));
        // 一台都没开、面板也没看:降频,登记表变了才读
        let (tick, boot, every) = sim_poll_plan(false, false);
        assert!(tick > POLL && boot >= IDLE_BOOT_POLL && !every);
    }

    fn rec(udid: &str, wd: &str, model: &str, selected_at: i64, last_used: i64, action: &str) -> DeviceRecord {
        DeviceRecord {
            udid: udid.into(),
            workdir: PathBuf::from(wd),
            model: model.into(),
            selected_at,
            last_used,
            last_action: action.into(),
            ..Default::default()
        }
    }

    #[test]
    fn badges_only_for_booted_lines_and_actions_expire() {
        let now = 100_000;
        let records = vec![
            rec("AAA", "/nope/a", "iPhone 16", 2, now - 500, "tap"),
            rec("BBB", "/nope/a", "iPad Air", 1, now - 10_000, ""),
            rec("CCC", "/nope/b", "iPhone 15", 1, now - ACTION_SHOWN_MS - 1, "old"),
            rec("DDD", "/nope/c", "iPhone 16", 1, now, "x"),
        ];
        let booted: HashSet<String> = ["aaa", "bbb", "ccc"].into_iter().map(String::from).collect();
        let b = line_badges(&records, &booted, now);
        let a = &b[&PathBuf::from("/nope/a")];
        assert_eq!(a.label, (crate::i18n::t().sidebar.sim_model)("iPhone 16", 1));
        assert_eq!(a.models, "iPhone 16, iPad Air");
        assert_eq!(a.acting.as_deref(), Some("tap"));
        // 动作过了 3 秒:回到机型
        let bb = &b[&PathBuf::from("/nope/b")];
        assert_eq!(bb.acting, None);
        assert_eq!(bb.label, "iPhone 15");
        // 关着的设备那条线没有
        assert!(!b.contains_key(&PathBuf::from("/nope/c")));
    }
}
