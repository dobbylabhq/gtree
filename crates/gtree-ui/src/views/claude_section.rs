//! 设置面板里的「Claude Code 集成」分组 + 工作台上「还没装 / 需要更新」的提示条。
//!
//! 状态是全局一份([`ClaudeState`]):启动时后台读一次(只读几个小文件),打开设置面板、
//! 做完任何操作后再读;MCP 要起 `claude mcp get`(慢,还会试连),只在打开设置面板时后台查。
//! 安装 / 卸载 / 换位置 / 开关 hook 都放后台(含 claude 子进程),完成后 toast + 刷新状态。
//! 具体怎么装、怎么认「自己的条目」见 `crate::claude_integration`。
use gpui::prelude::*;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::notification::{Notification, NotificationType};
use gpui_component::switch::Switch;
use gpui_component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable, WindowExt};

use super::common::licon;
use crate::claude_integration::{self as ci, Health, McpStatus, Report, Status};
use crate::codex_integration as cxi;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Busy {
    Install,
    Uninstall,
    Move,
    Toggle(&'static str),
}

#[derive(Default)]
pub(crate) struct ClaudeState {
    /// None = 还没读到
    status: Option<Status>,
    /// None = 正在查 / 还没查
    mcp: Option<McpStatus>,
    busy: Option<Busy>,
    confirm_uninstall: bool,
    /// 提示条点过 ×:本次运行不再出现
    hint_dismissed: bool,
}
impl Global for ClaudeState {}

/// 连上 Claude Code(= 按记录的选项安装 hook + MCP)。后台跑,完了 toast。
///
/// **只装 Claude Code**。Codex / Antigravity 等只在用户点设置里它们自己那一行时才装 —— 以前这里会把「检测到但没装全」
/// 的 agent 一起装上,用户在 agy 里手动删掉的 hook 就这样被装了回来(而那条 hook 正让 agy 改不了文件)。
/// 已经装着时按记录重装,用户在 settings.json 里手动删掉的条目不加回来(见 `InstallOpts::from_record`)。
pub(crate) fn connect(cx: &mut App) {
    run(Busy::Install, |env| ci::install(env, &ci::InstallOpts::from_record(env, true)), cx);
}

// ───────────────────────── Codex & 通用多 Agent 集成 ─────────────────────────

/// 这台机器上有 Codex(启动时后台读的状态;还没读到算没有)。
pub(crate) fn codex_detected(cx: &App) -> bool {
    cx.try_global::<CodexState>().and_then(|s| s.status.as_ref()).is_some_and(|s| s.detected)
        || cx
            .try_global::<ProviderIntegrations>()
            .and_then(|s| s.statuses.get("codex"))
            .is_some_and(|s| s.detected)
}

/// 某个非默认 agent 是否已在设置里连上 / 开启(只有用户开启的才出现在 `+` 菜单 / ⌘T / 开始页下拉里)。
pub(crate) fn is_provider_enabled(id: &str, cx: &App) -> bool {
    if id == "codex" && cx.try_global::<CodexState>().and_then(|s| s.status.as_ref()).is_some_and(|s| s.installed) {
        return true;
    }
    cx.try_global::<ProviderIntegrations>()
        .and_then(|s| s.statuses.get(id))
        .is_some_and(|s| s.installed)
}

#[derive(Default)]
pub(crate) struct CodexState {
    status: Option<cxi::Status>,
    #[allow(dead_code)]
    busy: bool,
}
impl Global for CodexState {}

#[derive(Default)]
struct ProviderIntegrations {
    statuses: std::collections::HashMap<&'static str, crate::agent_providers::IntegrationStatus>,
    busy: std::collections::HashSet<&'static str>,
}
impl Global for ProviderIntegrations {}

fn refresh_codex(cx: &mut App) {
    let Some(env) = ci::Env::current() else { return };
    cx.default_global::<CodexState>();
    cx.default_global::<ProviderIntegrations>();
    let env_all = env.clone();
    cx.spawn(async move |cx| {
        let (codex_st, all_st) = cx
            .background_executor()
            .spawn(async move {
                let c = cxi::status(&env);
                let mut map = std::collections::HashMap::new();
                for p in crate::agent_providers::init_registry().all() {
                    if p.id() == "claude" {
                        continue;
                    }
                    if let Some(integ) = p.integration() {
                        map.insert(p.id(), integ.status(&env_all));
                    }
                }
                (c, map)
            })
            .await;
        cx.update(|cx| {
            cx.global_mut::<CodexState>().status = Some(codex_st);
            cx.global_mut::<ProviderIntegrations>().statuses = all_st;
            cx.refresh_windows();
        });
    })
    .detach();
}

/// 装(`install = true`)/ 卸指定 provider 的集成(hook + MCP),后台跑,完了 toast + 刷新。
fn run_provider(id: &'static str, install: bool, cx: &mut App) {
    let Some(env) = ci::Env::current() else { return };
    let Some(provider) = crate::agent_providers::init_registry().get(id) else { return };
    let Some(integration) = provider.integration() else { return };
    let name = provider.name();
    let st = cx.default_global::<ProviderIntegrations>();
    if st.busy.contains(id) {
        return;
    }
    st.busy.insert(id);
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let res: Result<Option<String>, String> = cx
            .background_executor()
            .spawn(async move {
                if install {
                    integration.install(&env, true)
                } else {
                    integration.uninstall(&env, true).map(|()| None)
                }
            })
            .await;
        cx.update(|cx| {
            cx.global_mut::<ProviderIntegrations>().busy.remove(id);
            let t = &crate::i18n::t().claude;
            let n = match res {
                Err(e) => Notification::new().with_type(NotificationType::Error).message((t.agent_failed)(name, &e)).autohide(false),
                Ok(Some(manual)) if install => {
                    Notification::new().with_type(NotificationType::Warning).message((t.agent_mcp_manual)(name, &manual)).autohide(false)
                }
                Ok(_) => Notification::new()
                    .with_type(NotificationType::Success)
                    .message(if install { (t.agent_installed)(name) } else { (t.agent_uninstalled)(name) }),
            };
            if let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) {
                let _ = w.update(cx, |_, window, cx| window.push_notification(n, cx));
            }
            refresh_codex(cx);
            crate::agent_providers::refresh_detected(cx);
        });
    })
    .detach();
}

