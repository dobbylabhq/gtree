//! 对话视图协议(todo B15):`WS /api/convo/<tab>?sid=&epoch=&off=`。
//!
//! 这里只定义消息长什么样(解析手机发来的、拼图片块),会话逻辑(找会话记录、什么时候推)在界面进程里
//! (`gtree-ui/src/remote/convo.rs`)。事件本身由界面进程按 `gtree_core::convo` 拼成 JSON。
//!
//! 电脑 → 手机:
//! - `init {v, sid, epoch, from, off, events, more_before}`:接上时(游标对不上 / 没带游标)发最近几轮;`from` 是这批事件的起点偏移
//! - `ev {sid, epoch, off, events}`:新增的事件(合批)
//! - `page {from, events, more_before}`:回手机的 `before`(往上翻)
//! - `reset`:会话记录被重写 / 换了会话,手机清掉缓存,紧接着会有新的 `init`
//! - `status {phase, tool, arg, since}`:状态变了才发(`phase` = idle / working / tool / waiting / exited)
//! - `said {cid, ok, err}`:回 `say`;`img_ok {id}` / `img_err {id, err}`:回图片块
//! - `cmds {skills}`:会话里能用的技能 `[[名字, 说明], …]`(接上时、换会话时各一次)
//! - `none {reason}`:这个标签找不到会话记录(手机退到终端入口)
//!
//! 手机 → 电脑:
//! - `before {off, turns}`:要 `off` 之前的 `turns` 轮
//! - `say {text, cid, images}`:发一句话;`images` 是先用 `img` 传上来的图片 id
//! - `key {k}`:`esc`(停下)/ `shift-tab`(切模式)
//! - `img {id, seq, last, d}`:图片分块上传(`d` 是 base64,每块解码后最多 [`IMG_CHUNK_MAX`])

use base64::Engine;
use serde_json::Value;

/// 协议版本(加字段不抬,改语义才抬)。
pub const VERSION: u32 = 1;
/// 一次 `before` 最多要几轮。
pub const TURNS_MAX: u32 = 20;
/// 一句话最多多少字节(粘一大段日志也够)。
pub const SAY_MAX: usize = 32 * 1024;
/// 一张图解码后最多多大(手机已经压过,长边约 2000 像素)。
pub const IMG_MAX: usize = 8 * 1024 * 1024;
/// 图片一块解码后最多多大(WS 一条消息上限 256KB,base64 后 4/3 倍)。
pub const IMG_CHUNK_MAX: usize = 128 * 1024;
/// 一句话最多带几张图。
pub const IMAGES_PER_SAY: usize = 6;

/// 手机发来的消息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvoIn {
    Before { off: u64, turns: u32 },
    Say { text: String, cid: String, images: Vec<String> },
    Key { k: Key },
    Img { id: String, seq: u32, last: bool, data: Vec<u8> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Esc,
    ShiftTab,
}

/// 一条对话连接。Drop = 手机断开。
pub trait ConvoConn: Send {
    fn recv(&self, m: ConvoIn);
}

/// 手机手上的游标(断线回来只补缺的)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub sid: String,
    pub epoch: u32,
    pub off: u64,
}

/// 从查询串取游标;三个都在且格式对才算。
pub fn cursor(query: &[(String, String)]) -> Option<Cursor> {
    let get = |k: &str| query.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let sid = get("sid")?;
    if !valid_id(sid) {
        return None;
    }
    Some(Cursor { sid: sid.to_string(), epoch: get("epoch")?.parse().ok()?, off: get("off")?.parse().ok()? })
}

/// 会话 id / 图片 id / cid:只收字母数字和 `-` `_`,最长 64。
pub fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// 解析手机发来的一条。不认识的 / 不合法的返回 None(静默丢掉)。
pub fn parse(text: &str) -> Option<ConvoIn> {
    let v: Value = serde_json::from_str(text).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str);
    match s("t")? {
        "before" => Some(ConvoIn::Before {
            off: v.get("off")?.as_u64()?,
            turns: v.get("turns").and_then(Value::as_u64).unwrap_or(3).clamp(1, TURNS_MAX as u64) as u32,
        }),
        "say" => {
            let text = s("text")?;
            let cid = s("cid")?;
            if text.len() > SAY_MAX || !valid_id(cid) {
                return None;
            }
            let images: Vec<String> = match v.get("images") {
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                _ => Vec::new(),
            };
            if images.len() > IMAGES_PER_SAY || !images.iter().all(|i| valid_id(i)) {
                return None;
            }
            if text.trim().is_empty() && images.is_empty() {
                return None;
            }
            Some(ConvoIn::Say { text: text.to_string(), cid: cid.to_string(), images })
        }
        "key" => match s("k")? {
            "esc" => Some(ConvoIn::Key { k: Key::Esc }),
            "shift-tab" => Some(ConvoIn::Key { k: Key::ShiftTab }),
            _ => None,
        },
        "img" => {
            let id = s("id")?;
            if !valid_id(id) {
                return None;
            }
            let data = base64::engine::general_purpose::STANDARD.decode(s("d")?).ok()?;
            if data.len() > IMG_CHUNK_MAX {
                return None;
            }
            Some(ConvoIn::Img {
                id: id.to_string(),
                seq: v.get("seq")?.as_u64()? as u32,
                last: v.get("last").and_then(Value::as_bool).unwrap_or(false),
                data,
            })
        }
        _ => None,
    }
}

