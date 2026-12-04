//! 回环转发:把一个 HTTP 请求 / WS 连接原样交给本机的 gtree-remote(自己监听的那个地址)。
//! 端到端加密通道解密出的请求走这里;中继隧道(`tunnel.rs`)有一份同样做法的实现。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use serde_json::Value;
use tungstenite::client::IntoClientRequest;
use tungstenite::Message;

fn timeout_kind(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
}

/// 要原样拼进请求行的 method / path 合不合规(和 `tunnel.rs` 对中继转来的请求同一套规矩):
/// method 1–8 个大写字母;path `/` 开头、≤8KB、只有可见 ASCII —— 空白、`\r\n`、制表符、NUL 都能改写请求行。
pub(crate) fn request_line_ok(method: &str, path: &str) -> bool {
    (1..=8).contains(&method.len())
        && method.bytes().all(|c| c.is_ascii_uppercase())
        && path.starts_with('/')
        && path.len() <= 8 * 1024
        && path.bytes().all(|c| c.is_ascii_graphic())
}

/// 转发一个 HTTP 请求。本机服务每个响应都带 Content-Length 并关连接,读到 EOF 就是结束。
/// `on_head(状态, 头)` 先调一次,然后 `on_chunk(正文片段)` 若干次;任何一个返回 Err 就停。`cancel` 置位也停(返回 Ok)。
#[allow(clippy::too_many_arguments)]
pub fn http_forward(
    local: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: &[u8],
    cancel: &AtomicBool,
    on_head: &mut dyn FnMut(u16, serde_json::Map<String, Value>) -> Result<(), String>,
    on_chunk: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    if !request_line_ok(method, path) {
        return Err("bad request line".into());
    }
    let mut s = TcpStream::connect_timeout(&local, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_millis(500))).ok();
    s.set_write_timeout(Some(Duration::from_secs(10))).ok();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {local}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        let k = k.to_ascii_lowercase();
        if matches!(k.as_str(), "host" | "connection" | "content-length" | "transfer-encoding" | "upgrade" | "expect")
            || !v.chars().all(|c| c == '\t' || !c.is_control())
            || k.is_empty()
            || !k.bytes().all(|c| c.is_ascii_graphic() && c != b':')
        {
            continue;
        }
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    s.write_all(body).map_err(|e| e.to_string())?;

    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    let (head_len, status, hdrs) = loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut raw = [httparse::EMPTY_HEADER; 64];
        let mut resp = httparse::Response::new(&mut raw);
        match resp.parse(&buf) {
            Ok(httparse::Status::Complete(n)) => {
                let h: serde_json::Map<String, Value> = resp
                    .headers
                    .iter()
                    .map(|h| (h.name.to_ascii_lowercase(), String::from_utf8_lossy(h.value).to_string()))
                    .filter(|(k, _)| !matches!(k.as_str(), "connection" | "transfer-encoding" | "content-length" | "keep-alive"))
                    .map(|(k, v)| (k, Value::String(v)))
                    .collect();
                break (n, resp.code.unwrap_or(502), h);
            }
            Ok(httparse::Status::Partial) if buf.len() < 64 * 1024 => {}
            _ => return Err("bad response from local server".into()),
        }
        match s.read(&mut chunk) {
            Ok(0) => return Err("local server closed".into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if timeout_kind(&e) => {}
            Err(e) => return Err(e.to_string()),
        }
    };
    on_head(status, hdrs)?;
    if method == "HEAD" {
        return Ok(());
    }
    if buf.len() > head_len {
        on_chunk(&buf[head_len..])?;
    }
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(());
        }
        match s.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(n) => on_chunk(&chunk[..n])?,
            Err(e) if timeout_kind(&e) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

pub enum WsIn {
    Text(String),
    Bin(Vec<u8>),
    Close,
}

pub enum WsEvent {
    Opened,
    Text(String),
    Bin(Vec<u8>),
    /// 本机那头关了(或出错),带关闭码
    Closed(u16),
    /// 没连上 / 握手失败
    Failed(String),
    /// 本机服务拒绝升级成 WS,带 HTTP 状态码(404 = 没有这个终端:标签已经关了 / 电脑上的 gtree 重启过)。
    /// 单独交出去,手机才分得清「这个终端没了、别再重连」和「暂时连不上」
    Rejected(u16),
}

