//! 各视图共用的小组件与工具函数。
//!
//! 拆分 `root.rs` 时先把这些抽出来:它们被多个视图引用,留在原处会让每个视图
//! 文件都得反向依赖 root。

use gpui::prelude::*;
use gpui::*;
use gpui_component::h_flex;

use crate::state::workspace::GitOp;

/// lucide 图标快捷构造(name 为 assets/icons/lucide/ 下的文件名,不含扩展名)。
/// 全项目图标统一走 lucide SVG,禁用 emoji/unicode 字符图标。
pub(crate) fn licon(name: &str) -> gpui_component::Icon {
    gpui_component::Icon::default().path(SharedString::from(format!("lucide/{name}.svg")))
}

/// 分支是否已合并进主分支。
///
/// `merged_refs` 里同一个分支可能以本地名(`feat/x`)或远程名(`origin/feat/x`)出现,
/// 取决于哪一侧先被判定 —— 两个都要查,只查一个会漏。
pub(crate) fn is_branch_merged(
    merged: &std::collections::HashSet<String>,
    branch: &str,
) -> bool {
    !branch.is_empty()
        && (merged.contains(branch) || merged.contains(&format!("origin/{branch}")))
}

pub(crate) fn section_header(label: &'static str, color: Hsla) -> impl IntoElement {
    div()
        .px_4()
        .pt_3()
        .pb_1()
        .text_xs()
        .text_color(color)
        .child(label)
}

pub(crate) fn relative_time(ts: i64) -> String {
    crate::i18n::t().common.relative_time(ts)
}

/// 压成一行:换行和连续空白都变成一个空格。用户的提问、AI 起的标题常带换行,
/// 而 `truncate` 只截宽度、不管换行 —— 不压的话会折成两行,把固定高度的行撑乱。
pub(crate) fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// unix 秒 → 本地时区的「第几天」(相邻两天差 1)。用来判断今天 / 昨天,不能按 UTC 切日子 ——
/// 东八区早上 7 点前的会话会被算到前一天。
pub(crate) fn local_day(ts: i64) -> i64 {
    #[cfg(unix)]
    let offset = {
        let t = ts as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() { 0 } else { tm.tm_gmtoff as i64 }
    };
    #[cfg(not(unix))]
    let offset = 0;
    (ts + offset).div_euclid(86_400)
}

/// 拆分路径为 (目录, 文件名)。
pub(crate) fn split_path(path: &str) -> (String, String) {
    // 未跟踪整目录折叠时,git 给的路径形如 `pdftool/`(尾斜杠)。直接 rfind('/')
    // 会命中尾斜杠,把目录名当 dir、文件名拆成空。先剥尾斜杠再拆,并在名字上保留
    // 一个 `/` 标识「这是整个未跟踪目录」(区别于单文件)。
    let is_dir = path.ends_with('/');
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let (dir, mut name) = match trimmed.rfind('/') {
        Some(idx) => (trimmed[..idx].to_string(), trimmed[idx + 1..].to_string()),
        None => (String::new(), trimmed.to_string()),
    };
    if is_dir {
        name.push('/');
    }
    (dir, name)
}

/// 起一个外部程序,不等它结束;但在后台线程里 `wait` 回收它 —— 只 spawn 不 wait 的话,
/// 它退出后会变成僵尸进程挂在 gtree 下面,点一次留一个。
fn spawn_detached(cmd: &mut std::process::Command) -> bool {
    match cmd.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(_) => false,
    }
}

/// 用 VS Code 打开 worktree 目录(`code <path>`;失败时 macOS 回退 open -a)。
pub(crate) fn open_in_editor(path: &std::path::Path) {
    // 通过用户登录 shell 执行 `code`,继承终端环境的 PATH(GUI 启动的进程
    // 默认 PATH 不含 /usr/local/bin、homebrew 等,直接 spawn `code` 会找不到)。
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
    let quoted = path.to_string_lossy().replace('\'', r"'\''");
    if spawn_detached(std::process::Command::new(&shell).arg("-lic").arg(format!("code '{quoted}'"))) {
        return;
    }
    // 回退:直接尝试 code,再回退到 macOS open -a。
    if spawn_detached(std::process::Command::new("code").arg(path)) {
        return;
    }
    #[cfg(target_os = "macos")]
    spawn_detached(std::process::Command::new("open").arg("-a").arg("Visual Studio Code").arg(path));
}