/// 未安装该 Agent 时点「下载安装」:关掉设置面板,在当前 worktree 开内嵌终端运行官方安装命令(过程透明可见)。
fn launch_install_cli(name: &'static str, cmd: &'static str, window: &mut Window, cx: &mut App) {
    super::settings::close(cx);
    let Some(root) = crate::app::root_view(cx) else {
        return;
    };
    let cwd = root
        .read(cx)
        .workspace
        .read(cx)
        .active_worktree_info()
        .map(|w| w.path.clone())
        .or_else(|| std::env::var_os("HOME").map(std::path::PathBuf::from))
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    root.update(cx, |this, cx| {
        this.spawn_install_terminal(&cwd, name, cmd, window, cx);
    });
}

#[allow(dead_code)]
fn run_codex(install: bool, cx: &mut App) {
    run_provider("codex", install, cx);
}

/// 「连上 Claude Code」按钮:提示条、各视图的空状态、引导、设置里都用这一个,
/// 原地连上、不跳设置。需要修复时文字换成「修复」(做的是同一件事)。
pub(crate) fn connect_button(id: &'static str, cx: &App) -> Button {
    let t = &crate::i18n::t().claude;
    let st = cx.try_global::<ClaudeState>();
    let repair = st.and_then(|s| s.status.as_ref()).is_some_and(|s| s.health() == Health::NeedsUpdate);
    let busy = st.and_then(|s| s.busy);
    Button::new(id)
        .small()
        .primary()
        .icon(licon("plug"))
        .label(if repair { t.btn_update } else { t.btn_install })
        .loading(matches!(busy, Some(Busy::Install)))
        .disabled(busy.is_some())
        .on_click(|_, _, cx| connect(cx))
}

