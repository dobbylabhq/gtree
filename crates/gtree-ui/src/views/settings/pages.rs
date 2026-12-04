//! 设置面板右侧各分类页的内容。
//!
//! 每页是一串 [`Block`]:滚动区的直接子元素就是这些块,块的下标 = `ScrollHandle` 认的下标 ——
//! 搜索跳转靠它把某一项滚进视野、短暂高亮。卡片(圆角边框里的一组行)按行拆成块,
//! 每行自己画上 / 下边框和圆角,拼起来是一张卡片。
use gpui::prelude::*;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::switch::Switch;
use gpui_component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};

use super::{Item, Section, SettingsPanel, UninstallUi};
use crate::views::common::licon;

/// 滚动区里的一块。`items`:这一块里有哪些能搜到的设置项(跳转时滚到它、高亮它)。
pub(crate) struct Block {
    pub items: Vec<Item>,
    pub el: AnyElement,
}

impl Block {
    fn plain(el: impl IntoElement) -> Self {
        Self { items: vec![], el: el.into_any_element() }
    }
}

/// 卡片里的一行。`pad = false` 的行自己管内边距(「高级」那种整行可点的)。
pub(crate) struct Row {
    items: Vec<Item>,
    el: AnyElement,
    pad: bool,
}

fn r(item: Item, el: impl IntoElement) -> Row {
    Row { items: vec![item], el: el.into_any_element(), pad: true }
}

/// 队友页要的数据:由 RootView 从各个打开的项目里取(设置面板是全局的,读不到 RootView)。
pub(crate) struct TeamRow {
    pub ws: Entity<crate::state::workspace::WorkspaceState>,
    pub root: std::path::PathBuf,
    pub name: String,
    pub enabled: bool,
    pub others: Vec<String>,
    pub error: Option<gtree_net::team::ShareError>,
}

const CARD_R: f32 = 9.;

/// 一组行拼成一张卡片。`danger`:危险操作那张,边框带一点红。
fn card(rows: Vec<Row>, danger: bool, cx: &App) -> Vec<Block> {
    let theme = cx.theme();
    let border = if danger { crate::views::tokens::danger().opacity(0.45) } else { theme.border };
    let sep = theme.border;
    let bg = theme.popover;
    let n = rows.len();
    rows.into_iter()
        .enumerate()
        .map(|(i, row)| {
            let (first, last) = (i == 0, i + 1 == n);
            let el = div()
                .w_full()
                .bg(bg)
                .border_l_1()
                .border_r_1()
                .border_color(border)
                .when(first, |d| d.border_t_1().rounded_tl(px(CARD_R)).rounded_tr(px(CARD_R)))
                // 行之间的分隔线画成不占位置的细条(颜色和边框不一样时也不会错位)
                .when(!first, |d| d.relative().child(div().absolute().top_0().left_0().right_0().h(px(1.)).bg(sep)))
                .when(last, |d| d.border_b_1().rounded_bl(px(CARD_R)).rounded_br(px(CARD_R)))
                .when(row.pad, |d| d.px(px(14.)).py_3())
                .child(row.el);
            Block { items: row.items, el: el.into_any_element() }
        })
        .collect()
}

fn group_header(text: impl Into<SharedString>, color: Hsla, first: bool) -> Block {
    Block::plain(div().when(!first, |d| d.pt_5()).pb_1p5().pl_0p5().text_xs().text_color(color).child(text.into()))
}

fn page_sub(text: &'static str, muted: Hsla) -> Option<Block> {
    (!text.is_empty()).then(|| Block::plain(div().pb_4().text_xs().text_color(muted).child(text)))
}

/// 一行设置:左边标题 + 说明,右边控件。
pub(super) fn row(title: &str, desc: String, control: AnyElement, fg: Hsla, muted: Hsla) -> AnyElement {
    h_flex()
        .gap_4()
        .items_start()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().text_color(fg).child(title.to_string()))
                .when(!desc.is_empty(), |d| d.child(div().text_xs().text_color(muted).child(desc))),
        )
        .child(div().flex_none().pt_0p5().child(control))
        .into_any_element()
}

/// 某一页的全部块。
pub(crate) fn page(section: Section, team: &[TeamRow], cx: &App) -> Vec<Block> {
    let theme = cx.theme();
    let (fg, muted) = (theme.popover_foreground, theme.muted_foreground);
    let nav = &crate::i18n::t().settings_nav;
    let mut out: Vec<Block> = page_sub(nav.cat_subs[section as usize], muted).into_iter().collect();
    match section {
        Section::General => out.extend(general(fg, muted, cx)),
        Section::Agent => out.extend(agent(fg, muted, cx)),
        Section::Remote => out.extend(remote(fg, muted, cx)),
        Section::Plugins => out.extend(plugins(fg, muted, cx)),
        Section::Team => out.extend(team_page(team, fg, muted, cx)),
        Section::Privacy => out.extend(privacy(fg, muted, cx)),
        Section::About => out.extend(about(fg, muted, cx)),
    }
    out
}

// ───────────────────────── 通用 ─────────────────────────

