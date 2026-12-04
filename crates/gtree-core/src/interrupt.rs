//! agent「被迫停下」的识别:额度用完、限流、断网、要重新登录、账号用不了、对话太长……
//!
//! 纯函数,不读状态、不起线程。来源两种(见 docs/handoff.md 第四节):
//! - Claude Code 会话记录 jsonl 里的错误记录:`"isApiErrorMessage": true` + 顶层 `"error": "<类型>"`,
//!   人话在 `message.content` 的文字里(额度的带「resets 5am (Asia/Shanghai)」);
//! - Claude Code 的 `StopFailure` hook payload:`error`、可选 `error_details`、`last_assistant_message`(就是那句错误原文)。
//!
//! 只在 hook 本来就会起的那一次 `gtree agent-event` 里调用;读会话记录只读末尾 [`TAIL_BYTES`]。
//! 测试样本是用户本机真实记录里抽的(`interrupt_samples/claude_errors.jsonl`,只留需要的字段)。

use std::path::Path;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 为什么停下。界面上 RateLimited 和 Other 合并显示(「中途停了」),这里分开记。
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum InterruptKind {
    /// 额度用完(5 小时 / 每周上限、用量额度用光);常带恢复时间
    UsageLimit,
    /// 限流(第三方网关 429 等),没有恢复时间
    RateLimited,
    /// 断网 / 连接中断 / 睡眠打断 / 网络被拦(VPN、地区)
    Network,
    /// 登录过期:要在终端里 /login(401、OAuth token 过期)
    AuthExpired,
    /// 账号用不了:403、订阅额度不足(供应商配置)、组织禁用、账号冻结、账单问题 —— 等多久都不会自己好
    AccountUnavailable,
    /// 对话太长
    ContextTooLong,
    /// 别的错误(网关 5xx、400、未知)
    Other,
}

/// 一次中断。`message` 是原文(压成一行、有上限)。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Interruption {
    pub kind: InterruptKind,
    pub message: String,
    /// 几点恢复(unix 秒);认不出 / 没有就是 None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<i64>,
    /// 中断发生的时刻(unix 秒)
    pub at: i64,
}

/// 读会话记录末尾的上限。
pub const TAIL_BYTES: u64 = 64 * 1024;

/// 原文最多留多少字符(状态文件里、通知里够用)
const MESSAGE_MAX: usize = 300;

/// 按 Claude Code 的错误类型 + 原文归类。`error` 为空(别家 agent)时只看原文。
pub fn classify(error: &str, text: &str) -> InterruptKind {
    use InterruptKind::*;
    let t = text.to_ascii_lowercase();
    let has = |s: &str| t.contains(s);
    // 先看原文里明确的信号 —— error 字段有时不准(网络被拦归在 invalid_request、403 订阅额度不足归在 authentication_failed)
    if has("prompt is too long") || has("context length") || has("context window") || has("too many tokens") {
        return ContextTooLong;
    }
    if has("hit your") && has("limit") || has("out of usage") || has("usage limit") || has("free-models-per-day") {
        return UsageLimit;
    }
    if has("connection lost")
        || has("went to sleep")
        || has("can't reach")
        || has("cannot reach")
        || has("enotfound")
        || has("econnreset")
        || has("econnrefused")
        || has("etimedout")
        || has("response stopped arriving")
        || has("request timed out")
        || has("network this request came from")
        || has("fetch failed")
    {
        return Network;
    }
    if has(" 401") || has("token has expired") || has("invalid token") || has("re-authenticate") {
        return AuthExpired;
    }
    if has(" 403")
        || has("quota is insufficient")
        || has("disabled claude subscription")
        || has("account") && (has("on hold") || has("suspended") || has("disabled"))
        || has("billing")
    {
        return AccountUnavailable;
    }
    match error {
        "rate_limit" => RateLimited,
        "authentication_failed" => {
            if has("/login") {
                AuthExpired
            } else {
                AccountUnavailable
            }
        }
        "oauth_org_not_allowed" | "account_on_hold" | "billing_error" | "model_not_found" | "cloud_credential_error" => {
            AccountUnavailable
        }
        _ if has(" 429") || has("rate limit") => RateLimited,
        _ => Other,
    }
}

fn resets_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\bresets?\s+(?:on\s+)?(?:(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(\d{1,2})(?:,?\s+at)?\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)?(?:\s*\(([^)]+)\))?",
        )
        .expect("resets regex")
    })
}