/// 对本机服务开一个 WS 并双向转发,直到任一头关掉或 `stop`。事件经 `on_event` 交出去,要发给本机的消息从 `rx` 来。
pub fn ws_bridge(local: SocketAddr, path: &str, headers: &[(&str, String)], rx: &Receiver<WsIn>, on_event: &mut dyn FnMut(WsEvent), stop: &AtomicBool) {
    let Ok(stream) = TcpStream::connect_timeout(&local, Duration::from_secs(3)) else { return on_event(WsEvent::Failed("connect failed".into())) };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_nodelay(true);
    let Ok(mut request) = format!("ws://{local}{path}").into_client_request() else { return on_event(WsEvent::Failed("bad path".into())) };
    for (k, v) in headers {
        if let (Ok(name), Ok(val)) = (tungstenite::http::HeaderName::from_bytes(k.as_bytes()), tungstenite::http::HeaderValue::from_str(v)) {
            request.headers_mut().insert(name, val);
        }
    }
    let mut ws = match tungstenite::client(request, stream) {
        Ok((ws, _)) => ws,
        Err(tungstenite::handshake::HandshakeError::Failure(tungstenite::Error::Http(res))) => return on_event(WsEvent::Rejected(res.status().as_u16())),
        Err(_) => return on_event(WsEvent::Failed("handshake failed".into())),
    };
    let idle = Duration::from_millis(15);
    let _ = ws.get_mut().set_read_timeout(Some(idle));
    on_event(WsEvent::Opened);
    // 读本机那头时最多等这么久才去看手机发来的(rx):有动静后 2 秒内快拍(见 server.rs 的 WS_POLL_FAST)
    let mut active: Option<Instant> = None;
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if !crate::server::old_poll() {
            let _ = ws.get_mut().set_read_timeout(Some(crate::server::poll_for(active, idle)));
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                active = Some(Instant::now());
                on_event(WsEvent::Text(t.as_str().to_string()))
            }
            Ok(Message::Binary(b)) => {
                active = Some(Instant::now());
                on_event(WsEvent::Bin(b.to_vec()))
            }
            Ok(Message::Close(_)) => return on_event(WsEvent::Closed(1000)),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if timeout_kind(&e) => {}
            Err(_) => return on_event(WsEvent::Closed(1011)),
        }
        while let Ok(m) = rx.try_recv() {
            active = Some(Instant::now());
            let r = match m {
                WsIn::Text(s) => ws.send(Message::text(s)),
                WsIn::Bin(b) => ws.send(Message::binary(b)),
                WsIn::Close => {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    return;
                }
            };
            if r.is_err() {
                return on_event(WsEvent::Closed(1011));
            }
        }
    }
    let _ = ws.close(None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::channel;

    /// 本机服务回 404(没有这个终端)时交出 `Rejected(404)`,不是笼统的 `Failed` —— 手机靠它认出「终端没了、别再重连」
    #[test]
    fn 本机拒绝升级_带回状态码() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            let body = r#"{"error":"no_such_terminal"}"#;
            let _ = write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        });
        let (_tx, rx) = channel::<WsIn>();
        let mut got = Vec::new();
        ws_bridge(addr, "/api/tl/x", &[], &rx, &mut |ev| got.push(ev), &AtomicBool::new(false));
        srv.join().unwrap();
        assert!(matches!(got.as_slice(), [WsEvent::Rejected(404)]), "应只交出 Rejected(404)");
    }

    #[test]
    fn 请求行校验() {
        assert!(request_line_ok("GET", "/api/hello?x=1%20"));
        for (m, p) in [
            ("", "/api/x"),
            ("get", "/api/x"),
            ("GETTTTTTT", "/api/x"),
            ("GET", "api/x"),
            ("GET", "/api/x HTTP/1.1\r\nX: y"),
            ("GET", "/api/x\ty"),
            ("GET", "/api/\0"),
            ("GET", "/api/中"),
            ("G T", "/api/x"),
        ] {
            assert!(!request_line_ok(m, p), "{m:?} {p:?}");
        }
        assert!(!request_line_ok("GET", &format!("/{}", "a".repeat(8 * 1024))));
    }

    /// 头名 / 头值里的控制字符、空名字一律丢掉,不会拼出第二行
    #[test]
    fn 转发时丢掉坏请求头() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let srv = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                }
            }
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            String::from_utf8_lossy(&got).to_string()
        });
        let h = |k: &str, v: &str| (k.to_string(), v.to_string());
        let headers = vec![
            h("x-ok", "fine\tvalue"),
            h("x-crlf", "a\r\nx-injected: 1"),
            h("x-nul", "a\0b"),
            h("x\rbad", "v"),
            h("", "v"),
            h("content-length", "999"),
            h("host", "evil"),
        ];
        let mut status = 0;
        http_forward(addr, "GET", "/api/x", &headers, b"", &AtomicBool::new(false), &mut |s, _| {
            status = s;
            Ok(())
        }, &mut |_| Ok(()))
        .unwrap();
        let req = srv.join().unwrap();
        assert_eq!(status, 200);
        assert!(req.contains("x-ok: fine\tvalue\r\n"), "{req}");
        for bad in ["x-injected", "x-crlf", "x-nul", "bad", "999", "evil"] {
            assert!(!req.contains(bad), "{bad} 不该出现:{req}");
        }
        assert_eq!(req.matches("\r\n").count(), 6, "请求行 + Host + Connection + Content-Length + x-ok + 空行:{req}");
    }

    #[test]
    fn 连不上_仍是失败() {
        // 绑一个端口再放掉,确保没人在听
        let addr = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let (_tx, rx) = channel::<WsIn>();
        let mut got = Vec::new();
        ws_bridge(addr, "/api/tl/x", &[], &rx, &mut |ev| got.push(ev), &AtomicBool::new(false));
        assert!(matches!(got.as_slice(), [WsEvent::Failed(_)]));
    }
}