fn general(fg: Hsla, muted: Hsla, cx: &App) -> Vec<Block> {
    let s = &crate::i18n::t().settings;
    let panel = cx.global::<SettingsPanel>();
    let language = row(s.language, s.language_desc.to_string(), language_switcher(cx).into_any_element(), fg, muted);
    let notify = notify_row(fg, muted, cx);
    // 「gtree 命令」:系统终端里也能 `gtree <路径>`(见 cli_install.rs)
    let cli = {
        use crate::cli_install::Method;
        let desc = match &panel.cli {
            Some(Method::Symlink(p)) => format!("{}\n{}", s.cli_desc, (s.cli_on_link)(&p.to_string_lossy())),
            Some(Method::Profile(p)) => format!("{}\n{}", s.cli_desc, (s.cli_on_profile)(&tilde(p))),
            None => format!("{}\n{}", s.cli_desc, s.cli_off),
        };
        let installed = panel.cli.is_some();
        row(
            s.cli,
            desc,
            Button::new("settings-cli")
                .small()
                .label(if installed { s.cli_uninstall } else { s.cli_install })
                .disabled(panel.cli_busy)
                .on_click(move |_, _, cx| super::set_cli(!installed, cx))
                .into_any_element(),
            fg,
            muted,
        )
    };
    // 在关闭确认框里勾了「不再询问」的,从这里改回来
    let confirm_close = row(
        s.confirm_close,
        s.confirm_close_desc.to_string(),
        Switch::new("settings-confirm-close")
            .checked(crate::views::ai_terminal::confirm_close_claude())
            .on_click(|on: &bool, _, cx| {
                crate::views::ai_terminal::set_confirm_close_claude(*on);
                cx.refresh_windows();
            })
            .into_any_element(),
        fg,
        muted,
    );
    // 重启后让退出时在干活的 AI 接着做(会话本身总是接回,见 views/session_restore.rs)
    let resume_busy = row(
        s.resume_busy,
        s.resume_busy_desc.to_string(),
        Switch::new("settings-resume-busy")
            .checked(crate::views::session_restore::continue_busy())
            .on_click(|on: &bool, _, cx| {
                crate::views::session_restore::set_continue_busy(*on);
                cx.refresh_windows();
            })
            .into_any_element(),
        fg,
        muted,
    );
    // 重新看一遍首次启动引导:关掉设置,从第 1 页打开(老用户只能从这里看到引导)
    let onboarding = row(
        s.onboarding,
        s.onboarding_desc.to_string(),
        Button::new("settings-onboarding")
            .small()
            .label(s.onboarding_replay)
            .on_click(|_, _, cx| {
                super::close(cx);
                cx.defer(|cx| crate::views::onboarding::open(0, cx));
            })
            .into_any_element(),
        fg,
        muted,
    );
    card(
        vec![
            r(Item::Language, language),
            r(Item::Notify, notify),
            r(Item::Cli, cli),
            r(Item::ConfirmClose, confirm_close),
            r(Item::ResumeBusy, resume_busy),
            r(Item::Onboarding, onboarding),
        ],
        false,
        cx,
    )
}

/// 通知:按权限显示一行。还没问过 →「允许通知」(弹系统授权框);已允许 →「已开启」(灰色勾)+「发条测试通知」;
/// 拒绝过 → 说清楚只能去系统设置开 + 直达按钮;开发版(不是 .app)→ 说明发不了。
fn notify_row(fg: Hsla, muted: Hsla, _cx: &App) -> AnyElement {
    use crate::notify::Permission;
    let s = &crate::i18n::t().settings;
    let (desc, control): (String, AnyElement) = match crate::notify::permission() {
        Permission::Unsupported => (s.notify_unsupported.to_string(), div().into_any_element()),
        Permission::Allowed => (
            s.notify_desc.to_string(),
            h_flex()
                .gap_2()
                .items_center()
                .child(h_flex().gap_1().items_center().text_xs().text_color(muted).child(licon("circle-check").size_3p5()).child(s.notify_on))
                .child(
                    Button::new("settings-notify-test")
                        .small()
                        .label(s.notify_test)
                        .on_click(|_, _, _cx| crate::notify::test(crate::i18n::t().settings.notify_test_title, crate::i18n::t().settings.notify_test_body)),
                )
                .into_any_element(),
        ),
        Permission::Denied => (
            format!("{} {}", s.notify_desc, s.notify_denied),
            Button::new("settings-notify-open")
                .small()
                .label(s.notify_open_settings)
                .on_click(|_, _, cx| {
                    crate::notify::open_system_settings();
                    super::watch_permission(cx);
                })
                .into_any_element(),
        ),
        Permission::NotAsked | Permission::Unknown => (
            s.notify_desc.to_string(),
            Button::new("settings-notify-allow")
                .small()
                .primary()
                .label(s.notify_allow)
                .on_click(|_, _, cx| {
                    crate::notify::request_permission();
                    super::watch_permission(cx);
                })
                .into_any_element(),
        ),
    };
    row(s.notify, desc, control, fg, muted)
}

/// 语言的三段按钮。每个按钮写语言自己的名字(English / 日本語 / 中文),
/// 换到看不懂的语言也找得回来。点了立刻生效(`i18n::set_language`)。
fn language_switcher(cx: &App) -> impl IntoElement {
    use crate::i18n::{self, Lang};
    let current = i18n::lang();
    segmented(
        cx,
        Lang::ALL
            .into_iter()
            .map(|l| {
                (SharedString::from(format!("settings-lang-{}", l.code())), l.native_name(), l == current, Box::new(move |cx: &mut App| {
                    if i18n::lang() != l {
                        i18n::set_language(l, cx);
                    }
                }) as Box<dyn Fn(&mut App)>)
            })
            .collect(),
    )
}