/// 从原文里解析「几点恢复」,相对事件时刻 `at` 推算:
/// - `resets 2:40pm (Asia/Shanghai)` / `resets 5am`:`at` 之后最近的那个钟点;
/// - `resets Nov 22 at 5am (Asia/Shanghai)`:那一天(跨年时取下一年);
/// - 括号里的时区认 IANA 名(jiff 读系统时区库),没有 / 认不出用本机时区。
/// 没有 am/pm 的按 24 小时制。认不出返回 None。
pub fn parse_resets(text: &str, at: i64) -> Option<i64> {
    let c = resets_re().captures(text)?;
    let mut hour: i8 = c.get(3)?.as_str().parse().ok()?;
    let minute: i8 = c.get(4).map_or(Some(0), |m| m.as_str().parse().ok())?;
    match c.get(5).map(|m| m.as_str().to_ascii_lowercase()) {
        Some(ap) => {
            if !(1..=12).contains(&hour) {
                return None;
            }
            hour %= 12;
            if ap == "pm" {
                hour += 12;
            }
        }
        None if c.get(4).is_none() => return None, // 「resets 5」这种没单位的不猜
        None => {}
    }
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
        return None;
    }
    let tz = c
        .get(6)
        .and_then(|m| jiff::tz::TimeZone::get(m.as_str().trim()).ok())
        .unwrap_or_else(jiff::tz::TimeZone::system);
    let now = jiff::Timestamp::from_second(at).ok()?.to_zoned(tz.clone());
    let time = jiff::civil::time(hour, minute, 0, 0);
    let ts = if let (Some(mon), Some(day)) = (c.get(1), c.get(2)) {
        let month = month_of(mon.as_str())?;
        let day: i8 = day.as_str().parse().ok()?;
        let mut year = now.year();
        let pick = |y: i16| jiff::civil::Date::new(y, month, day).ok().map(|d| d.to_datetime(time));
        let mut dt = pick(year)?;
        // 跨年:12 月底说「resets Jan 2」—— 那一天比事件早了一大截,就是明年
        if dt.to_zoned(tz.clone()).ok()?.timestamp().as_second() < at - 86_400 {
            year += 1;
            dt = pick(year)?;
        }
        dt.to_zoned(tz).ok()?.timestamp().as_second()
    } else {
        let mut dt = now.date().to_datetime(time);
        let mut s = dt.to_zoned(tz.clone()).ok()?.timestamp().as_second();
        if s <= at {
            dt = dt.date().tomorrow().ok()?.to_datetime(time);
            s = dt.to_zoned(tz).ok()?.timestamp().as_second();
        }
        s
    };
    Some(ts)
}

fn month_of(s: &str) -> Option<i8> {
    const M: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let s = s.to_ascii_lowercase();
    M.iter().position(|m| s.starts_with(m)).map(|i| i as i8 + 1)
}

fn flat(s: &str) -> String {
    let f = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if f.chars().count() <= MESSAGE_MAX {
        f
    } else {
        f.chars().take(MESSAGE_MAX).collect::<String>() + "…"
    }
}

/// 由类型 + 原文 + 时刻拼出一次中断。
pub fn build(error: &str, text: &str, at: i64) -> Interruption {
    let kind = classify(error, text);
    let resets_at = if kind == InterruptKind::UsageLimit { parse_resets(text, at) } else { None };
    Interruption { kind, message: flat(text), resets_at, at }
}

/// 会话记录里的一行(已解析)→ 中断。不是 `isApiErrorMessage` 的记录返回 None。
pub fn from_record(v: &Value) -> Option<Interruption> {
    if v.get("isApiErrorMessage").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let error = v.get("error").and_then(Value::as_str).unwrap_or("");
    let text = record_text(v);
    let at = v
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(|t| t.parse::<jiff::Timestamp>().ok())
        .map(|t| t.as_second())?;
    Some(build(error, &text, at))
}

