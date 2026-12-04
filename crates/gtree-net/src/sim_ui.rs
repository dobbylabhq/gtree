//! 按界面元素操作模拟器:读无障碍树(`sim_describe_ui`)、按文字 / id / 角色点(`sim_tap` 的 text/id/role)、
//! 等某个元素出现(`sim_wait_visible`)、等画面停稳(`sim_wait_idle`)。
//!
//! 让 agent 不必从截图里估坐标:元素清单一行一个,带中心点,能直接点。读取见 `gtree_sim::ax`。
//! 和 `sim_tools.rs` 分开放,那边只在工具表和分发处各接一行。

use serde_json::{json, Value};

/// 元素清单最多列几行(再多 agent 也看不过来,还费 token)。
const MAX_LINES: usize = 150;

fn selector_props(d: fn(&'static str, &'static str) -> &'static str) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert("text".into(), json!({ "type": "string", "description": d(
        "元素上的文字(无障碍 label 或 value),不分大小写;先找完全相同的,没有再找包含的",
        "Text on the element (accessibility label or value), case-insensitive; exact match first, then substring") }));
    m.insert("id".into(), json!({ "type": "string", "description": d("元素的 accessibilityIdentifier,完全相同", "The element's accessibilityIdentifier, exact match") }));
    m.insert("role".into(), json!({ "type": "string", "description": d(
        "角色:button / text / field / switch / cell / link / image / heading …(sim_describe_ui 每行开头那个词)",
        "Role: button / text / field / switch / cell / link / image / heading … (the first word of each sim_describe_ui line)") }));
    m.insert("index".into(), json!({ "type": "integer", "description": d(
        "有多个匹配时取第几个(从 0 数,按屏幕上从上到下、从左到右)",
        "Which match to use when several match (0-based, top-to-bottom then left-to-right on screen)") }));
    m
}

/// `sim_tap` 的定义:坐标点击(原用法)或按元素点。
pub fn tap_tool() -> Value {
    let d = crate::tr;
    let mut props = selector_props(d);
    props.insert("x".into(), json!({ "type": "number", "description": d("横坐标(点)", "x in points") }));
    props.insert("y".into(), json!({ "type": "number", "description": d("纵坐标(点)", "y in points") }));
    props.insert("screenshot".into(), json!({ "type": "boolean", "description": d("动作做完后是否附一张截图,默认 true", "Attach a screenshot after the action, default true") }));
    json!({
        "name": "sim_tap",
        "description": d(
            "点模拟器屏幕:给 x/y(点,从截图或 sim_describe_ui 量),或用 text / id / role 指定元素(推荐,不用估坐标)。找不到会列出最接近的候选,多个匹配会列出来让你用 index 选。",
            "Tap the simulator screen: give x/y (points, from the screenshot or sim_describe_ui), or pick an element by text / id / role (preferred, no coordinate guessing). If nothing matches, the closest candidates are listed; if several match, they are listed so you can pick one with index."),
        "inputSchema": { "type": "object", "properties": props }
    })
}