/// 分段按钮(语言、远程连法):只能选一个。
fn segmented(cx: &App, opts: Vec<(SharedString, &'static str, bool, Box<dyn Fn(&mut App)>)>) -> impl IntoElement {
    let theme = cx.theme();
    let (fg, muted, border, sel_bg, hover) = (theme.foreground, theme.muted_foreground, theme.border, theme.background, theme.accent);
    // 整组裹成一个 flex_none 的块:窄的时候整组一起换行,别把最后一个甩下去(见 CLAUDE.md flex_wrap)
    h_flex().flex_none().p_0p5().gap_0p5().rounded_md().border_1().border_color(border).bg(theme.muted).children(opts.into_iter().map(
        move |(id, label, on, act)| {
            div()
                .id(id)
                .flex_none()
                .px_2p5()
                .py_0p5()
                .rounded_sm()
                .text_xs()
                .whitespace_nowrap()
                .cursor_pointer()
                .text_color(if on { fg } else { muted })
                .when(on, |d| d.bg(sel_bg).shadow_xs())
                .when(!on, |d| d.hover(move |s| s.bg(hover).text_color(fg)))
                .child(label)
                .on_click(move |_, _, cx| act(cx))
        },
    ))
}

// ───────────────────────── Agent ─────────────────────────

fn agent(fg: Hsla, muted: Hsla, cx: &App) -> Vec<Block> {
    use crate::views::claude_section as cs;
    let nav = &crate::i18n::t().settings_nav;
    let s = &crate::i18n::t().settings;
    let panel = cx.global::<SettingsPanel>();
    let mut out = vec![group_header(nav.group_connect, muted, true)];

    let mut rows = vec![r(Item::Claude, cs::claude_row(cx))];
    for (id, row) in cs::provider_rows(cx) {
        rows.push(r(if id == "codex" { Item::Codex } else { Item::Claude }, row));
    }
    // 「高级」:hook / MCP 这些机制收在这里,第一层只说人话。标题后一句灰字说明里面有什么
    if cs::has_advanced(cx) {
        let open = panel.adv.slide.open;
        let header = h_flex()
            .id("settings-advanced")
            .px(px(14.))
            .py_2p5()
            .gap_1p5()
            .items_center()
            .cursor_pointer()
            .text_xs()
            .text_color(muted)
            .hover(move |s| s.text_color(fg))
            .child(licon(if open { "chevron-down" } else { "chevron-right" }).size_3p5().flex_none())
            .child(div().flex_none().text_color(fg).child(nav.advanced))
            .child(div().flex_1().min_w_0().truncate().child(format!("· {}", nav.advanced_hint)))
            .on_click(|_, _, cx| super::toggle_advanced(cx));
        let body = panel.adv.wrap(div().px(px(14.)).pb_4().children(cs::advanced_body(cx)));
        rows.push(Row { items: vec![Item::InstallDir, Item::Hooks, Item::Mcp], el: v_flex().child(header).children(body).into_any_element(), pad: false });
    }
    out.extend(card(rows, false, cx));

    // 启动参数:新开各 Agent 时默认带的(按注册表动态生成,见 `agent_args.rs` / `agent_providers`)
    out.push(group_header(nav.group_args, muted, false));
    let inputs = cx.try_global::<crate::agent_args::AgentArgsInputs>();
    let field = |label: &'static str, input: Option<&Entity<gpui_component::input::InputState>>| {
        h_flex()
            .gap_2()
            .items_center()
            .child(div().w(px(96.)).flex_none().text_xs().text_color(muted).child(label))
            .child(div().flex_1().min_w_0().children(input.map(|i| gpui_component::input::Input::new(i).small().into_any_element())))
    };
    let mut args = v_flex().gap_2().child(div().text_xs().text_color(muted).child(s.agent_args_desc));
    for provider in crate::agent_providers::init_registry().all() {
        args = args.child(field(provider.name(), inputs.and_then(|i| i.get(provider.id()))));
    }
    out.extend(card(vec![r(Item::AgentArgs, args)], false, cx));

    // 委派时不再问我(原「总是允许」)
    out.push(group_header(nav.group_trusted, muted, false));
    let mut rows = vec![r(Item::Trusted, div().text_xs().text_color(muted).child(nav.trusted_desc))];
    let trusted = crate::views::gui_rpc::trusted_rows(fg, muted);
    if trusted.is_empty() {
        rows.push(r(Item::Trusted, div().text_xs().text_color(muted).child(nav.trusted_none)));
    }
    rows.extend(trusted.into_iter().map(|el| r(Item::Trusted, el)));
    out.extend(card(rows, false, cx));
    out
}

// ───────────────────────── 远程控制 ─────────────────────────

