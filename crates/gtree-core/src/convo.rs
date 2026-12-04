//! 会话记录(Claude Code 的 jsonl)→ 手机对话视图要的事件(todo B15)。
//!
//! 三件事:
//! - [`parse_line`]:一行记录 → 0..n 个 [`ConvoEvent`]。**最外层 `type` 只走白名单**:
//!   `user` / `assistant` / `system` 的几种 subtype / `attachment` 的 `queued_command`。
//!   `api-request*`(请求原文)、hook 注入、`file-history-snapshot` 等一律跳过;
//!   `toolUseResult`(Edit 的结果带整份文件)根本不读。认不出的静默跳过,永不 panic。
//! - [`Tail`]:按字节偏移增量读(只读到最后一个换行,半行留到下次;文件变短 = 被重写,`epoch + 1` 从头来)。
//! - [`start_of_last_turns`]:从文件末尾往回扫,找到「倒数第 N 次真人提问」那一行的偏移 ——
//!   大会话(几十 MB)接上时只读最后几轮。
//!
//! 事件里只放渲染要的东西,状态文字(「正在运行 xxx」)在手机上按语言拼。`Debug` 手写成只打印类型和长度,
//! 日志里不可能出现正文。

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::Value;
use std::borrow::Cow;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// 工具输出预览最多几行 / 几个字符(全文点开才取)。
const PREVIEW_LINES: usize = 6;
const PREVIEW_CHARS: usize = 600;
/// Bash 命令原文最多保留几个字符。
const DETAIL_CHARS: usize = 400;

/// 对话里的一件事。`id` 在一个会话里唯一且稳定(手机按它去重);`off` 是这一行**结束**处的字节偏移(续传游标)。
#[derive(Clone, PartialEq)]
pub struct ConvoEvent {
    pub id: String,
    pub off: u64,
    /// 记录里的时间(ISO 8601 原文),没有就空
    pub ts: String,
    pub kind: EventKind,
}

#[derive(Clone, PartialEq)]
pub enum EventKind {
    /// 你说的话。`queued` = 它干活时插的话(排队送进去的)
    User { text: String, images: usize, queued: bool },
    /// 回答的一段(Markdown 原文)
    Text { md: String },
    /// 想了一下(原文大多不写进记录,只有用时)
    Thinking { ms: u64 },
    /// 开始调一个工具
    ToolStart(ToolStart),
    /// 工具做完了(按 `call` 对回 [`EventKind::ToolStart`])
    ToolEnd(ToolEnd),
    /// 这一轮结束,用了多久
    TurnDone { ms: u64 },
    Notice(Notice),
}

#[derive(Clone, PartialEq)]
pub struct ToolStart {
    pub call: String,
    /// 工具名原样(`Bash` / `Read` / `AskUserQuestion` …),手机按它挑图标和动词
    pub tool: String,
    /// 一行摘要的参数:Bash 的说明(没有就命令)、文件路径、搜索词……
    pub title: String,
    /// 补充:Bash 的命令原文(截断过)
    pub detail: String,
    /// `AskUserQuestion` 的题目
    pub questions: Vec<Question>,
}

#[derive(Clone, PartialEq)]
pub struct Question {
    pub question: String,
    pub header: String,
    pub options: Vec<(String, String)>,
}

#[derive(Clone, PartialEq)]
pub struct ToolEnd {
    pub call: String,
    pub ok: bool,
    /// 输出的前几行
    pub preview: String,
    /// 输出一共几行
    pub lines: usize,
    /// `AskUserQuestion` 的回答:(题目, 选的 / 写的)
    pub answers: Vec<(String, String)>,
}

#[derive(Clone, PartialEq)]
pub enum Notice {
    /// 你打断了这一轮
    Interrupted,
    /// 后台任务 / 子 agent 做完了(摘要原文)
    TaskDone(String),
    /// 你离开期间的摘要
    Recap(String),
}