/// 已连上 Claude Code(读到的状态里装着)。还没读到算没连上。
pub(crate) fn connected(cx: &App) -> bool {
    cx.try_global::<ClaudeState>().and_then(|s| s.status.as_ref()).is_some_and(|s| s.installed)
}

/// 后台重读文件状态(快)。`with_mcp` 时再查一次 MCP(慢)。
pub(crate) fn refresh(with_mcp: bool, cx: &mut App) {
    crate::agent_providers::refresh_detected(cx);
    let Some(env) = ci::Env::current() else { return };
    refresh_codex(cx);
    cx.default_global::<ClaudeState>();
    if with_mcp {
        cx.global_mut::<ClaudeState>().mcp = None;
    }
    let exe = env.launcher_cmd();
    cx.spawn(async move |cx| {
        let st = cx.background_executor().spawn(async move { ci::status(&env) }).await;
        cx.update(|cx| {
            cx.global_mut::<ClaudeState>().status = Some(st);
            cx.refresh_windows();
        });
        if with_mcp {
            let m = cx.background_executor().spawn(async move { ci::mcp_status(&exe) }).await;
            cx.update(|cx| {
                cx.global_mut::<ClaudeState>().mcp = Some(m);
                cx.refresh_windows();
            });
        }
    })
    .detach();
}

/// 后台跑一个操作;完成后 toast(成功 / 失败)并刷新状态。
fn run(busy: Busy, op: impl FnOnce(&ci::Env) -> Report + Send + 'static, cx: &mut App) {
    let Some(env) = ci::Env::current() else { return };
    let st = cx.default_global::<ClaudeState>();
    if st.busy.is_some() {
        return;
    }
    st.busy = Some(busy);
    st.confirm_uninstall = false;
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let rep = cx.background_executor().spawn(async move { op(&env) }).await;
        cx.update(|cx| {
            cx.global_mut::<ClaudeState>().busy = None;
            toast_for(busy, &rep, cx);
            // 装 / 卸会动 MCP,顺带重查;开关 hook 不动它
            refresh(!matches!(busy, Busy::Toggle(_)), cx);
        });
    })
    .detach();
}

fn toast_for(busy: Busy, rep: &Report, cx: &mut App) {
    let t = &crate::i18n::t().claude;
    let n = if let Some(f) = &rep.failure {
        Notification::new()
            .with_type(NotificationType::Error)
            .title(t.toast_failed)
            .message(ci::describe_failure(f))
            .autohide(false)
    } else {
        let title = match busy {
            Busy::Install => t.toast_installed,
            Busy::Uninstall => t.toast_uninstalled,
            Busy::Move => t.toast_moved,
            // 开关成功不打扰
            Busy::Toggle(_) => return,
        };
        // MCP 没注册上要说出来(找不到 claude 命令时附手动执行的命令)
        let mcp_warn: Vec<String> = rep
            .steps
            .iter()
            .filter(|s| matches!(s, ci::Step::Mcp(ci::McpOutcome::NoClaude { .. } | ci::McpOutcome::Failed(_))))
            .map(ci::describe_step)
            .collect();
        let mut msg = if busy == Busy::Uninstall { String::new() } else { t.toast_restart.to_string() };
        for w in &mcp_warn {
            if !msg.is_empty() {
                msg.push('\n');
            }
            msg.push_str(w);
        }
        Notification::new()
            .with_type(if mcp_warn.is_empty() { NotificationType::Success } else { NotificationType::Warning })
            .title(title)
            .message(msg)
    };
    // 这里是后台任务完成后的回调,不在动作分发里,可以直接 update 窗口
    if let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) {
        let _ = w.update(cx, |_, window, cx| window.push_notification(n, cx));
    }
}

/// 系统文件夹选择器 → 换安装位置。
fn choose_location(cx: &mut App) {
    let rx = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(crate::i18n::t().claude.choose_location.into()),
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = rx.await else { return };
        let Some(dir) = paths.into_iter().next() else { return };
        cx.update(|cx| run(Busy::Move, move |env| ci::change_dir(env, &dir), cx));
    })
    .detach();
}