/// 网页类文件:右键菜单多给一项「在浏览器中打开」。
pub(crate) fn is_web_page(name: &str) -> bool {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e).to_ascii_lowercase();
    matches!(ext.as_str(), "html" | "htm" | "xhtml")
}

/// 用默认浏览器打开本地文件。不能直接 `open <file>` —— 那走的是**文件类型**的默认程序,
/// .html 常被编辑器认领(VS Code / Zed 装完就是),点了反而进了编辑器;
/// 所以先问系统「谁处理 http 链接」,再用那个程序打开。
pub(crate) fn open_in_browser(path: &std::path::Path, cx: &App) {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::{NSString, NSURL};
        let browser = NSURL::URLWithString(&NSString::from_str("https://example.com"))
            .and_then(|u| NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&u))
            .and_then(|app| app.path())
            .map(|p| p.to_string());
        if let Some(app) = browser {
            if spawn_detached(std::process::Command::new("open").arg("-a").arg(app).arg(path)) {
                return;
            }
        }
    }
    cx.open_url(&format!("file://{}", path.to_string_lossy()));
}

/// claude 状态的颜色:深青 = AI 在跑,红 = 要你动手(授权 / 提问 / 出错)。
/// 与 git 自己的黄(未推送)、蓝(待拉取)、橙(重叠)分开。
pub(crate) fn agent_color(phase: gtree_core::AgentPhase, muted: Hsla) -> Hsla {
    use gtree_core::AgentPhase as P;
    match phase {
        P::Waiting | P::Error => super::tokens::danger(),
        P::Working | P::Tool => super::tokens::ai(),
        P::Idle => muted,
    }
}

/// 一个 agent 状态的一句话说明(状态图标的悬停提示、侧栏小圆点的提示里逐个列)。
pub(crate) fn phase_tip(phase: gtree_core::AgentPhase) -> &'static str {
    use gtree_core::AgentPhase as P;
    let s = &crate::i18n::t().common;
    match phase {
        P::Working => s.tip_working,
        P::Tool => s.tip_tool,
        P::Waiting => s.tip_waiting,
        P::Error => s.tip_error,
        P::Idle => s.tip_idle,
    }
}

/// claude / 终端状态的图标,不带文字(悬停看说明)。会动的只有两种,一眼就分得出:
/// - 思考中 / 执行中:转圈;
/// - 等你(授权、提问):铃铛一明一暗地闪;
/// - 出错:静止的红叉;开着但空闲:灰色的机器人;只开着终端、没在跑 claude:淡色终端图标。
///
/// `id` 要在同一帧里唯一(动画状态按它存)。`pad`:悬停范围往外扩一圈(`hover_pad`),只给侧栏行尾用 ——
/// 它靠负外边距,放进按内容算宽度的容器(AI 标签页)会把容器宽度算错,标签被压成只剩一个图标(0.3.12 踩过)。
/// 返回指定 agent 对应的品牌 logo 图标名(未识别时退回通用的 `"bot"`)。
pub(crate) fn agent_logo_icon(agent: Option<&str>) -> &'static str {
    agent
        .and_then(|id| crate::agent_providers::init_registry().get(id))
        .map(|p| p.icon())
        .unwrap_or("bot")
}

/// 返回指定 agent 对应的品牌主色(未配置时退回 `fallback`)。
pub(crate) fn agent_brand_color(agent: Option<&str>, fallback: Hsla) -> Hsla {
    agent
        .and_then(|id| crate::agent_providers::init_registry().get(id))
        .and_then(|p| p.brand_color())
        .map(|hex| gpui::rgb(hex).into())
        .unwrap_or(fallback)
}

pub(crate) fn agent_status_icon(
    id: impl Into<ElementId>,
    phase: Option<gtree_core::AgentPhase>,
    term: bool,
    muted: Hsla,
    pad: bool,
) -> Option<AnyElement> {
    agent_status_icon_for(id, phase, term, None, muted, pad)
}

