//! agent 的额度:决策卡「换谁接着做」上每个候选写的「额度已用 85%」「17:00 恢复」。
//!
//! 只读本机现成的数据,不发网络请求、不起 agent:
//! - Codex:最近一份 rollout(`~/.codex/sessions/**/rollout-*.jsonl`)末尾 `token_count` 事件的 `rate_limits`
//!   (`primary` / `secondary` 各有 `used_percent` / `window_minutes` / `resets_at`,`rate_limit_reached_type` 非空 = 已经撞上限);
//! - Claude Code:没有落盘的用量数据,只有 P1 认出的「额度用完 · 几点恢复」(调用方从 agent 状态里拿)。

use serde_json::Value;
use std::path::{Path, PathBuf};

/// 某个 agent 的额度状态。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Quota {
    /// 已用百分比(取几个窗口里最高的那个),不知道为 None
    pub used_percent: Option<f64>,
    /// 那个窗口几点重置(unix 秒)
    pub resets_at: Option<i64>,
    /// 已经用完 / 撞上限
    pub exhausted: bool,
}

/// rollout 末尾这么多字节里找最后一条 token_count。
const TAIL: u64 = 256 * 1024;

/// 一行 rollout 记录里的额度(不是 token_count 或没带 rate_limits 返回 None)。
pub fn codex_rate_limits_of(v: &Value) -> Option<Quota> {
    let p = v.get("payload")?;
    if p.get("type").and_then(Value::as_str) != Some("token_count") {
        return None;
    }
    let rl = p.get("rate_limits").filter(|r| r.is_object())?;
    let mut q = Quota::default();
    for w in ["primary", "secondary"] {
        let Some(win) = rl.get(w).filter(|x| x.is_object()) else { continue };
        let Some(used) = win.get("used_percent").and_then(Value::as_f64) else { continue };
        if q.used_percent.is_none_or(|u| used > u) {
            q.used_percent = Some(used);
            q.resets_at = win.get("resets_at").and_then(Value::as_i64);
        }
    }
    let reached = rl.get("rate_limit_reached_type").is_some_and(|r| !r.is_null());
    q.exhausted = reached || q.used_percent.is_some_and(|u| u >= 100.0);
    Some(q)
}

/// 一份 rollout 末尾最后一条带额度的 token_count。
pub fn codex_rate_limits_in(file: &Path) -> Option<Quota> {
    let text = crate::task::read_tail(file, TAIL)?;
    text.lines()
        .rev()
        .filter(|l| l.contains("\"rate_limits\""))
        .find_map(|l| serde_json::from_str::<Value>(l).ok().and_then(|v| codex_rate_limits_of(&v)))
}

/// `<codex home>/sessions` 下最新的 rollout 文件:按 年/月/日 目录名倒序找第一个有文件的日子,
/// 再取那天修改时间最新的(不遍历整棵树)。
pub fn latest_codex_rollout(codex_home: &Path) -> Option<PathBuf> {
    let sorted_dirs = |d: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        v.sort();
        v.reverse();
        v
    };
    for y in sorted_dirs(&codex_home.join("sessions")) {
        for m in sorted_dirs(&y) {
            for d in sorted_dirs(&m) {
                let best = std::fs::read_dir(&d)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| e.file_name().to_string_lossy().starts_with("rollout-") && e.file_name().to_string_lossy().ends_with(".jsonl"))
                    .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                    .max_by_key(|(t, _)| *t)
                    .map(|(_, p)| p);
                if best.is_some() {
                    return best;
                }
            }
        }
    }
    None
}

/// Codex 现在的额度(最新 rollout 里最后一次报的)。读不到返回 None。
pub fn codex_quota(codex_home: &Path) -> Option<Quota> {
    codex_rate_limits_in(&latest_codex_rollout(codex_home)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = r#"{"timestamp":"2026-10-29T06:35:22.267Z","type":"event_msg","payload":{"type":"token_count","info":{},"rate_limits":{"limit_id":"codex","primary":{"used_percent":85.0,"window_minutes":300,"resets_at":1795847549},"secondary":{"used_percent":12.0,"window_minutes":10080,"resets_at":1796000000},"credits":{"has_credits":false},"plan_type":"plus","rate_limit_reached_type":null}}}"#;

    #[test]
    fn 读最近_rollout_的额度() {
        let home = std::env::temp_dir().join(format!("gtree-quota-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let old = home.join("sessions/2026/10/28");
        let new = home.join("sessions/2026/10/29");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("rollout-a.jsonl"), LINE.replace("85.0", "5.0")).unwrap();
        std::fs::write(new.join("rollout-b.jsonl"), format!("{{\"type\":\"session_meta\"}}\n{LINE}\n{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"agent_message\",\"message\":\"x\"}}}}\n")).unwrap();
        let q = codex_quota(&home).unwrap();
        assert_eq!(q.used_percent, Some(85.0));
        assert_eq!(q.resets_at, Some(1795847549));
        assert!(!q.exhausted);
        // 撞上限
        let hit = LINE.replace("\"rate_limit_reached_type\":null", "\"rate_limit_reached_type\":\"primary\"");
        let q = codex_rate_limits_of(&serde_json::from_str(&hit).unwrap()).unwrap();
        assert!(q.exhausted);
        assert!(codex_quota(&home.join("nope")).is_none());
        let _ = std::fs::remove_dir_all(&home);
    }
}