// ───────────────────────── 工作台提示条 ─────────────────────────

/// 提示要不要出现,出现的话是哪种(图标、颜色、文字)。没装 / 需要更新时才有;关了本次运行不再出现。
fn hint_kind(cx: &App) -> Option<(&'static str, Hsla, &'static str)> {
    let st = cx.try_global::<ClaudeState>()?;
    if st.hint_dismissed {
        return None;
    }
    let health = st.status.as_ref()?.health();
    let t = &crate::i18n::t().claude;
    match health {
        Health::Installed => None,
        Health::NeedsUpdate => Some(("circle-alert", super::tokens::warn(), t.hint_needs_update)),
        // 没连上不算「有风险」,不上色,用主题的灰
        _ => Some(("plug", cx.theme().muted_foreground, t.hint_not_installed)),
    }
}

fn hint_close(cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let (fg, muted) = (theme.foreground, theme.muted_foreground);
    div()
        .id("claude-hint-close")
        .flex_none()
        .p_0p5()
        .rounded_sm()
        .cursor_pointer()
        .text_color(muted)
        .hover(move |s| s.text_color(fg))
        .child(licon("x").size_4())
        .on_click(|_, _, cx| {
            cx.default_global::<ClaudeState>().hint_dismissed = true;
            cx.refresh_windows();
        })
}

fn hint_settings_btn() -> Button {
    Button::new("claude-hint-open")
        .small()
        .ghost()
        .label(crate::i18n::t().claude.hint_open_settings)
        .on_click(|_, _, cx| super::settings::open_at(super::settings::Section::Agent, cx))
}

/// 开始页上的版本:一张和状况卡同样式的圆角卡片。栏只有 560 宽,文字和按钮挤一行的话文字被压成窄窄一列,
/// 所以文字占满一行、按钮另起一行(位置固定,不随文字长短飘)。
pub(crate) fn render_hint_card(cx: &App) -> Option<AnyElement> {
    let (icon, color, text) = hint_kind(cx)?;
    let theme = cx.theme();
    let (fg, border) = (theme.foreground, theme.border);
    Some(
        v_flex()
            .id("claude-hint")
            .w_full()
            .p_3()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_start()
                    .child(licon(icon).size_4().flex_none().mt_0p5().text_color(color))
                    .child(div().flex_1().min_w_0().text_sm().text_color(fg).child(text))
                    .child(hint_close(cx)),
            )
            .child(
                h_flex()
                    .pl_6()
                    .gap_2()
                    .child(connect_button("claude-hint-connect", cx))
                    .child(hint_settings_btn()),
            )
            .into_any_element(),
    )
}

/// 待处理页顶上的整宽提示条。
pub(crate) fn render_hint(cx: &App) -> Option<AnyElement> {
    let (icon, color, text) = hint_kind(cx)?;
    let theme = cx.theme();
    let (fg, border) = (theme.foreground, theme.border);
    Some(
        h_flex()
            .id("claude-hint")
            .w_full()
            .px_4()
            .py_2()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(licon(icon).size_4().flex_none().text_color(color))
            .child(div().flex_1().min_w_0().text_sm().text_color(fg).child(text))
            .child(connect_button("claude-hint-connect", cx))
            .child(hint_settings_btn())
            .child(hint_close(cx))
            .into_any_element(),
    )
}

// ───────────────────────── 设置面板「Agent」页 ─────────────────────────

/// Claude Code 需要修复(设置左栏「Agent」挂红点)。
pub(crate) fn needs_fix(cx: &App) -> bool {
    cx.try_global::<ClaudeState>().and_then(|s| s.status.as_ref()).is_some_and(|s| s.health() == Health::NeedsUpdate)
}

/// 已经连上过(装着 / 需要修复):「高级」才有东西可看。
pub(crate) fn has_advanced(cx: &App) -> bool {
    cx.try_global::<ClaudeState>().and_then(|s| s.status.as_ref()).is_some_and(|s| s.health() != Health::NotInstalled)
}