impl std::fmt::Debug for ConvoEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ConvoEvent({} @{} ", self.id, self.off)?;
        match &self.kind {
            EventKind::User { text, images, queued } => write!(f, "User len={} images={images} queued={queued}", text.len()),
            EventKind::Text { md } => write!(f, "Text len={}", md.len()),
            EventKind::Thinking { ms } => write!(f, "Thinking {ms}ms"),
            EventKind::ToolStart(t) => write!(f, "ToolStart {} call={} title_len={}", t.tool, t.call, t.title.len()),
            EventKind::ToolEnd(t) => write!(f, "ToolEnd call={} ok={} lines={}", t.call, t.ok, t.lines),
            EventKind::TurnDone { ms } => write!(f, "TurnDone {ms}ms"),
            EventKind::Notice(n) => match n {
                Notice::Interrupted => write!(f, "Interrupted"),
                Notice::TaskDone(s) => write!(f, "TaskDone len={}", s.len()),
                Notice::Recap(s) => write!(f, "Recap len={}", s.len()),
            },
        }?;
        write!(f, ")")
    }
}

/// 一行记录里用得到的字段。`message` / `attachment` 留成 RawValue,按类型再展开;`toolUseResult` 不声明 = 不读。
#[derive(Deserialize)]
struct Record<'a> {
    #[serde(rename = "type", borrow, default)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    subtype: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    uuid: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    timestamp: Option<Cow<'a, str>>,
    #[serde(rename = "isMeta", default)]
    is_meta: bool,
    #[serde(rename = "isSidechain", default)]
    is_sidechain: bool,
    #[serde(rename = "isCompactSummary", default)]
    is_compact_summary: bool,
    #[serde(rename = "promptSource", borrow, default)]
    prompt_source: Option<Cow<'a, str>>,
    #[serde(rename = "thinkingDurationMs", default)]
    thinking_ms: Option<u64>,
    #[serde(rename = "durationMs", default)]
    duration_ms: Option<u64>,
    #[serde(borrow, default)]
    content: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    message: Option<&'a RawValue>,
    #[serde(borrow, default)]
    attachment: Option<&'a RawValue>,
}

/// 解析一行。`end_off` = 这一行结束处(含换行)的字节偏移。认不出 / 不该显示的返回空。
pub fn parse_line(line: &str, end_off: u64) -> Vec<ConvoEvent> {
    let Ok(r) = serde_json::from_str::<Record>(line) else { return Vec::new() };
    if r.is_sidechain {
        return Vec::new();
    }
    let base = r.uuid.as_deref().map(str::to_string).unwrap_or_else(|| format!("@{end_off}"));
    let ts = r.timestamp.as_deref().unwrap_or_default().to_string();
    let mut out = Vec::new();
    let mut push = |n: usize, kind: EventKind| {
        let id = if n == 0 { base.clone() } else { format!("{base}#{n}") };
        out.push(ConvoEvent { id, off: end_off, ts: ts.clone(), kind });
    };
    match r.kind.as_deref() {
        Some("user") => {
            if r.is_meta || r.is_compact_summary {
                return Vec::new();
            }
            let Some(msg) = r.message.and_then(|m| serde_json::from_str::<Value>(m.get()).ok()) else { return Vec::new() };
            let content = msg.get("content");
            // 工具结果:一行可能带好几个
            if let Some(Value::Array(blocks)) = content {
                if blocks.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")) {
                    let mut n = 0;
                    for b in blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result")) {
                        let call = b.get("tool_use_id").and_then(Value::as_str).unwrap_or_default().to_string();
                        let is_err = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        let text = result_text(b.get("content"));
                        let (preview, lines) = preview(&text);
                        let answers = if is_err { Vec::new() } else { parse_answers(&text) };
                        push(n, EventKind::ToolEnd(ToolEnd { call, ok: !is_err, preview, lines, answers }));
                        n += 1;
                    }
                    return out;
                }
            }
            let (text, images) = match content {
                Some(Value::String(s)) => (s.clone(), 0),
                Some(Value::Array(blocks)) => {
                    let text = blocks
                        .iter()
                        .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                        .filter_map(|b| b.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n");
                    let images = blocks.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("image")).count();
                    (text, images)
                }
                _ => return Vec::new(),
            };
            if let Some(k) = user_text_event(&text, images, r.prompt_source.as_deref() == Some("queued")) {
                push(0, k);
            }
        }
        Some("attachment") => {
            #[derive(Deserialize)]
            struct Att<'a> {
                #[serde(rename = "type", borrow, default)]
                kind: Option<Cow<'a, str>>,
                #[serde(rename = "commandMode", borrow, default)]
                mode: Option<Cow<'a, str>>,
                #[serde(default)]
                prompt: Option<String>,
            }
            let Some(a) = r.attachment.and_then(|a| serde_json::from_str::<Att>(a.get()).ok()) else { return Vec::new() };
            // 它干活时你插的话;后台任务通知等别的 commandMode 不算你的话
            if a.kind.as_deref() == Some("queued_command") && a.mode.as_deref() == Some("prompt") {
                if let Some(k) = a.prompt.and_then(|p| user_text_event(&p, 0, true)) {
                    push(0, k);
                }
            }
        }
        Some("assistant") => {
            let Some(msg) = r.message.and_then(|m| serde_json::from_str::<Value>(m.get()).ok()) else { return Vec::new() };
            let Some(Value::Array(blocks)) = msg.get("content") else { return Vec::new() };
            for (n, b) in blocks.iter().enumerate() {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let md = b.get("text").and_then(Value::as_str).unwrap_or_default();
                        if !md.trim().is_empty() && md.trim() != "No response requested." {
                            push(n, EventKind::Text { md: md.to_string() });
                        }
                    }
                    Some("thinking") | Some("redacted_thinking") => push(n, EventKind::Thinking { ms: r.thinking_ms.unwrap_or(0) }),
                    Some("tool_use") => {
                        let call = b.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                        let tool = b.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                        let input = b.get("input").cloned().unwrap_or(Value::Null);
                        let (title, detail) = tool_summary(&tool, &input);
                        let questions = if tool == "AskUserQuestion" { questions(&input) } else { Vec::new() };
                        push(n, EventKind::ToolStart(ToolStart { call, tool, title, detail, questions }));
                    }
                    _ => {}
                }
            }
        }
        Some("system") => match r.subtype.as_deref() {
            Some("turn_duration") => push(0, EventKind::TurnDone { ms: r.duration_ms.unwrap_or(0) }),
            Some("away_summary") => {
                let text = r.content.as_deref().unwrap_or_default();
                let text = text.split(" (disable recaps").next().unwrap_or(text).trim();
                if !text.is_empty() {
                    push(0, EventKind::Notice(Notice::Recap(text.to_string())));
                }
            }
            _ => {}
        },
        _ => {}
    }
    out
}