/// 图片是什么格式(看文件头,不信手机说的):扩展名。不是常见图片返回 None。
pub fn image_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// 一张正在分块上传的图。块必须按顺序来(`seq` 从 0 起);乱序、超大一律作废。
#[derive(Default)]
pub struct ImgUpload {
    next: u32,
    pub data: Vec<u8>,
    failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImgError {
    /// 块乱序 / 重复
    Order,
    TooLarge,
    /// 不是 png / jpg / gif / webp
    NotImage,
}

impl ImgError {
    pub fn code(self) -> &'static str {
        match self {
            ImgError::Order => "order",
            ImgError::TooLarge => "too_large",
            ImgError::NotImage => "not_image",
        }
    }
}

impl ImgUpload {
    /// 收一块。返回 Ok(Some(扩展名)) = 收齐了;Ok(None) = 还要;Err = 作废(之后的块都不收)。
    pub fn push(&mut self, seq: u32, last: bool, chunk: &[u8]) -> Result<Option<&'static str>, ImgError> {
        if self.failed {
            return Err(ImgError::Order);
        }
        if seq != self.next {
            self.failed = true;
            return Err(ImgError::Order);
        }
        if self.data.len() + chunk.len() > IMG_MAX {
            self.failed = true;
            self.data = Vec::new();
            return Err(ImgError::TooLarge);
        }
        self.data.extend_from_slice(chunk);
        self.next += 1;
        if !last {
            return Ok(None);
        }
        match image_ext(&self.data) {
            Some(ext) => Ok(Some(ext)),
            None => {
                self.failed = true;
                Err(ImgError::NotImage)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_messages() {
        assert_eq!(parse(r#"{"t":"before","off":100,"turns":99}"#), Some(ConvoIn::Before { off: 100, turns: TURNS_MAX }));
        assert_eq!(
            parse(r#"{"t":"say","text":"改一下","cid":"c1","images":["i1"]}"#),
            Some(ConvoIn::Say { text: "改一下".into(), cid: "c1".into(), images: vec!["i1".into()] })
        );
        // 只有图片也行;空话不行;cid / 图片 id 不合法不行
        assert!(parse(r#"{"t":"say","text":"","cid":"c1","images":["i1"]}"#).is_some());
        assert!(parse(r#"{"t":"say","text":"  ","cid":"c1"}"#).is_none());
        assert!(parse(r#"{"t":"say","text":"x","cid":"../x"}"#).is_none());
        assert!(parse(r#"{"t":"say","text":"x","cid":"c","images":["a/b"]}"#).is_none());
        let long = "x".repeat(SAY_MAX + 1);
        assert!(parse(&format!(r#"{{"t":"say","text":"{long}","cid":"c"}}"#)).is_none());
        assert_eq!(parse(r#"{"t":"key","k":"esc"}"#), Some(ConvoIn::Key { k: Key::Esc }));
        assert_eq!(parse(r#"{"t":"key","k":"ctrl-c"}"#), None);
        assert_eq!(parse(r#"{"t":"nope"}"#), None);
        assert_eq!(parse("not json"), None);
    }

    #[test]
    fn cursor_from_query() {
        let q = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert_eq!(cursor(&q(&[("sid", "abc-1"), ("epoch", "2"), ("off", "300")])), Some(Cursor { sid: "abc-1".into(), epoch: 2, off: 300 }));
        assert_eq!(cursor(&q(&[("sid", "abc"), ("off", "3")])), None);
        assert_eq!(cursor(&q(&[("sid", "a/../b"), ("epoch", "0"), ("off", "3")])), None);
    }

    #[test]
    fn image_upload() {
        let png = b"\x89PNG\r\n\x1a\nrest-of-file";
        let mut u = ImgUpload::default();
        assert_eq!(u.push(0, false, &png[..5]), Ok(None));
        assert_eq!(u.push(1, true, &png[5..]), Ok(Some("png")));
        assert_eq!(u.data, png);
        // 乱序作废,之后都不收
        let mut u = ImgUpload::default();
        assert_eq!(u.push(1, false, b"x"), Err(ImgError::Order));
        assert_eq!(u.push(0, true, png), Err(ImgError::Order));
        // 不是图片
        let mut u = ImgUpload::default();
        assert_eq!(u.push(0, true, b"#!/bin/sh\nrm -rf /"), Err(ImgError::NotImage));
        // 太大
        let mut u = ImgUpload::default();
        let big = vec![0u8; IMG_CHUNK_MAX];
        let mut r = Ok(None);
        for i in 0..(IMG_MAX / IMG_CHUNK_MAX + 1) as u32 {
            r = u.push(i, false, &big);
            if r.is_err() {
                break;
            }
        }
        assert_eq!(r, Err(ImgError::TooLarge));
        // base64 解码后超过一块的上限:丢掉
        let d = base64::engine::general_purpose::STANDARD.encode(vec![0u8; IMG_CHUNK_MAX + 1]);
        assert!(parse(&format!(r#"{{"t":"img","id":"i","seq":0,"d":"{d}"}}"#)).is_none());
    }
}
