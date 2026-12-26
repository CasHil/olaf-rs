// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
// Olaf: Copyright (C) 2019-2025  Joren Six
// Rust port: Copyright (C) 2026  the olaf-rs contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//! The HTTP/1.1 server side the REST server needs, with the behaviour of
//! Zig's `std.http.Server` that upstream uses: the same request-head rules,
//! response heads byte for byte ("HTTP/1.1 200 OK", lower-case
//! "content-length", "connection: close" only when the connection ends),
//! `Expect: 100-continue`, and draining an unread body before the next
//! request on the connection.

use std::io::{Read, Write};

/// The size of the receive buffer, which a request head must fit in.
const MAX_HEAD: usize = 16 * 1024;

/// A request method (`std.http.Method`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Delete,
    Connect,
    Options,
    Trace,
    Patch,
    Query,
}

impl Method {
    const ALL: [(Method, &'static str); 10] = [
        (Method::Get, "GET"),
        (Method::Head, "HEAD"),
        (Method::Post, "POST"),
        (Method::Put, "PUT"),
        (Method::Delete, "DELETE"),
        (Method::Connect, "CONNECT"),
        (Method::Options, "OPTIONS"),
        (Method::Trace, "TRACE"),
        (Method::Patch, "PATCH"),
        (Method::Query, "QUERY"),
    ];

    pub fn name(self) -> &'static str {
        Method::ALL
            .iter()
            .find(|(m, _)| *m == self)
            .map_or("", |(_, n)| n)
    }

    fn from_name(name: &[u8]) -> Option<Method> {
        Method::ALL
            .iter()
            .find(|(_, n)| n.as_bytes() == name)
            .map(|(m, _)| *m)
    }

    pub fn request_has_body(self) -> bool {
        matches!(
            self,
            Method::Post | Method::Put | Method::Patch | Method::Query
        )
    }
}

/// The reason phrase of a status (`std.http.Status.phrase`), empty for
/// codes without one.
pub fn phrase(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        102 => "Processing",
        103 => "Early Hints",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non-Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        207 => "Multi-Status",
        208 => "Already Reported",
        226 => "IM Used",
        300 => "Multiple Choice",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        305 => "Use Proxy",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        418 => "I'm a teapot",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        423 => "Locked",
        424 => "Failed Dependency",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        506 => "Variant Also Negotiates",
        507 => "Insufficient Storage",
        508 => "Loop Detected",
        510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => "",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Http10,
    Http11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transfer {
    None,
    Chunked,
}

/// A parsed request head (`std.http.Server.Request.Head`).
#[derive(Clone, Debug)]
pub struct Head {
    pub method: Method,
    pub target: String,
    pub expect: Option<String>,
    pub content_type: Option<String>,
    pub content_length: Option<u64>,
    transfer: Transfer,
    pub keep_alive: bool,
    /// Every header as sent (`iterateHeaders`).
    pub headers: Vec<(String, String)>,
}

/// `Head.parse`; `None` for anything Zig rejects.
fn parse_head(bytes: &[u8]) -> Option<Head> {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let mut lines = split_crlf(bytes);
    let first = lines.next()?;
    if first.len() < 10 {
        return None;
    }
    let method_end = first.iter().position(|&b| b == b' ')?;
    let method = Method::from_name(&first[..method_end])?;
    let version_start = first.iter().rposition(|&b| b == b' ')?;
    if version_start == method_end {
        return None;
    }
    let version = match &first[version_start + 1..] {
        b"HTTP/1.0" => Version::Http10,
        b"HTTP/1.1" => Version::Http11,
        _ => return None,
    };
    let mut head = Head {
        method,
        target: text(&first[method_end + 1..version_start]),
        expect: None,
        content_type: None,
        content_length: None,
        transfer: Transfer::None,
        keep_alive: version == Version::Http11,
        headers: Vec::new(),
    };
    let mut compressed = false;
    for line in lines {
        if line.is_empty() {
            return Some(head);
        }
        if matches!(line[0], b' ' | b'\t') {
            return None;
        }
        let colon = line.iter().position(|&b| b == b':');
        let name = &line[..colon.unwrap_or(line.len())];
        let value = colon.map_or(&b""[..], |c| trim(&line[c + 1..], b" \t"));
        if name.is_empty() {
            return None;
        }
        head.headers.push((text(name), text(value)));
        let is = |n: &str| name.eq_ignore_ascii_case(n.as_bytes());
        if is("connection") {
            head.keep_alive = !value.eq_ignore_ascii_case(b"close");
        } else if is("expect") {
            head.expect = Some(text(value));
        } else if is("content-type") {
            head.content_type = Some(text(value));
        } else if is("content-length") {
            if head.content_length.is_some() {
                return None;
            }
            head.content_length = Some(parse_u64(value)?);
        } else if is("content-encoding") {
            if compressed || !is_content_encoding(trim(value, b" ")) {
                return None;
            }
            compressed = trim(value, b" ") != b"identity";
        } else if is("transfer-encoding") {
            // "deflate, chunked": the last one is the transfer encoding.
            let mut parts = value.rsplit(|&b| b == b',');
            let first = parts.next().unwrap_or(b"");
            let mut next = Some(first);
            if matches!(trim(first, b" "), b"chunked" | b"none") {
                if head.transfer != Transfer::None {
                    return None;
                }
                if trim(first, b" ") == b"chunked" {
                    head.transfer = Transfer::Chunked;
                }
                next = parts.next();
            }
            if let Some(second) = next {
                if !is_content_encoding(trim(second, b" ")) || compressed {
                    return None;
                }
                compressed = trim(second, b" ") != b"identity";
            }
            if parts.next().is_some() {
                return None;
            }
        }
    }
    None
}

fn is_content_encoding(v: &[u8]) -> bool {
    ["zstd", "gzip", "deflate", "compress", "identity", "x-gzip"]
        .iter()
        .any(|e| v.eq_ignore_ascii_case(e.as_bytes()))
}

/// `std.fmt.parseInt(u64, s, 10)`: an optional '+', digits and '_'
/// between digits.
pub fn parse_u64(s: &[u8]) -> Option<u64> {
    let digits = s.strip_prefix(b"+").unwrap_or(s);
    if digits.is_empty() || digits[0] == b'_' || digits[digits.len() - 1] == b'_' {
        return None;
    }
    let mut n: u64 = 0;
    for &b in digits {
        if b == b'_' {
            continue;
        }
        let d = (b as char).to_digit(10)?;
        n = n.checked_mul(10)?.checked_add(u64::from(d))?;
    }
    Some(n)
}

pub fn trim<'a>(s: &'a [u8], set: &[u8]) -> &'a [u8] {
    let start = s.iter().position(|b| !set.contains(b)).unwrap_or(s.len());
    let end = s
        .iter()
        .rposition(|b| !set.contains(b))
        .map_or(start, |e| e + 1);
    &s[start..end]
}