/// 用户那一行的文字 → 事件。系统塞进来的标签(system-reminder、本地命令输出)藏掉;打断、后台任务通知变成提示。
fn user_text_event(text: &str, images: usize, queued: bool) -> Option<EventKind> {
    let t = text.trim();
    if t.starts_with("[Request interrupted") {
        return Some(EventKind::Notice(Notice::Interrupted));
    }
    if t.starts_with("<task-notification>") {
        let summary = between(t, "<summary>", "</summary>").unwrap_or_default().trim().to_string();
        return Some(EventKind::Notice(Notice::TaskDone(summary)));
    }
    if t.starts_with('<') && images == 0 {
        return None;
    }
    // `[Image #1]` 占位去掉,张数另给
    let mut clean = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find("[Image #") {
        clean.push_str(&rest[..i]);
        match rest[i..].find(']') {
            Some(j) => rest = rest[i + j + 1..].trim_start_matches(' '),
            None => {
                rest = &rest[i..];
                break;
            }
        }
    }
    clean.push_str(rest);
    let clean = clean.trim().to_string();
    if clean.is_empty() && images == 0 {
        return None;
    }
    Some(EventKind::User { text: clean, images, queued })
}

fn between<'a>(s: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let i = s.find(a)? + a.len();
    let j = s[i..].find(b)? + i;
    Some(&s[i..j])
}

