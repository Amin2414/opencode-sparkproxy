//! Minimal HTTP/1.1 client on top of raw TCP sockets. We only talk to
//! localhost (OpenCode service) and `ip-api.com`, so we avoid pulling a full
//! HTTP/TLS stack into the static binary. Supports Content-Length, chunked
//! responses and a streaming line reader for Server-Sent Events.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use crate::util;

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.body).ok()
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn resolve(host: &str, port: u16, timeout: Duration) -> Result<SocketAddr, String> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS {}: {}", host, e))?;
    let mut last = None;
    for a in addrs {
        match TcpStream::connect_timeout(&a, timeout) {
            Ok(_) => return Ok(a),
            Err(e) => last = Some(e.to_string()),
        }
    }
    Err(last.unwrap_or_else(|| format!("DNS {}: heç bir ünvan", host)))
}

fn connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    let addr = resolve(host, port, timeout)?;
    let s = TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("qoşulma {}:{}: {}", host, port, e))?;
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(timeout));
    let _ = s.set_nodelay(true);
    Ok(s)
}

fn build_request(
    method: &str,
    host: &str,
    port: u16,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    stream: bool,
) -> Vec<u8> {
    let mut req = String::new();
    req.push_str(&format!("{} {} HTTP/1.1\r\n", method, path));
    if port == 80 {
        req.push_str(&format!("Host: {}\r\n", host));
    } else {
        req.push_str(&format!("Host: {}:{}\r\n", host, port));
    }
    req.push_str("User-Agent: OpenCode-SparkProxy/1.0\r\n");
    req.push_str("Accept-Encoding: identity\r\n");
    req.push_str("Connection: close\r\n");
    let mut has_content_type = false;
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("content-type") {
            has_content_type = true;
        }
        req.push_str(&format!("{}: {}\r\n", k, v));
    }
    if let Some(b) = body {
        if !has_content_type {
            req.push_str("Content-Type: application/json\r\n");
        }
        req.push_str(&format!("Content-Length: {}\r\n", b.len()));
    } else if method != "GET" && method != "HEAD" {
        req.push_str("Content-Length: 0\r\n");
    }
    if stream {
        req.push_str("Accept: text/event-stream\r\n");
    }
    req.push_str("\r\n");
    let mut out = req.into_bytes();
    if let Some(b) = body {
        out.extend_from_slice(b);
    }
    out
}

pub fn basic_auth(user: &str, password: &str) -> String {
    format!("Basic {}", util::base64(format!("{}:{}", user, password).as_bytes()))
}

fn parse_head(data: &[u8]) -> Option<(u16, Vec<(String, String)>, usize)> {
    let pos = data.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&data[..pos]);
    let mut lines = head.split("\r\n");
    let status_line = lines.next()?;
    let mut parts = status_line.split_whitespace();
    let _http = parts.next()?;
    let status: u16 = parts.next()?.parse().ok()?;
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    Some((status, headers, pos + 4))
}

pub fn decode_chunked(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = data;
    loop {
        let Some(pos) = rest.windows(2).position(|w| w == b"\r\n") else { break };
        let line = String::from_utf8_lossy(&rest[..pos]);
        let size_str = line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_str, 16) else { break };
        rest = &rest[pos + 2..];
        if size == 0 {
            break;
        }
        if rest.len() < size {
            out.extend_from_slice(rest);
            break;
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size..];
        if rest.starts_with(b"\r\n") {
            rest = &rest[2..];
        }
    }
    out
}

pub fn request(
    method: &str,
    host: &str,
    port: u16,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<HttpResponse, String> {
    let mut stream = connect(host, port, timeout)?;
    let req = build_request(method, host, port, path, headers, body, false);
    stream
        .write_all(&req)
        .map_err(|e| format!("yazma xətası: {}", e))?;
    let mut data = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => data.extend_from_slice(&buf[..n]),
            Err(e) => {
                if e.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                if data.is_empty() {
                    return Err(format!("oxuma xətası: {}", e));
                }
                break;
            }
        }
        // If we already have the complete body, stop early (server may keep
        // the connection open briefly even with Connection: close).
        if let Some((_, ref headers, body_start)) = parse_head(&data) {
            let chunked = headers
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.to_lowercase().contains("chunked"));
            if !chunked {
                if let Some((_, v)) = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")) {
                    if let Ok(len) = v.parse::<usize>() {
                        if data.len() >= body_start + len {
                            break;
                        }
                    }
                }
            }
        }
    }
    let Some((status, headers, body_start)) = parse_head(&data) else {
        return Err(format!("HTTP cavabı oxunmadı ({} bayt)", data.len()));
    };
    let raw_body = &data[body_start..];
    let chunked = headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.to_lowercase().contains("chunked"));
    let body = if chunked {
        decode_chunked(raw_body)
    } else {
        raw_body.to_vec()
    };
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

pub fn get(host: &str, port: u16, path: &str, auth: Option<&str>, timeout: Duration) -> Result<HttpResponse, String> {
    let mut headers: Vec<(&str, &str)> = vec![("Accept", "application/json")];
    if let Some(a) = auth {
        headers.push(("Authorization", a));
    }
    request("GET", host, port, path, &headers, None, timeout)
}