fn remote(fg: Hsla, muted: Hsla, cx: &App) -> Vec<Block> {
    use crate::remote::{self, Method, RelayCheck};
    use gtree_remote::tailscale::State as Ts;
    let s = &crate::i18n::t().settings;
    let nav = &crate::i18n::t().settings_nav;
    let (warn, danger) = (crate::views::tokens::warn(), crate::views::tokens::danger());
    let border = cx.theme().border;
    let panel = cx.global::<SettingsPanel>();
    let st = cx.try_global::<remote::RemoteState>();
    let on = |m: Method| remote::method_on(m);
    let note = |text: String, c: Hsla| div().text_xs().text_color(c).child(text);
    let mut out = vec![];

    // 等确认的手机:页顶一张卡片(红 = 需要你),来了 / 处理完都是展开收起
    let (allowed, pending) = remote::device_rows(cx);
    let pend_rows: Vec<AnyElement> = pending
        .iter()
        .map(|p| {
            let (a, d) = (p.clone(), p.clone());
            h_flex()
                .gap_3()
                .items_start()
                .child(licon("smartphone").size_4().flex_none().mt_0p5().text_color(muted))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(h_flex().gap_2().child(div().min_w_0().truncate().text_sm().text_color(fg).child(p.name.clone())).child(div().flex_none().text_xs().text_color(danger).child(s.remote_pair_waiting)))
                        .child(div().text_xs().text_color(muted).child((s.remote_pair_check)(&p.check)))
                        .child(div().text_xs().text_color(muted).child(s.remote_pair_check_hint)),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .gap_2()
                        .child(Button::new(SharedString::from(format!("settings-pair-deny-{}", p.id))).small().label(s.remote_pair_deny).on_click(move |_, window, cx| remote::decide_device(&d, false, window, cx)))
                        .child(Button::new(SharedString::from(format!("settings-pair-allow-{}", p.id))).small().primary().label(s.remote_pair_allow).on_click(move |_, window, cx| remote::decide_device(&a, true, window, cx))),
                )
                .into_any_element()
        })
        .collect();
    if !pend_rows.is_empty() || !panel.pending_r.hidden() {
        let card_el = v_flex()
            .pb_5()
            .child(div().pb_1p5().pl_0p5().text_xs().text_color(danger).child(nav.pending_title))
            .child(v_flex().rounded(px(CARD_R)).border_1().border_color(danger.opacity(0.45)).bg(cx.theme().popover).children(pend_rows.into_iter().enumerate().map(|(i, el)| {
                div().px(px(14.)).py_3().when(i > 0, |d| d.border_t_1().border_color(border)).child(el)
            })));
        // 处理完最后一台时内容已经没了,收起途中只剩标题跟着收(够用,不另存一份)
        if let Some(el) = panel.pending_r.wrap(card_el) {
            out.push(Block { items: vec![Item::Devices], el });
        }
    }

    // 连法:局域网 / Tailscale / 中继服务器,几种可以同时开(2026-12 起;手机自己选最快的那条)。每种一行开关,开着的下面是它的说明
    let mut rows = vec![];
    let mut method_rows = v_flex().gap_3().child(note(if remote::any_on() { s.remote_routes_desc } else { s.remote_off_desc }.to_string(), muted));
    let methods: [(Method, &'static str, &'static str, &'static str); 3] =
        [(Method::Lan, s.remote_lan, s.remote_lan_desc, "lan"), (Method::Tailscale, s.remote_ts, s.remote_ts_desc, "ts"), (Method::Relay, s.remote_relay, s.remote_relay_desc, "relay")];
    for (m, label, desc, id) in methods {
        let sw = Switch::new(SharedString::from(format!("settings-remote-{id}")))
            .checked(on(m))
            .on_click(move |v: &bool, _, cx| remote::set_method_on(m, *v, cx))
            .into_any_element();
        let mut detail = v_flex().gap_1p5().child(row(label, desc.to_string(), sw, fg, muted));
        if on(m) && m == Method::Lan {
            if st.is_some_and(|r| r.lan_missing) {
                detail = detail.child(note(s.remote_lan_none.to_string(), danger));
            }
            detail = detail.child(h_flex().gap_1().items_start().text_xs().text_color(warn).child(licon("triangle-alert").size_3p5().flex_none().mt_0p5()).child(div().flex_1().min_w_0().child(s.remote_lan_warn)));
        }
        if on(m) && m == Method::Tailscale {
            let recheck = Button::new("settings-ts-recheck").small().label(s.remote_ts_recheck).on_click(|_, _, cx| remote::detect_tailscale(cx));
            let install = Button::new("settings-ts-install").small().label(s.remote_ts_install).on_click(|_, _, cx| cx.open_url("https://tailscale.com/download"));
            match st.and_then(|r| r.ts.clone()) {
                None => detail = detail.child(note(s.remote_ts_checking.to_string(), muted)),
                Some(Ts::Ready { ip, dns }) => {
                    let a = dns.map(|d| format!("{ip} · {d}")).unwrap_or_else(|| ip.to_string());
                    detail = detail.child(h_flex().gap_1().items_center().text_xs().text_color(muted).child(licon("circle-check").size_3p5().flex_none()).child((s.remote_ts_ready)(&a)));
                    if st.is_some_and(|r| r.ts_unbound) {
                        detail = detail.child(note(s.remote_ts_unbound.to_string(), warn)).child(h_flex().gap_2().child(recheck));
                    }
                }
                Some(Ts::NotLoggedIn) => detail = detail.child(note(s.remote_ts_not_logged.to_string(), warn)).child(h_flex().gap_2().child(recheck)),
                Some(Ts::NotInstalled) => detail = detail.child(note(s.remote_ts_missing.to_string(), warn)).child(h_flex().gap_2().child(install).child(recheck)),
            }
        }
        method_rows = method_rows.child(detail);
    }
    if let Some(r) = st {
        if r.not_primary && remote::any_on() {
            method_rows = method_rows.child(note(s.remote_not_primary.to_string(), warn));
        }
        if let Some(e) = &r.error {
            method_rows = method_rows.child(note(e.clone(), danger));
        }
    }
    rows.push(r(Item::RemoteMethod, method_rows));

    // 中继服务器:地址 + 密钥 + 状态(单独一行,搜「中继服务器」直接到这里)
    if on(Method::Relay) {
        let field = |label: &'static str, input: Option<&Entity<gpui_component::input::InputState>>, secret: bool| {
            h_flex().gap_2().items_center().child(div().w(px(96.)).flex_none().text_xs().text_color(muted).child(label)).child(div().flex_1().min_w_0().children(input.map(|i| {
                let inp = gpui_component::input::Input::new(i).small();
                if secret {
                    inp.mask_toggle().into_any_element()
                } else {
                    inp.into_any_element()
                }
            })))
        };
        let check = st.map(|r| r.relay_check).unwrap_or(RelayCheck::Idle);
        let tunnel = remote::relay_status(cx);
        let (text, c, good): (Option<String>, Hsla, bool) = match (&tunnel, check) {
            (Some(t), _) if *t == gtree_remote::tunnel::Status::Connected => (Some((s.remote_relay_state)(t).to_string()), muted, true),
            (_, RelayCheck::Checking) => (Some(s.remote_relay_checking.to_string()), muted, false),
            (_, RelayCheck::Done(gtree_remote::tunnel::Check::BadKey)) => (Some(s.remote_relay_badkey.to_string()), danger, false),
            (_, RelayCheck::Done(gtree_remote::tunnel::Check::NotRelay)) => (Some(s.remote_relay_notrelay.to_string()), danger, false),
            (_, RelayCheck::Done(gtree_remote::tunnel::Check::Unreachable)) => (Some(s.remote_relay_unreachable.to_string()), warn, false),
            (Some(t), _) => {
                let bad = matches!(t, gtree_remote::tunnel::Status::Replaced | gtree_remote::tunnel::Status::Rejected(_));
                (Some((s.remote_relay_state)(t).to_string()), if bad { danger } else { warn }, false)
            }
            (None, RelayCheck::Done(gtree_remote::tunnel::Check::Ok)) => (Some(s.remote_relay_ok.to_string()), muted, true),
            _ => (None, muted, false),
        };
        // 旧中继(不托管手机网页,安全审查 H1):二维码还是旧格式、页面由这台电脑经隧道下发
        let old_relay = tunnel.is_some() && st.and_then(|r| r.relay_pages) == Some(0);
        let relay = v_flex()
            .gap_2()
            .child(field(s.remote_relay_url, st.and_then(|r| r.relay_input.as_ref()), false))
            .child(field(s.remote_relay_key, st.and_then(|r| r.key_input.as_ref()), true))
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .children(text.map(|t| h_flex().flex_1().min_w_0().gap_1().items_center().text_xs().text_color(c).when(good, |d| d.child(licon("circle-check").size_3p5().flex_none())).child(t)))
                    .child(
                        div()
                            .id("settings-relay-deploy")
                            .flex_none()
                            .text_xs()
                            .text_color(muted)
                            .underline()
                            .cursor_pointer()
                            .hover(move |s| s.text_color(fg))
                            .child(s.remote_relay_deploy)
                            .on_click(|_, _, cx| cx.open_url("https://github.com/dobbylabhq/gtree-relay")),
                    ),
            )
            .when(old_relay, |d| d.child(note(s.remote_relay_old.to_string(), warn)));
        rows.push(r(Item::RelayUrl, relay));
    }

    // 二维码 + 地址(开着某种连法、服务起来了才有)
    if let Some(info) = st.and_then(|r| r.info.as_ref()) {
        let r_st = st.expect("info 来自 st");
        rows.push(r(Item::Qr, qr_block(info, r_st, fg, muted, warn, cx)));
    }
    out.extend(card(rows, false, cx));

    // 允许连接的手机
    out.push(group_header(s.remote_devices, muted, false));
    let now = gtree_remote::devices::now();
    let legacy_left = remote::legacy_days_left(cx);
    let mut rows = vec![];
    if allowed.is_empty() {
        rows.push(r(Item::Devices, div().text_xs().text_color(muted).child(s.remote_devices_none)));
    }
    for d in allowed {
        let id = d.id.clone();
        let meta = (s.remote_device_meta)(remote::device_via_label(&d.last_via), &(s.remote_ago)(now.saturating_sub(d.last_used)));
        let el = h_flex()
            .gap_3()
            .items_start()
            .child(licon("smartphone").size_4().flex_none().mt_0p5().text_color(muted))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().min_w_0().truncate().text_sm().text_color(fg).child(d.name.clone()))
                            .when(d.push.is_some(), |r| r.child(div().flex_none().px_1p5().rounded_sm().border_1().border_color(border).text_xs().text_color(muted).child(s.remote_device_push_on))),
                    )
                    .child(div().truncate().text_xs().text_color(muted).child(meta))
                    .child({
                        // 能不能从这台手机新开任务(默认能;关掉后手机上点「开工」会被告知去电脑上打开)
                        let tid = d.id.clone();
                        h_flex()
                            .gap_1p5()
                            .mt_1()
                            .child(
                                Switch::new(SharedString::from(format!("settings-device-task-{tid}")))
                                    .small()
                                    .checked(!d.no_task)
                                    .on_click(move |v: &bool, _, cx| remote::set_device_task(&tid, *v, cx)),
                            )
                            .child(div().text_xs().text_color(muted).child(s.remote_device_task))
                    })
                    .when(d.legacy(), |c| {
                        // 过渡期最后一周起 / 已过:琥珀(有风险 —— 再不更新就连不上了)
                        let c2 = if legacy_left.is_some_and(|n| n <= 7) { warn } else { muted };
                        c.child(div().text_xs().text_color(c2).child((s.remote_device_legacy)(legacy_left)))
                    }),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .when(d.push.is_some(), |row| {
                        let pid = d.id.clone();
                        row.child(Button::new(SharedString::from(format!("settings-device-push-stop-{pid}"))).small().ghost().label(s.remote_device_push_stop).on_click(move |_, _, cx| remote::stop_push(&pid, cx)))
                    })
                    .child(Button::new(SharedString::from(format!("settings-device-remove-{id}"))).small().ghost().label(s.remote_device_remove).on_click(move |_, _, cx| remote::remove_device(&id, cx))),
            );
        rows.push(r(Item::Devices, el));
    }
    out.extend(card(rows, false, cx));
    out
}