/// 同 [`agent_status_icon`],但空闲态显示该 agent 自己的品牌 logo(`agent-claude` / `agent-codex` / `agent-antigravity`)。
pub(crate) fn agent_status_icon_for(
    id: impl Into<ElementId>,
    phase: Option<gtree_core::AgentPhase>,
    term: bool,
    agent: Option<&str>,
    muted: Hsla,
    pad: bool,
) -> Option<AnyElement> {
    use gtree_core::AgentPhase as P;
    let s = &crate::i18n::t().common;
    let idle_icon = agent_logo_icon(agent);
    let (icon, tip): (&str, &'static str) = match phase {
        Some(p @ (P::Working | P::Tool)) => ("loader-circle", phase_tip(p)),
        Some(P::Waiting) => ("bell-ring", s.tip_waiting),
        Some(P::Error) => ("circle-x", s.tip_error),
        Some(P::Idle) => (idle_icon, s.tip_idle),
        None if term => match agent.and_then(|id| crate::agent_providers::init_registry().get(id)) {
            Some(p) => (p.icon(), s.tip_idle),
            None => ("square-terminal", s.tip_term_only),
        },
        None => return None,
    };
    let color = match phase {
        // 空闲态显示对应 agent 的品牌主色(Claude 橙 / Codex 绿 / Antigravity 蓝),一眼区分各家;
        // 干活(转圈)与等你(铃铛)仍用状态语义色
        Some(P::Idle) => agent_brand_color(agent, muted),
        Some(p) => agent_color(p, muted),
        None if term => agent_brand_color(agent, muted),
        None => muted,
    };
    let id: ElementId = id.into();
    let svg = licon(icon).size_3p5().text_color(color);
    // 低帧率动画,由覆盖层按节拍画,见 `tick.rs`(`with_animation` 会让整窗按屏幕刷新率重建;
    // 自己通知所在视图的话,整个侧栏 / 主内容区每 80ms 重建一次)
    let path = || SharedString::from(format!("lucide/{icon}.svg"));
    let el: AnyElement = match phase {
        Some(P::Working | P::Tool) => super::tick::anim_icon(path(), px(14.), color, super::tick::Anim::Spin).into_any_element(),
        Some(P::Waiting) => super::tick::anim_icon(path(), px(14.), color, super::tick::Anim::Pulse).into_any_element(),
        _ => svg.into_any_element(),
    };
    let wrap = if pad { hover_pad(div().id(id)) } else { div().id(id) };
    Some(
        wrap.flex_none()
            .child(el)
            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
            .into_any_element(),
    )
}

/// MR 的完整说法:「MR !4283 · 未合并」(GitHub 叫 PR)。
pub(crate) fn mr_title(mr: &gtree_core::mr::MrInfo) -> String {
    use gtree_core::mr::MrState as S;
    let c = &crate::i18n::t().common;
    let st = match mr.state {
        S::Open => c.mr_open,
        S::Merged => c.mr_merged,
        S::Closed => c.mr_closed,
    };
    format!("{} {} · {st}", if mr.github { "PR" } else { "MR" }, mr.label())
}

/// 浮层里显示的链接:去掉主机和组,留「项目/-/merge_requests/4283」—— 截断时编号不能被截掉。
fn short_mr_link(url: &str) -> String {
    let path = url.trim_start_matches("https://").split_once('/').map_or(url, |(_, p)| p);
    match path.split_once("/-/") {
        Some((project, rest)) => format!("{}/-/{rest}", project.rsplit('/').next().unwrap_or(project)),
        None => path.to_string(),
    }
}

/// 状态小图标的悬停范围往外扩一圈(不改占位):图标只有 12–14px、数字只有 6px 宽,不扩很难停到上面看提示。
/// 靠负外边距实现,**只能用在宽度不由它决定的地方**(侧栏行尾:名字 `flex_1` 吃掉剩余宽度);
/// 放进按内容算宽度的容器会把容器宽度算小。
pub(crate) fn hover_pad(d: Stateful<Div>) -> Stateful<Div> {
    d.p_1().m(px(-4.))
}