/// 新增的三个工具。
pub fn tools() -> Vec<Value> {
    let d = crate::tr;
    let shot_off = json!({ "type": "boolean", "description": d("是否附一张截图,默认 false", "Attach a screenshot, default false") });
    let mut wait_props = selector_props(d);
    wait_props.remove("index");
    wait_props.insert("timeout".into(), json!({ "type": "number", "description": d("最多等几秒,默认 10,最多 60", "Max seconds to wait, default 10, at most 60") }));
    wait_props.insert("gone".into(), json!({ "type": "boolean", "description": d("改成等它消失(加载圈、弹窗关掉)", "Wait for it to disappear instead (spinner, dismissed alert)") }));
    wait_props.insert("screenshot".into(), shot_off.clone());
    vec![
        json!({
            "name": "sim_describe_ui",
            "description": d(
                "列出模拟器当前界面上的元素(读无障碍树,比截图省 token,坐标精确):一行一个,格式「角色 \"文字\" = \"值\" #id (中心x,中心y)」,中心点可直接给 sim_tap;已去掉看不见的和没意义的容器。给 x/y 时只查那一点上的元素。看不到的内容(游戏画面、没做无障碍的自绘控件)要截图看。",
                "List the elements on the simulator's current screen (reads the accessibility tree; cheaper than a screenshot, exact coordinates): one per line as `role \"text\" = \"value\" #id (centerX,centerY)`; the center can be passed to sim_tap. Invisible elements and meaningless containers are dropped. With x/y, describes only the element at that point. Content without accessibility (games, custom-drawn views) needs a screenshot."),
            "inputSchema": { "type": "object", "properties": {
                "x": { "type": "number", "description": d("只查这一点(点)", "Only the element at this point (points)") },
                "y": { "type": "number", "description": d("只查这一点(点)", "Only the element at this point (points)") },
                "screenshot": shot_off
            } }
        }),
        json!({
            "name": "sim_wait_visible",
            "description": d(
                "等某个元素出现在界面上(按 text / id / role,至少给一个),出现就返回那一行;超时报错并列出现在最接近的元素。页面跳转、网络加载后用它代替固定的等待。",
                "Wait until an element (by text / id / role, at least one) is on screen; returns its line. On timeout, errors with the closest elements currently on screen. Use instead of fixed sleeps after navigation or loading."),
            "inputSchema": { "type": "object", "properties": wait_props }
        }),
        json!({
            "name": "sim_wait_idle",
            "description": d(
                "等模拟器画面停下来(一段时间没有变化),动画、转场结束后再截图 / 读界面。一直在动(视频、转圈)时到超时就返回。",
                "Wait until the simulator screen stops changing (animations / transitions done) before screenshotting or reading the UI. Returns at the timeout if it keeps moving (video, spinner)."),
            "inputSchema": { "type": "object", "properties": {
                "quiet_ms": { "type": "number", "description": d("多久不变算停稳,默认 500 毫秒", "How long without change counts as idle, default 500 ms") },
                "timeout": { "type": "number", "description": d("最多等几秒,默认 5,最多 30", "Max seconds to wait, default 5, at most 30") },
                "screenshot": shot_off
            } }
        }),
    ]
}

pub fn handles(name: &str) -> bool {
    matches!(name, "sim_describe_ui" | "sim_wait_visible" | "sim_wait_idle")
}

/// 参数里的选择条件(text / id / role / index)。
fn selector(args: &Value) -> (gtree_sim::ax::Selector, Option<usize>) {
    let s = |k: &str| args.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).map(String::from);
    let sel = gtree_sim::ax::Selector { text: s("text"), id: s("id"), role: s("role") };
    let index = args.get("index").and_then(|v| v.as_u64()).map(|i| i as usize);
    (sel, index)
}

