//! 终端时间线协议(docs/mobile.md 第八节):`WS /api/tl/<tab>`。
//!
//! 这里只定义消息长什么样(拼 JSON、解析手机发来的),会话逻辑(什么时候推、推给谁)在界面进程里。
//!
//! 电脑 → 手机:
//! - `init`:接上时一次。实时区整屏(`d`,给 xterm.js 的 ANSI)、列 × 行、目录(`first` 起每个已满块的指纹 `fps`、
//!   一共多少行 `total`、提问所在行 `anchors`),以及最后那个没满的块里的行(`tail`,从 `tail_from` 起)。
//! - `live`:手机停在底部(跟随)时推:实时区的变化 `d`、新定稿的行 `add`(从 `from` 起)、新满的块的指纹、新的锚点;
//!   `shown` = 从这一行起的历史此刻也在实时区里(屏幕变高时被拉回去的),手机把它们从历史区藏起来(`init` 里也有)。
//!   合批、限频,一条里什么都可能有也可能没有。
//! - `more`:手机往上翻着(不跟随)时,只说「一共多少行了」,每秒最多一条。
//! - `blocks`:回手机要的块:`[{i, fp, lines}]`。`range`:回一段没满块的行。
//! - `title` / `exit`。
//!
//! `init` / `live` 都带 `own`:终端此刻是不是按**这台手机**的尺寸(谁最后在用按谁,见 gpui-term 的 `size_owner`)。
//! 默认是 `false`(手机看终端不影响电脑):`cols` × `rows` 是电脑(或别的手机)的,手机按宽度缩放显示。
//! 手机上打开「用手机尺寸」才发 `resize`(之后 `own` 变 `true`);关掉发 `release`。电脑上点了 / 按了键会收回(`own` 变回 `false`)。
//!
//! 手机 → 电脑:`follow {on, have}`、`blocks {ids}`、`range {from, to}`、`in {d}`、`resize {cols, rows}`、`release`。
//!
//! 一行 = `[文字, 样式段…]`,样式段是扁平的 5 元组(起点、长度按 UTF-16,前景、背景、标记),只记非默认样式。

use serde_json::{json, Value};

/// 一次 `range` 最多给多少行。
pub const RANGE_MAX: u64 = 1024;
/// 一次最多要多少块。
pub const BLOCKS_MAX: usize = 16;

/// 一行(借用,省得拷贝)。
pub struct LineRef<'a> {
    pub text: &'a str,
    pub spans: &'a [[i32; 5]],
}

pub fn line_json(l: &LineRef) -> Value {
    let mut v = Vec::with_capacity(1 + l.spans.len() * 5);
    v.push(Value::from(l.text));
    for s in l.spans {
        v.extend(s.iter().map(|&x| Value::from(x)));
    }
    Value::Array(v)
}

fn lines_json<'a>(lines: impl IntoIterator<Item = LineRef<'a>>) -> Value {
    Value::Array(lines.into_iter().map(|l| line_json(&l)).collect())
}

/// 接上时的第一条。
pub struct Init<'a, L: IntoIterator<Item = LineRef<'a>>> {
    pub d: String,
    pub cols: u16,
    pub rows: u16,
    /// 程序在备用屏里(vim、全屏模式的 Claude Code):时间线停着,手机提示「这时往上翻看不到历史」
    pub alt: bool,
    /// 开远程访问之前起的 Claude Code(全屏渲染,回滚区为空):手机的空状态说「重开一个就能翻历史」
    pub pre_remote: bool,
    pub title: String,
    pub first: u64,
    pub total: u64,
    pub fps: Vec<String>,
    pub anchors: Vec<u64>,
    pub tail_from: u64,
    pub tail: L,
    /// 从这一行起的历史此刻也在实时区里(屏幕变高时被拉回去的),手机先藏起来
    pub shown: u64,
    /// 终端此刻按这台手机的尺寸(见模块说明)
    pub own: bool,
}

pub fn init<'a, L: IntoIterator<Item = LineRef<'a>>>(m: Init<'a, L>) -> Value {
    json!({
        "t": "init", "v": 1, "d": m.d, "cols": m.cols, "rows": m.rows, "alt": m.alt, "pre_remote": m.pre_remote, "title": m.title,
        "first": m.first, "total": m.total, "fps": m.fps, "anchors": m.anchors,
        "tail_from": m.tail_from, "tail": lines_json(m.tail), "shown": m.shown, "own": m.own,
    })
}

