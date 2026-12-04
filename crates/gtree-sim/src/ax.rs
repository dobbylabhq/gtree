//! 模拟器里当前界面的无障碍树:元素列表、过滤、按文字 / id / 角色找元素。
//!
//! 读取在 [`describe`] / [`at_point`](macOS,见 `ax_read.rs`);这里其余部分是纯函数,各平台都能编译、能测。
//! 坐标一律用「点」,和截图、`hid::tap` 同一套(左上角为原点)。

/// 元素的外框(点)。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
    pub fn area(&self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    /// 翻译成 macOS 风格的角色(`AXButton`、`AXStaticText` …)
    pub role: String,
    pub subrole: String,
    pub label: String,
    pub value: String,
    /// 开发者设的 accessibilityIdentifier
    pub identifier: String,
    pub frame: Rect,
    pub enabled: bool,
    /// 在树里的深度(前台 App 本身是 0)
    pub depth: usize,
}

/// 能点 / 能输入的角色(去掉 `AX` 前缀后比较)。
const INTERACTIVE: &[&str] = &[
    "Button", "Link", "TextField", "SecureTextField", "TextArea", "SearchField", "ComboBox", "CheckBox", "Switch", "RadioButton",
    "Slider", "Incrementor", "PopUpButton", "MenuButton", "MenuItem", "Cell", "Tab", "DisclosureTriangle", "ColorWell",
];

/// 只是装东西、自己没意义的角色。
const CONTAINERS: &[&str] = &["Application", "Window", "Group", "ScrollArea", "Unknown", "List", "Table", "Outline", "LayoutArea", "SplitGroup", "Toolbar", "Grid"];

impl Element {
    fn bare_role(&self) -> &str {
        self.role.strip_prefix("AX").unwrap_or(&self.role)
    }

    /// 给 agent 看的短角色名:`button` / `text` / `field` / `switch` …
    pub fn kind(&self) -> String {
        let sub = self.subrole.strip_prefix("AX").unwrap_or(&self.subrole);
        if sub == "Switch" || sub == "Toggle" {
            return "switch".into();
        }
        if sub == "SearchField" {
            return "search".into();
        }
        match self.bare_role() {
            "" => "element".into(),
            "StaticText" => "text".into(),
            "TextField" | "SecureTextField" | "TextArea" | "ComboBox" => "field".into(),
            "SearchField" => "search".into(),
            "CheckBox" => "switch".into(),
            "RadioButton" => "radio".into(),
            "PopUpButton" | "MenuButton" => "menu".into(),
            "Heading" => "heading".into(),
            "Image" => "image".into(),
            r => r.to_lowercase(),
        }
    }

    pub fn interactive(&self) -> bool {
        let sub = self.subrole.strip_prefix("AX").unwrap_or(&self.subrole);
        INTERACTIVE.contains(&self.bare_role()) || matches!(sub, "Switch" | "Toggle" | "SearchField" | "TabButton")
    }

    pub fn is_container(&self) -> bool {
        CONTAINERS.contains(&self.bare_role())
    }

    /// 元素上的文字:有 label 用 label,没有用 value。
    pub fn text(&self) -> &str {
        if self.label.trim().is_empty() { self.value.trim() } else { self.label.trim() }
    }

    /// value 和 label 不同时才值得单独显示(开关的 0/1、输入框里的内容)。
    fn extra_value(&self) -> Option<&str> {
        let v = self.value.trim();
        (!v.is_empty() && !self.label.trim().is_empty() && v != self.label.trim()).then_some(v)
    }
}