fn record_text(v: &Value) -> String {
    match v.pointer("/message/content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

/// Claude Code `StopFailure` hook payload → 中断(`at` = 收到 hook 的时刻)。不是 StopFailure 返回 None。
pub fn from_stop_failure(v: &Value, at: i64) -> Option<Interruption> {
    if v.get("hook_event_name").and_then(Value::as_str) != Some("StopFailure") {
        return None;
    }
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let error = s("error");
    let (msg, details) = (s("last_assistant_message"), s("error_details"));
    // 原文优先取界面上显示的那句;细节不同时接在后面(归类、找恢复时间都用得上)
    let text = match (msg.is_empty(), details.is_empty() || msg.contains(&details)) {
        (false, true) => msg,
        (false, false) => format!("{msg} · {details}"),
        (true, _) if !details.is_empty() => details,
        _ => error.clone(),
    };
    Some(build(&error, &text, at))
}

/// 这份中断信息不够用、值得去会话记录末尾补:没有原文,或者是额度 / 限流 / 别的错误却没有恢复时间
/// (hook 只给了 `rate_limit` 时分不出是「额度用完 · 几点恢复」还是网关限流,原文在记录里)。
pub fn needs_detail(i: &Interruption) -> bool {
    use InterruptKind::*;
    i.message.is_empty() || (i.resets_at.is_none() && matches!(i.kind, UsageLimit | RateLimited | Other))
}

/// 会话记录**末尾**(≤ [`TAIL_BYTES`])里最后一条 API 错误记录。读不了 / 没有返回 None。
pub fn last_in_transcript(path: &Path) -> Option<Interruption> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.take(TAIL_BYTES).read_to_end(&mut buf).ok()?;
    // 第一行可能被截断:解析失败就跳过
    String::from_utf8_lossy(&buf)
        .lines()
        .rev()
        .filter(|l| l.contains("\"isApiErrorMessage\""))
        .find_map(|l| serde_json::from_str::<Value>(l).ok().and_then(|v| from_record(&v)))
}

/// 用会话记录末尾补全 hook 给的信息(见 [`needs_detail`])。记录里那条要是太旧(和这次 hook 相差 10 分钟以上,
/// 说明是以前的错误、这次的没落盘)就不用。`hook` 为 None(hook 没认出)时直接取记录里的。
pub fn enrich(hook: Option<Interruption>, transcript: &Path, now: i64) -> Option<Interruption> {
    if hook.as_ref().is_some_and(|h| !needs_detail(h)) {
        return hook;
    }
    let rec = last_in_transcript(transcript).filter(|r| (now - r.at).abs() <= 600);
    match (hook, rec) {
        (None, r) => r,
        (Some(h), None) => Some(h),
        (Some(h), Some(r)) => {
            // 记录里的原文更全;类型以能认出具体原因的那份为准
            let kind = if r.kind != InterruptKind::Other { r.kind } else { h.kind };
            let resets_at = h.resets_at.or(r.resets_at);
            let message = if r.message.is_empty() { h.message } else { r.message };
            Some(Interruption { kind, message, resets_at, at: h.at })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use InterruptKind::*;

    const SAMPLES: &str = include_str!("interrupt_samples/claude_errors.jsonl");

    /// 2026-11-20T13:51:14Z 这种 → unix 秒
    fn ts(s: &str) -> i64 {
        s.parse::<jiff::Timestamp>().unwrap().as_second()
    }

    /// 真实样本:每条都要认对类型;额度的要算对恢复时间(全是 Asia/Shanghai,= UTC+8,无夏令时)
    #[test]
    fn 真实样本全部认对() {
        let lines: Vec<Value> = SAMPLES.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 60, "样本条数变了,下面的期望要跟着改");
        let mut seen = std::collections::HashMap::new();
        for (i, v) in lines.iter().enumerate() {
            let got = from_record(v).unwrap_or_else(|| panic!("第 {i} 条没认出"));
            let text = record_text(v);
            let want = expected_kind(&text);
            assert_eq!(got.kind, want, "第 {i} 条:{text}");
            assert!(!got.message.is_empty());
            assert_eq!(got.at, ts(v["timestamp"].as_str().unwrap()));
            if got.kind == UsageLimit && text.contains("resets") {
                let r = got.resets_at.unwrap_or_else(|| panic!("第 {i} 条没解析出恢复时间:{text}"));
                assert_eq!(r, expected_reset(&text, got.at), "第 {i} 条:{text}");
                assert!(r > got.at && r - got.at <= 8 * 86_400, "恢复时间在事件之后、一周之内");
            } else {
                assert_eq!(got.resets_at, None, "第 {i} 条:{text}");
            }
            *seen.entry(got.kind).or_insert(0) += 1;
        }
        // 每种类型都有样本
        for k in [UsageLimit, RateLimited, Network, AuthExpired, AccountUnavailable, ContextTooLong, Other] {
            assert!(seen.get(&k).copied().unwrap_or(0) > 0, "{k:?} 没有样本");
        }
    }

    /// 按原文写死的期望类型(和 classify 分开写,免得自己验自己)
    fn expected_kind(t: &str) -> InterruptKind {
        let table: &[(&str, InterruptKind)] = &[
            ("You've hit your", UsageLimit),
            ("out of usage credits", UsageLimit),
            ("free-models-per-day", UsageLimit),
            ("exceeded token rate limit", RateLimited),
            ("Prompt is too long", ContextTooLong),
            ("went to sleep", Network),
            ("Connection lost", Network),
            ("ENOTFOUND", Network),
            ("response stopped arriving", Network),
            ("Request timed out", Network),
            ("network this request came from", Network),
            ("401 OAuth access token has expired", AuthExpired),
            ("401 Invalid token", AuthExpired),
            ("403 Subscription quota is insufficient", AccountUnavailable),
            ("403 Forbidden", AccountUnavailable),
            ("403 Request not allowed", AccountUnavailable),
            ("403 Attention Required! | Cloudflare", AccountUnavailable),
            ("403 This token has no access", AccountUnavailable),
            ("disabled Claude subscription access", AccountUnavailable),
            ("503 No available", Other),
            ("499 Client Closed", Other),
            ("400 messages.1", Other),
            ("has not been priced", Other),
        ];
        table.iter().find(|(k, _)| t.contains(k)).map(|(_, v)| *v).unwrap_or_else(|| panic!("样本没写期望:{t}"))
    }

    /// 样本里的恢复时间:上海时间(UTC+8)。按原文手算
    fn expected_reset(t: &str, at: i64) -> i64 {
        let table: &[(&str, &str, &str)] = &[
            // (原文里的片段, 事件 UTC 时刻前缀, 期望恢复的 UTC 时刻)
            ("resets 2:40pm", "", "2026-10-29T06:40:00Z"), // 事件 12:38 上海 → 同日 14:40
            ("resets 1am", "", "2026-11-02T17:00:00Z"),    // 事件 11-03 00:33 上海 → 同日 01:00
            ("resets 6am", "", "2026-11-02T22:00:00Z"),    // 事件 11-03 04:29 上海 → 同日 06:00
            ("resets Nov 8 at 5am", "", "2026-11-07T21:00:00Z"),
            ("resets Nov 22 at 5am", "", "2026-11-21T21:00:00Z"),
            ("resets 5am", "", "2026-11-21T21:00:00Z"), // 事件 11-21 10:39 上海 → 次日 05:00
        ];
        if t.contains("resets 5:40pm") {
            // 两条:11-16 17:34 上海 → 当天 17:40;11-27 17:30 上海 → 当天 17:40
            let day = jiff::Timestamp::from_second(at + 8 * 3600).unwrap().to_string()[..10].to_string();
            return ts(&format!("{day}T09:40:00Z"));
        }
        let (_, _, want) = table.iter().find(|(k, _, _)| t.contains(k)).unwrap_or_else(|| panic!("没写恢复期望:{t}"));
        ts(want)
    }

    #[test]
    fn 恢复时间的边界() {
        let at = ts("2026-11-27T04:00:00Z"); // 上海 12:00
        let p = |s: &str| parse_resets(s, at);
        assert_eq!(p("resets 12pm (Asia/Shanghai)"), Some(ts("2026-11-28T04:00:00Z")), "正好是现在这一刻 → 明天");
        assert_eq!(p("resets 12am (Asia/Shanghai)"), Some(ts("2026-11-27T16:00:00Z")), "12am = 午夜");
        assert_eq!(p("resets 12:30pm (Asia/Shanghai)"), Some(ts("2026-11-27T04:30:00Z")));
        assert_eq!(p("resets 17:40 (Asia/Shanghai)"), Some(ts("2026-11-27T09:40:00Z")), "24 小时制");
        assert_eq!(p("resets 5 (Asia/Shanghai)"), None, "没单位的数字不猜");
        assert_eq!(p("resets 13pm (Asia/Shanghai)"), None);
        assert_eq!(p("You've hit your limit"), None, "没有恢复时间");
        // 别的时区(有夏令时的也走系统时区库)
        assert_eq!(p("resets 9am (America/New_York)"), Some(ts("2026-11-27T14:00:00Z")), "纽约 11 月是 UTC-5");
        assert_eq!(p("resets 9am (UTC)"), Some(ts("2026-11-27T09:00:00Z")), "UTC 现在 4 点 → 当天 9 点");
        assert_eq!(p("resets 3am (UTC)"), Some(ts("2026-11-28T03:00:00Z")), "UTC 3 点已过 → 明天");
        // 认不出的时区 / 没有时区:按本机时区,结果在 24 小时内
        for s in ["resets 3pm (Mars/Olympus)", "resets 3pm"] {
            let r = p(s).unwrap();
            assert!(r > at && r <= at + 86_400, "{s}");
        }
        // 跨年
        let dec = ts("2026-12-30T04:00:00Z");
        assert_eq!(parse_resets("resets Jan 2 at 5am (Asia/Shanghai)", dec), Some(ts("2027-01-01T21:00:00Z")));
        // 写全的月份
        assert_eq!(parse_resets("resets December 31 at 5am (UTC)", dec), Some(ts("2026-12-31T05:00:00Z")));
    }

    #[test]
    fn stop_failure_payload() {
        let at = ts("2026-11-21T02:39:14Z");
        let v = serde_json::json!({
            "session_id": "s", "transcript_path": "/x.jsonl", "cwd": "/r",
            "hook_event_name": "StopFailure", "error": "rate_limit",
            "last_assistant_message": "You've hit your weekly limit · resets 5am (Asia/Shanghai)"
        });
        let i = from_stop_failure(&v, at).unwrap();
        assert_eq!((i.kind, i.resets_at, i.at), (UsageLimit, Some(ts("2026-11-21T21:00:00Z")), at));
        // 官方文档的例子:只有一句笼统的限流
        let doc = serde_json::json!({
            "hook_event_name": "StopFailure", "error": "rate_limit",
            "error_details": "429 Too Many Requests", "last_assistant_message": "API Error: Rate limit reached"
        });
        let i = from_stop_failure(&doc, at).unwrap();
        assert_eq!(i.kind, RateLimited);
        assert_eq!(i.message, "API Error: Rate limit reached · 429 Too Many Requests");
        // 只有类型
        let bare = serde_json::json!({ "hook_event_name": "StopFailure", "error": "oauth_org_not_allowed" });
        assert_eq!(from_stop_failure(&bare, at).unwrap().kind, AccountUnavailable);
        let bare = serde_json::json!({ "hook_event_name": "StopFailure", "error": "server_error" });
        assert_eq!(from_stop_failure(&bare, at).unwrap().kind, Other);
        for (e, k) in [("authentication_failed", AccountUnavailable), ("billing_error", AccountUnavailable), ("account_on_hold", AccountUnavailable), ("max_output_tokens", Other), ("unknown", Other)] {
            let v = serde_json::json!({ "hook_event_name": "StopFailure", "error": e });
            assert_eq!(from_stop_failure(&v, at).unwrap().kind, k, "{e}");
        }
        // 不是 StopFailure
        assert!(from_stop_failure(&serde_json::json!({ "hook_event_name": "Stop" }), at).is_none());
    }

    #[test]
    fn 从会话记录末尾补全() {
        let dir = std::env::temp_dir().join(format!("gtree-interrupt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("s.jsonl");
        let at = ts("2026-11-20T13:51:20Z");
        // 前面塞一大段(> 64KB)普通记录,最后一条是错误
        let filler = format!("{{\"type\":\"user\",\"message\":{{\"content\":\"{}\"}}}}\n", "x".repeat(1000));
        let err = SAMPLES.lines().find(|l| l.contains("resets Nov 22 at 5am") && l.contains("2026-11-20T13:51")).unwrap();
        let tail = "{\"type\":\"system\",\"subtype\":\"turn_duration\"}\n";
        std::fs::write(&f, filler.repeat(100) + err + "\n" + tail).unwrap();
        // hook 只给了类型:补出原文和恢复时间,时刻用 hook 的
        let hook = from_stop_failure(&serde_json::json!({ "hook_event_name": "StopFailure", "error": "rate_limit" }), at);
        let got = enrich(hook, &f, at).unwrap();
        assert_eq!((got.kind, got.resets_at, got.at), (UsageLimit, Some(ts("2026-11-21T21:00:00Z")), at));
        assert!(got.message.contains("weekly limit"));
        // 记录里那条太旧:不用
        let later = at + 3600;
        let hook = from_stop_failure(&serde_json::json!({ "hook_event_name": "StopFailure", "error": "rate_limit" }), later);
        assert_eq!(enrich(hook, &f, later).unwrap().kind, RateLimited);
        // hook 已经够了:不读文件(给个不存在的路径也一样)
        let full = from_stop_failure(
            &serde_json::json!({ "hook_event_name": "StopFailure", "error": "server_error", "last_assistant_message": "API Error: Connection lost mid-response." }),
            at,
        );
        assert_eq!(enrich(full, &dir.join("missing"), at).unwrap().kind, Network);
        // 文件里没有错误记录
        std::fs::write(&f, filler.repeat(3)).unwrap();
        assert!(last_in_transcript(&f).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn 旧状态里没有这个字段照常能读() {
        let i: Interruption = serde_json::from_str(r#"{"kind":"network","message":"x","at":1}"#).unwrap();
        assert_eq!((i.kind, i.resets_at), (Network, None));
        let s = serde_json::to_string(&build("rate_limit", "You've hit your 5-hour limit · resets 5am (UTC)", 0)).unwrap();
        assert!(s.contains("\"kind\":\"usage_limit\"") && s.contains("resets_at"));
    }
}