fn clip(s: &str, n: usize) -> String {
    let s = s.trim();
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn str_field(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// 工具调用的一行摘要:(参数, 补充)。
fn tool_summary(tool: &str, input: &Value) -> (String, String) {
    match tool {
        "Bash" => {
            let cmd = clip(&str_field(input, "command"), DETAIL_CHARS);
            let desc = str_field(input, "description");
            (if desc.is_empty() { clip(&cmd, 80) } else { desc }, cmd)
        }
        "Read" | "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let p = str_field(input, "file_path");
            (if p.is_empty() { str_field(input, "notebook_path") } else { p }, String::new())
        }
        "Grep" => (str_field(input, "pattern"), str_field(input, "path")),
        "Glob" => (str_field(input, "pattern"), String::new()),
        "WebSearch" => (str_field(input, "query"), String::new()),
        "WebFetch" => (str_field(input, "url"), String::new()),
        "Agent" | "Task" => (str_field(input, "description"), String::new()),
        "SendMessage" => (str_field(input, "summary"), String::new()),
        "ToolSearch" => (str_field(input, "query"), String::new()),
        "Skill" => (str_field(input, "skill"), String::new()),
        _ => (String::new(), String::new()),
    }
}

fn questions(input: &Value) -> Vec<Question> {
    let Some(Value::Array(qs)) = input.get("questions") else { return Vec::new() };
    qs.iter()
        .map(|q| Question {
            question: str_field(q, "question"),
            header: str_field(q, "header"),
            options: match q.get("options") {
                Some(Value::Array(os)) => os.iter().map(|o| (str_field(o, "label"), str_field(o, "description"))).collect(),
                _ => Vec::new(),
            },
        })
        .collect()
}

fn result_text(c: Option<&Value>) -> String {
    match c {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn preview(text: &str) -> (String, usize) {
    let text = text.trim();
    if text.is_empty() {
        return (String::new(), 0);
    }
    let lines = text.lines().count();
    let head = text.lines().take(PREVIEW_LINES).collect::<Vec<_>>().join("\n");
    (clip(&head, PREVIEW_CHARS), lines)
}

/// `AskUserQuestion` 的结果文字:`… "题目"="回答", "题目"="回答". You can now …`
fn parse_answers(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("\"=\"") {
        let Some(qs) = rest[..i].rfind('"') else { break };
        let question = &rest[qs + 1..i];
        let after = &rest[i + 3..];
        // 回答到下一个 `", "`(下一题)或 `".`(结尾)为止
        let end = [after.find("\", \""), after.find("\".")].into_iter().flatten().min().unwrap_or(after.len());
        out.push((question.to_string(), after[..end].to_string()));
        rest = &after[end..];
    }
    out
}

/// 增量读一个会话记录。
pub struct Tail {
    path: PathBuf,
    /// 下一次从这里读(总是落在行首)
    pub off: u64,
    /// 文件被重写过几次(变短 = 重写);手机据此清缓存
    pub epoch: u32,
}

/// 一次增量读的结果。
pub struct Chunk {
    pub events: Vec<ConvoEvent>,
    /// 这次是不是从头重读(文件被重写了)
    pub reset: bool,
    /// 还有没读完的(这次读满了 `max_bytes`)
    pub more: bool,
}

impl Tail {
    /// 从 `off` 开始读(要落在行首;0 = 从头)。
    pub fn new(path: impl Into<PathBuf>, off: u64) -> Self {
        Self { path: path.into(), off, epoch: 0 }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 读新增的完整行,最多读 `max_bytes`(超长的单行照读完)。文件不存在 / 读不了返回空。
    pub fn read(&mut self, max_bytes: u64) -> Chunk {
        let mut chunk = Chunk { events: Vec::new(), reset: false, more: false };
        let Ok(mut f) = std::fs::File::open(&self.path) else { return chunk };
        let Ok(len) = f.metadata().map(|m| m.len()) else { return chunk };
        if len < self.off {
            self.off = 0;
            self.epoch += 1;
            chunk.reset = true;
        }
        if len == self.off || f.seek(SeekFrom::Start(self.off)).is_err() {
            return chunk;
        }
        let want = (len - self.off).min(max_bytes.max(1));
        let mut buf = Vec::with_capacity(want as usize);
        if (&mut f).take(want).read_to_end(&mut buf).is_err() {
            return chunk;
        }
        // 一行比 max_bytes 还长:接着读到这一行的换行为止
        if !buf.contains(&b'\n') && self.off + want < len {
            let mut more = Vec::new();
            let _ = (&mut f).take(len - self.off - want).read_to_end(&mut more);
            match more.iter().position(|&b| b == b'\n') {
                Some(i) => buf.extend_from_slice(&more[..=i]),
                None => return chunk, // 最后一行还没写完
            }
        }
        let Some(last_nl) = buf.iter().rposition(|&b| b == b'\n') else { return chunk };
        let mut pos = self.off;
        for raw in buf[..=last_nl].split_inclusive(|&b| b == b'\n') {
            pos += raw.len() as u64;
            if let Ok(line) = std::str::from_utf8(raw) {
                chunk.events.extend(parse_line(line.trim_end(), pos));
            }
        }
        self.off = pos;
        chunk.more = self.off < len;
        chunk
    }
}

/// 找「倒数第 `turns` 次真人提问」那一行的起点偏移(从文件末尾按块往回扫,不读整份文件)。
/// 不够 `turns` 次就返回 0(从头读)。
pub fn start_of_last_turns(path: &Path, turns: usize) -> u64 {
    start_of_turns_before(path, u64::MAX, turns)
}

/// 同 [`start_of_last_turns`],但只看 `before`(行首偏移)之前的部分:往上翻页用。
pub fn start_of_turns_before(path: &Path, before: u64, turns: usize) -> u64 {
    const BLOCK: u64 = 64 * 1024;
    let Ok(mut f) = std::fs::File::open(path) else { return 0 };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return 0 };
    let len = len.min(before);
    if turns == 0 {
        return len;
    }
    let mut found = 0;
    // 上一块最前面那段半行(它的开头在更前面的块里),接在这一块后面一起切
    let mut carry: Vec<u8> = Vec::new();
    let mut end = len;
    loop {
        let start = end.saturating_sub(BLOCK);
        let mut buf = vec![0; (end - start) as usize];
        if f.seek(SeekFrom::Start(start)).is_err() || f.read_exact(&mut buf).is_err() {
            return 0;
        }
        buf.extend_from_slice(&carry);
        // 从后往前:每个换行之后到下一个换行之前是完整的一行
        let mut line_end = buf.len();
        while let Some(i) = buf[..line_end].iter().rposition(|&b| b == b'\n') {
            if is_human_prompt(&buf[i + 1..line_end]) {
                found += 1;
                if found == turns {
                    return start + i as u64 + 1;
                }
            }
            line_end = i;
        }
        if start == 0 {
            // 文件第一行
            if is_human_prompt(&buf[..line_end]) {
                found += 1;
                if found == turns {
                    return 0;
                }
            }
            return 0;
        }
        carry = buf[..line_end].to_vec();
        end = start;
    }
}

/// 会话里能用的技能(`/名字` 就能调):取会话记录里最后一份 `skill_listing` 附件(名字 + 一句说明)。
/// 它在会话开头(之后只有增量),所以只读前 [`SKILLS_SCAN`] 字节。读不到返回空。
pub fn skills(path: &Path) -> Vec<(String, String)> {
    #[derive(Deserialize)]
    struct Att<'a> {
        #[serde(rename = "type", borrow, default)]
        kind: Option<Cow<'a, str>>,
        #[serde(default)]
        content: Option<String>,
    }
    let Ok(f) = std::fs::File::open(path) else { return Vec::new() };
    let mut buf = Vec::new();
    if f.take(SKILLS_SCAN).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let mut last: Option<String> = None;
    for raw in buf.split(|&b| b == b'\n') {
        let Ok(line) = std::str::from_utf8(raw) else { continue };
        if !line.contains("skill_listing") {
            continue;
        }
        let Ok(r) = serde_json::from_str::<Record>(line) else { continue };
        if r.kind.as_deref() != Some("attachment") {
            continue;
        }
        if let Some(a) = r.attachment.and_then(|a| serde_json::from_str::<Att>(a.get()).ok()) {
            if a.kind.as_deref() == Some("skill_listing") {
                last = a.content.or(last);
            }
        }
    }
    let Some(text) = last else { return Vec::new() };
    // 每行 `- 名字: 说明`
    text.lines()
        .filter_map(|l| {
            let l = l.strip_prefix("- ")?;
            let (name, desc) = l.split_once(": ").unwrap_or((l, ""));
            let name = name.trim();
            (!name.is_empty() && !name.contains(' ')).then(|| (name.to_string(), clip(desc, 80)))
        })
        .collect()
}

/// [`skills`] 只读会话记录开头这么多。
const SKILLS_SCAN: u64 = 4 << 20;

/// 这一行是不是一次真人提问(手打的、它干活时插的话)。只看几个字段,不展开 message。
fn is_human_prompt(line: &[u8]) -> bool {
    // 先粗筛,省得每行都解析
    let Ok(s) = std::str::from_utf8(line) else { return false };
    if !s.contains("\"user\"") && !s.contains("queued_command") {
        return false;
    }
    let ev = parse_line(s.trim_end(), 0);
    ev.iter().any(|e| matches!(e.kind, EventKind::User { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(uuid: &str, text: &str) -> String {
        serde_json::json!({"type":"user","uuid":uuid,"timestamp":"2026-11-10T01:00:00Z","promptSource":"typed",
            "message":{"role":"user","content":text}})
        .to_string()
    }

    #[test]
    fn whitelist_skips_request_blobs_and_file_copies() {
        let blob = serde_json::json!({"type":"api-request-blob","message":{"content":[{"type":"text","text":"SECRET-PROMPT"}]}}).to_string();
        assert!(parse_line(&blob, 10).is_empty());
        let snap = serde_json::json!({"type":"file-history-snapshot","snapshot":{"x":"SECRET"}}).to_string();
        assert!(parse_line(&snap, 10).is_empty());
        // 工具结果:toolUseResult 里的整份文件不读,预览只来自 tool_result 的文字
        let res = serde_json::json!({"type":"user","uuid":"u2","message":{"content":[
            {"type":"tool_result","tool_use_id":"t1","content":"line1\nline2"}]},
            "toolUseResult":{"originalFile":"SECRET-FILE"}})
        .to_string();
        let ev = parse_line(&res, 20);
        let dbg = format!("{ev:?}");
        assert!(!dbg.contains("SECRET"));
        match &ev[0].kind {
            EventKind::ToolEnd(t) => {
                assert_eq!(t.call, "t1");
                assert_eq!(t.preview, "line1\nline2");
                assert_eq!(t.lines, 2);
                assert!(!t.preview.contains("SECRET"));
            }
            _ => panic!("want ToolEnd"),
        }
    }

    #[test]
    fn debug_never_prints_text() {
        let ev = parse_line(&user("u1", "我的密码是 hunter2"), 5);
        assert_eq!(ev.len(), 1);
        let dbg = format!("{ev:?}");
        assert!(!dbg.contains("hunter2"), "{dbg}");
    }

    #[test]
    fn user_variants() {
        // 系统塞的标签藏掉;打断和后台任务变成提示;图片占位去掉、张数另给
        assert!(parse_line(&user("a", "<system-reminder>x</system-reminder>"), 1).is_empty());
        assert!(matches!(parse_line(&user("b", "[Request interrupted by user for tool use]"), 1)[0].kind, EventKind::Notice(Notice::Interrupted)));
        let task = user("c", "<task-notification>\n<summary>Agent \"x\" finished</summary>\n</task-notification>");
        assert!(matches!(&parse_line(&task, 1)[0].kind, EventKind::Notice(Notice::TaskDone(s)) if s == "Agent \"x\" finished"));
        let img = serde_json::json!({"type":"user","uuid":"d","message":{"content":[
            {"type":"text","text":"[Image #1] 看看这个"},{"type":"image","source":{"type":"base64","data":"AAAA"}}]}})
        .to_string();
        match &parse_line(&img, 1)[0].kind {
            EventKind::User { text, images, queued } => {
                assert_eq!(text, "看看这个");
                assert_eq!(*images, 1);
                assert!(!queued);
            }
            _ => panic!(),
        }
        // 插话:附件形式和 promptSource 形式都认;后台任务的 commandMode 不算
        let q1 = serde_json::json!({"type":"attachment","uuid":"e","attachment":{"type":"queued_command","commandMode":"prompt","prompt":"顺便改下"}}).to_string();
        assert!(matches!(&parse_line(&q1, 1)[0].kind, EventKind::User { queued: true, .. }));
        let q2 = serde_json::json!({"type":"attachment","uuid":"f","attachment":{"type":"queued_command","commandMode":"task-notification","prompt":"<task-notification>"}}).to_string();
        assert!(parse_line(&q2, 1).is_empty());
        // meta 行、子 agent 行不显示
        let meta = serde_json::json!({"type":"user","isMeta":true,"message":{"content":"x"}}).to_string();
        assert!(parse_line(&meta, 1).is_empty());
        let side = serde_json::json!({"type":"user","isSidechain":true,"message":{"content":"x"}}).to_string();
        assert!(parse_line(&side, 1).is_empty());
    }

    #[test]
    fn assistant_blocks_and_ask() {
        let a = serde_json::json!({"type":"assistant","uuid":"a1","thinkingDurationMs":4200,"message":{"content":[
            {"type":"thinking","thinking":"","signature":"x"},
            {"type":"text","text":"好的"},
            {"type":"tool_use","id":"t9","name":"Bash","input":{"command":"ls -la","description":"列文件"}},
            {"type":"tool_use","id":"t10","name":"AskUserQuestion","input":{"questions":[
                {"question":"选哪个?","header":"H","options":[{"label":"A","description":"甲"},{"label":"B","description":"乙"}]}]}}]}})
        .to_string();
        let ev = parse_line(&a, 99);
        assert_eq!(ev.len(), 4);
        assert_eq!(ev[0].id, "a1");
        assert_eq!(ev[1].id, "a1#1");
        assert!(matches!(ev[0].kind, EventKind::Thinking { ms: 4200 }));
        match &ev[2].kind {
            EventKind::ToolStart(t) => {
                assert_eq!((t.tool.as_str(), t.title.as_str(), t.detail.as_str()), ("Bash", "列文件", "ls -la"));
            }
            _ => panic!(),
        }
        match &ev[3].kind {
            EventKind::ToolStart(t) => assert_eq!(t.questions[0].options[1], ("B".into(), "乙".into())),
            _ => panic!(),
        }
        let ans = r#"User has answered your questions: "选哪个?"="B", "第二题"="自己写的, 带逗号". You can now continue with these answers in mind."#;
        assert_eq!(parse_answers(ans), vec![("选哪个?".into(), "B".into()), ("第二题".into(), "自己写的, 带逗号".into())]);
    }

    #[test]
    fn system_turn_and_recap() {
        let t = serde_json::json!({"type":"system","subtype":"turn_duration","uuid":"s1","durationMs":9340}).to_string();
        assert!(matches!(parse_line(&t, 1)[0].kind, EventKind::TurnDone { ms: 9340 }));
        let r = serde_json::json!({"type":"system","subtype":"away_summary","uuid":"s2","content":"做完了一半。 (disable recaps in /config)"}).to_string();
        assert!(matches!(&parse_line(&r, 1)[0].kind, EventKind::Notice(Notice::Recap(s)) if s == "做完了一半。"));
        assert!(parse_line("{not json", 1).is_empty());
        assert!(parse_line("", 1).is_empty());
    }

    #[test]
    fn skills_from_listing() {
        let p = tmp("skills");
        let att = serde_json::json!({"type":"attachment","attachment":{"type":"skill_listing",
            "content":"- adapt: Adapt designs to work across screens.\n- x-post: gtree 的 X 发帖专家\n- not a skill line"}}).to_string();
        std::fs::write(&p, format!("{}\n{att}\n", user("u1", "hi"))).unwrap();
        let sk = skills(&p);
        assert_eq!(sk.len(), 2);
        assert_eq!(sk[0].0, "adapt");
        assert_eq!(sk[1], ("x-post".into(), "gtree 的 X 发帖专家".into()));
        assert!(skills(&tmp("nope")).is_empty());
        let _ = std::fs::remove_file(&p);
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gtree-convo-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&d);
        d
    }

    #[test]
    fn tail_half_lines_and_rewrite() {
        use std::io::Write;
        let p = tmp("tail");
        let l1 = user("u1", "第一句");
        let l2 = user("u2", "第二句");
        std::fs::write(&p, format!("{l1}\n{}", &l2[..10])).unwrap();
        let mut t = Tail::new(&p, 0);
        let c = t.read(1 << 20);
        assert_eq!(c.events.len(), 1);
        assert_eq!(c.events[0].off, l1.len() as u64 + 1);
        assert_eq!(t.off, l1.len() as u64 + 1, "半行留到下次");
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        write!(f, "{}\n", &l2[10..]).unwrap();
        let c = t.read(1 << 20);
        assert_eq!(c.events.len(), 1);
        assert_eq!(c.events[0].id, "u2");
        assert!(t.read(1 << 20).events.is_empty());
        // 文件变短 = 被重写:epoch + 1,从头读
        std::fs::write(&p, format!("{l1}\n")).unwrap();
        let c = t.read(1 << 20);
        assert!(c.reset);
        assert_eq!(t.epoch, 1);
        assert_eq!(c.events.len(), 1);
        // 限量读:每次最多一行多一点,more 标出还有
        std::fs::write(&p, format!("{l1}\n{l2}\n{l1}\n")).unwrap();
        let mut t = Tail::new(&p, 0);
        let c = t.read(10);
        assert_eq!(c.events.len(), 1);
        assert!(c.more);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn start_of_last_turns_scans_backwards() {
        let p = tmp("turns");
        let filler = serde_json::json!({"type":"assistant","uuid":"x","message":{"content":[{"type":"text","text":"x".repeat(50_000)}]}}).to_string();
        let mut s = String::new();
        let mut starts = Vec::new();
        for i in 0..5 {
            starts.push(s.len() as u64);
            s.push_str(&user(&format!("u{i}"), &format!("第 {i} 问")));
            s.push('\n');
            for _ in 0..3 {
                s.push_str(&filler);
                s.push('\n');
            }
        }
        std::fs::write(&p, &s).unwrap();
        assert_eq!(start_of_last_turns(&p, 1), starts[4]);
        assert_eq!(start_of_last_turns(&p, 3), starts[2]);
        assert_eq!(start_of_last_turns(&p, 5), starts[0]);
        assert_eq!(start_of_last_turns(&p, 9), 0);
        assert_eq!(start_of_turns_before(&p, starts[4], 1), starts[3]);
        assert_eq!(start_of_turns_before(&p, starts[2], 2), starts[0]);
        assert_eq!(start_of_turns_before(&p, starts[1], 5), 0);
        // 从找到的位置读,第一件事就是那次提问
        let mut t = Tail::new(&p, start_of_last_turns(&p, 2));
        let c = t.read(u64::MAX);
        assert!(matches!(&c.events[0].kind, EventKind::User { text, .. } if text == "第 3 问"));
        let _ = std::fs::remove_file(&p);
    }
}

/// 用真实会话记录核对(手动跑):`GTREE_CONVO_SAMPLE=<jsonl> cargo test -p gtree-core --lib convo::real -- --ignored --nocapture`
#[cfg(test)]
mod real {
    use super::*;

    #[test]
    #[ignore]
    fn real() {
        let Ok(p) = std::env::var("GTREE_CONVO_SAMPLE") else { return };
        let p = PathBuf::from(p);
        let t0 = std::time::Instant::now();
        let mut t = Tail::new(&p, 0);
        let mut all = Vec::new();
        loop {
            let c = t.read(4 << 20);
            all.extend(c.events);
            if !c.more {
                break;
            }
        }
        let full = t0.elapsed();
        let mut counts = std::collections::BTreeMap::new();
        for e in &all {
            let k = match &e.kind {
                EventKind::User { .. } => "user",
                EventKind::Text { .. } => "text",
                EventKind::Thinking { .. } => "think",
                EventKind::ToolStart(_) => "tool",
                EventKind::ToolEnd(_) => "tool_end",
                EventKind::TurnDone { .. } => "turn",
                EventKind::Notice(_) => "notice",
            };
            *counts.entry(k).or_insert(0) += 1;
        }
        let t1 = std::time::Instant::now();
        let off = start_of_last_turns(&p, 3);
        let mut t = Tail::new(&p, off);
        let mut last = Vec::new();
        loop {
            let c = t.read(4 << 20);
            last.extend(c.events);
            if !c.more {
                break;
            }
        }
        let tail_time = t1.elapsed();
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
        println!("size={size} full_read={full:?} events={} {counts:?}", all.len());
        println!("last3: from={off} events={} took={tail_time:?}", last.len());
        let sk = skills(&p);
        println!("skills={} first={:?}", sk.len(), sk.first().map(|s| &s.0));
    }
}