fn split_crlf(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = Some(bytes);
    std::iter::from_fn(move || {
        let r = rest?;
        match r.windows(2).position(|w| w == b"\r\n") {
            Some(i) => {
                rest = Some(&r[i + 2..]);
                Some(&r[..i])
            }
            None => {
                rest = None;
                Some(r)
            }
        }
    })
}

/// Where the end of a head is: the first blank line ("\r\n\r\n", "\n\n",
/// "\n\r\n" or "\r\n\n", as `std.http.HeadParser` finds it).
pub fn head_end(buf: &[u8]) -> Option<usize> {
    for i in 0..buf.len() {
        if buf[i] != b'\n' {
            continue;
        }
        match &buf[i + 1..] {
            [b'\n', ..] => return Some(i + 2),
            [b'\r', b'\n', ..] => return Some(i + 3),
            _ => {}
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Between requests.
    Ready,
    /// A head was read; its body (if any) was not.
    ReceivedHead,
    /// The body was read.
    BodyRead,
}

/// Why a body could not be read.
#[derive(Debug, PartialEq, Eq)]
pub enum BodyError {
    /// Larger than the limit (only reported for chunked bodies).
    TooLong,
    /// The connection failed or the chunks were malformed.
    Failed,
}

/// One connection: requests are read from it and answered in turn.
pub struct Conn<S> {
    stream: S,
    buf: Vec<u8>,
    state: State,
}

/// The request just received on a connection.
pub struct Request {
    pub head: Head,
}

impl<S: Read + Write> Conn<S> {
    pub fn new(stream: S) -> Conn<S> {
        Conn {
            stream,
            buf: Vec::with_capacity(MAX_HEAD),
            state: State::Ready,
        }
    }

    fn fill(&mut self) -> std::io::Result<usize> {
        let mut chunk = [0u8; 8192];
        let n = self.stream.read(&mut chunk)?;
        self.buf.extend_from_slice(&chunk[..n]);
        Ok(n)
    }

    /// The next request's head; `None` when the connection closed, the head
    /// is too large or not HTTP (the connection is then dropped).
    pub fn receive_head(&mut self) -> Option<Request> {
        loop {
            let limit = self.buf.len().min(MAX_HEAD);
            if let Some(end) = head_end(&self.buf[..limit]) {
                let bytes: Vec<u8> = self.buf.drain(..end).collect();
                self.state = State::ReceivedHead;
                return parse_head(&bytes).map(|head| Request { head });
            }
            if self.buf.len() >= MAX_HEAD {
                return None;
            }
            if self.fill().ok()? == 0 {
                return None;
            }
        }
    }

    /// Sends "100 Continue" when the client asked for it
    /// (`writeExpectContinue`); `Err` for any other expectation.
    pub fn write_expect_continue(&mut self, req: &mut Request) -> Result<(), &'static str> {
        let Some(expect) = req.head.expect.take() else {
            return Ok(());
        };
        if expect != "100-continue" {
            req.head.expect = Some(expect);
            return Err("HttpExpectationFailed");
        }
        self.stream
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .map_err(|_| "WriteFailed")
    }

    /// Reads the whole body, at most `limit` bytes (`readerExpectNone` and
    /// `allocRemaining`).
    pub fn read_body(&mut self, req: &Request, limit: usize) -> Result<Vec<u8>, BodyError> {
        self.state = State::BodyRead;
        if req.head.method == Method::Head {
            return Ok(Vec::new());
        }
        match (req.head.transfer, req.head.content_length) {
            (Transfer::Chunked, _) => self.read_chunked(Some(limit)),
            (Transfer::None, Some(len)) => {
                let len = usize::try_from(len).map_err(|_| BodyError::TooLong)?;
                if len > limit {
                    return Err(BodyError::TooLong);
                }
                self.read_exact_body(len)
            }
            (Transfer::None, None) => Ok(Vec::new()),
        }
    }

    /// Reads and drops the body (`discardRemaining`); `false` when that fails.
    pub fn discard_body(&mut self, req: &Request) -> bool {
        self.state = State::BodyRead;
        if req.head.method == Method::Head {
            return true;
        }
        match (req.head.transfer, req.head.content_length) {
            (Transfer::Chunked, _) => self.read_chunked(None).is_ok(),
            (Transfer::None, Some(len)) => self.discard_exact(len),
            (Transfer::None, None) => true,
        }
    }

    fn discard_exact(&mut self, len: u64) -> bool {
        let mut left = len;
        while left > 0 {
            if self.buf.is_empty() && !matches!(self.fill(), Ok(n) if n > 0) {
                return false;
            }
            let take = usize::try_from(left)
                .unwrap_or(usize::MAX)
                .min(self.buf.len());
            self.buf.drain(..take);
            left -= take as u64;
        }
        true
    }

    fn read_exact_body(&mut self, len: usize) -> Result<Vec<u8>, BodyError> {
        while self.buf.len() < len {
            if !matches!(self.fill(), Ok(n) if n > 0) {
                return Err(BodyError::Failed);
            }
        }
        Ok(self.buf.drain(..len).collect())
    }

    fn read_line(&mut self) -> Result<Vec<u8>, BodyError> {
        loop {
            if let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.buf.drain(..=i).collect();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(line);
            }
            if self.buf.len() >= MAX_HEAD {
                return Err(BodyError::Failed);
            }
            if !matches!(self.fill(), Ok(n) if n > 0) {
                return Err(BodyError::Failed);
            }
        }
    }

    /// A chunked body; with `limit`, `TooLong` once it would pass it.
    fn read_chunked(&mut self, limit: Option<usize>) -> Result<Vec<u8>, BodyError> {
        let mut body = Vec::new();
        loop {
            let line = self.read_line()?;
            let size_text = line.split(|&b| b == b';').next().unwrap_or(b"");
            let size_text = trim(size_text, b" \t");
            if size_text.is_empty() || !size_text.iter().all(u8::is_ascii_hexdigit) {
                return Err(BodyError::Failed);
            }
            let size = usize::from_str_radix(std::str::from_utf8(size_text).unwrap_or("x"), 16)
                .map_err(|_| BodyError::Failed)?;
            if size == 0 {
                // Trailers, up to a blank line.
                while !self.read_line()?.is_empty() {}
                return Ok(body);
            }
            if let Some(limit) = limit {
                if size > limit - body.len() {
                    return Err(BodyError::TooLong);
                }
                body.extend_from_slice(&self.read_exact_body(size)?);
            } else if !self.discard_exact(size as u64) {
                return Err(BodyError::Failed);
            }
            if !self.read_line()?.is_empty() {
                return Err(BodyError::Failed);
            }
        }
    }

    /// Sends a whole response (`respond`): returns whether the connection
    /// can serve another request. `Err` names the error (Zig's) when the
    /// expectation or the write failed.
    pub fn respond(
        &mut self,
        req: &mut Request,
        status: u16,
        keep_alive: bool,
        headers: &[(&str, &str)],
        content: &[u8],
    ) -> Result<bool, &'static str> {
        self.write_expect_continue(req)?;
        let keep = keep_alive && req.head.keep_alive && self.drain_unread(req);
        let mut out = format!("HTTP/1.1 {status} {}\r\n", phrase(status)).into_bytes();
        if !keep {
            out.extend_from_slice(b"connection: close\r\n");
        }
        out.extend_from_slice(format!("content-length: {}\r\n", content.len()).as_bytes());
        for (name, value) in headers {
            out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
        }
        out.extend_from_slice(b"\r\n");
        if req.head.method != Method::Head {
            out.extend_from_slice(content);
        }
        self.stream.write_all(&out).map_err(|_| "WriteFailed")?;
        self.stream.flush().map_err(|_| "WriteFailed")?;
        if !keep {
            self.state = State::Ready;
        }
        Ok(keep && req.head.keep_alive)
    }

    /// `discardBody` with keep-alive: a body nobody read is read and
    /// dropped, so the next request starts in the right place.
    fn drain_unread(&mut self, req: &Request) -> bool {
        match self.state {
            State::ReceivedHead => {
                let has_body =
                    req.head.transfer != Transfer::None || req.head.content_length.is_some();
                let ok = !has_body || self.discard_body(req);
                if ok {
                    self.state = State::Ready;
                }
                ok
            }
            State::BodyRead | State::Ready => {
                self.state = State::Ready;
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads_parse_like_zig() {
        let h = parse_head(
            b"GET /hi HTTP/1.0\r\ncontent-tYpe: text/plain\r\ncontent-Length:10\r\nexpeCt:   100-continue \r\nTRansfer-encoding:\tdeflate, chunked \r\nconnectioN:\t keep-alive \r\n\r\n",
        )
        .unwrap();
        assert_eq!(h.method, Method::Get);
        assert_eq!(h.target, "/hi");
        assert_eq!(h.content_type.as_deref(), Some("text/plain"));
        assert_eq!(h.expect.as_deref(), Some("100-continue"));
        assert!(h.keep_alive);
        assert_eq!(h.content_length, Some(10));
        assert_eq!(h.transfer, Transfer::Chunked);
        assert!(parse_head(b"BREW /x HTTP/1.1\r\n\r\n").is_none());
        assert!(parse_head(b"GET /x HTTP/2.0\r\n\r\n").is_none());
        assert!(parse_head(b"GET HTTP/1.1\r\n\r\n").is_none());
        assert!(parse_head(b"GET / HTTP/1.1\r\n folded\r\n\r\n").is_none());
        assert!(
            parse_head(b"GET / HTTP/1.1\r\ncontent-length: 1\r\ncontent-length: 1\r\n\r\n")
                .is_none()
        );
        assert!(parse_head(b"GET / HTTP/1.1\r\ncontent-length: x\r\n\r\n").is_none());
        assert!(
            !parse_head(b"GET / HTTP/1.1\r\nConnection: Close\r\n\r\n")
                .unwrap()
                .keep_alive
        );
        assert!(!parse_head(b"GET / HTTP/1.0\r\n\r\n").unwrap().keep_alive);
        assert_eq!(parse_u64(b"1_000"), Some(1000));
        assert_eq!(parse_u64(b"+5"), Some(5));
        assert_eq!(parse_u64(b"_5"), None);
    }

    #[test]
    fn head_ends() {
        assert_eq!(head_end(b"GET / HTTP/1.1\r\n\r\nbody"), Some(18));
        assert_eq!(head_end(b"GET / HTTP/1.1\n\nbody"), Some(16));
        assert_eq!(head_end(b"GET / HTTP/1.1\r\n"), None);
    }

    /// A connection on in-memory bytes.
    struct Pipe {
        input: std::io::Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl Read for Pipe {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for Pipe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.output.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn conn(input: &[u8]) -> Conn<Pipe> {
        Conn::new(Pipe {
            input: std::io::Cursor::new(input.to_vec()),
            output: Vec::new(),
        })
    }

    #[test]
    fn bodies_and_keep_alive() {
        let mut c = conn(
            b"POST /a HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\nGET /b HTTP/1.1\r\ncontent-length: 2\r\n\r\nxyHEAD /c HTTP/1.1\r\n\r\n",
        );
        let mut r = c.receive_head().unwrap();
        assert_eq!(c.read_body(&r, 100).unwrap(), b"abcde");
        assert!(c
            .respond(&mut r, 200, true, &[("content-type", "text/plain")], b"ok")
            .unwrap());
        // The unread body of /b is skipped.
        let mut r = c.receive_head().unwrap();
        assert_eq!(r.head.target, "/b");
        assert!(c.respond(&mut r, 404, true, &[], b"no").unwrap());
        let mut r = c.receive_head().unwrap();
        assert!(!c.respond(&mut r, 999, false, &[], b"hidden").unwrap());
        assert!(c.receive_head().is_none());
        assert_eq!(
            String::from_utf8(c.stream.output).unwrap(),
            "HTTP/1.1 200 OK\r\ncontent-length: 2\r\ncontent-type: text/plain\r\n\r\nok\
             HTTP/1.1 404 Not Found\r\ncontent-length: 2\r\n\r\nno\
             HTTP/1.1 999 \r\nconnection: close\r\ncontent-length: 6\r\n\r\n"
        );
    }

    #[test]
    fn limits_and_expectations() {
        let mut c =
            conn(b"POST /a HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n5\r\nabcde\r\n0\r\n\r\n");
        let r = c.receive_head().unwrap();
        assert_eq!(c.read_body(&r, 4), Err(BodyError::TooLong));
        let mut c = conn(b"POST /a HTTP/1.1\r\nexpect: 100-continue\r\ncontent-length: 1\r\n\r\nx");
        let mut r = c.receive_head().unwrap();
        c.write_expect_continue(&mut r).unwrap();
        assert_eq!(c.read_body(&r, 4).unwrap(), b"x");
        assert_eq!(c.stream.output, b"HTTP/1.1 100 Continue\r\n\r\n");
        let mut c = conn(b"GET /a HTTP/1.1\r\nexpect: tea\r\n\r\n");
        let mut r = c.receive_head().unwrap();
        assert_eq!(
            c.respond(&mut r, 200, true, &[], b""),
            Err("HttpExpectationFailed")
        );
        let mut c = conn(&[b'a'; MAX_HEAD + 10]);
        assert!(c.receive_head().is_none());
    }

    #[test]
    fn a_chunk_longer_than_what_is_left_of_the_limit_is_too_long() {
        for size in ["4", "ffffffffffffffff"] {
            let head = "POST /a HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n";
            let mut c = conn(format!("{head}2\r\nab\r\n{size}\r\ncdef\r\n0\r\n\r\n").as_bytes());
            let r = c.receive_head().unwrap();
            assert_eq!(c.read_body(&r, 5), Err(BodyError::TooLong));
        }
    }

    #[test]
    fn chunk_size_lines_end_within_the_receive_buffer() {
        let mut input = b"POST /a HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n".to_vec();
        input.resize(16 * MAX_HEAD, b'1');
        let mut c = conn(&input);
        let r = c.receive_head().unwrap();
        assert_eq!(c.read_body(&r, usize::MAX), Err(BodyError::Failed));
        assert!(c.stream.input.position() < 3 * MAX_HEAD as u64);
    }

    #[test]
    fn a_dropped_chunk_is_not_kept_in_memory() {
        let mut input = b"GET /a HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n".to_vec();
        input.extend_from_slice(format!("{:x}\r\n", 64 * MAX_HEAD).as_bytes());
        input.resize(input.len() + 64 * MAX_HEAD, b'a');
        input.extend_from_slice(b"\r\n0\r\n\r\nGET /b HTTP/1.1\r\n\r\n");
        let mut c = conn(&input);
        let mut r = c.receive_head().unwrap();
        assert!(c.respond(&mut r, 200, true, &[], b"").unwrap());
        assert!(c.buf.capacity() <= 4 * MAX_HEAD);
        assert_eq!(c.receive_head().unwrap().head.target, "/b");
    }
}
