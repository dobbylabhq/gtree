//! 极小的 HTTP/1.1 读写:只够这个服务用(请求头 + Content-Length 的请求体;响应一律 `Connection: close`)。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const MAX_HEAD: usize = 16 * 1024;
/// 收完一个请求(头 + 体)总共最多等多久。只设「每次 read 的超时」不够:对方每 9 秒滴一个字节,
/// 每次 read 都不超时,一条连接就能挂好几个小时 —— 64 条就把连接位占满,手机再也连不上(慢速攻击)。
pub const READ_DEADLINE: Duration = Duration::from_secs(15);
/// 单次 read 最长等多久(总时限之内)
const READ_STEP: Duration = Duration::from_secs(10);

pub struct Request {
    pub method: String,
    /// 解码后的路径,不含查询串
    pub path: String,
    pub query: Vec<(String, String)>,
    /// 名字小写
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    pub fn query_get(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

#[derive(Debug)]
pub enum ReadError {
    /// 对方没发完就断了 / 超时:不用回应
    Closed,
    /// 该回一个错误状态
    Status(u16),
}

pub fn read_request(stream: &mut TcpStream, max_body: usize) -> Result<Request, ReadError> {
    read_request_within(stream, max_body, READ_DEADLINE)
}

/// 同 [`read_request`],总时限可调(测试用短的)。
pub fn read_request_within(stream: &mut TcpStream, max_body: usize, limit: Duration) -> Result<Request, ReadError> {
    let deadline = Instant::now() + limit;
    // 每次 read 之前把超时设成「离总时限还剩多少」(不超过 READ_STEP);到点了当对方断了
    let arm = |s: &TcpStream| -> Result<(), ReadError> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ReadError::Closed);
        }
        s.set_read_timeout(Some(left.min(READ_STEP))).map_err(|_| ReadError::Closed)
    };
    let mut buf: Vec<u8> = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    let (head_len, method, target, headers) = loop {
        let mut hdrs = [httparse::EMPTY_HEADER; 64];
        let mut req = httparse::Request::new(&mut hdrs);
        match req.parse(&buf) {
            Ok(httparse::Status::Complete(n)) => {
                let headers: Vec<(String, String)> = req
                    .headers
                    .iter()
                    .map(|h| (h.name.to_ascii_lowercase(), String::from_utf8_lossy(h.value).trim().to_string()))
                    .collect();
                break (n, req.method.unwrap_or("").to_string(), req.path.unwrap_or("").to_string(), headers);
            }
            Ok(httparse::Status::Partial) => {
                if buf.len() > MAX_HEAD {
                    return Err(ReadError::Status(431));
                }
            }
            Err(_) => return Err(ReadError::Status(400)),
        }
        arm(stream)?;
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(ReadError::Closed),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    if headers.iter().any(|(k, _)| k == "transfer-encoding") {
        return Err(ReadError::Status(411));
    }
    let len = match headers.iter().find(|(k, _)| k == "content-length") {
        Some((_, v)) => v.parse::<usize>().map_err(|_| ReadError::Status(400))?,
        None => 0,
    };
    if len > max_body {
        return Err(ReadError::Status(413));
    }
    let mut body: Vec<u8> = buf[head_len..].to_vec();
    body.truncate(len);
    while body.len() < len {
        arm(stream)?;
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(ReadError::Closed),
            Ok(n) => {
                let take = n.min(len - body.len());
                body.extend_from_slice(&chunk[..take]);
            }
        }
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target.as_str(), ""),
    };
    let query = query
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|kv| match kv.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(kv), String::new()),
        })
        .collect();
    Ok(Request { method, path: percent_decode(path), query, headers, body })
}