/// 「连接」卡片里 Claude Code 那一行:名字、状态(图标 + 文字,不只靠颜色)、一句为什么,右边是按钮。
/// 正常状态用灰色勾(绿色只给 git);需要修复是红的(需要你)。
pub(crate) fn claude_row(cx: &App) -> AnyElement {
    let t = &crate::i18n::t().claude;
    let theme = cx.theme();
    let (fg, muted) = (theme.popover_foreground, theme.muted_foreground);
    let (danger, warn) = (super::tokens::danger(), super::tokens::warn());
    let empty = ClaudeState::default();
    let st = cx.try_global::<ClaudeState>().unwrap_or(&empty);
    let busy = st.busy;
    let any_busy = busy.is_some();

    let status_line = |icon: &'static str, color: Hsla, label: &'static str| {
        h_flex().gap_1p5().items_center().text_xs().text_color(color).child(licon(icon).size_3p5().flex_none()).child(label)
    };
    let claude_color = super::common::agent_brand_color(Some("claude"), fg);
    let Some(status) = st.status.as_ref() else {
        return row_shell("agent-claude", claude_color, "Claude Code", status_line("loader-circle", muted, t.mcp_checking), None, fg);
    };
    let health = status.health();
    let (icon, color, label) = match health {
        Health::Installed => ("circle-check", muted, t.status_installed),
        Health::NeedsUpdate => ("circle-alert", danger, t.status_needs_update),
        Health::NotInstalled => ("circle-minus", muted, t.status_not_installed),
    };
    let primary_btn = Button::new("claude-install")
        .small()
        .primary()
        .label(if health == Health::NeedsUpdate { t.btn_update } else { t.btn_install })
        .loading(matches!(busy, Some(Busy::Install)))
        .disabled(any_busy)
        .on_click(|_, _, cx| run(Busy::Install, |env| ci::install(env, &ci::InstallOpts::from_record(env, true)), cx));
    let controls = if st.confirm_uninstall {
        h_flex()
            .gap_2()
            .child(Button::new("claude-uninstall-cancel").small().label(crate::i18n::t().common.cancel).on_click(|_, _, cx| {
                cx.global_mut::<ClaudeState>().confirm_uninstall = false;
                cx.refresh_windows();
            }))
            .child(
                Button::new("claude-uninstall-ok")
                    .small()
                    .danger()
                    .label(t.btn_confirm_uninstall)
                    .on_click(|_, _, cx| run(Busy::Uninstall, |env| ci::uninstall(env, true), cx)),
            )
    } else {
        h_flex()
            .gap_2()
            .when(status.installed && health == Health::Installed, |d| {
                d.child(
                    Button::new("claude-uninstall")
                        .small()
                        .ghost()
                        .label(t.btn_uninstall)
                        .loading(matches!(busy, Some(Busy::Uninstall)))
                        .disabled(any_busy)
                        .on_click(|_, _, cx| {
                            cx.global_mut::<ClaudeState>().confirm_uninstall = true;
                            cx.refresh_windows();
                        }),
                )
            })
            // 已连上时不放「重新连接」:没坏就不用点,放着只会让人犹豫要不要点
            .when(health != Health::Installed, |d| d.child(primary_btn))
    };
    let note = st.confirm_uninstall.then(|| div().text_xs().text_color(warn).child(t.uninstall_confirm).into_any_element());
    let body = v_flex().gap_1().child(status_line(icon, color, label)).child(div().text_xs().text_color(muted).child(t.why)).children(note);
    row_shell("agent-claude", claude_color, "Claude Code", body, Some(controls.into_any_element()), fg)
}

/// 一行的骨架:左边品牌 logo + 名字 + 下面的内容,右边控件。
fn row_shell(logo: &'static str, logo_color: Hsla, title: &str, body: impl IntoElement, control: Option<AnyElement>, fg: Hsla) -> AnyElement {
    h_flex()
        .gap_4()
        .items_start()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .child(licon(logo).size_4().flex_none().text_color(logo_color))
                        .child(div().text_sm().text_color(fg).child(title.to_string())),
                )
                .child(body),
        )
        .children(control.map(|c| div().flex_none().child(c)))
        .into_any_element()
}