/// 侧栏分支那一行行尾的 MR 图标:未合并 `git-pull-request`(正常灰)、已合并 `git-merge`(浅灰,这条线做完了)。
/// 颜色不用色相 —— 绿只给「已暂存」、深青是 AI。关掉没合的不显示。
/// 悬停出一张能移进去的浮层(编号 · 状态、标题、链接),点链接或点图标本身都在浏览器打开。
pub(crate) fn mr_badge(id: impl Into<ElementId>, mr: &gtree_core::mr::MrInfo, cx: &App) -> Option<AnyElement> {
    use gpui_component::ActiveTheme;
    use gtree_core::mr::MrState as S;
    let theme = cx.theme();
    let (icon, color) = match mr.state {
        S::Open => ("git-pull-request", theme.foreground.opacity(0.75)),
        S::Merged => ("git-merge", theme.muted_foreground.opacity(0.7)),
        S::Closed => return None,
    };
    let url = mr.url.clone();
    let (head, title, link) = (mr_title(mr), one_line(&mr.title), mr.url.clone());
    Some(
        hover_pad(div().id(id))
            .flex_none()
            .cursor_pointer()
            .child(licon(icon).size_3().text_color(color))
            .hoverable_tooltip(move |window, cx| {
                let (head, title, link) = (head.clone(), title.clone(), link.clone());
                gpui_component::tooltip::Tooltip::element(move |_, cx| {
                    use gpui_component::ActiveTheme;
                    let theme = cx.theme();
                    let (muted, link_c) = (theme.muted_foreground, theme.link);
                    let open = link.clone();
                    let shown = short_mr_link(&link);
                    gpui_component::v_flex()
                        .py_1()
                        .gap_0p5()
                        .max_w(px(360.))
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(head.clone()))
                        .when(!title.is_empty(), |d| d.child(div().text_sm().truncate().child(title.clone())))
                        .child(
                            div()
                                .id("mr-link")
                                .text_xs()
                                .text_color(link_c)
                                .cursor_pointer()
                                .truncate()
                                .hover(|s| s.underline())
                                .child(shown)
                                .on_click(move |_, _, cx| cx.open_url(&open)),
                        )
                        .child(div().text_xs().text_color(muted).child(crate::i18n::t().common.mr_click))
                })
                .build(window, cx)
            })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&url);
            })
            .into_any_element(),
    )
}

/// 大数缩写:1234 → 1.2k,12345 → 12k。
fn compact(n: u32) -> String {
    match n {
        0..=999 => n.to_string(),
        1000..=9_999 => format!("{:.1}k", n as f32 / 1000.).replace(".0k", "k"),
        _ => format!("{}k", n / 1000),
    }
}

/// 未提交改动的行数:「+24 −3」(为 0 的那边不写)。一行没变(只改了文件模式)时为空。
pub(crate) fn line_delta(added: u32, removed: u32) -> String {
    let mut v = Vec::new();
    if added > 0 {
        v.push(format!("+{}", compact(added)));
    }
    if removed > 0 {
        v.push(format!("\u{2212}{}", compact(removed)));
    }
    v.join(" ")
}

/// 状态图标照它的意思动起来,和 `agent_status_icon` 一个规矩:`loader-circle`(在干活)转圈,
/// `bell-ring`(在等你)一明一暗地闪,其他的静止。「待处理」的列表用它 —— 以前那里是静态图标,
/// 侧栏在转、这里不转,用户以为卡住了。`id` 要在同一帧里唯一(动画状态按它存)。
pub(crate) fn animated_icon(id: impl Into<ElementId>, icon: &'static str, color: Hsla) -> AnyElement {
    let svg = licon(icon).size_4().flex_none().text_color(color);
    let _ = id.into();
    let path = || SharedString::from(format!("lucide/{icon}.svg"));
    match icon {
        "loader-circle" => super::tick::anim_icon(path(), px(16.), color, super::tick::Anim::Spin).into_any_element(),
        "bell-ring" => super::tick::anim_icon(path(), px(16.), color, super::tick::Anim::Pulse).into_any_element(),
        _ => svg.into_any_element(),
    }
}

/// 骨架条的宽度(占可用宽度的比例)。固定一串而不是随机 —— 每帧重渲染时不跳。
const SKELETON_W: [f32; 8] = [0.62, 0.45, 0.78, 0.54, 0.7, 0.38, 0.66, 0.5];