fn qr_block(info: &crate::remote::Info, st: &crate::remote::RemoteState, fg: Hsla, muted: Hsla, _warn: Hsla, cx: &App) -> AnyElement {
    let s = &crate::i18n::t().settings;
    let border = cx.theme().border;
    let web = st.qr_web;
    let (w, modules) = info.qr(web).clone();
    // 模块取整数像素,白底按二维码实际大小收紧(不留空边)。链接 v2 带着几条路,比以前长:框放大一点,模块至少 2 像素
    let cell_px = (168. / w.max(1) as f32).floor().max(2.);
    let side = cell_px * w as f32 + 14.;
    let qr = div().flex_none().size(px(side)).p(px(7.)).bg(gpui::white()).rounded_md().border_1().border_color(border).child(
        canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                if w == 0 {
                    return;
                }
                for y in 0..w {
                    // 一行里连续的深色块合成一个矩形
                    let mut x = 0;
                    while x < w {
                        if !modules[y * w + x] {
                            x += 1;
                            continue;
                        }
                        let start = x;
                        while x < w && modules[y * w + x] {
                            x += 1;
                        }
                        let origin = point(b.origin.x + px(cell_px * start as f32), b.origin.y + px(cell_px * y as f32));
                        window.paint_quad(fill(Bounds::new(origin, size(px(cell_px * (x - start) as f32), px(cell_px))), gpui::black()));
                    }
                }
            },
        )
        .size_full(),
    );
    let copied = st.copied.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2));
    // 二维码给 App(默认)还是给浏览器:没装 App 的手机切到网页
    let switch = segmented(
        cx,
        vec![
            (SharedString::from("settings-remote-qr-app"), s.remote_qr_app, !web, Box::new(|cx: &mut App| crate::remote::set_qr_web(false, cx)) as Box<dyn Fn(&mut App)>),
            (SharedString::from("settings-remote-qr-web"), s.remote_qr_web, web, Box::new(|cx: &mut App| crate::remote::set_qr_web(true, cx)) as Box<dyn Fn(&mut App)>),
        ],
    );
    // 每条路一行:方式 + 地址(不带连接码)。手机那边一律走端到端加密,这里不再分「加密 / 未加密」
    let routes = v_flex().gap_1().children(info.entries.iter().map(|e| {
        h_flex()
            .gap_2()
            .items_center()
            .child(div().w(px(72.)).flex_none().text_xs().text_color(fg).child(e.method.label()))
            .child(div().flex_1().min_w_0().text_xs().font_family("Menlo").text_color(muted).truncate().child(e.shown.clone()))
    }));
    h_flex()
        .gap_4()
        .items_start()
        .child(v_flex().flex_none().gap_2().items_center().child(switch).child(qr))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(div().text_xs().text_color(muted).child(if web { s.remote_scan_web } else { s.remote_scan_app }))
                .child(routes)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(Button::new("settings-remote-copy").small().icon(licon("copy")).label(if copied { s.remote_copied } else { s.remote_copy }).on_click(|_, _, cx| crate::remote::copy_url(cx)))
                        .child(h_flex().flex_none().gap_1().items_center().px_1p5().rounded_sm().border_1().border_color(border).text_xs().text_color(muted).child(licon("lock").size_3().flex_none()).child(s.remote_encrypted))
                        .child(div().text_xs().text_color(muted).child((s.remote_phones)(st.phones))),
                )
                .child(h_flex().pt_1().child(Button::new("settings-remote-regen").small().label(s.remote_regen).on_click(|_, _, cx| crate::remote::regenerate(cx))))
                .child(div().text_xs().text_color(muted).child(s.remote_regen_desc)),
        )
        .into_any_element()
}

