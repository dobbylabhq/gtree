//! 手机「等你」卡片上的选项和命令从终端画面读(B13 第 2 步),不再猜「1 / 2 / esc」。
//!
//! - 扫一轮 agent 状态后,对每个在等授权 / 在问你、开在 gtree 终端里的会话,读那个终端此刻的屏幕,用
//!   [`gtree_core::cc_prompt::parse`] 认出提示,把问句、详情(工具名 + 命令)、真实选项和指纹写进 `waiting`([`enrich`])。
//!   认不出就不给选项 —— 手机上只给「去终端里回答」。
//! - 手机按某项时带回指纹;电脑当场再认一遍屏幕,对得上才按([`decide`]),不然回「画面已变」。
//!
//! 都是纯函数,读屏幕由调用方传进来,方便测试。

use std::collections::HashSet;

use gtree_core::cc_prompt::{self, Fingerprint, Prompt, Refuse};
use gtree_core::AgentPhase;
use gtree_remote::{AnswerError, PromptFp};
use serde_json::{json, Value};

/// 一块提示 → `waiting` 里多出来的字段。
fn prompt_fields(p: &Prompt) -> Value {
    let fp = p.fingerprint();
    json!({
        "question": p.question,
        "detail": p.detail,
        "truncated": p.truncated,
        "options": p.options.iter().map(|o| json!({ "key": o.key, "label": o.label, "selected": o.selected })).collect::<Vec<_>>(),
        "fp": { "question": fp.question, "detail": fp.detail, "options": fp.options },
    })
}

/// 给 agents JSON 里每个在等你的会话补上终端里认出来的提示。`screen(tab)` 返回那个终端此刻的屏幕文字
/// (不是 gtree 终端 / 已退出返回 None)。返回此刻在等你的标签(按键时用来判断 hook 状态)。
pub(super) fn enrich(v: &mut Value, mut screen: impl FnMut(&str) -> Option<String>) -> HashSet<String> {
    let mut waiting = HashSet::new();
    let Some(projects) = v.get_mut("projects").and_then(Value::as_array_mut) else { return waiting };
    for p in projects {
        let Some(wts) = p.get_mut("worktrees").and_then(Value::as_array_mut) else { continue };
        for w in wts {
            let Some(agents) = w.get_mut("agents").and_then(Value::as_array_mut) else { continue };
            for a in agents {
                let tab = a.get("tab").and_then(Value::as_str).unwrap_or("").to_string();
                let Some(wait) = a.get_mut("waiting").and_then(Value::as_object_mut) else { continue };
                let kind = wait.get("kind").and_then(Value::as_str).unwrap_or("");
                if !matches!(kind, "permission" | "question") || tab.is_empty() {
                    continue;
                }
                waiting.insert(tab.clone());
                let Some(text) = screen(&tab) else { continue };
                if let Some(Value::Object(extra)) = cc_prompt::parse(&text, AgentPhase::Waiting).map(|p| prompt_fields(&p)) {
                    wait.extend(extra);
                }
            }
        }
    }
    waiting
}

/// 手机要按 `key`、带着指纹 `fp`:对着此刻的屏幕再认一遍,返回要往终端里写的字节。
/// `waiting` = hook 说这个标签在等用户。数字键必须带指纹;esc 带了指纹也核对(没带就照按,取消是安全的)。
pub(super) fn decide(screen: &str, waiting: bool, key: &str, fp: Option<&PromptFp>) -> Result<Vec<u8>, AnswerError> {
    let phase = if waiting { AgentPhase::Waiting } else { AgentPhase::Idle };
    let seen = fp.map(|f| Fingerprint { question: f.question.clone(), detail: f.detail.clone(), options: f.options.clone() });
    if key == "esc" {
        if let Some(seen) = &seen {
            match cc_prompt::parse(screen, phase) {
                Some(p) if &p.fingerprint() == seen => {}
                _ => return Err(AnswerError::Changed),
            }
        }
        return Ok(b"\x1b".to_vec());
    }
    let Some(seen) = seen else { return Err(AnswerError::Changed) };
    match cc_prompt::confirm_key(screen, phase, &seen, key) {
        Ok(k) => Ok(k.into_bytes()),
        Err(Refuse::NoPrompt | Refuse::Changed | Refuse::NoSuchOption) => Err(AnswerError::Changed),
    }
}