/// 「连接」卡片里除 Claude Code 外的所有已注册 Agent 行(Codex / Antigravity / 未来新增):
/// - 本机已检测到(或已安装集成):显示「已连上 / 未连上 / 需要重新连接」+「连上 / 重新连接 / 断开」;
/// - 本机未安装且提供了安装指引:显示「本机未安装」+「下载安装」(在内嵌终端里透明运行官方安装命令)+ 文档链接。
pub(crate) fn provider_rows(cx: &App) -> Vec<(&'static str, AnyElement)> {
    let t = &crate::i18n::t().claude;
    let theme = cx.theme();
    let (fg, muted) = (theme.popover_foreground, theme.muted_foreground);
    let warn = super::tokens::warn();
    let empty = ProviderIntegrations::default();
    let state = cx.try_global::<ProviderIntegrations>().unwrap_or(&empty);

    let mut out = Vec::new();
    for provider in crate::agent_providers::init_registry().all() {
        let id = provider.id();
        if id == "claude" {
            continue;
        }
        let name = provider.name();
        let busy = state.busy.contains(id);
        let st = state.statuses.get(id);

        if let Some(status) = st.filter(|s| s.detected || s.installed) {
            let (icon, color, label) = if let Some(e) = &status.bad_file {
                ("circle-alert", warn, (t.codex_bad_file)(e))
            } else if status.complete {
                ("circle-check", muted, t.codex_on.to_string())
            } else if status.installed {
                ("circle-alert", warn, t.codex_needs_update.to_string())
            } else {
                ("circle-minus", muted, t.codex_off.to_string())
            };
            let btn = if status.complete {
                Button::new(SharedString::from(format!("agent-uninstall-{id}")))
                    .small()
                    .ghost()
                    .label(t.codex_disconnect)
                    .loading(busy)
                    .disabled(busy)
                    .on_click(move |_, _, cx| run_provider(id, false, cx))
            } else {
                Button::new(SharedString::from(format!("agent-install-{id}")))
                    .small()
                    .primary()
                    .label(if status.installed { t.codex_repair.to_string() } else { (t.agent_connect)(name) })
                    .loading(busy)
                    .disabled(busy || status.bad_file.is_some())
                    .on_click(move |_, _, cx| run_provider(id, true, cx))
            };
            let body = v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .text_xs()
                        .text_color(color)
                        .child(licon(icon).size_3p5().flex_none())
                        .child(div().min_w_0().child(label)),
                )
                .child(div().text_xs().text_color(muted).child((t.agent_desc)(name)))
                .when(id == "codex" && !status.complete, |d| d.child(div().text_xs().text_color(muted).child(t.codex_trust_note)));
            let logo_color = super::common::agent_brand_color(Some(id), fg);
            out.push((id, row_shell(provider.icon(), logo_color, name, body, Some(btn.into_any_element()), fg)));
        } else if let Some(guide) = provider.install_guide() {
            let controls = h_flex()
                .gap_1p5()
                .child(
                    Button::new(SharedString::from(format!("agent-docs-{id}")))
                        .small()
                        .ghost()
                        .icon(licon("external-link"))
                        .tooltip(t.agent_docs)
                        .on_click(move |_, _, cx| cx.open_url(guide.docs_url)),
                )
                .child(
                    Button::new(SharedString::from(format!("agent-download-{id}")))
                        .small()
                        .icon(licon("cloud-download"))
                        .label(t.agent_install_cli)
                        .on_click(move |_, window, cx| launch_install_cli(name, guide.shell_cmd, window, cx)),
                );
            let body = v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .text_xs()
                        .text_color(muted)
                        .child(licon("circle-minus").size_3p5().flex_none())
                        .child(t.agent_not_installed),
                )
                .child(div().text_xs().text_color(muted).child((t.agent_desc)(name)));
            let logo_color = super::common::agent_brand_color(Some(id), fg);
            out.push((id, row_shell(provider.icon(), logo_color, name, body, Some(controls.into_any_element()), fg)));
        }
    }
    out
}

