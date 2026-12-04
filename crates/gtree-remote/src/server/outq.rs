//! 加密通道的外发队列(B13 第 9 步):终端帧优先,大文件分块、和别的请求轮流发。
//!
//! 一条通道里同时走终端(时间线 / 整屏帧)、事件和 HTTP 请求的回应。以前所有帧按产生顺序排一个队:
//! 手机点开一张 5MB 的图,几百个分块排在前面,终端的回显、「等你」的回答都要等图发完(中继下就是几秒)。现在:
//! - **高优先**:通道里的 WS 帧(终端、事件)、设备状态、错误 —— 有就先发;
//! - **低优先**:HTTP 回应(`res` + `chunk`… + `end`),按请求分开排,**每个请求轮流发一帧**,小请求不被大文件堵住;
//!   同一个请求内部顺序不变(`res` 在前、`end` 在后)。
//! - 分块:回应体按 [`CHUNK`] 切开再编码,单帧大小有上限,高优先的帧最多等一块。

use std::collections::{HashMap, VecDeque};

/// 回应体一块的上限(编码前)。
pub(super) const CHUNK: usize = 32 * 1024;

/// 工人线程交给通道主循环的一帧(明文 JSON)。
pub(super) enum Out {
    /// 终端 / 事件 WS 帧、设备状态、错误
    Hi(String),
    /// HTTP 回应的一帧:`(请求 id, 帧)`
    Lo(String, String),
}

#[derive(Default)]
pub(super) struct OutQueue {
    hi: VecDeque<String>,
    lo: HashMap<String, VecDeque<String>>,
    /// 轮到谁(有帧待发的请求 id,按到达先后)
    turn: VecDeque<String>,
}

impl OutQueue {
    pub(super) fn push(&mut self, o: Out) {
        match o {
            Out::Hi(s) => self.hi.push_back(s),
            Out::Lo(id, s) => {
                let q = self.lo.entry(id.clone()).or_default();
                if q.is_empty() {
                    self.turn.push_back(id);
                }
                q.push_back(s);
            }
        }
    }

    /// 下一帧:高优先的先;没有就轮到下一个请求、发它的一帧。
    pub(super) fn pop(&mut self) -> Option<String> {
        self.pop_kind().map(|(s, _)| s)
    }

    /// 同 [`OutQueue::pop`],另外说这一帧是不是低优先的(主循环按它算每轮的低优先额度)。
    pub(super) fn pop_kind(&mut self) -> Option<(String, bool)> {
        if let Some(s) = self.hi.pop_front() {
            return Some((s, false));
        }
        let id = self.turn.pop_front()?;
        let q = self.lo.get_mut(&id)?;
        let s = q.pop_front();
        if q.is_empty() {
            self.lo.remove(&id);
        } else {
            self.turn.push_back(id);
        }
        s.map(|s| (s, true))
    }

    pub(super) fn hi_empty(&self) -> bool {
        self.hi.is_empty()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.hi.is_empty() && self.turn.is_empty()
    }
}

/// 把一段回应体切成不超过 [`CHUNK`] 的块。
pub(super) fn split(body: &[u8]) -> impl Iterator<Item = &[u8]> {
    body.chunks(CHUNK)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lo(id: &str, s: &str) -> Out {
        Out::Lo(id.into(), s.into())
    }

    #[test]
    fn 终端帧插队_大文件和小请求轮流() {
        let mut q = OutQueue::default();
        // 一张大图先排了好几块,然后来了一个小请求和两帧终端
        q.push(lo("img", "res"));
        for i in 0..4 {
            q.push(lo("img", &format!("c{i}")));
        }
        q.push(lo("img", "end"));
        q.push(lo("ans", "res"));
        q.push(lo("ans", "c"));
        q.push(lo("ans", "end"));
        q.push(Out::Hi("term1".into()));
        assert_eq!(q.pop().as_deref(), Some("term1"));
        assert_eq!(q.pop().as_deref(), Some("res")); // img
        assert_eq!(q.pop().as_deref(), Some("res")); // ans
        // 中途又来一帧终端:下一帧就是它
        q.push(Out::Hi("term2".into()));
        assert_eq!(q.pop().as_deref(), Some("term2"));
        let rest: Vec<String> = std::iter::from_fn(|| q.pop()).collect();
        // 小请求在大图发完之前就发完了;各自内部顺序不变
        assert_eq!(rest, ["c0", "c", "c1", "end", "c2", "c3", "end"]);
        assert!(q.is_empty());
    }

    #[test]
    fn 同一请求顺序不变() {
        let mut q = OutQueue::default();
        for s in ["res", "a", "b", "end"] {
            q.push(lo("x", s));
        }
        let got: Vec<String> = std::iter::from_fn(|| q.pop()).collect();
        assert_eq!(got, ["res", "a", "b", "end"]);
        // 发完之后同一个 id 再来(不会发生,但别丢)
        q.push(lo("x", "again"));
        assert_eq!(q.pop().as_deref(), Some("again"));
        assert_eq!(q.pop(), None);
    }

    #[test]
    fn 分块不超过上限() {
        let body = vec![7u8; CHUNK * 2 + 5];
        let parts: Vec<&[u8]> = split(&body).collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [CHUNK, CHUNK, 5]);
        assert_eq!(split(&[]).count(), 0);
    }
}