// ───────────────────────── 插件 ─────────────────────────

fn plugins(fg: Hsla, muted: Hsla, cx: &App) -> Vec<Block> {
    use crate::plugins::Plugin;
    let p = &crate::i18n::t().plugins;
    let nav = &crate::i18n::t().settings_nav;
    // 都是内置、不增加包体积的,所以默认开;这台机器上用不了的灰着、说明原因
    let mut out = vec![group_header(nav.group_files, muted, true)];
    let rows = Plugin::ALL
        .into_iter()
        .enumerate()
        .map(|(i, plugin)| {
            let ok = plugin.supported();
            let item = match plugin {
                Plugin::MarkdownPreview => Item::Markdown,
                Plugin::PdfPreview => Item::Pdf,
            };
            r(
                item,
                row(
                    plugin.name(),
                    if ok { plugin.desc().to_string() } else { format!("{} · {}", plugin.desc(), p.unsupported) },
                    Switch::new(("settings-plugin", i))
                        .checked(plugin.enabled())
                        .disabled(!ok)
                        .on_click(move |on: &bool, _, cx| {
                            plugin.set_enabled(*on);
                            cx.refresh_windows();
                        })
                        .into_any_element(),
                    fg,
                    muted,
                ),
            )
        })
        .collect();
    out.extend(card(rows, false, cx));
    // agent 插件(委派等,见 views/gui_rpc.rs)
    out.push(group_header(nav.group_workflows, muted, false));
    out.extend(card(vec![r(Item::AgentPlugins, crate::views::gui_rpc::agent_plugins_block(fg, muted, cx))], false, cx));
    out
}

// ───────────────────────── 队友 ─────────────────────────