#[allow(dead_code)]
pub(crate) fn codex_row(cx: &App) -> Option<AnyElement> {
    provider_rows(cx).into_iter().find(|(id, _)| *id == "codex").map(|(_, el)| el)
}

/// 「高级」里的内容:哪里不对(需要修复时)、会改动什么、安装位置、hook、MCP。没连上时 None。
pub(crate) fn advanced_body(cx: &App) -> Option<AnyElement> {
    let t = &crate::i18n::t().claude;
    let nav = &crate::i18n::t().settings_nav;
    let theme = cx.theme();
    let (fg, muted, border) = (theme.popover_foreground, theme.muted_foreground, theme.border);
    let mono = theme.mono_font_family.clone();
    let warn = super::tokens::warn();
    let st = cx.try_global::<ClaudeState>()?;
    let status = st.status.as_ref()?;
    let health = status.health();
    if health == Health::NotInstalled {
        return None;
    }
    let busy = st.busy;
    let any_busy = busy.is_some();
    let bullet = |s: String| div().text_xs().text_color(muted).child(format!("· {s}"));

    // ── 具体哪里不对 ──
    let problems = (health == Health::NeedsUpdate).then(|| {
        v_flex().gap_0p5().child(div().text_sm().text_color(fg).child(nav.what_wrong)).children(status.problems.iter().map(|p| {
            let mut line = ci::describe_problem(p).to_string();
            // 旧位置是哪儿也说出来
            if *p == ci::Problem::StaleLocation {
                let dirs: Vec<String> = status.stale_dirs.iter().map(|d| tilde(&d.to_string_lossy())).collect();
                line.push_str(&format!(" ({})", dirs.join(", ")));
            }
            bullet(line)
        }))
    });

    // ── 会改动什么 ──
    let details = v_flex()
        .gap_0p5()
        .child(bullet((t.details_scripts)(&status.dir.to_string_lossy())))
        .child(bullet((t.details_settings)(&status.settings_path.to_string_lossy())))
        .child(bullet(t.details_mcp.to_string()))
        .child(bullet((t.details_exe)(&status.exe)))
        .when_some(status.backup.as_ref(), |d, b| d.child(bullet((t.details_backup)(&b.to_string_lossy()))))
        .when(status.legacy_prompt, |d| d.child(bullet(t.details_legacy.to_string())));

    // ── 安装位置 ──
    let dir = status.dir.clone();
    let dir_exists = dir.is_dir();
    let location = v_flex()
        .gap_1()
        .child(div().text_sm().text_color(fg).child(t.location))
        .child(div().text_xs().text_color(muted).child(t.location_desc))
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .bg(theme.muted)
                        .child(licon("folder").size_3p5().flex_none().text_color(muted))
                        .child(div().flex_1().min_w_0().truncate().text_xs().font_family(mono.clone()).text_color(fg).child(tilde(&dir.to_string_lossy())))
                        .when(status.is_default_dir, |d| d.child(div().flex_none().text_xs().text_color(muted).child(t.location_default))),
                )
                .child(
                    Button::new("claude-change-dir")
                        .small()
                        .label(t.btn_change_location)
                        .loading(matches!(busy, Some(Busy::Move)))
                        .disabled(any_busy)
                        .on_click(|_, _, cx| choose_location(cx)),
                )
                .child(
                    Button::new("claude-reveal-dir")
                        .small()
                        .ghost()
                        .icon(licon("folder-open"))
                        .tooltip(t.btn_reveal)
                        .disabled(!dir_exists)
                        .on_click(move |_, _, cx| cx.reveal_path(&dir)),
                ),
        );

    // ── hook 列表 ──
    let hooks = v_flex()
        .gap_1()
        .child(div().text_sm().text_color(fg).child(t.hooks_title))
        .child(div().text_xs().text_color(muted).child(t.hooks_desc))
        .child(v_flex().mt_1().rounded_md().border_1().border_color(border).children(status.hooks.iter().enumerate().map(|(i, h)| {
            let id = h.spec.id;
            let (desc, off_warn) = t.hook(id);
            let event = if h.spec.script == ci::Script::Context { format!("{} · context", h.spec.event) } else { h.spec.event.to_string() };
            let matcher = if h.spec.matcher.is_empty() { t.matcher_all.to_string() } else { h.spec.matcher.to_string() };
            let on = h.enabled;
            // 开着却没生效(条目被删 / 脚本缺失 / 指向别的 gtree):行内标出来,悬停看 command
            let inactive = status.installed && on && !(h.present && h.script_exists && h.exe_matches);
            let tip = match &h.script_exe {
                Some(x) => format!("{}\n→ {x}", h.command),
                None => h.command.clone(),
            };
            h_flex()
                .flex_none()
                .px_3()
                .py_2()
                .gap_3()
                .items_start()
                .when(i > 0, |d| d.border_t_1().border_color(border))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("claude-hook-cmd-{id}")))
                                        .flex_none()
                                        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                                        .text_xs()
                                        .font_family(mono.clone())
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if on { fg } else { muted })
                                        .child(event),
                                )
                                .child(div().min_w_0().truncate().px_1().rounded_sm().bg(theme.muted).text_xs().font_family(mono.clone()).text_color(muted).child(matcher)),
                        )
                        .child(div().text_xs().text_color(muted).child(desc))
                        .when(inactive, |d| {
                            d.child(h_flex().gap_1().items_center().text_xs().text_color(warn).child(licon("circle-alert").size_3().flex_none()).child(t.hook_not_active))
                        })
                        .when(!on, |d| {
                            d.child(
                                h_flex()
                                    .gap_1()
                                    .items_start()
                                    .text_xs()
                                    .text_color(warn)
                                    .child(licon("triangle-alert").size_3().flex_none().mt_0p5())
                                    .child(div().flex_1().min_w_0().child(off_warn)),
                            )
                        }),
                )
                .child(
                    div().flex_none().pt_0p5().child(
                        Switch::new(SharedString::from(format!("claude-hook-{id}"))).checked(on).disabled(any_busy).on_click(move |v: &bool, _, cx| {
                            let v = *v;
                            run(Busy::Toggle(id), move |env| ci::set_hook_enabled(env, id, v), cx)
                        }),
                    ),
                )
        })));

    // ── MCP ──(正常是灰色勾)
    let (mcp_icon, mcp_color, mcp_text) = match &st.mcp {
        None => ("loader-circle", muted, t.mcp_checking),
        Some(McpStatus::Registered { exe_matches: true }) => ("circle-check", muted, t.mcp_registered),
        Some(McpStatus::Registered { exe_matches: false }) => ("circle-alert", warn, t.mcp_other_exe),
        Some(McpStatus::NotRegistered) => ("circle-minus", muted, t.mcp_not_registered),
        Some(McpStatus::NoClaude) => ("circle-alert", warn, t.mcp_no_claude),
    };
    let mcp = h_flex()
        .gap_4()
        .items_start()
        .child(v_flex().flex_1().min_w_0().gap_0p5().child(div().text_sm().text_color(fg).child(t.mcp)).child(div().text_xs().text_color(muted).child(t.mcp_desc)))
        .child(
            h_flex()
                .flex_none()
                .max_w(px(200.))
                .gap_1()
                .pt_0p5()
                .items_center()
                .text_xs()
                .text_color(mcp_color)
                .child(licon(mcp_icon).size_3p5().flex_none())
                .child(div().min_w_0().truncate().child(mcp_text)),
        );

    Some(v_flex().gap_4().children(problems).child(details).child(location).child(hooks).child(mcp).into_any_element())
}

/// 家目录换成 `~`,路径短一点
fn tilde(p: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && p.starts_with(&h) => format!("~{}", &p[h.len()..]),
        _ => p.to_string(),
    }
}
