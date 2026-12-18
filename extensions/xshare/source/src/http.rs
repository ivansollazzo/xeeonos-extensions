//! Just enough HTTP/1.1 for the LocalSend API: one request per connection,
//! bodies with Content-Length or chunked, JSON or raw bytes.

use std::collections::HashMap;
use std::io::{self, BufRead, Read, Write};

/// The longest request or status line plus headers we accept.
const MAX_HEAD: usize = 64 * 1024;
/// The largest JSON body (metadata of many files with previews).
pub const MAX_JSON: u64 = 8 * 1024 * 1024;

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
}

impl Request {
    pub fn body_len(&self) -> Option<u64> {
        self.headers.get("content-length")?.trim().parse().ok()
    }
    pub fn chunked(&self) -> bool {
        self.headers
            .get("transfer-encoding")
            .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    }
}

pub struct Response {
    pub status: u16,
    pub headers: HashMap<String, String>,
}

impl Response {
    pub fn body_len(&self) -> Option<u64> {
        self.headers.get("content-length")?.trim().parse().ok()
    }
    pub fn chunked(&self) -> bool {
        self.headers
            .get("transfer-encoding")
            .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    }
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

fn read_line(r: &mut impl BufRead, budget: &mut usize) -> io::Result<String> {
    let mut line = Vec::new();
    let n = r.take(*budget as u64 + 1).read_until(b'\n', &mut line)?;
    if n == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "connection closed",
        ));
    }
    if n > *budget {
        return Err(bad("header too large"));
    }
    *budget -= n;
    while line.last().is_some_and(|c| *c == b'\n' || *c == b'\r') {
        line.pop();
    }
    String::from_utf8(line).map_err(|_| bad("header not UTF-8"))
}

fn read_headers(r: &mut impl BufRead, budget: &mut usize) -> io::Result<HashMap<String, String>> {
    let mut headers = HashMap::new();
    loop {
        let line = read_line(r, budget)?;
        if line.is_empty() {
            return Ok(headers);
        }
        let (k, v) = line.split_once(':').ok_or_else(|| bad("bad header"))?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
    }
}

pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let hex = |c: u8| (c as char).to_digit(16);
                match (hex(b[i + 1]), hex(b[i + 2])) {
                    (Some(h), Some(l)) => {
                        out.push((h * 16 + l) as u8);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn read_request(r: &mut impl BufRead) -> io::Result<Request> {
    let mut budget = MAX_HEAD;
    let line = read_line(r, &mut budget)?;
    let mut parts = line.split(' ');
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().ok_or_else(|| bad("bad request line"))?;
    let (path, qs) = target.split_once('?').unwrap_or((target, ""));
    let mut query = HashMap::new();
    for pair in qs.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        query.insert(decode(k), decode(v));
    }
    let headers = read_headers(r, &mut budget)?;
    Ok(Request {
        method,
        path: path.to_string(),
        query,
        headers,
    })
}

pub fn read_response(r: &mut impl BufRead) -> io::Result<Response> {
    let mut budget = MAX_HEAD;
    let line = read_line(r, &mut budget)?;
    let status = line
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| bad("bad status line"))?;
    let headers = read_headers(r, &mut budget)?;
    Ok(Response { status, headers })
}

/// A reader of one body: `len` bytes, or chunked, or (len None and not
/// chunked) nothing.
pub struct Body<'a, R: BufRead> {
    inner: &'a mut R,
    chunked: bool,
    left: u64,
    done: bool,
}

impl<'a, R: BufRead> Body<'a, R> {
    pub fn new(inner: &'a mut R, len: Option<u64>, chunked: bool) -> Self {
        Body {
            inner,
            chunked,
            left: if chunked { 0 } else { len.unwrap_or(0) },
            done: !chunked && len.unwrap_or(0) == 0,
        }
    }
}

impl<R: BufRead> Read for Body<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            if !self.chunked {
                self.done = true;
                return Ok(0);
            }
            let mut budget = 1024;
            let line = read_line(self.inner, &mut budget)?;
            let line = if line.is_empty() {
                // the CRLF after the previous chunk
                read_line(self.inner, &mut budget)?
            } else {
                line
            };
            let size = line.split(';').next().unwrap_or("").trim();
            let size = u64::from_str_radix(size, 16).map_err(|_| bad("bad chunk"))?;
            if size == 0 {
                let mut budget = MAX_HEAD;
                read_headers(self.inner, &mut budget)?;
                self.done = true;
                return Ok(0);
            }
            self.left = size;
        }
        let want = buf.len().min(self.left as usize);
        let n = self.inner.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "body cut short",
            ));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// The whole body, if it is not larger than `max`.
pub fn read_all(mut body: impl Read, max: u64) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    body.by_ref().take(max + 1).read_to_end(&mut out)?;
    if out.len() as u64 > max {
        return Err(bad("body too large"));
    }
    Ok(out)
}

pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        302 => "Found",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        _ => "Internal Server Error",
    }
}

pub fn write_response(
    w: &mut impl Write,
    status: u16,
    json: Option<&serde_json::Value>,
) -> io::Result<()> {
    let body = json.map(|v| v.to_string()).unwrap_or_default();
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nConnection: close\r\n",
        reason(status)
    );
    if json.is_some() {
        head.push_str("Content-Type: application/json\r\n");
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    w.write_all(head.as_bytes())?;
    w.write_all(body.as_bytes())?;
    w.flush()
}

/// The head of any response (HTML pages, files of a share via link).
pub fn write_head(
    w: &mut impl Write,
    status: u16,
    content_type: &str,
    len: u64,
    extra: &[(&str, &str)],
) -> io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status} {}\r\nConnection: close\r\nContent-Type: {content_type}\r\nContent-Length: {len}\r\nCache-Control: no-store\r\n",
        reason(status)
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    w.write_all(head.as_bytes())
}

pub fn write_request_head(
    w: &mut impl Write,
    method: &str,
    host: &str,
    target: &str,
    content_type: &str,
    len: u64,
) -> io::Result<()> {
    let head = format!(
        "{method} {target} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: xshare\r\nConnection: close\r\nContent-Type: {content_type}\r\nContent-Length: {len}\r\n\r\n"
    );
    w.write_all(head.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    #[test]
    fn request_with_query_and_length() {
        let raw = b"POST /api/localsend/v2/upload?sessionId=a%20b&fileId=1&token=x HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\n\r\nhelloEXTRA";
        let mut r = BufReader::new(&raw[..]);
        let req = read_request(&mut r).unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/api/localsend/v2/upload");
        assert_eq!(req.query["sessionId"], "a b");
        let len = req.body_len();
        let body = read_all(Body::new(&mut r, len, false), 100).unwrap();
        assert_eq!(body, b"hello");
    }

    #[test]
    fn chunked_body() {
        let raw = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let mut r = BufReader::new(&raw[..]);
        let body = read_all(Body::new(&mut r, None, true), 100).unwrap();
        assert_eq!(body, b"hello world");
    }

    #[test]
    fn too_large_body_is_refused() {
        let raw = b"0123456789";
        let mut r = BufReader::new(&raw[..]);
        assert!(read_all(Body::new(&mut r, Some(10), false), 5).is_err());
    }

    #[test]
    fn url_encoding_round_trip() {
        assert_eq!(decode(&encode("a b/ç?&=")), "a b/ç?&=");
        assert_eq!(decode("100%"), "100%");
    }
}