/// 加载中的骨架列表:`rows` 行占位条,一明一暗地呼吸(gpui-component 的 `Skeleton`)。
/// `two_line`:每行带一条更短的副行(名字 + 分支那种两层的列表)。
/// `indent`:按行错开缩进(文件树那种层级感)。
/// 首次打开大仓库时数据要几秒才回来,空白一片会让人以为卡死了。
pub(crate) fn skeleton_list(rows: usize, row_h: f32, two_line: bool, indent: bool) -> impl IntoElement {
    use gpui_component::skeleton::Skeleton;
    gpui_component::v_flex().w_full().children((0..rows).map(move |i| {
        let w = SKELETON_W[i % SKELETON_W.len()];
        let pad = if indent { [0., 14., 14., 28., 28., 14., 0., 14.][i % 8] } else { 0. };
        gpui_component::v_flex()
            .flex_none()
            .h(px(row_h))
            .pl(px(pad))
            .justify_center()
            .gap_1p5()
            .child(Skeleton::new().h(px(10.)).w(relative(w)).rounded_sm())
            .when(two_line, |d| d.child(Skeleton::new().secondary().h(px(8.)).w(relative(w * 0.6)).rounded_sm()))
    }))
}

/// 面板开合按钮。侧栏、文件面板、AI 历史栏、协作动态栏都用它,长相统一:
/// lucide `panel-*` 图标、同样的尺寸与悬停色(调用方自己挂 `on_click`)。
pub(crate) fn panel_btn(
    id: &'static str,
    icon: &'static str,
    tip: Option<&'static str>,
    cx: &App,
) -> Stateful<Div> {
    use gpui_component::ActiveTheme;
    let theme = cx.theme();
    let (fg, muted, accent) = (theme.foreground, theme.muted_foreground, theme.accent);
    div()
        .id(id)
        // 挡住鼠标:面板按钮都在顶栏里,别让点它冒泡成「双击顶栏放大窗口 / 按住拖窗口」
        .occlude()
        .flex_none()
        .p_1()
        .rounded_md()
        .cursor_pointer()
        .text_color(muted)
        .hover(move |s| s.bg(accent).text_color(fg))
        .child(licon(icon).size_4())
        .when_some(tip, |d, tip| d.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx)))
}

/// 工具栏小按钮(搜索上/下导航)。
pub(crate) fn nav_btn(
    id: &'static str,
    icon: &'static str,
    fg: Hsla,
    hover_bg: Hsla,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .text_sm()
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .child(licon(icon).size_3p5())
        .on_click(on_click)
}

/// 高级筛选下拉按钮。
#[allow(clippy::too_many_arguments)]
pub(crate) fn filter_dropdown(
    id: &'static str,
    label: String,
    open: bool,
    fg: Hsla,
    muted: Hsla,
    border: Hsla,
    secondary: Hsla,
    accent: Hsla,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    h_flex()
        .id(id)
        .px_2p5()
        .py_1()
        .gap_2()
        .rounded_md()
        .bg(secondary)
        .border_1()
        .border_color(border)
        .text_sm()
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(accent))
        .child(label)
        .child(licon(if open { "chevron-down" } else { "chevron-right" }).size_3().text_color(muted).flex_none())
        .on_click(on_click)
}

pub(crate) fn pending_banner_info(p: &gtree_core::git_ops::PendingState) -> (String, GitOp, GitOp, bool) {
    use gtree_core::git_ops::PendingOpKind as K;
    let has_conflicts = !p.conflicts.is_empty();
    let s = &crate::i18n::t().common;
    let text = if has_conflicts {
        (s.pending_conflicts)(p.kind.label(), p.conflicts.len())
    } else {
        (s.pending_resolved)(p.kind.label())
    };
    let (abort, cont) = match p.kind {
        K::Merging => (GitOp::MergeAbort, GitOp::MergeContinue),
        K::Rebasing => (GitOp::RebaseAbort, GitOp::RebaseContinue),
        K::CherryPicking => (GitOp::CherryPickAbort, GitOp::CherryPickContinue),
    };
    (text, abort, cont, has_conflicts)
}

/// 鼠标挪动多少(逻辑像素)才算「真的动了」。触控板上手指搭着时会有零点几像素的抖动,不算。
const POINTER_MOVE_MIN: f32 = 1.;