pub fn post_json(
    host: &str,
    port: u16,
    path: &str,
    auth: Option<&str>,
    body: &str,
    timeout: Duration,
) -> Result<HttpResponse, String> {
    let mut headers: Vec<(&str, &str)> = vec![("Accept", "application/json")];
    if let Some(a) = auth {
        headers.push(("Authorization", a));
    }
    request("POST", host, port, path, &headers, Some(body.as_bytes()), timeout)
}

/// Blocking SSE connection with incremental chunked decoding.
pub struct SseConn {
    stream: TcpStream,
    raw: Vec<u8>,
    out: Vec<u8>,
    chunked: bool,
    state: ChunkState,
    eof: bool,
}

#[derive(Clone, Copy)]
enum ChunkState {
    Size,
    Data(usize),
    Done,
}

impl SseConn {
    pub fn connect(host: &str, port: u16, path: &str, auth: &str, read_timeout: Duration) -> Result<SseConn, String> {
        let connect_timeout = Duration::from_secs(5);
        let mut stream = connect(host, port, connect_timeout)?;
        let _ = stream.set_read_timeout(Some(read_timeout));
        let req = build_request(
            "GET",
            host,
            port,
            path,
            &[("Authorization", auth), ("Cache-Control", "no-cache")],
            None,
            true,
        );
        stream.write_all(&req).map_err(|e| format!("SSE yazma: {}", e))?;
        // Read response head first.
        let mut head = Vec::new();
        let mut buf = [0u8; 4096];
        let deadline = Instant::now() + connect_timeout;
        let (status, headers, rest) = loop {
            match stream.read(&mut buf) {
                Ok(0) => return Err("SSE: bağlantı bağlandı".into()),
                Ok(n) => head.extend_from_slice(&buf[..n]),
                Err(e) => {
                    if Instant::now() > deadline {
                        return Err(format!("SSE cavab vaxtı bitdi: {}", e));
                    }
                    continue;
                }
            }
            if let Some((status, headers, body_start)) = parse_head(&head) {
                break (status, headers, head[body_start..].to_vec());
            }
            if head.len() > 64 * 1024 {
                return Err("SSE: cavab başlığı çox böyükdür".into());
            }
        };
        if status != 200 {
            return Err(format!("SSE HTTP {}", status));
        }
        let chunked = headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.to_lowercase().contains("chunked"));
        Ok(SseConn {
            stream,
            raw: rest,
            out: Vec::new(),
            chunked,
            state: ChunkState::Size,
            eof: false,
        })
    }

    fn pump(&mut self) {
        if !self.chunked {
            self.out.append(&mut self.raw);
            return;
        }
        loop {
            match self.state {
                ChunkState::Done => {
                    self.raw.clear();
                    break;
                }
                ChunkState::Size => {
                    let Some(pos) = self.raw.windows(2).position(|w| w == b"\r\n") else { break };
                    let line = String::from_utf8_lossy(&self.raw[..pos]).into_owned();
                    let size_str = line.split(';').next().unwrap_or("").trim();
                    let Ok(size) = usize::from_str_radix(size_str, 16) else {
                        self.state = ChunkState::Done;
                        break;
                    };
                    self.raw.drain(..pos + 2);
                    if size == 0 {
                        self.state = ChunkState::Done;
                    } else {
                        self.state = ChunkState::Data(size);
                    }
                }
                ChunkState::Data(size) => {
                    if self.raw.len() < size + 2 {
                        break;
                    }
                    let chunk: Vec<u8> = self.raw.drain(..size).collect();
                    self.out.extend_from_slice(&chunk);
                    self.raw.drain(..2.min(self.raw.len()));
                    self.state = ChunkState::Size;
                }
            }
        }
    }

    /// Returns one line (without trailing \r\n). Blocks up to the configured
    /// read timeout. `Ok(None)` means clean EOF. Errors (including timeouts)
    /// mean the caller should reconnect.
    pub fn read_line(&mut self) -> Result<Option<String>, String> {
        loop {
            self.pump();
            if let Some(pos) = self.out.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.out.drain(..=pos).collect();
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
            }
            if self.eof {
                if !self.out.is_empty() {
                    let line = String::from_utf8_lossy(&self.out).into_owned();
                    self.out.clear();
                    return Ok(Some(line));
                }
                return Ok(None);
            }
            let mut buf = [0u8; 2048];
            match self.stream.read(&mut buf) {
                Ok(0) => {
                    self.eof = true;
                }
                Ok(n) => self.raw.extend_from_slice(&buf[..n]),
                Err(e) => {
                    if e.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    if e.kind() == std::io::ErrorKind::TimedOut
                        || e.kind() == std::io::ErrorKind::WouldBlock
                    {
                        // Caller uses this to poll its stop flag while idle.
                        return Err("TIMEOUT".into());
                    }
                    return Err(format!("SSE oxuma: {}", e));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunked_decoding() {
        let data = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(decode_chunked(data), b"hello world");
        let data2 = b"a;ext=1\r\n0123456789\r\n0\r\n\r\n";
        assert_eq!(decode_chunked(data2), b"0123456789");
    }

    #[test]
    fn parse_headers() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}";
        let (status, headers, start) = parse_head(raw).unwrap();
        assert_eq!(status, 200);
        assert_eq!(headers.len(), 2);
        assert_eq!(&raw[start..], b"{}");
    }
}