/// 按项目开关「和队友互相看到还在写的代码」—— 和侧栏「队友」一节是同一份状态(`WorkspaceState::set_team_sharing`)。
/// 开启前就地展开确认,如实说清会同步什么;团队版也放这一页。
fn team_page(team: &[TeamRow], fg: Hsla, muted: Hsla, cx: &App) -> Vec<Block> {
    use gtree_net::team::ShareError;
    let nav = &crate::i18n::t().settings_nav;
    let sb = &crate::i18n::t().sidebar;
    let s = &crate::i18n::t().settings;
    let danger = crate::views::tokens::danger();
    let panel = cx.global::<SettingsPanel>();
    let mut out = vec![group_header(nav.team_group, muted, true)];
    let mut rows = vec![];
    if team.is_empty() {
        rows.push(r(Item::TeamShare, div().text_xs().text_color(muted).child(nav.team_none)));
    }
    for (i, t) in team.iter().enumerate() {
        let status: AnyElement = if t.enabled {
            match t.error {
                None => h_flex()
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(licon("circle-check").size_3p5().flex_none())
                    .child(nav.team_sharing)
                    .when_some(t.others.first(), |d, name| d.child(format!("· {}", (sb.team_others_on)(name, t.others.len()))))
                    .into_any_element(),
                Some(e) => {
                    let text = match e {
                        ShareError::NoEmail => sb.team_no_email,
                        ShareError::NoRemote => sb.team_no_remote,
                        ShareError::Failed => sb.team_share_failed,
                    };
                    div().text_xs().text_color(danger).child(text).into_any_element()
                }
            }
        } else {
            let hint = match t.others.first() {
                Some(name) => (sb.team_others_on)(name, t.others.len()),
                None => sb.team_off_hint.into(),
            };
            div().text_xs().text_color(muted).child(hint).into_any_element()
        };
        let reveal = panel.team_r.get(&t.root).cloned().unwrap_or_default();
        let confirming = reveal.slide.open;
        let control: Option<AnyElement> = if t.enabled {
            let ws = t.ws.clone();
            Some(Button::new(("settings-team-off", i)).small().ghost().label(nav.team_off).on_click(move |_, _, cx| ws.update(cx, |w, cx| w.set_team_sharing(false, cx))).into_any_element())
        } else if !confirming {
            let root = t.root.clone();
            Some(Button::new(("settings-team-on", i)).small().label(nav.team_on).on_click(move |_, _, cx| super::team_confirm(&root, true, cx)).into_any_element())
        } else {
            None
        };
        let (ws, root_yes, root_no) = (t.ws.clone(), t.root.clone(), t.root.clone());
        let confirm = reveal.wrap(
            v_flex()
                .mt_2p5()
                .p_3()
                .gap_3()
                .rounded_md()
                .bg(cx.theme().muted)
                .child(div().text_xs().text_color(fg).child(sb.team_confirm))
                .child(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(Button::new(("settings-team-no", i)).small().label(sb.team_confirm_no).on_click(move |_, _, cx| super::team_confirm(&root_no, false, cx)))
                        .child(Button::new(("settings-team-yes", i)).small().primary().label(sb.team_confirm_yes).on_click(move |_, _, cx| {
                            super::team_confirm(&root_yes, false, cx);
                            ws.update(cx, |w, cx| w.set_team_sharing(true, cx));
                        })),
                ),
        );
        let el = v_flex()
            .child(
                h_flex()
                    .gap_4()
                    .items_start()
                    .child(v_flex().flex_1().min_w_0().gap_0p5().child(div().text_sm().text_color(fg).truncate().child(t.name.clone())).child(status))
                    .children(control.map(|c| div().flex_none().child(c))),
            )
            .children(confirm);
        rows.push(r(Item::TeamShare, el));
    }
    out.extend(card(rows, false, cx));

    // 团队版(开发中)。只放说明和去官网的入口:团队功能要服务器,授权、试用、收款都在服务器端做
    // (docs/todo.md E4),app 里不做本地授权。
    let border = cx.theme().border;
    out.push(Block::plain(
        h_flex()
            .pt_5()
            .pb_1p5()
            .pl_0p5()
            .gap_2()
            .items_center()
            .child(div().text_xs().text_color(muted).child(s.team))
            .child(div().px_1p5().rounded_sm().border_1().border_color(border).text_xs().text_color(muted).child(s.team_status)),
    ));
    let plan = h_flex()
        .gap_4()
        .items_start()
        .child(v_flex().flex_1().min_w_0().gap_1p5().child(div().text_xs().text_color(fg).child(s.team_desc)).child(div().text_xs().text_color(muted).child(s.team_price)))
        .child(div().flex_none().child(Button::new("settings-team-join").small().label(s.team_join).on_click(|_, _, cx| cx.open_url(&team_url()))));
    out.extend(card(vec![r(Item::TeamPlan, plan)], false, cx));
    out
}

/// 官网对应语言页面的定价区。
fn team_url() -> String {
    let path = match crate::i18n::lang() {
        crate::i18n::Lang::En => "",
        crate::i18n::Lang::Ja => "ja/",
        crate::i18n::Lang::Zh => "zh/",
    };
    format!("https://gtree.dobbylab.com/{path}#pricing")
}

// ───────────────────────── 隐私与数据 ─────────────────────────

fn privacy(fg: Hsla, muted: Hsla, cx: &App) -> Vec<Block> {
    let s = &crate::i18n::t().settings;
    let nav = &crate::i18n::t().settings_nav;
    let panel = cx.global::<SettingsPanel>();
    let env_forced_off = std::env::var_os("GTREE_NO_TELEMETRY").is_some();
    let telemetry = row(
        s.telemetry,
        if env_forced_off { s.telemetry_forced_off.to_string() } else { s.telemetry_desc.to_string() },
        Switch::new("settings-telemetry")
            .checked(panel.telemetry && !env_forced_off)
            .disabled(env_forced_off)
            .on_click(|on: &bool, _, cx| {
                crate::telemetry::set_enabled(*on);
                cx.global_mut::<SettingsPanel>().telemetry = *on;
                cx.refresh_windows();
            })
            .into_any_element(),
        fg,
        muted,
    );
    let data_dir = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".gtree"));
    let mono = cx.theme().mono_font_family.clone();
    let data = h_flex()
        .gap_4()
        .items_start()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().text_color(fg).child(nav.data_dir))
                .child(div().text_xs().text_color(muted).child(nav.data_dir_desc))
                .child(div().text_xs().font_family(mono).text_color(fg).child("~/.gtree")),
        )
        .child(
            div().flex_none().pt_0p5().child(
                Button::new("settings-data-reveal")
                    .small()
                    .label(nav.reveal)
                    .disabled(!data_dir.as_ref().is_some_and(|d| d.is_dir()))
                    .on_click(move |_, _, cx| {
                        if let Some(d) = &data_dir {
                            cx.reveal_path(d);
                        }
                    }),
            ),
        );
    let mut out = card(vec![r(Item::Telemetry, telemetry), r(Item::DataDir, data)], false, cx);
    out.push(group_header(nav.danger_zone, muted, false));
    out.extend(card(vec![Row { items: vec![Item::Uninstall], el: uninstall(&panel.uninstall, fg, muted, cx), pad: true }], true, cx));
    out
}