/// 跟随时的一次推送。全是空的就不该发(调用方先看 [`Live::is_empty`])。
#[derive(Default)]
pub struct Live<'a> {
    pub d: Option<String>,
    pub cols: u16,
    pub rows: u16,
    pub alt: bool,
    pub from: u64,
    pub add: Vec<LineRef<'a>>,
    pub total: u64,
    /// 新满的块的指纹:块号从 `fps_from` 起
    pub fps_from: u64,
    pub fps: Vec<String>,
    pub anchors: Vec<u64>,
    pub shown: u64,
    /// 终端此刻按这台手机的尺寸(见模块说明)
    pub own: bool,
}

impl Live<'_> {
    pub fn is_empty(&self) -> bool {
        self.d.is_none() && self.add.is_empty() && self.fps.is_empty() && self.anchors.is_empty()
    }
}

pub fn live(m: Live) -> Value {
    let mut v = json!({ "t": "live", "cols": m.cols, "rows": m.rows, "alt": m.alt, "total": m.total, "shown": m.shown, "own": m.own });
    let o = v.as_object_mut().unwrap();
    if let Some(d) = m.d {
        o.insert("d".into(), d.into());
    }
    if !m.add.is_empty() {
        o.insert("from".into(), m.from.into());
        o.insert("add".into(), lines_json(m.add));
    }
    if !m.fps.is_empty() {
        o.insert("fps_from".into(), m.fps_from.into());
        o.insert("fps".into(), m.fps.into());
    }
    if !m.anchors.is_empty() {
        o.insert("anchors".into(), m.anchors.into());
    }
    v
}

pub fn more(total: u64) -> Value {
    json!({ "t": "more", "total": total })
}

/// 一块:(块号, 指纹, 行)。
pub fn blocks<'a>(list: impl IntoIterator<Item = (u64, String, Vec<LineRef<'a>>)>) -> Value {
    let list: Vec<Value> = list.into_iter().map(|(i, fp, lines)| json!({ "i": i, "fp": fp, "lines": lines_json(lines) })).collect();
    json!({ "t": "blocks", "list": list })
}

pub fn range<'a>(from: u64, lines: impl IntoIterator<Item = LineRef<'a>>) -> Value {
    json!({ "t": "range", "from": from, "lines": lines_json(lines) })
}

pub fn title(s: &str) -> Value {
    json!({ "t": "title", "s": s })
}

pub fn exit() -> Value {
    json!({ "t": "exit" })
}

/// 手机发来的。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TlIn {
    /// 停在底部(看得到实时区)= 跟随;`have` = 手机手上连续的行已经到哪一行(不含)
    Follow { on: bool, have: Option<u64> },
    Blocks(Vec<u64>),
    Range { from: u64, to: u64 },
    Input(String),
    Resize { cols: u16, rows: u16 },
    Release,
}

/// 解析手机发来的一条;不认识 / 不合法返回 None(忽略,不断开)。
pub fn parse(text: &str) -> Option<TlIn> {
    let v: Value = serde_json::from_str(text).ok()?;
    let n = |k: &str| v.get(k).and_then(Value::as_u64);
    Some(match v.get("t")?.as_str()? {
        "follow" => TlIn::Follow { on: v.get("on")?.as_bool()?, have: n("have") },
        "blocks" => {
            let ids: Vec<u64> = v.get("ids")?.as_array()?.iter().filter_map(Value::as_u64).take(BLOCKS_MAX).collect();
            TlIn::Blocks(ids)
        }
        "range" => {
            let (from, to) = (n("from")?, n("to")?);
            if to < from {
                return None;
            }
            // from 是手机给的任意 u64:加法要饱和,不然 from 接近 u64::MAX 时溢出(调试版 panic、正式版绕回)
            TlIn::Range { from, to: to.min(from.saturating_add(RANGE_MAX)) }
        }
        "in" => TlIn::Input(v.get("d")?.as_str()?.to_string()),
        "resize" => TlIn::Resize { cols: n("cols")?.clamp(10, 500) as u16, rows: n("rows")?.clamp(4, 200) as u16 },
        "release" => TlIn::Release,
        _ => return None,
    })
}