/// 给 agent 看的元素:去掉看不见的、零大小的、没文字没 id 的容器,以及重复的。`screen` 是屏幕大小(点)。
pub fn visible(all: &[Element], screen: (f32, f32)) -> Vec<Element> {
    let (sw, sh) = screen;
    let mut out: Vec<Element> = Vec::new();
    for e in all {
        let f = e.frame;
        if f.w < 1.0 || f.h < 1.0 {
            continue;
        }
        // 完全在屏幕外(滚出去的列表行)
        if sw > 0.0 && sh > 0.0 && (f.x >= sw || f.y >= sh || f.x + f.w <= 0.0 || f.y + f.h <= 0.0) {
            continue;
        }
        let has_text = !e.text().is_empty() || !e.identifier.trim().is_empty();
        if !has_text && (!e.interactive() || e.is_container()) {
            continue;
        }
        if e.is_container() && !e.interactive() && e.identifier.trim().is_empty() {
            // 有 label 的容器(「App 本身」「某个分组」)多半和里面的文字重复,只在它自己有 id 时留
            continue;
        }
        if out.iter().any(|o| o.role == e.role && o.text() == e.text() && o.identifier == e.identifier && same_frame(&o.frame, &f)) {
            continue;
        }
        out.push(e.clone());
    }
    // 按屏幕上从上到下、从左到右排(树的顺序里导航栏标题常排在列表后面,读起来乱)
    out.sort_by(|a, b| screen_order(&a.frame, &b.frame));
    out
}

/// 屏幕阅读顺序:先比顶边(取整,同一行的几个按左右排),再比左边。
fn screen_order(a: &Rect, b: &Rect) -> std::cmp::Ordering {
    let (ay, by) = (a.y.round(), b.y.round());
    ay.partial_cmp(&by).unwrap_or(std::cmp::Ordering::Equal).then(a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
}

fn same_frame(a: &Rect, b: &Rect) -> bool {
    (a.x - b.x).abs() < 0.5 && (a.y - b.y).abs() < 0.5 && (a.w - b.w).abs() < 0.5 && (a.h - b.h).abs() < 0.5
}

/// 一行一个元素,省 token:`button "通用" #general_cell (201,402)`;
/// 不能用的加 `[disabled]`,value 和文字不同时加 `= "…"`。
pub fn line(e: &Element) -> String {
    let mut s = e.kind();
    let t = one_line(e.text(), 80);
    if !t.is_empty() {
        s.push_str(&format!(" {t:?}"));
    }
    if let Some(v) = e.extra_value() {
        s.push_str(&format!(" = {:?}", one_line(v, 40)));
    }
    if !e.identifier.trim().is_empty() {
        s.push_str(&format!(" #{}", e.identifier.trim()));
    }
    let (cx, cy) = e.frame.center();
    s.push_str(&format!(" ({cx:.0},{cy:.0})"));
    if !e.enabled {
        s.push_str(" [disabled]");
    }
    s
}

/// 整个外框,`sim_describe_ui` 查单点时用。
pub fn frame_text(e: &Element) -> String {
    let f = e.frame;
    format!("x={:.0} y={:.0} w={:.0} h={:.0}", f.x, f.y, f.w, f.h)
}

fn one_line(s: &str, max: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > max {
        format!("{}…", flat.chars().take(max).collect::<String>())
    } else {
        flat
    }
}

/// 按什么找元素。几个条件同时给时都要满足。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selector {
    /// 元素上的文字(label 或 value),不分大小写;先找完全相同的,没有再找包含的
    pub text: Option<String>,
    /// accessibilityIdentifier,完全相同
    pub id: Option<String>,
    /// 角色:`button` / `text` / `field` / `switch` …(也认 `AXButton` 这种原名)
    pub role: Option<String>,
}

impl Selector {
    pub fn is_empty(&self) -> bool {
        self.text.is_none() && self.id.is_none() && self.role.is_none()
    }

    /// 写进提示里的样子:`text="通用" role=button`
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(t) = &self.text {
            parts.push(format!("text={t:?}"));
        }
        if let Some(i) = &self.id {
            parts.push(format!("id={i:?}"));
        }
        if let Some(r) = &self.role {
            parts.push(format!("role={r}"));
        }
        parts.join(" ")
    }

    fn role_ok(&self, e: &Element) -> bool {
        let Some(r) = &self.role else { return true };
        let r = r.trim().to_lowercase();
        let r = r.strip_prefix("ax").unwrap_or(&r);
        e.kind() == r || e.bare_role().to_lowercase() == r || e.subrole.trim_start_matches("AX").to_lowercase() == r
    }

    fn id_ok(&self, e: &Element) -> bool {
        self.id.as_ref().is_none_or(|i| e.identifier.trim() == i.trim())
    }
}