thread_local! {
    /// 上一次被认作「真的动了」时鼠标在哪(`pointer_moved`)
    static POINTER_ANCHOR: std::cell::Cell<Option<Point<Pixels>>> = const { std::cell::Cell::new(None) };
}

/// 从 `anchor` 到 `pos` 算不算真的动了。`anchor` 为空(还没记过)时不算:浮层刚打开、鼠标原地不动时
/// 收到的移动事件不该抢走默认选中项。
fn pointer_moved_from(anchor: Option<Point<Pixels>>, pos: Point<Pixels>) -> bool {
    anchor.is_some_and(|a| {
        f32::from((pos.x - a.x).abs()) >= POINTER_MOVE_MIN || f32::from((pos.y - a.y).abs()) >= POINTER_MOVE_MIN
    })
}

/// 键盘 + 悬停都能选的列表(机型选择、⌘Y 历史对话、⌘T 新开、跳到定义的选择框):**悬停改选中只认鼠标真的移动了**。
///
/// 直接拿 `on_hover` 改选中的话,↑↓ 让列表一滚,停着不动的鼠标下面换了一行 —— GPUI 在布局变化时会补报悬停,
/// macOS 也会在原地发移动事件 —— 选中项就被鼠标下面那行抢走。所以行上用
/// `.on_mouse_move(common::when_pointer_moved(..))`:鼠标位置和上次认下的比,变了才调 `f`。
/// 位置记在一个全局的锚点里(同一时刻只有一个鼠标),各列表共用。
pub(crate) fn when_pointer_moved(
    f: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static,
) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static {
    move |ev, window, cx| {
        let moved = POINTER_ANCHOR.with(|a| {
            let anchor = a.get();
            let moved = pointer_moved_from(anchor, ev.position);
            if moved || anchor.is_none() {
                a.set(Some(ev.position));
            }
            moved
        });
        if moved {
            f(ev, window, cx);
        }
    }
}

/// git 失败的几种常见原因(从 git 的输出里认),[`git_error_explain`] 据此给一句人话。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitErrKind {
    /// 未跟踪文件会被 merge / checkout 覆盖(文件数)
    Untracked(usize),
    /// 未提交的改动会被覆盖(文件数)
    LocalChanges(usize),
    /// 本地和远端分叉,不能快进
    Diverged,
    /// 连不上远端 / 认证失败
    Remote,
    Other,
}

/// 数「标题行」之后列出的文件行(git 用 tab 缩进列出文件)。
fn count_listed(output: &str, header: &str) -> usize {
    let mut lines = output.lines().skip_while(|l| !l.contains(header));
    lines.next();
    lines.take_while(|l| l.starts_with('\t') || l.starts_with("    ")).filter(|l| !l.trim().is_empty()).count()
}

/// 从 git 的输出认出失败原因(纯函数,有测试)。
pub(crate) fn classify_git_error(output: &str) -> GitErrKind {
    const UNTRACKED: &str = "untracked working tree files would be overwritten by";
    const LOCAL: &str = "Your local changes to the following files would be overwritten";
    if output.contains(UNTRACKED) {
        return GitErrKind::Untracked(count_listed(output, UNTRACKED));
    }
    if output.contains(LOCAL) {
        return GitErrKind::LocalChanges(count_listed(output, LOCAL));
    }
    if output.contains("Not possible to fast-forward") || output.contains("divergent branches") {
        return GitErrKind::Diverged;
    }
    const REMOTE: [&str; 6] = [
        "Authentication failed",
        "Could not resolve host",
        "Permission denied (publickey",
        "Could not read from remote repository",
        "Connection timed out",
        "Connection refused",
    ];
    if REMOTE.iter().any(|k| output.contains(k)) {
        return GitErrKind::Remote;
    }
    GitErrKind::Other
}

/// git 失败时给用户的一句话:认得的原因说人话,认不得的取输出最后一行非空行(git 常把关键信息放最后)。
pub(crate) fn git_error_explain(output: &str) -> String {
    let t = &crate::i18n::t().root;
    match classify_git_error(output) {
        GitErrKind::Untracked(n) => (t.git_err_untracked)(n),
        GitErrKind::LocalChanges(n) => (t.git_err_local_changes)(n),
        GitErrKind::Diverged => t.git_err_diverged.to_string(),
        GitErrKind::Remote => t.git_err_remote.to_string(),
        GitErrKind::Other => {
            let last = output.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
            if last.is_empty() { t.op_failed.to_string() } else { last.to_string() }
        }
    }
}