/// 一条时间线连接。Drop = 手机断开(实现方放手尺寸、停止推送)。
pub trait TlConn: Send {
    fn recv(&self, m: TlIn);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 行的编码是扁平数组() {
        let spans = [[3, 2, 1, -1, 129]];
        let v = line_json(&LineRef { text: "ok 红色", spans: &spans });
        assert_eq!(v, json!(["ok 红色", 3, 2, 1, -1, 129]));
        assert_eq!(line_json(&LineRef { text: "", spans: &[] }), json!([""]));
    }

    #[test]
    fn live_只带有的字段() {
        let v = live(Live { cols: 40, rows: 20, total: 7, ..Default::default() });
        assert_eq!(v, json!({ "t": "live", "cols": 40, "rows": 20, "alt": false, "total": 7, "shown": 0, "own": false }));
        let spans: [[i32; 5]; 0] = [];
        let m = Live { d: Some("x".into()), cols: 1, rows: 1, from: 5, add: vec![LineRef { text: "a", spans: &spans }], total: 6, ..Default::default() };
        assert!(!m.is_empty());
        let v = live(m);
        assert_eq!(v["from"], 5);
        assert_eq!(v["add"], json!([["a"]]));
        assert!(v.get("fps").is_none());
        // 终端此刻按不按这台手机的尺寸(谁最后在用按谁)
        assert_eq!(live(Live { own: true, ..Default::default() })["own"], true);
    }

    #[test]
    fn 解析手机发来的() {
        assert_eq!(parse(r#"{"t":"follow","on":true,"have":12}"#), Some(TlIn::Follow { on: true, have: Some(12) }));
        assert_eq!(parse(r#"{"t":"follow","on":false}"#), Some(TlIn::Follow { on: false, have: None }));
        let many: Vec<u64> = (0..100).collect();
        assert_eq!(parse(&json!({"t":"blocks","ids":many}).to_string()), Some(TlIn::Blocks((0..BLOCKS_MAX as u64).collect())));
        assert_eq!(parse(r#"{"t":"range","from":10,"to":5000}"#), Some(TlIn::Range { from: 10, to: 10 + RANGE_MAX }));
        assert_eq!(parse(r#"{"t":"range","from":10,"to":5}"#), None);
        assert_eq!(parse(r#"{"t":"resize","cols":1,"rows":9999}"#), Some(TlIn::Resize { cols: 10, rows: 200 }));
        assert_eq!(parse(r#"{"t":"in","d":"ls\r"}"#), Some(TlIn::Input("ls\r".into())));
        assert_eq!(parse(r#"{"t":"nope"}"#), None);
        assert_eq!(parse("garbage"), None);
    }

    #[test]
    fn 解析_极端数字与畸形输入不panic() {
        let max = u64::MAX;
        assert_eq!(parse(&format!(r#"{{"t":"range","from":{max},"to":{max}}}"#)), Some(TlIn::Range { from: max, to: max }));
        assert_eq!(parse(&format!(r#"{{"t":"range","from":{},"to":{max}}}"#, max - 1)), Some(TlIn::Range { from: max - 1, to: max }));
        assert_eq!(parse(&format!(r#"{{"t":"resize","cols":{max},"rows":{max}}}"#)), Some(TlIn::Resize { cols: 500, rows: 200 }));
        for bad in [
            r#"{"t":"range","from":-1,"to":5}"#,
            r#"{"t":"range","from":1.5,"to":5}"#,
            r#"{"t":"range","from":1e30,"to":5}"#,
            r#"{"t":"follow","on":"yes"}"#,
            r#"{"t":"blocks","ids":"x"}"#,
            r#"{"t":"in","d":5}"#,
            r#"{"t":null}"#,
            r#"[]"#,
            r#""#,
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        // 很深的嵌套(serde_json 有递归上限,返回错误而不是栈溢出)
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(parse(&deep), None);
        assert_eq!(parse(r#"{"t":"blocks","ids":[1,"a",-3,2.5,4]}"#), Some(TlIn::Blocks(vec![1, 4])));
    }
}