/// 「多个匹配 / 找不到」时给 agent 看的清单。
fn listing(list: &[gtree_sim::ax::Element], numbered: bool) -> String {
    list.iter()
        .take(12)
        .enumerate()
        .map(|(i, e)| if numbered { format!("  [{i}] {}", gtree_sim::ax::line(e)) } else { format!("  {}", gtree_sim::ax::line(e)) })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 找不到时的说明:有像的列像的;没有像的列界面上现在有什么(前 8 个),省得 agent 再调一次 sim_describe_ui。
fn not_found_msg(sel: &gtree_sim::ax::Selector, closest: &[gtree_sim::ax::Element], on_screen: &[gtree_sim::ax::Element]) -> String {
    let tr = crate::tr;
    let mut m = format!("{} {}", tr("界面上没有符合的元素:", "No element on screen matches"), sel.describe());
    if !closest.is_empty() {
        m.push_str(tr("。最接近的:\n", ". Closest:\n"));
        m.push_str(&listing(closest, false));
    } else if !on_screen.is_empty() {
        m.push_str(tr("。没有相近的;界面上现在有:\n", ". Nothing similar; on screen now:\n"));
        m.push_str(&listing(&on_screen[..on_screen.len().min(8)], false));
        if on_screen.len() > 8 {
            m.push_str(&format!("\n  … {} {}", on_screen.len() - 8, tr("个没列出(sim_describe_ui 看全部)", "more (sim_describe_ui lists all)")));
        }
    } else {
        m.push_str(tr(
            "。界面上也没有可读的元素 —— 可能还在加载,或者这块是自绘的(试试 sim_screenshot 看看)",
            ". Nothing readable on screen either — it may still be loading, or it is custom-drawn (try sim_screenshot)",
        ));
    }
    m
}

fn ambiguous_msg(sel: &gtree_sim::ax::Selector, many: &[gtree_sim::ax::Element]) -> String {
    let tr = crate::tr;
    let mut m = format!("{} {} {}", many.len(), tr("个元素符合", "elements match"), sel.describe());
    m.push_str(tr("。用 index 选一个(或加 role / id 缩小):\n", ". Pick one with index (or narrow with role / id):\n"));
    m.push_str(&listing(many, true));
    if many.len() > 12 {
        m.push_str(&format!("\n  … {} {}", many.len() - 12, tr("个没列出", "more not listed")));
    }
    m
}

#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use anyhow::{anyhow, bail, Result};
    use gtree_sim::ax::{self, Element, Found};
    use gtree_sim::display::Display;
    use std::time::{Duration, Instant};

    /// 读一次前台 App 的元素。返回 (过滤后的元素, 屏幕大小(点), App 名)。
    fn read_once(udid: &str) -> Result<(Vec<Element>, (f32, f32), String)> {
        let all = ax::describe(udid)?;
        let (screen, app) = match all.first() {
            Some(a) if a.depth == 0 => ((a.frame.w, a.frame.h), a.label.trim().to_string()),
            _ => ((0.0, 0.0), String::new()),
        };
        let screen = if screen.0 > 0.0 { screen } else { screen_points(udid) };
        Ok((ax::visible(&all, screen), screen, app))
    }

    /// 同上,但刚开机 / 刚切 App 的一小会儿拿不到前台 App:重试到 3 秒。
    fn read(udid: &str) -> Result<(Vec<Element>, (f32, f32), String)> {
        let t0 = Instant::now();
        loop {
            match read_once(udid) {
                Ok(r) => return Ok(r),
                Err(e) if t0.elapsed() < Duration::from_secs(3) => {
                    tracing::debug!("ax describe retry: {e:#}");
                    std::thread::sleep(Duration::from_millis(400));
                }
                Err(e) => return Err(anyhow!("{}: {e:#}", crate::tr("读不到界面元素", "Could not read the UI elements"))),
            }
        }
    }

    fn screen_points(udid: &str) -> (f32, f32) {
        Display::open(udid).map(|d| (d.screen.pt_w(), d.screen.pt_h())).unwrap_or((0.0, 0.0))
    }

    /// `sim_tap` 的目标点:有 x/y 用 x/y(原用法),否则按 text / id / role 找元素。返回 (x, y, 给 agent 的说明)。
    pub fn tap_target(udid: &str, args: &Value) -> Result<(f32, f32, String)> {
        let tr = crate::tr;
        let f = |k: &str| args.get(k).and_then(|v| v.as_f64()).map(|v| v as f32);
        if let (Some(x), Some(y)) = (f("x"), f("y")) {
            return Ok((x, y, format!("{} ({x:.0}, {y:.0})", tr("点了", "tapped"))));
        }
        let (sel, index) = selector(args);
        if sel.is_empty() {
            bail!("{}", tr("要给 x/y,或者 text / id / role 之一", "Give x/y, or one of text / id / role"));
        }
        settle(udid);
        let (els, screen, _) = read(udid)?;
        match ax::find(&els, &sel, index) {
            Found::One(e) => {
                let (x, y) = ax::tap_point(&e, screen);
                Ok((x, y, format!("{} {}", tr("点了", "tapped"), ax::line(&e))))
            }
            Found::Many(m) => bail!("{}", ambiguous_msg(&sel, &m)),
            Found::None(c) => bail!("{}", not_found_msg(&sel, &c, &els)),
        }
    }

    /// 三个新工具。返回 (动作简述(界面状态条用), 正文, 默认要不要截图)。
    pub fn call(udid: &str, name: &str, args: &Value) -> Result<(String, String, bool)> {
        let tr = crate::tr;
        let f = |k: &str| args.get(k).and_then(|v| v.as_f64());
        match name {
            "sim_describe_ui" => {
                if let (Some(x), Some(y)) = (f("x"), f("y")) {
                    let body = match ax::at_point(udid, x as f32, y as f32)? {
                        Some(e) => format!("{}\n{}", ax::line(&e), ax::frame_text(&e)),
                        None => format!("{} ({x:.0}, {y:.0})", tr("这一点上没有元素", "No element at")),
                    };
                    return Ok((format!("{} ({x:.0}, {y:.0})", tr("查了元素", "inspected")), body, false));
                }
                let (els, screen, app) = read(udid)?;
                let mut body = header(&app, els.len(), screen);
                for e in els.iter().take(MAX_LINES) {
                    body.push('\n');
                    body.push_str(&ax::line(e));
                }
                if els.len() > MAX_LINES {
                    body.push_str(&format!("\n… {} {}", els.len() - MAX_LINES, tr("个没列出", "more not listed")));
                }
                if els.is_empty() {
                    body.push('\n');
                    body.push_str(tr(
                        "(没有可读的元素:可能还在加载,或这块是自绘的,用 sim_screenshot 看)",
                        "(no readable elements: still loading, or custom-drawn — use sim_screenshot)",
                    ));
                }
                Ok((tr("读了界面元素", "read UI elements").to_string(), body, false))
            }
            "sim_wait_visible" => {
                let (sel, _) = selector(args);
                if sel.is_empty() {
                    bail!("{}", tr("要给 text / id / role 之一", "Give one of text / id / role"));
                }
                let gone = args.get("gone").and_then(|v| v.as_bool()).unwrap_or(false);
                let timeout = Duration::from_secs_f64(f("timeout").unwrap_or(10.0).clamp(0.5, 60.0));
                let t0 = Instant::now();
                loop {
                    // 转场中途读不到(前台 App 正在换)当作「还没有」,接着等,不报错
                    let mut els = read_once(udid).map(|(e, _, _)| e).unwrap_or_default();
                    let mut found = ax::find(&els, &sel, None);
                    let mut present = !matches!(found, Found::None(_));
                    if present != gone {
                        // 看到了也先等转场收尾再重读一次:动画里的位置还在飞,紧接着的 sim_tap 也会被吞掉
                        settle(udid);
                        els = read_once(udid).map(|(e, _, _)| e).unwrap_or_default();
                        found = ax::find(&els, &sel, None);
                        present = !matches!(found, Found::None(_));
                    }
                    let secs = t0.elapsed().as_secs_f32();
                    if present != gone {
                        let body = match found {
                            Found::One(e) => format!("{} ({secs:.1}s): {}", tr("出现了", "Visible"), ax::line(&e)),
                            Found::Many(m) => format!("{} ({secs:.1}s), {} {}:\n{}", tr("出现了", "Visible"), m.len(), tr("个符合", "match"), listing(&m, true)),
                            Found::None(_) => format!("{} ({secs:.1}s): {}", tr("已经没有了", "Gone"), sel.describe()),
                        };
                        return Ok((format!("{} {}", tr("等到了", "waited for"), sel.describe()), body, false));
                    }
                    if t0.elapsed() >= timeout {
                        if gone {
                            bail!("{} {:.1}s {} {}", tr("等了", "Waited"), timeout.as_secs_f32(), tr("还在:", "and it is still there:"), sel.describe());
                        }
                        let closest = match found {
                            Found::None(c) => c,
                            _ => Vec::new(),
                        };
                        bail!("{} {:.1}s, {}", tr("等了", "Waited"), timeout.as_secs_f32(), not_found_msg(&sel, &closest, &els));
                    }
                    std::thread::sleep(Duration::from_millis(400));
                }
            }
            "sim_wait_idle" => {
                let quiet = Duration::from_millis(f("quiet_ms").unwrap_or(500.0).clamp(100.0, 5000.0) as u64);
                let timeout = Duration::from_secs_f64(f("timeout").unwrap_or(5.0).clamp(0.2, 30.0));
                let d = Display::open(udid)?;
                let (idle, took) = wait_idle(&d, quiet, timeout, START_GRACE);
                let body = if idle {
                    format!("{} ({:.1}s)", tr("画面已停稳", "Screen is idle"), took.as_secs_f32())
                } else {
                    format!("{} {:.0}s {}", tr("画面", "The screen kept changing for"), took.as_secs_f32(), tr("内一直在变(动画、视频或转圈?)", "(animation, video or spinner?)"))
                };
                Ok((tr("等画面停稳", "waited for idle").to_string(), body, false))
            }
            other => bail!("unknown tool: {other}"),
        }
    }

    fn header(app: &str, n: usize, screen: (f32, f32)) -> String {
        let tr = crate::tr;
        let app = if app.is_empty() { String::new() } else { format!("{app} · ") };
        format!(
            "{app}{n} {} · {} {:.0}×{:.0} {} · {}",
            tr("个元素", "elements"),
            tr("屏幕", "screen"),
            screen.0,
            screen.1,
            tr("点", "pt"),
            tr("括号里是中心点,可直接给 sim_tap", "(x,y) is the center, usable by sim_tap")
        )
    }

    /// 画面 `quiet` 时间内没变就算停稳。返回 (是否停稳, 用时)。
    ///
    /// 动作发出后画面要过一会儿才开始动(按 home、打开 App 的动画实测要 0.5 秒以上),
    /// 一开始那段「还没动」不能当成停稳:画面一直没变的话,至少等满 `grace` 才算(`sim_wait_idle` 用 [`START_GRACE`];
    /// 已经知道动作做完、只想等转场收尾的地方给 0)。
    fn wait_idle(d: &Display, quiet: Duration, timeout: Duration, grace: Duration) -> (bool, Duration) {
        let t0 = Instant::now();
        let mut seed = d.seed();
        let mut since = Instant::now();
        let mut changed = false;
        loop {
            if since.elapsed() >= quiet && (changed || t0.elapsed() >= grace) {
                return (true, t0.elapsed());
            }
            if t0.elapsed() >= timeout {
                return (false, t0.elapsed());
            }
            std::thread::sleep(Duration::from_millis(30));
            let s = d.seed();
            if s != seed {
                seed = s;
                since = Instant::now();
                changed = true;
            }
        }
    }

    const START_GRACE: Duration = Duration::from_millis(800);

    /// 等正在进行的转场收尾(画面 250ms 不变,最多 2 秒)。转场中途读到的元素位置还在飞、
    /// 点下去 UIKit 也常常不认(实测:「关于本机」推进来的动画里点返回,点了没反应)。
    fn settle(udid: &str) {
        if let Ok(d) = Display::open(udid) {
            wait_idle(&d, Duration::from_millis(250), Duration::from_secs(2), Duration::ZERO);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ambiguous_msg, not_found_msg, selector};
    use gtree_sim::ax::{Element, Rect, Selector};
    use serde_json::json;

    fn el(label: &str, y: f32) -> Element {
        Element { role: "AXButton".into(), label: label.into(), frame: Rect { x: 0.0, y, w: 100.0, h: 40.0 }, enabled: true, ..Default::default() }
    }

    #[test]
    fn 参数解析成选择条件() {
        let (s, i) = selector(&json!({ "text": "  通用 ", "id": "", "role": "button", "index": 2 }));
        assert_eq!(s, Selector { text: Some("通用".into()), id: None, role: Some("button".into()) });
        assert_eq!(i, Some(2));
        let (s, i) = selector(&json!({ "x": 1, "y": 2 }));
        assert!(s.is_empty());
        assert_eq!(i, None);
    }

    #[test]
    fn 找不到时_有像的列像的_没有就列界面上有什么() {
        let sel = Selector { text: Some("蓝牙".into()), ..Default::default() };
        let screen: Vec<Element> = (0..10).map(|i| el(&format!("行{i}"), i as f32 * 50.0)).collect();
        let m = not_found_msg(&sel, &[el("蓝牙耳机", 0.0)], &screen);
        assert!(m.contains(r#"button "蓝牙耳机" (50,20)"#), "{m}");
        assert!(!m.contains("行0"), "{m}");
        let m = not_found_msg(&sel, &[], &screen);
        assert!(m.contains(r#"button "行7""#) && !m.contains(r#"button "行8""#), "只列前 8 个: {m}");
        assert!(m.contains("… 2"), "{m}");
        let m = not_found_msg(&sel, &[], &[]);
        assert!(m.contains("sim_screenshot"), "{m}");
    }

    #[test]
    fn 歧义时编号列出_太多时说还有几个() {
        let sel = Selector { text: Some("删除".into()), ..Default::default() };
        let many: Vec<Element> = (0..14).map(|i| el("删除", i as f32 * 50.0)).collect();
        let m = ambiguous_msg(&sel, &many);
        assert!(m.starts_with("14 "), "{m}");
        assert!(m.contains("  [0] button \"删除\" (50,20)") && m.contains("[11]") && !m.contains("[12]"), "{m}");
        assert!(m.contains("… 2"), "{m}");
    }
}
