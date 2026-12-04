//! Claude Code 会话记录(jsonl)里的一行 → 可回放的对话条目。
//!
//! jsonl 每行一条记录,其中 assistant / user 记录的 `message.content` 是内容块数组
//! (实测每行最多一个有意义的块):assistant 的文字或工具调用,user 回灌的工具结果。
//! 本模块把它们解析出来,再归并成对话条目 —— 连续文字合成一个气泡,工具结果回填到
//! 对应的工具调用上。真人提问、元信息的判定在 [`crate::claude_sessions`]。

use serde_json::Value;
use std::path::Path;

/// 一行里有意义的那个内容块。
#[derive(Debug, Clone)]
pub enum Block {
    /// assistant 的一段文字
    Text(String),
    /// assistant 发起的工具调用
    ToolUse { id: String, name: String, input: Value },
    /// 工具结果(以 user 消息回灌)
    ToolResult { tool_use_id: String, content: String, is_error: bool },
}

/// 解析一行。**永不 panic**:格式不认识、没有有意义的块就是 `None` —— 记录格式随
/// Claude Code 版本漂移,不认识的行不该让回放失败。
pub fn parse_line(line: &str) -> Option<Block> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let blocks = v.get("message")?.get("content")?.as_array()?;
    let str_of = |b: &Value, k: &str| b.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match v.get("type")?.as_str()? {
        "assistant" => blocks.iter().find_map(|b| match b.get("type")?.as_str()? {
            "text" => {
                let t = str_of(b, "text");
                (!t.trim().is_empty()).then_some(Block::Text(t))
            }
            "tool_use" => Some(Block::ToolUse {
                id: str_of(b, "id"),
                name: str_of(b, "name"),
                input: b.get("input").cloned().unwrap_or(Value::Null),
            }),
            _ => None,
        }),
        "user" => blocks.iter().find_map(|b| {
            (b.get("type")?.as_str()? == "tool_result").then(|| Block::ToolResult {
                tool_use_id: str_of(b, "tool_use_id"),
                content: content_to_text(b.get("content")),
                is_error: b.get("is_error").and_then(Value::as_bool).unwrap_or(false),
            })
        }),
        _ => None,
    }
}

/// tool_result 的 content 可能是字符串,也可能是 block 数组 —— 都压成文本。
fn content_to_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// 一次工具调用的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    /// 还没见到结果(解析到一半时的中间态;整段读完仍没有结果的会改成 Interrupted)
    Running,
    Ok,
    Failed,
    /// 结果始终没回来:会话在它执行时结束了
    Interrupted,
}

#[derive(Debug, Clone)]
pub struct ToolCall {
    /// `tool_use_id`,结果回来时靠它找回这条
    pub id: String,
    pub name: String,
    /// 人话摘要,与工作台卡片同一套措辞
    pub summary: String,
    pub status: ToolStatus,
    /// 工具输出(截断后的),展开时显示
    pub result: String,
    /// 该调用操作的文件(相对仓库根)。有值时展开的详情里给一个「打开文件」入口
    pub file: Option<String>,
    /// 改动的行级 hunk(Edit/Write/MultiEdit),用与 Diff 面板同一套引擎算出来
    pub hunks: Vec<crate::diff::DiffHunk>,
}

/// 对话里的一条。
#[derive(Debug, Clone)]
pub enum ChatEntry {
    User(String),
    Assistant(String),
    Tool(ToolCall),
    /// 提示性的一行(比如「上下文已压缩」)
    Notice(String),
}

/// 工具输出留多长。刷屏的构建日志没必要整段进对话 —— 要的是「它干了什么、成没成」。
const MAX_TOOL_RESULT: usize = 600;

/// 把一个内容块归并进对话;返回是否发生了变化。
/// - **连续的 assistant 文字合并进同一个气泡** —— 一段话常被拆成多条记录;
/// - **工具结果回填到对应的工具调用上**(靠 `tool_use_id`),而不是新起一条。
pub fn apply(entries: &mut Vec<ChatEntry>, block: &Block, cwd: &Path) -> bool {
    match block {
        Block::Text(t) => {
            if let Some(ChatEntry::Assistant(prev)) = entries.last_mut() {
                prev.push('\n');
                prev.push_str(t);
            } else {
                entries.push(ChatEntry::Assistant(t.clone()));
            }
            true
        }
        Block::ToolUse { id, name, input } => {
            entries.push(ChatEntry::Tool(ToolCall {
                id: id.clone(),
                name: name.clone(),
                summary: crate::agent::tool_summary(name, input, cwd),
                status: ToolStatus::Running,
                result: String::new(),
                file: touched_file(input, cwd),
                hunks: edit_hunks(name, input),
            }));
            true
        }
        Block::ToolResult { tool_use_id, content, is_error } => {
            // 从后往前找:同一个 id 只会有一条,后面的更可能是它
            for e in entries.iter_mut().rev() {
                if let ChatEntry::Tool(t) = e {
                    if &t.id == tool_use_id {
                        t.status = if *is_error { ToolStatus::Failed } else { ToolStatus::Ok };
                        t.result = clip(content, MAX_TOOL_RESULT);
                        return true;
                    }
                }
            }
            false
        }
    }
}