/// git 成功输出的一句摘要:有「N files changed, …」统计行就取它(拉取 / 合并的末行常是「create mode …」,没意义),否则取最后一行非空行。
pub(crate) fn git_success_summary(output: &str) -> String {
    let lines = || output.lines().map(str::trim).filter(|l| !l.is_empty());
    lines()
        .find(|l| l.contains(" changed,") || l.ends_with(" changed"))
        .or_else(|| lines().last())
        .unwrap_or("")
        .to_string()
}

/// git 操作失败的通知。**别把整段输出塞进 `.message()`**:几十行未跟踪文件会把通知撑出窗口(用户报过)。
/// 这里 `.message()` 只放一句人话([`git_error_explain`]),完整输出放进下面一个限高、超出纵向滚动的
/// 等宽小字块([`with_git_output`]);点通知复制的仍是完整原文。不自动消失。
pub(crate) fn git_error_notification(
    title: impl Into<SharedString>,
    output: &str,
) -> gpui_component::notification::Notification {
    use gpui_component::notification::{Notification, NotificationType};

    let t = &crate::i18n::t().root;
    let output = output.trim().to_string();
    let n = Notification::new()
        .with_type(NotificationType::Error)
        .title(title)
        .message(if output.is_empty() { t.op_failed.to_string() } else { git_error_explain(&output) })
        .autohide(false);
    if output.is_empty() {
        return n;
    }
    let full = output.clone();
    with_git_output(n, &output, Some(t.click_to_copy_error)).on_click(move |_ev, _window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
    })
}

/// 通知里放一段 git 原始输出:限高 180px、超出纵向滚动(带滚动条)、等宽小字、长行自动换行。
/// `hint` 是块下面的一行灰字(如「点击复制完整错误」)。
pub(crate) fn with_git_output(
    n: gpui_component::notification::Notification,
    output: &str,
    hint: Option<&'static str>,
) -> gpui_component::notification::Notification {
    use gpui_component::scroll::ScrollableElement;
    use gpui_component::{v_flex, ActiveTheme};

    // tab 在 GPUI 里画不出缩进,换成空格
    let shown = SharedString::from(output.trim().replace('\t', "    "));
    // 滚动区自己带 max_h + overflow_y_scroll(别用 `overflow_y_scrollbar()`:它里面套一层 size_full,
    // 外面只有 max_h 时高度不确定,滚轮滚不动);滚动条叠在上面
    let scroll = ScrollHandle::new();
    n.content(move |_, _window, cx| {
        let theme = cx.theme();
        v_flex()
            .mt_2()
            .gap_1()
            .child(
                div()
                    .id("git-output")
                    .relative()
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .vertical_scrollbar(&scroll)
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .child(
                        div()
                            .px_2()
                            .py_1p5()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(shown.clone()),
                    ),
            )
            .when_some(hint, |d, h| d.child(div().text_xs().text_color(theme.muted_foreground).child(h)))
            .into_any_element()
    })
}

#[cfg(test)]
mod git_error_tests {
    use super::{classify_git_error, git_error_explain, git_success_summary, GitErrKind};

    #[test]
    fn 成功摘要取文件统计行() {
        let out = "Updating 1a..2b\nFast-forward\n a.txt | 1 +\n b.txt | 1 +\n 2 files changed, 2 insertions(+)\n create mode 100644 a.txt\n create mode 100644 b.txt";
        assert_eq!(git_success_summary(out), "2 files changed, 2 insertions(+)");
        assert_eq!(git_success_summary("Everything up-to-date\n"), "Everything up-to-date");
    }

    const UNTRACKED: &str = "From /tmp/remote\n * branch            main       -> FETCH_HEAD\nUpdating 1a2b3c4..5d6e7f8\nerror: The following untracked working tree files would be overwritten by merge:\n\ta.txt\n\tdir/b.txt\n\tc.txt\nPlease move or remove them before you merge.\nAborting";