/// `%XX` 解码(不把 `+` 当空格:路径里的 `+` 就是加号;查询里本服务也不用空格)。坏序列原样保留。
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hexval(b[i + 1]), hexval(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hexval(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

pub fn reason(status: u16) -> &'static str {
    match status {
        101 => "Switching Protocols",
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Payload Too Large",
        426 => "Upgrade Required",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

pub fn write_head(stream: &mut TcpStream, status: u16, headers: &[(&str, String)]) -> std::io::Result<()> {
    let mut s = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (k, v) in headers {
        s.push_str(k);
        s.push_str(": ");
        s.push_str(v);
        s.push_str("\r\n");
    }
    s.push_str("\r\n");
    stream.write_all(s.as_bytes())
}

/// 写一个完整响应。`head_only`(HEAD 请求)只写头,Content-Length 仍是实际长度。
pub fn respond(stream: &mut TcpStream, status: u16, content_type: &str, extra: &[(&str, String)], body: &[u8], head_only: bool) {
    let mut h: Vec<(&str, String)> = vec![
        ("Content-Type", content_type.to_string()),
        ("Content-Length", body.len().to_string()),
        ("Connection", "close".to_string()),
        ("X-Content-Type-Options", "nosniff".to_string()),
        ("Referrer-Policy", "no-referrer".to_string()),
    ];
    h.extend(extra.iter().map(|(k, v)| (*k, v.clone())));
    if write_head(stream, status, &h).is_ok() && !head_only {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

pub fn respond_json(stream: &mut TcpStream, status: u16, value: &serde_json::Value) {
    // 接口返回的是账号 / 终端内容,别让任何中间层缓存
    respond(stream, status, "application/json; charset=utf-8", &[("Cache-Control", "no-store".into())], value.to_string().as_bytes(), false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 百分号解码() {
        assert_eq!(percent_decode("/a%20b/%E4%B8%AD"), "/a b/中");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
        assert_eq!(percent_decode("a+b"), "a+b");
        assert_eq!(percent_decode("%2e%2e"), "..");
    }

    /// 本地一对连接:(客户端, 服务端)
    fn pair() -> (TcpStream, TcpStream) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s, _) = l.accept().unwrap();
        (c, s)
    }

    #[test]
    fn 慢速滴字节_到总时限就放弃() {
        let (mut c, mut s) = pair();
        // 每 100ms 滴一个字节,永远不发完请求头;单次 read 从不超时
        let dripper = std::thread::spawn(move || {
            for b in b"GET /api/hello HTTP/1.1\r\nX-Slow: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".iter().cycle().take(200) {
                if c.write_all(&[*b]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let t = Instant::now();
        let r = read_request_within(&mut s, 1024, Duration::from_millis(800));
        assert!(matches!(r, Err(ReadError::Closed)), "{:?}", r.err());
        assert!(t.elapsed() < Duration::from_secs(3), "总时限没起作用:{:?}", t.elapsed());
        drop(s);
        let _ = dripper.join();
    }

    #[test]
    fn 请求体慢慢发_也受总时限() {
        let (mut c, mut s) = pair();
        c.write_all(b"POST /api/answer HTTP/1.1\r\nContent-Length: 100\r\n\r\nab").unwrap();
        let t = Instant::now();
        let r = read_request_within(&mut s, 1024, Duration::from_millis(500));
        assert!(matches!(r, Err(ReadError::Closed)));
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    /// 畸形 / 超长输入:只许返回错误,不许 panic、不许无限读
    #[test]
    fn 畸形请求_不panic() {
        let cases: Vec<Vec<u8>> = vec![
            b"\r\n\r\n".to_vec(),
            b"GET\r\n\r\n".to_vec(),
            b"GET / HTTP/9.9\r\n\r\n".to_vec(),
            b"G\x00T / HTTP/1.1\r\n\r\n".to_vec(),
            b"GET / HTTP/1.1\r\nContent-Length: -1\r\n\r\n".to_vec(),
            b"GET / HTTP/1.1\r\nContent-Length: 99999999999999999999999\r\n\r\n".to_vec(),
            b"GET / HTTP/1.1\r\nContent-Length: 1, 2\r\n\r\n".to_vec(),
            b"GET / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec(),
            b"GET /%ff%fe%%%2 HTTP/1.1\r\n\r\n".to_vec(),
            b"GET /?&&=&k&=v%zz HTTP/1.1\r\n\r\n".to_vec(),
            [b"GET / HTTP/1.1\r\n".to_vec(), (0..100).flat_map(|i| format!("H{i}: v\r\n").into_bytes()).collect(), b"\r\n".to_vec()].concat(),
            [b"GET /".to_vec(), vec![b'a'; 40 * 1024]].concat(),
            [b"GET / HTTP/1.1\r\nX: ".to_vec(), vec![0xff; 20 * 1024]].concat(),
        ];
        for raw in cases {
            let (mut c, mut s) = pair();
            let w = std::thread::spawn(move || {
                let _ = c.write_all(&raw);
                c
            });
            let r = read_request_within(&mut s, 1024, Duration::from_millis(500));
            let _c = w.join().unwrap();
            if let Ok(req) = r {
                // 能解析出来的,解码结果也得是合法 UTF-8 字符串(lossy)
                assert!(req.body.len() <= 1024);
            }
        }
    }

    #[test]
    fn 百分号解码_任意字节不panic() {
        for s in ["%", "%%", "%%%", "%e4%b8", "%E4%B8%AD%", "a%", "%a", "\u{10FFFF}%41"] {
            let _ = percent_decode(s);
        }
        assert_eq!(percent_decode("%41%"), "A%");
    }
}