#[cfg(test)]
mod tests {
    use super::{decide, enrich};
    use gtree_remote::{AnswerError, PromptFp};
    use serde_json::json;

    const BASH: &str = include_str!("../../../gtree-core/src/cc_prompt_samples/bash_2_1_319.txt");
    const WRITE: &str = include_str!("../../../gtree-core/src/cc_prompt_samples/write_2_1_319.txt");

    fn agents(kind: &str, tab: &str) -> serde_json::Value {
        json!({ "projects": [{ "name": "p", "worktrees": [{ "name": "w", "agents": [
            { "id": "s1", "tab": tab, "phase": "waiting", "waiting": { "kind": kind, "text": "要执行命令" } },
            { "id": "s2", "tab": "t9", "phase": "working" },
        ] }] }] })
    }

    fn fp_of(v: &serde_json::Value) -> PromptFp {
        let f = &v["projects"][0]["worktrees"][0]["agents"][0]["waiting"]["fp"];
        PromptFp { question: f["question"].as_str().unwrap().into(), detail: f["detail"].as_str().unwrap().into(), options: f["options"].as_str().unwrap().into() }
    }

    #[test]
    fn enrich_从屏幕读出选项和命令() {
        let mut v = agents("permission", "t1");
        let waiting = enrich(&mut v, |tab| (tab == "t1").then(|| BASH.to_string()));
        assert!(waiting.contains("t1") && !waiting.contains("t9"));
        let w = &v["projects"][0]["worktrees"][0]["agents"][0]["waiting"];
        assert_eq!(w["question"], "Do you want to proceed?");
        assert_eq!(w["detail"][0], "Bash command");
        assert_eq!(w["detail"].as_array().unwrap().last().unwrap(), "rm -rf build_output_dir_tmp");
        let opts = w["options"].as_array().unwrap();
        assert_eq!(opts.len(), 4);
        assert_eq!((opts[0]["key"].as_str(), opts[0]["label"].as_str(), opts[0]["selected"].as_bool()), (Some("1"), Some("Yes"), Some(true)));
        assert_eq!(opts[3]["label"], "No");
        assert_eq!(w["fp"]["question"].as_str().unwrap().len(), 32);
        // hook 给的那句话还在
        assert_eq!(w["text"], "要执行命令");
    }

    #[test]
    fn enrich_认不出就不给选项() {
        let mut v = agents("permission", "t1");
        enrich(&mut v, |_| Some("$ cargo build\n   Compiling foo\n".into()));
        let w = &v["projects"][0]["worktrees"][0]["agents"][0]["waiting"];
        assert!(w.get("options").is_none() && w.get("fp").is_none());
        // 不在 gtree 终端里(没有 tab)、做完一轮(idle):不读屏幕
        for (kind, tab) in [("permission", ""), ("idle", "t1")] {
            let mut v = agents(kind, tab);
            let mut read = false;
            enrich(&mut v, |_| {
                read = true;
                Some(BASH.into())
            });
            assert!(!read, "{kind}/{tab}");
        }
    }

    #[test]
    fn decide_指纹对上才按() {
        let mut v = agents("permission", "t1");
        enrich(&mut v, |_| Some(BASH.to_string()));
        let fp = fp_of(&v);
        // 同一块提示:按真实编号(4 = No)
        assert_eq!(decide(BASH, true, "1", Some(&fp)), Ok(b"1".to_vec()));
        assert_eq!(decide(BASH, true, "4", Some(&fp)), Ok(b"4".to_vec()));
        assert_eq!(decide(BASH, true, "esc", Some(&fp)), Ok(b"\x1b".to_vec()));
        // 没有第 5 项
        assert_eq!(decide(BASH, true, "5", Some(&fp)), Err(AnswerError::Changed));
        // 画面已经换成下一个授权(写文件):不按,哪怕编号都有
        assert_eq!(decide(WRITE, true, "1", Some(&fp)), Err(AnswerError::Changed));
        assert_eq!(decide(WRITE, true, "esc", Some(&fp)), Err(AnswerError::Changed));
        // hook 说已经不在等了
        assert_eq!(decide(BASH, false, "1", Some(&fp)), Err(AnswerError::Changed));
        // 数字键没指纹不按;esc 没指纹照按
        assert_eq!(decide(BASH, true, "1", None), Err(AnswerError::Changed));
        assert_eq!(decide("whatever", false, "esc", None), Ok(b"\x1b".to_vec()));
    }
}