    #[test]
    fn 未跟踪文件会被覆盖_数出文件数() {
        assert_eq!(classify_git_error(UNTRACKED), GitErrKind::Untracked(3));
        let checkout = "error: The following untracked working tree files would be overwritten by checkout:\n\tx\nPlease move or remove them before you switch branches.\nAborting";
        assert_eq!(classify_git_error(checkout), GitErrKind::Untracked(1));
        // 按当前语言算期望值(语言是全局的,默认跟随系统)
        assert_eq!(git_error_explain(UNTRACKED), (crate::i18n::t().root.git_err_untracked)(3));
    }

    #[test]
    fn 本地改动会被覆盖() {
        let out = "error: Your local changes to the following files would be overwritten by merge:\n\tsrc/main.rs\n\tREADME.md\nPlease commit your changes or stash them before you merge.\nAborting";
        assert_eq!(classify_git_error(out), GitErrKind::LocalChanges(2));
        assert_eq!(git_error_explain(out), (crate::i18n::t().root.git_err_local_changes)(2));
    }

    #[test]
    fn 分叉_不能快进() {
        let out = "hint: You have divergent branches and need to specify how to reconcile them.\nfatal: Need to specify how to reconcile divergent branches.";
        assert_eq!(classify_git_error(out), GitErrKind::Diverged);
        assert_eq!(classify_git_error("fatal: Not possible to fast-forward, aborting."), GitErrKind::Diverged);
        assert_eq!(git_error_explain(out), crate::i18n::t().root.git_err_diverged);
    }

    #[test]
    fn 连不上远端或没权限() {
        for out in [
            "remote: HTTP Basic: Access denied\nfatal: Authentication failed for 'https://example.com/x.git/'",
            "fatal: unable to access 'https://example.com/x.git/': Could not resolve host: example.com",
            "git@example.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
        ] {
            assert_eq!(classify_git_error(out), GitErrKind::Remote, "{out}");
        }
    }

    #[test]
    fn 认不得的取最后一行() {
        let out = "something\nfatal: bad thing happened\n\n";
        assert_eq!(classify_git_error(out), GitErrKind::Other);
        assert_eq!(git_error_explain(out), "fatal: bad thing happened");
        assert_eq!(git_error_explain("  \n"), crate::i18n::t().root.op_failed);
    }
}

#[cfg(test)]
mod pointer_tests {
    use super::pointer_moved_from;
    use gpui::{point, px};

    #[test]
    fn 原地的移动事件不算动_挪开才算() {
        let p = point(px(100.), px(200.));
        assert!(!pointer_moved_from(None, p), "还没记过位置:不算");
        assert!(!pointer_moved_from(Some(p), p), "原地(列表滚动后补报的那种):不算");
        assert!(!pointer_moved_from(Some(p), point(px(100.4), px(200.3))), "触控板抖动:不算");
        assert!(pointer_moved_from(Some(p), point(px(100.), px(203.))), "往下挪了 3px:算");
        assert!(pointer_moved_from(Some(p), point(px(98.), px(200.))), "往左挪了 2px:算");
    }
}

#[cfg(test)]
mod tests {
    /// 扫源码里所有 `licon("x")`,确认 `assets/icons/lucide/x.svg` 真的存在。
    ///
    /// 图标名是**字符串**,编译器管不着;而 `AssetSource::load` 找不到资源时是
    /// 静默回落的 —— 不报错、不打日志,图标就这么消失了,肉眼看界面才发现。
    /// 这个用例把这类失败提前到 `cargo test`。
    #[test]
    fn 所有_licon_引用的图标都存在() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let icons = root.join("../../assets/icons/lucide");
        let mut missing: Vec<String> = vec![];

        let mut stack = vec![root.join("src")];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "rs") {
                    continue;
                }
                let src = std::fs::read_to_string(&p).unwrap();
                for (i, _) in src.match_indices("licon(\"") {
                    let rest = &src[i + 7..];
                    // 只看字面量形式;`licon(变量)` 这里查不了,交给运行时
                    let Some(end) = rest.find('"') else { continue };
                    let name = &rest[..end];
                    if !icons.join(format!("{name}.svg")).exists() {
                        missing.push(format!("{}: {name}", p.display()));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "引用了不存在的图标:\n  {}", missing.join("\n  "));
    }
}