/// 从工具入参算出这次改动的行级 hunk。只对改文件的工具有意义;
/// 入参里没有内容(或内容过大)就返回空,只显示摘要。
fn edit_hunks(tool: &str, input: &Value) -> Vec<crate::diff::DiffHunk> {
    /// 单次调用参与 diff 的文本上限。agent 偶尔会整体重写大文件,算得慢也没法看
    const MAX: usize = 64 * 1024;
    let str_of = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("");

    let pairs: Vec<(&str, &str)> = match tool {
        "Edit" => vec![(str_of("old_string"), str_of("new_string"))],
        // 新建文件:整份内容都是新增
        "Write" => vec![("", str_of("content"))],
        // MultiEdit 是一串 Edit,逐条算完拼在一起
        "MultiEdit" => input
            .get("edits")
            .and_then(Value::as_array)
            .map(|es| {
                es.iter()
                    .map(|e| {
                        (
                            e.get("old_string").and_then(Value::as_str).unwrap_or(""),
                            e.get("new_string").and_then(Value::as_str).unwrap_or(""),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => return vec![],
    };

    pairs
        .into_iter()
        .filter(|(o, n)| !(o.is_empty() && n.is_empty()) && o.len() + n.len() <= MAX)
        .flat_map(|(o, n)| crate::diff::line_hunks(o, n).0)
        .collect()
}

/// 从工具入参里取出它操作的文件,转成相对仓库根的路径。
/// 仓库外的路径返回 `None` —— 文件树里没有它,给了入口也跳不过去。
fn touched_file(input: &Value, cwd: &Path) -> Option<String> {
    let p = input.get("file_path").and_then(Value::as_str)?;
    let rel = Path::new(p).strip_prefix(cwd).ok()?;
    let s = rel.to_string_lossy().to_string();
    (!s.is_empty()).then_some(s)
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    s.chars().take(max).collect::<String>() + "…(输出已截断)"
}

// ── 排成终端文本:回放用,样子跟 Claude Code 自己在终端里的一致 ─────────────

/// 一个工具结果最多显示几行(其余折成「… 还有 N 行」)
const RESULT_LINES: usize = 6;
/// 一次改动的 diff 最多显示几行
const DIFF_LINES: usize = 40;

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";

/// 把对话排成带颜色的终端文本(SGR + `\r\n` 换行),喂给只显示的终端。
/// 长行不手动折 —— 交给终端按当前宽度折,窗口变宽变窄时它会重新折。
pub fn to_ansi(entries: &[ChatEntry]) -> String {
    let mut out = String::new();
    for e in entries {
        match e {
            ChatEntry::User(t) => block(&mut out, &format!("{BOLD}❯{RESET} "), BOLD, t),
            ChatEntry::Assistant(t) => block(&mut out, "⏺ ", "", t),
            ChatEntry::Notice(t) => block(&mut out, &format!("{DIM}※{RESET} "), DIM, t),
            ChatEntry::Tool(t) => tool(&mut out, t),
        }
        out.push_str("\r\n");
    }
    out
}

/// 一段多行文字:第一行带前缀,后面的行缩进对齐。
fn block(out: &mut String, prefix: &str, style: &str, text: &str) {
    for (i, line) in clean(text).lines().enumerate() {
        out.push_str(if i == 0 { prefix } else { "  " });
        out.push_str(style);
        out.push_str(line);
        out.push_str(RESET);
        out.push_str("\r\n");
    }
}

fn tool(out: &mut String, t: &ToolCall) {
    // 圆点颜色表示结果:绿成功、红失败、灰没等到结果
    let dot = match t.status {
        ToolStatus::Ok => "\x1b[32m",
        ToolStatus::Failed => "\x1b[31m",
        ToolStatus::Running | ToolStatus::Interrupted => DIM,
    };
    out.push_str(&format!("{dot}⏺{RESET} {BOLD}{}{RESET}\r\n", clean(&t.summary)));

    let mut lines: Vec<String> = Vec::new();
    if !t.hunks.is_empty() {
        for h in &t.hunks {
            lines.extend(h.old_lines.iter().map(|l| format!("\x1b[31m- {}{RESET}", clean(l))));
            lines.extend(h.new_lines.iter().map(|l| format!("\x1b[32m+ {}{RESET}", clean(l))));
        }
        truncate(&mut lines, DIFF_LINES);
    } else if !t.result.trim().is_empty() {
        lines = clean(&t.result).lines().map(|l| format!("{DIM}{l}{RESET}")).collect();
        truncate(&mut lines, RESULT_LINES);
    } else if t.status == ToolStatus::Interrupted {
        lines.push(format!("{DIM}(没有结果:会话在它执行时结束了){RESET}"));
    }
    for (i, l) in lines.iter().enumerate() {
        out.push_str(if i == 0 { "  ⎿  " } else { "     " });
        out.push_str(l);
        out.push_str("\r\n");
    }
}

fn truncate(lines: &mut Vec<String>, max: usize) {
    if lines.len() > max {
        let more = lines.len() - max;
        lines.truncate(max);
        lines.push(format!("{DIM}… 还有 {more} 行{RESET}"));
    }
}

/// 去掉内容里的控制字符和转义序列:工具输出里常带颜色码,混进来的光标移动、清屏会把
/// 回放的排版搞乱。保留换行和 tab。
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                // CSI:ESC [ 参数… 结束字节(0x40–0x7e);其他 ESC 序列只吃掉下一个字符
                if chars.next_if_eq(&'[').is_some() {
                    while let Some(x) = chars.next() {
                        if ('\x40'..='\x7e').contains(&x) {
                            break;
                        }
                    }
                } else {
                    chars.next();
                }
            }
            '\n' | '\t' => out.push(c),
            '\r' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn 条目(entries: &[ChatEntry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match e {
                ChatEntry::User(t) => format!("U:{t}"),
                ChatEntry::Assistant(t) => format!("A:{t}"),
                ChatEntry::Tool(t) => format!("T:{}({:?})", t.summary, t.status),
                ChatEntry::Notice(t) => format!("N:{t}"),
            })
            .collect()
    }

    fn tool_use(id: &str, name: &str, input: Value) -> Block {
        Block::ToolUse { id: id.into(), name: name.into(), input }
    }

    #[test]
    fn 解析文字与工具调用() {
        let text = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"好的"}]}}"#;
        assert!(matches!(parse_line(text), Some(Block::Text(t)) if t == "好的"));
        let tool = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#;
        assert!(matches!(parse_line(tool), Some(Block::ToolUse { name, .. }) if name == "Bash"));
        // 只有空白文字的块不算
        let blank = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"  "}]}}"#;
        assert!(parse_line(blank).is_none());
    }

    #[test]
    fn 解析工具结果_两种_content_形态() {
        let s = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"out","is_error":false}]}}"#;
        assert!(matches!(parse_line(s), Some(Block::ToolResult { content, is_error: false, .. }) if content == "out"));
        let arr = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"a"},{"type":"text","text":"b"}],"is_error":true}]}}"#;
        assert!(matches!(parse_line(arr), Some(Block::ToolResult { content, is_error: true, .. }) if content == "a\nb"));
    }

    #[test]
    fn 连续文字合并进同一个气泡() {
        let mut e = vec![];
        let cwd = Path::new("/repo");
        apply(&mut e, &Block::Text("第一段".into()), cwd);
        apply(&mut e, &Block::Text("第二段".into()), cwd);
        assert_eq!(条目(&e), vec!["A:第一段\n第二段"]);
    }

    #[test]
    fn 工具结果回填到对应条目而不是新起一条() {
        let mut e = vec![];
        let cwd = Path::new("/repo");
        apply(&mut e, &tool_use("t1", "Bash", json!({"command": "cargo test"})), cwd);
        assert_eq!(条目(&e), vec!["T:$ cargo test(Running)"]);
        apply(&mut e, &Block::ToolResult { tool_use_id: "t1".into(), content: "ok".into(), is_error: false }, cwd);
        assert_eq!(条目(&e), vec!["T:$ cargo test(Ok)"], "结果应回填,不该新增条目");
        let ChatEntry::Tool(t) = &e[0] else { panic!() };
        assert_eq!(t.result, "ok");
    }

    #[test]
    fn 找不到对应工具的结果不改变历史() {
        let mut e = vec![ChatEntry::Assistant("hi".into())];
        let block = Block::ToolResult { tool_use_id: "不存在".into(), content: "x".into(), is_error: false };
        assert!(!apply(&mut e, &block, Path::new("/repo")));
        assert_eq!(e.len(), 1);
    }

    #[test]
    fn edit_工具算出行级改动() {
        let mut e = vec![];
        let input = json!({
            "file_path": "/repo/a.rs",
            "old_string": "fn a() {}\nfn keep() {}",
            "new_string": "fn a(x: u8) {}\nfn keep() {}",
        });
        apply(&mut e, &tool_use("t1", "Edit", input), Path::new("/repo"));
        let ChatEntry::Tool(t) = &e[0] else { panic!() };
        let h = &t.hunks[0];
        assert_eq!(h.old_lines, vec!["fn a() {}"]);
        assert_eq!(h.new_lines, vec!["fn a(x: u8) {}"]);
    }

    #[test]
    fn write_工具视为整份新增() {
        let mut e = vec![];
        apply(&mut e, &tool_use("t1", "Write", json!({"file_path": "/repo/n.rs", "content": "a\nb\n"})), Path::new("/repo"));
        let ChatEntry::Tool(t) = &e[0] else { panic!() };
        let added: usize = t.hunks.iter().map(|h| h.new_lines.len()).sum();
        let removed: usize = t.hunks.iter().map(|h| h.old_lines.len()).sum();
        assert_eq!((added, removed), (2, 0));
    }

    #[test]
    fn 非改文件的工具与超大改动不算_diff() {
        let mut e = vec![];
        let cwd = Path::new("/repo");
        apply(&mut e, &tool_use("t1", "Bash", json!({"command": "ls"})), cwd);
        let big = "x\n".repeat(40_000); // 80KB > 上限
        apply(&mut e, &tool_use("t2", "Write", json!({"file_path": "/repo/big.rs", "content": big})), cwd);
        for x in &e {
            let ChatEntry::Tool(t) = x else { panic!() };
            assert!(t.hunks.is_empty());
        }
    }

    #[test]
    fn 记住工具操作的文件_仓库外的不记() {
        let mut e = vec![];
        let cwd = Path::new("/repo");
        apply(&mut e, &tool_use("t1", "Edit", json!({"file_path": "/repo/src/a.rs"})), cwd);
        apply(&mut e, &tool_use("t2", "Edit", json!({"file_path": "/somewhere/else.rs"})), cwd);
        let f = |i: usize| match &e[i] {
            ChatEntry::Tool(t) => t.file.clone(),
            _ => None,
        };
        assert_eq!(f(0), Some("src/a.rs".to_string()));
        assert_eq!(f(1), None, "仓库外的文件树里没有,不该给入口");
    }

    #[test]
    fn 超长工具输出被截断() {
        let mut e = vec![];
        let cwd = Path::new("/repo");
        apply(&mut e, &tool_use("t1", "Bash", json!({"command": "x"})), cwd);
        apply(&mut e, &Block::ToolResult { tool_use_id: "t1".into(), content: "字".repeat(5000), is_error: false }, cwd);
        let ChatEntry::Tool(t) = &e[0] else { panic!() };
        assert!(t.result.chars().count() < 700, "应截断");
        assert!(t.result.ends_with("(输出已截断)"));
    }

    #[test]
    fn 排成终端文本_提问回复工具各有前缀() {
        let mut e = vec![ChatEntry::User("改一下\n第二行".into())];
        let cwd = Path::new("/repo");
        apply(&mut e, &Block::Text("好的".into()), cwd);
        apply(&mut e, &tool_use("t1", "Bash", json!({"command": "cargo test"})), cwd);
        apply(&mut e, &Block::ToolResult { tool_use_id: "t1".into(), content: "ok".into(), is_error: false }, cwd);
        let plain = strip(&to_ansi(&e));
        assert_eq!(plain, "❯ 改一下\n  第二行\n\n⏺ 好的\n\n⏺ $ cargo test\n  ⎿  ok\n\n");
    }

    #[test]
    fn 排版时清掉工具输出里的转义序列并截断长输出() {
        let mut e = vec![];
        let cwd = Path::new("/repo");
        apply(&mut e, &tool_use("t1", "Bash", json!({"command": "x"})), cwd);
        let noisy = format!("\x1b[31mred\x1b[0m\x1b[2J{}", (1..=10).map(|i| format!("\nl{i}")).collect::<String>());
        apply(&mut e, &Block::ToolResult { tool_use_id: "t1".into(), content: noisy, is_error: true }, cwd);
        let plain = strip(&to_ansi(&e));
        assert!(plain.contains("⎿  red\n"), "颜色码和清屏被去掉:{plain}");
        assert!(plain.contains("… 还有 5 行"), "6 行之后折起来:{plain}");
    }

    /// 去掉我们自己加的 SGR,`\r\n` 换成 `\n`,方便断言
    fn strip(s: &str) -> String {
        clean(s).replace("\r\n", "\n")
    }

    #[test]
    fn 垃圾输入一律忽略而不是崩掉() {
        for bad in ["", "   ", "not json", "{}", "[]", r#"{"type":"未来的新类型"}"#, r#"{"type":"assistant"}"#,
                    r#"{"type":"system","subtype":"init"}"#] {
            assert!(parse_line(bad).is_none(), "{bad:?} 应被忽略");
        }
    }
}