/// 删除 gtree:一行说明 +「删除 gtree…」;点了在原地展开确认区(阻尼展开),用大白话列出会删什么。
/// 真正的步骤和顺序在 `crate::uninstall`。
fn uninstall(st: &UninstallUi, fg: Hsla, muted: Hsla, cx: &App) -> AnyElement {
    let s = &crate::i18n::t().settings;
    let danger = crate::views::tokens::danger();
    let panel = cx.global::<SettingsPanel>();
    let head = row(
        s.uninstall,
        s.uninstall_desc.to_string(),
        Button::new("settings-uninstall")
            .small()
            .danger()
            .outline()
            .label(s.uninstall_open)
            .disabled(st.confirming)
            .on_click(|_, _, cx| super::uninstall_confirm(true, cx))
            .into_any_element(),
        fg,
        muted,
    );
    let plan = crate::uninstall::plan();
    let item = |text: String, struck: bool| {
        h_flex()
            .gap_2()
            .items_start()
            .child(div().flex_none().text_color(muted).child("·"))
            .child(div().flex_1().min_w_0().when(struck, |d| d.line_through().opacity(0.5)).child(text))
    };
    // 没连上 Claude Code 就别提 hook / MCP —— 用户根本不知道那是什么
    let mut items = vec![];
    if crate::views::claude_section::connected(cx) {
        items.push(item(s.uninstall_item_claude.into(), false));
    }
    items.push(item(s.uninstall_item_config.into(), false));
    items.push(item(s.uninstall_item_data.into(), st.keep_data));
    if let Some(app) = &plan.bundle {
        items.push(item((s.uninstall_item_app)(&app.display().to_string()), false));
    }
    let busy = st.busy;
    let confirm = panel.uninstall_r.wrap(
        v_flex()
            .mt_3()
            .p_3()
            .gap_2()
            .rounded_md()
            .bg(danger.opacity(0.06))
            .text_xs()
            .text_color(fg)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(s.uninstall_will))
            .children(items)
            .when(plan.translocated, |d| d.child(div().text_color(danger).child(s.uninstall_translocated)))
            .child(
                h_flex()
                    .gap_2()
                    .pt_1()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(s.uninstall_keep_data))
                    .child(Switch::new("settings-uninstall-keep").small().checked(st.keep_data).disabled(busy).on_click(|on: &bool, _, cx| {
                        cx.global_mut::<SettingsPanel>().uninstall.keep_data = *on;
                        cx.refresh_windows();
                    })),
            )
            .child(div().text_color(muted).child(s.uninstall_quit_note))
            .when_some(st.error.clone(), |d, e| d.child(div().text_color(danger).child((s.uninstall_failed)(&e))))
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(Button::new("settings-uninstall-cancel").small().label(crate::i18n::t().common.cancel).disabled(busy).on_click(|_, _, cx| super::uninstall_confirm(false, cx)))
                    .child(
                        Button::new("settings-uninstall-ok")
                            .small()
                            .danger()
                            .label(if busy { s.uninstall_busy } else { s.uninstall_confirm })
                            .disabled(busy)
                            .on_click(|_, _, cx| super::start_uninstall(cx)),
                    ),
            ),
    );
    v_flex().child(head).children(confirm).into_any_element()
}

// ───────────────────────── 关于 ─────────────────────────

fn about(fg: Hsla, muted: Hsla, cx: &App) -> Vec<Block> {
    let nav = &crate::i18n::t().settings_nav;
    let hero = h_flex()
        .gap_3p5()
        .items_center()
        .pt_1()
        .pb_5()
        .child(img(crate::views::start_page::gtree_logo()).size(px(52.)).flex_none())
        .child(
            v_flex()
                .child(div().text_base().font_weight(FontWeight::SEMIBOLD).text_color(fg).child("gtree"))
                .child(div().text_xs().text_color(muted).child((nav.version)(crate::updater::CURRENT_VERSION))),
        );
    let mut out = vec![Block::plain(hero)];
    if let Some(update) = update_row(fg, muted, cx) {
        out.extend(card(vec![r(Item::Update, update)], false, cx));
    }
    out
}

/// 版本更新:有新版本 →「更新并重启」;没有 →「检查更新」;
/// 被 macOS 转移运行(从下载处直接打开)→ 先「移过去并重启」,不然更新不了。
/// 关掉了侧栏卡片的用户从这里装。Dev 版 / `cargo run` 不显示。
fn update_row(fg: Hsla, muted: Hsla, cx: &App) -> Option<AnyElement> {
    use crate::views::update_card::Status;
    let (s, c) = (&crate::i18n::t().settings, &crate::i18n::t().cards);
    let cur = crate::updater::CURRENT_VERSION;
    let danger = crate::views::tokens::danger();
    let button = |id: &'static str, label: &'static str, primary: bool, busy: bool| {
        Button::new(id).small().when(primary, |b| b.primary()).label(if busy { s.update_busy } else { label }).loading(busy).disabled(busy)
    };

    let (desc, control, error): (String, Button, Option<String>) = if let Some(busy) = crate::views::move_card::needed(cx) {
        (c.move_body.to_string(), button("settings-move", c.move_action, true, busy).on_click(|_, _, cx| crate::views::move_card::start_move(cx)), None)
    } else {
        match crate::views::update_card::status(cx)? {
            Status::Available { version, busy, error } => (
                (s.update_available)(&version, cur),
                button("settings-update", if error.is_some() { c.update_retry } else { c.update_install }, true, busy).on_click(|_, _, cx| crate::views::update_card::install(cx)),
                error.map(|e| (c.update_failed)(&e)),
            ),
            status => {
                let checking = matches!(status, Status::Checking);
                let (desc, error) = match status {
                    Status::Checking => (s.update_checking.to_string(), None),
                    Status::UpToDate => ((s.update_latest)(cur), None),
                    Status::CheckFailed(e) => ((s.update_idle)(cur), Some((s.update_check_failed)(&e))),
                    _ => ((s.update_idle)(cur), None),
                };
                let check = Button::new("settings-check-update").small().label(s.update_check).loading(checking).disabled(checking).on_click(|_, _, cx| crate::views::update_card::check_now(cx));
                (desc, check, error)
            }
        }
    };
    Some(
        v_flex()
            .gap_1()
            .child(row(s.update, desc, control.into_any_element(), fg, muted))
            .when_some(error, |d, e| d.child(div().text_xs().text_color(danger).line_clamp(3).child(e)))
            .into_any_element(),
    )
}

/// `/Users/me/.zprofile` → `~/.zprofile`
fn tilde(p: &std::path::Path) -> String {
    match std::env::var_os("HOME").map(std::path::PathBuf::from).and_then(|h| p.strip_prefix(&h).ok().map(|r| r.to_path_buf())) {
        Some(rel) => format!("~/{}", rel.display()),
        None => p.display().to_string(),
    }
}