#[derive(Debug, PartialEq)]
pub enum Found {
    One(Element),
    /// 不止一个符合的(已按屏幕位置从上到下排好)
    Many(Vec<Element>),
    /// 一个都没有;附上最接近的几个候选(可能为空)
    None(Vec<Element>),
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// 在元素里找。`index` 给了(从 0 数,按屏幕上从上到下、从左到右)就在多个匹配里取那一个。
///
/// 规则:先看完全相同的文字,没有再看包含的;多个匹配里只有一个能点时取能点的那个
/// (「通用」这一行的文字和整行按钮常常同时出现)。
pub fn find(elements: &[Element], sel: &Selector, index: Option<usize>) -> Found {
    let base: Vec<&Element> = elements.iter().filter(|e| sel.role_ok(e) && sel.id_ok(e)).collect();
    let mut hits: Vec<Element> = match &sel.text {
        None => base.iter().map(|e| (*e).clone()).collect(),
        Some(t) => {
            let t = norm(t);
            let exact: Vec<Element> = base
                .iter()
                .filter(|e| norm(&e.label) == t || (!e.value.is_empty() && norm(&e.value) == t))
                .map(|e| (*e).clone())
                .collect();
            if !exact.is_empty() {
                exact
            } else {
                base.iter()
                    .filter(|e| !t.is_empty() && (norm(&e.label).contains(&t) || norm(&e.value).contains(&t)))
                    .map(|e| (*e).clone())
                    .collect()
            }
        }
    };
    hits.sort_by(|a, b| screen_order(&a.frame, &b.frame));
    if hits.is_empty() {
        return Found::None(closest(elements, sel, 5));
    }
    if let Some(i) = index {
        return match hits.get(i) {
            Some(e) => Found::One(e.clone()),
            None => Found::Many(hits),
        };
    }
    if hits.len() == 1 {
        return Found::One(hits.remove(0));
    }
    // 文字和包着它的按钮叠在一起:只有一个能点的就是它;同一处叠着的几层也算一个
    let clickable: Vec<&Element> = hits.iter().filter(|e| e.interactive()).collect();
    if clickable.len() == 1 {
        return Found::One(clickable[0].clone());
    }
    if clickable.is_empty() && hits.windows(2).all(|w| w[0].frame.contains(w[1].frame.center().0, w[1].frame.center().1) || w[1].frame.contains(w[0].frame.center().0, w[0].frame.center().1)) {
        return Found::One(hits.remove(0));
    }
    Found::Many(hits)
}

/// 真正「像」的门槛:低于它的候选(「蓝牙」对「通用」)列出来只会误导。
const MIN_SIMILARITY: f32 = 0.34;

/// 和选择条件最像的几个元素(找不到时提示 agent)。按文字 / id 的相似度排,角色对得上的略靠前;
/// 只给了角色时没有可比的文字,返回空(调用方改列「界面上现在有什么」)。
pub fn closest(elements: &[Element], sel: &Selector, n: usize) -> Vec<Element> {
    let want = sel.text.as_deref().or(sel.id.as_deref()).map(norm).unwrap_or_default();
    if want.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(f32, &Element)> = elements
        .iter()
        .filter(|e| !e.text().is_empty() || !e.identifier.is_empty())
        .filter_map(|e| {
            let s = similarity(&want, &norm(e.text()))
                .max(similarity(&want, &norm(&e.label)))
                .max(similarity(&want, &norm(&e.value)))
                .max(similarity(&want, &norm(&e.identifier)));
            (s >= MIN_SIMILARITY).then(|| (s + if sel.role_ok(e) { 0.05 } else { 0.0 }, e))
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().take(n).map(|(_, e)| e.clone()).collect()
}

/// 0..1 的相似度:1 − 编辑距离 / 较长的长度;一方包含另一方时至少 0.6。
fn similarity(a: &str, b: &str) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let (ac, bc): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=bc.len()).collect();
    for (i, ca) in ac.iter().enumerate() {
        let mut cur = vec![i + 1; bc.len() + 1];
        for (j, cb) in bc.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    let s = 1.0 - prev[bc.len()] as f32 / ac.len().max(bc.len()) as f32;
    if a.contains(b) || b.contains(a) { s.max(0.6) } else { s }
}

/// 点一个元素该点哪儿:外框在屏幕内那部分的中心(半截在屏幕外的大元素,点中心会点到屏幕外)。
pub fn tap_point(e: &Element, screen: (f32, f32)) -> (f32, f32) {
    let f = e.frame;
    let (sw, sh) = screen;
    if sw <= 0.0 || sh <= 0.0 {
        return f.center();
    }
    let (x0, y0) = (f.x.max(0.0), f.y.max(0.0));
    let (x1, y1) = ((f.x + f.w).min(sw), (f.y + f.h).min(sh));
    if x1 <= x0 || y1 <= y0 {
        return f.center();
    }
    ((x0 + x1) / 2.0, (y0 + y1) / 2.0)
}

#[cfg(target_os = "macos")]
pub use crate::ax_read::{at_point, describe};

#[cfg(test)]
mod tests {
    use super::*;

    fn el(role: &str, label: &str, id: &str, x: f32, y: f32, w: f32, h: f32) -> Element {
        Element { role: role.into(), label: label.into(), identifier: id.into(), frame: Rect { x, y, w, h }, enabled: true, ..Default::default() }
    }

    fn settings() -> Vec<Element> {
        vec![
            el("AXApplication", "设置", "", 0.0, 0.0, 402.0, 874.0),
            el("AXHeading", "设置", "", 16.0, 100.0, 200.0, 40.0),
            el("AXButton", "通用", "com.apple.settings.general", 16.0, 380.0, 370.0, 44.0),
            el("AXStaticText", "通用", "", 60.0, 390.0, 60.0, 24.0),
            el("AXButton", "辅助功能", "", 16.0, 424.0, 370.0, 44.0),
            el("AXButton", "隐私与安全性", "", 16.0, 468.0, 370.0, 44.0),
            el("AXButton", "离屏", "", 16.0, 1200.0, 370.0, 44.0),
            el("AXGroup", "", "", 0.0, 0.0, 402.0, 300.0),
            el("AXButton", "", "", 0.0, 0.0, 0.0, 0.0),
        ]
    }

    #[test]
    fn 过滤掉容器_零大小_屏幕外() {
        let v = visible(&settings(), (402.0, 874.0));
        let names: Vec<String> = v.iter().map(|e| format!("{} {}", e.kind(), e.text())).collect();
        assert_eq!(names, ["heading 设置", "button 通用", "text 通用", "button 辅助功能", "button 隐私与安全性"]);
    }

    #[test]
    fn 重复的元素只留一个() {
        let mut all = settings();
        all.push(el("AXButton", "通用", "com.apple.settings.general", 16.0, 380.0, 370.0, 44.0));
        assert_eq!(visible(&all, (402.0, 874.0)).len(), 5);
    }

    #[test]
    fn 一行的格式() {
        let mut e = el("AXButton", "Wi-Fi", "wifi", 16.0, 380.0, 370.0, 44.0);
        e.value = "未连接".into();
        assert_eq!(line(&e), r#"button "Wi-Fi" = "未连接" #wifi (201,402)"#);
        let mut s = el("AXCheckBox", "飞行模式", "", 0.0, 0.0, 100.0, 40.0);
        s.value = "0".into();
        s.enabled = false;
        assert_eq!(line(&s), r#"switch "飞行模式" = "0" (50,20) [disabled]"#);
        let t = el("AXStaticText", "第一行\n第二行", "", 0.0, 0.0, 10.0, 10.0);
        assert_eq!(line(&t), r#"text "第一行 第二行" (5,5)"#);
    }

    #[test]
    fn 文字和按钮叠在一起时取按钮() {
        let v = visible(&settings(), (402.0, 874.0));
        let sel = Selector { text: Some("通用".into()), ..Default::default() };
        match find(&v, &sel, None) {
            Found::One(e) => assert_eq!(e.role, "AXButton"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn 完全相同优先于包含_不分大小写() {
        let v = vec![el("AXButton", "General Settings", "", 0.0, 0.0, 10.0, 10.0), el("AXButton", "general", "", 0.0, 50.0, 10.0, 10.0)];
        let sel = Selector { text: Some("General".into()), ..Default::default() };
        assert_eq!(find(&v, &sel, None), Found::One(v[1].clone()));
        let sel = Selector { text: Some("settings".into()), ..Default::default() };
        assert_eq!(find(&v, &sel, None), Found::One(v[0].clone()));
    }

    #[test]
    fn 多个匹配报歧义_给序号就取那个() {
        let v = vec![
            el("AXButton", "删除", "", 0.0, 300.0, 10.0, 10.0),
            el("AXButton", "删除", "", 0.0, 100.0, 10.0, 10.0),
        ];
        let sel = Selector { text: Some("删除".into()), ..Default::default() };
        match find(&v, &sel, None) {
            Found::Many(m) => assert_eq!(m[0].frame.y, 100.0, "按从上到下排"),
            other => panic!("{other:?}"),
        }
        assert_eq!(find(&v, &sel, Some(1)), Found::One(v[0].clone()));
        assert!(matches!(find(&v, &sel, Some(5)), Found::Many(_)));
    }

    #[test]
    fn 按id和角色找() {
        let v = visible(&settings(), (402.0, 874.0));
        let sel = Selector { id: Some("com.apple.settings.general".into()), ..Default::default() };
        assert!(matches!(find(&v, &sel, None), Found::One(e) if e.text() == "通用"));
        let sel = Selector { role: Some("heading".into()), ..Default::default() };
        assert!(matches!(find(&v, &sel, None), Found::One(e) if e.text() == "设置"));
        let sel = Selector { role: Some("AXStaticText".into()), text: Some("通用".into()), ..Default::default() };
        assert!(matches!(find(&v, &sel, None), Found::One(e) if e.role == "AXStaticText"));
    }

    #[test]
    fn 找不到时给最接近的候选() {
        let v = visible(&settings(), (402.0, 874.0));
        let sel = Selector { text: Some("隐私".into()), role: Some("switch".into()), ..Default::default() };
        match find(&v, &sel, None) {
            Found::None(c) => assert_eq!(c[0].text(), "隐私与安全性"),
            other => panic!("{other:?}"),
        }
        let sel = Selector { text: Some("辅助".into()), id: Some("nope".into()), ..Default::default() };
        assert!(matches!(find(&v, &sel, None), Found::None(c) if c[0].text() == "辅助功能"));
        // 一点都不像的不当候选(列出来只会误导);只给角色时没有可比的,也是空
        let sel = Selector { text: Some("蓝牙".into()), ..Default::default() };
        assert_eq!(find(&v, &sel, None), Found::None(vec![]));
        let sel = Selector { role: Some("slider".into()), ..Default::default() };
        assert_eq!(find(&v, &sel, None), Found::None(vec![]));
    }

    #[test]
    fn 清单按屏幕从上到下排() {
        let all = vec![
            el("AXButton", "下面", "", 0.0, 500.0, 100.0, 40.0),
            el("AXButton", "右", "", 200.0, 100.0, 100.0, 40.0),
            el("AXHeading", "标题", "", 0.0, 50.0, 100.0, 40.0),
            el("AXButton", "左", "", 0.0, 100.3, 100.0, 40.0),
        ];
        let v = visible(&all, (402.0, 874.0));
        let names: Vec<&str> = v.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(names, ["标题", "左", "右", "下面"]);
    }

    #[test]
    fn 点击点落在屏幕内的部分() {
        let e = el("AXButton", "x", "", 0.0, 800.0, 400.0, 100.0);
        assert_eq!(tap_point(&e, (402.0, 874.0)), (200.0, 837.0));
        let e = el("AXButton", "x", "", 10.0, 10.0, 20.0, 20.0);
        assert_eq!(tap_point(&e, (402.0, 874.0)), (20.0, 20.0));
        assert_eq!(tap_point(&e, (0.0, 0.0)), (20.0, 20.0));
    }

    #[test]
    fn 相似度() {
        assert!(similarity("general", "general") > 0.99);
        assert!(similarity("genral", "general") > 0.8);
        assert!(similarity("通用", "通用设置") >= 0.6);
        assert_eq!(similarity("", "x"), 0.0);
    }
}
