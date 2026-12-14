use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_HEADER_LINES: usize = 64;

/// Aggregate raw-wire byte cap for concurrent buffered HTTP request bodies (e.g. `POST /mcp`
/// JSON-RPC payloads; `POST /api/upload` streams straight to disk with a 64 KiB chunk buffer).
/// Parsed JSON trees are not separately metered here.
pub(super) const MAX_INFLIGHT_BODY_BYTES: usize = 64 * 1024 * 1024;
/// Maximum `POST /mcp` body accepted without a live `Mcp-Session-Id` (sufficient for `initialize`
/// and small JSON-RPC calls while blocking sessionless 16 MiB body floods).
pub(super) const MAX_SESSIONLESS_MCP_BODY_BYTES: usize = 64 * 1024;

/// Overall deadline for receiving the complete HTTP request line + headers.
pub(super) const HEADER_READ_DEADLINE: Duration = Duration::from_secs(10);
/// Idle wait budget (in seconds) between requests on a persistent keep-alive connection.
pub(super) const KEEP_ALIVE_IDLE_TIMEOUT_SECS: u64 = 5;
/// Maximum idle wait between keep-alive requests before closing silently.
pub(super) const KEEP_ALIVE_IDLE_TIMEOUT: Duration =
    Duration::from_secs(KEEP_ALIVE_IDLE_TIMEOUT_SECS);
/// Read-timeout slice while idling on a keep-alive socket so shutdown closes promptly.
const KEEP_ALIVE_IDLE_SLICE: Duration = Duration::from_millis(200);
/// Per-read inactivity timeout while streaming an HTTP request body.
const BODY_READ_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Base aggregate wall-clock budget for reading a request body; scales up with `Content-Length`
/// (~256 KiB/s floor) so large uploads succeed while stalled connections still time out.
pub(super) const BODY_READ_BASE_DEADLINE: Duration = Duration::from_secs(30);
pub(super) const BODY_READ_MIN_BYTES_PER_SEC: usize = 256 * 1024;
/// Incremental chunk size for streaming HTTP request bodies without upfront `Content-Length` allocation.
const BODY_READ_CHUNK_BYTES: usize = 64 * 1024;

/// Shared atomic RAM budget capping aggregate bytes buffered across concurrent HTTP requests.
pub(super) struct BodyMemoryBudget {
    max_bytes: usize,
    in_use: AtomicUsize,
}

impl BodyMemoryBudget {
    pub(super) fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            in_use: AtomicUsize::new(0),
        }
    }

    pub(super) fn try_reserve(&self, bytes: usize) -> bool {
        if bytes == 0 {
            return true;
        }
        self.in_use
            .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                let next = cur.checked_add(bytes)?;
                (next <= self.max_bytes).then_some(next)
            })
            .is_ok()
    }

    pub(super) fn release(&self, bytes: usize) {
        if bytes > 0 {
            self.in_use.fetch_sub(bytes, Ordering::AcqRel);
        }
    }

    #[cfg(test)]
    pub(super) fn in_use_bytes(&self) -> usize {
        self.in_use.load(Ordering::Acquire)
    }
}

/// Request body buffer paired with an RAII [`BodyMemoryBudget`] reservation so aggregate buffered
/// RAM is always reclaimed on normal drop, early error return, or panic unwind.
pub(super) struct BoundedBody {
    bytes: Vec<u8>,
    reserved: usize,
    budget: Option<Arc<BodyMemoryBudget>>,
}

impl BoundedBody {
    pub(super) fn empty() -> Self {
        Self {
            bytes: Vec::new(),
            reserved: 0,
            budget: None,
        }
    }
}

impl Deref for BoundedBody {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}

impl Drop for BoundedBody {
    fn drop(&mut self) {
        if let Some(ref budget) = self.budget {
            budget.release(self.reserved);
            self.reserved = 0;
        }
    }
}

pub(super) struct ParsedRequestHead {
    pub method: String,
    pub path: String,
    pub query: String,
    pub http_version: String,
    pub content_length: Option<usize>,
    pub host: Option<String>,
    pub origin: Option<String>,
    pub sec_fetch_site: Option<String>,
    pub accept: Option<String>,
    pub session_id: Option<String>,
    pub x_filename: Option<String>,
    pub skip_file_output: bool,
    pub connection_close: bool,
    pub connection_keep_alive: bool,
}

pub(super) enum HeadParseError {
    Empty,
    HeaderTooLarge(&'static str),
    Timeout,
    BadRequest(&'static str),
    LengthRequired,
    Io(String),
}

enum ReadLineError {
    Timeout,
    Io(String),
}

pub(super) enum ReadBodyError {
    Timeout,
    Truncated,
    MemoryBudgetExceeded,
    SinkIo(String),
    Io(String),
}

/// RFC 9110 §5.6.2 HTTP token (`1*tchar`).
fn is_http_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(is_http_tchar)
}

fn is_http_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

/// Waits up to `idle_timeout` for the first byte of the next request on a keep-alive socket,
/// polling `shutdown` in short slices so server shutdown closes idle sockets promptly. Returns
/// `HeadParseError::Empty` if the socket closes, resets, shuts down, or idles out before any byte
/// arrives; once the first byte arrives, enforces `HEADER_READ_DEADLINE` as normal.
pub(super) fn read_request_head_with_idle_wait(
    reader: &mut BufReader<TcpStream>,
    idle_timeout: Duration,
    shutdown: &AtomicBool,
) -> Result<ParsedRequestHead, HeadParseError> {
    if shutdown.load(Ordering::Relaxed) {
        return Err(HeadParseError::Empty);
    }
    if reader.buffer().is_empty() {
        let idle_deadline = Instant::now() + idle_timeout;
        loop {
            if shutdown.load(Ordering::Relaxed) {
                return Err(HeadParseError::Empty);
            }
            let remaining = idle_deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(HeadParseError::Empty);
            }
            let slice = remaining.min(KEEP_ALIVE_IDLE_SLICE);
            let _ = reader.get_ref().set_read_timeout(Some(slice));
            match reader.fill_buf() {
                Ok([]) => return Err(HeadParseError::Empty),
                Ok(_) => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    continue;
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::BrokenPipe
                            | std::io::ErrorKind::ConnectionAborted
                            | std::io::ErrorKind::UnexpectedEof
                    ) =>
                {
                    return Err(HeadParseError::Empty);
                }
                Err(e) => return Err(HeadParseError::Io(e.to_string())),
            }
        }
    }
    read_request_head(reader, Instant::now() + HEADER_READ_DEADLINE)
}

/// Parses the HTTP request line and headers while enforcing strict HTTP/1.x syntax, header byte
/// and line caps, slowloris wall-clock deadlines, and duplicate security-sensitive header rejection.
pub(super) fn read_request_head(
    reader: &mut BufReader<TcpStream>,
    header_deadline: Instant,
) -> Result<ParsedRequestHead, HeadParseError> {
    let mut total_header_bytes = 0usize;
    let request_line = match read_bounded_line(reader, &mut total_header_bytes, header_deadline) {
        Ok(Some(line)) => line,
        Ok(None) => {
            return Err(HeadParseError::HeaderTooLarge(
                "Request line exceeds header limit",
            ));
        }
        Err(ReadLineError::Timeout) => return Err(HeadParseError::Timeout),
        Err(ReadLineError::Io(e)) => return Err(HeadParseError::Io(e)),
    };
    if request_line.is_empty() {
        return Err(HeadParseError::Empty);
    }

    let req_line = request_line
        .strip_suffix("\r\n")
        .or_else(|| request_line.strip_suffix('\n'))
        .ok_or(HeadParseError::BadRequest("Invalid HTTP request line"))?;
    let mut parts = req_line.split(' ');
    let (Some(method), Some(raw_target), Some(http_version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(HeadParseError::BadRequest("Invalid HTTP request line"));
    };
    let target_ok = !raw_target.is_empty()
        && !raw_target.bytes().any(|b| b <= 0x20 || b == 0x7f)
        && (raw_target.starts_with('/') || (method == "OPTIONS" && raw_target == "*"));
    if !is_http_token(method) || !target_ok || !matches!(http_version, "HTTP/1.1" | "HTTP/1.0") {
        return Err(HeadParseError::BadRequest("Invalid HTTP request line"));
    }
    let (path, query) = raw_target.split_once('?').unwrap_or((raw_target, ""));

    let mut head = ParsedRequestHead {
        method: method.to_string(),
        path: path.to_string(),
        query: query.to_string(),
        http_version: http_version.to_string(),
        content_length: None,
        host: None,
        origin: None,
        sec_fetch_site: None,
        accept: None,
        session_id: None,
        x_filename: None,
        skip_file_output: false,
        connection_close: false,
        connection_keep_alive: false,
    };

    let mut header_count = 0usize;
    let mut seen_host = false;
    let mut seen_origin = false;
    let mut seen_sec_fetch_site = false;
    let mut seen_session_id = false;
    loop {
        let line = match read_bounded_line(reader, &mut total_header_bytes, header_deadline) {
            Ok(Some(l)) => l,
            Ok(None) => {
                return Err(HeadParseError::HeaderTooLarge(
                    "Request headers exceed limit",
                ));
            }
            Err(ReadLineError::Timeout) => return Err(HeadParseError::Timeout),
            Err(ReadLineError::Io(e)) => return Err(HeadParseError::Io(e)),
        };
        if line == "\r\n" || line == "\n" {
            break;
        }
        if line.is_empty() {
            return Err(HeadParseError::BadRequest(
                "Incomplete HTTP request headers",
            ));
        }
        let header_line = line
            .strip_suffix("\r\n")
            .or_else(|| line.strip_suffix('\n'))
            .ok_or(HeadParseError::BadRequest("Invalid HTTP header line"))?;
        header_count += 1;
        if header_count > MAX_HEADER_LINES {
            return Err(HeadParseError::HeaderTooLarge("Too many HTTP headers"));
        }
        let Some((key, raw_val)) = header_line.split_once(':') else {
            return Err(HeadParseError::BadRequest("Invalid HTTP header line"));
        };
        if !is_http_token(key) {
            return Err(HeadParseError::BadRequest("Invalid HTTP header name"));
        }
        if raw_val.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
            return Err(HeadParseError::BadRequest("Invalid HTTP header value"));
        }
        let val = raw_val.trim_matches(|c| c == ' ' || c == '\t');
        if key.eq_ignore_ascii_case("content-length") {
            if head.content_length.is_some() {
                return Err(HeadParseError::BadRequest(
                    "Duplicate Content-Length header",
                ));
            }
            if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
                return Err(HeadParseError::BadRequest("Invalid Content-Length header"));
            }
            match val.parse::<usize>() {
                Ok(n) => head.content_length = Some(n),
                Err(_) => {
                    return Err(HeadParseError::BadRequest("Invalid Content-Length header"));
                }
            }
        } else if key.eq_ignore_ascii_case("transfer-encoding") {
            return Err(HeadParseError::LengthRequired);
        } else if key.eq_ignore_ascii_case("host") {
            if seen_host {
                return Err(HeadParseError::BadRequest("Duplicate Host header"));
            }
            seen_host = true;
            head.host = Some(val.to_string());
        } else if key.eq_ignore_ascii_case("origin") {
            if seen_origin {
                return Err(HeadParseError::BadRequest("Duplicate Origin header"));
            }
            seen_origin = true;
            if !val.is_empty() {
                head.origin = Some(val.to_string());
            }
        } else if key.eq_ignore_ascii_case("sec-fetch-site") {
            if seen_sec_fetch_site {
                return Err(HeadParseError::BadRequest(
                    "Duplicate Sec-Fetch-Site header",
                ));
            }
            seen_sec_fetch_site = true;
            if !val.is_empty() {
                head.sec_fetch_site = Some(val.to_string());
            }
        } else if key.eq_ignore_ascii_case("accept") && !val.is_empty() {
            head.accept = Some(val.to_string());
        } else if key.eq_ignore_ascii_case("mcp-session-id") {
            if seen_session_id {
                return Err(HeadParseError::BadRequest(
                    "Duplicate Mcp-Session-Id header",
                ));
            }
            seen_session_id = true;
            if !val.is_empty() {
                head.session_id = Some(val.to_string());
            }
        } else if key.eq_ignore_ascii_case("x-filename") && !val.is_empty() {
            head.x_filename = Some(val.to_string());
        } else if key.eq_ignore_ascii_case("x-quire-skip-file-output") {
            head.skip_file_output = val == "1" || val.eq_ignore_ascii_case("true");
        } else if key.eq_ignore_ascii_case("connection") {
            for token in val.split(',') {
                let tok = token.trim_matches(|c| c == ' ' || c == '\t');
                if tok.eq_ignore_ascii_case("close") {
                    head.connection_close = true;
                } else if tok.eq_ignore_ascii_case("keep-alive") {
                    head.connection_keep_alive = true;
                }
            }
        }
    }

    Ok(head)
}

/// Reads a single header line while enforcing an aggregate `MAX_HEADER_BYTES` cap and an overall
/// wall-clock deadline (`header_deadline`) across every underlying socket read inside the line
/// so a client trickling 1 byte every 2 seconds cannot defeat the 10 s header timeout (`P5-07`).
/// Returns `Ok(None)` if the byte cap is exceeded.
fn read_bounded_line(
    reader: &mut BufReader<TcpStream>,
    total_bytes: &mut usize,
    header_deadline: Instant,
) -> Result<Option<String>, ReadLineError> {
    let remaining = MAX_HEADER_BYTES.saturating_sub(*total_bytes);
    if remaining == 0 {
        return Ok(None);
    }
    let mut buf = Vec::new();
    loop {
        let remaining_time = header_deadline.saturating_duration_since(Instant::now());
        if remaining_time.is_zero() {
            return Err(ReadLineError::Timeout);
        }
        let _ = reader.get_ref().set_read_timeout(Some(remaining_time));

        let available = match reader.fill_buf() {
            Ok(slice) => slice,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                return Err(ReadLineError::Timeout);
            }
            Err(e) => return Err(ReadLineError::Io(e.to_string())),
        };
        if available.is_empty() {
            break;
        }
        let available_len = available.len();
        let newline_pos = available.iter().position(|&b| b == b'\n');
        let take_len = match newline_pos {
            Some(pos) => pos + 1,
            None => available_len,
        };
        let room = remaining.saturating_sub(buf.len());
        if take_len > room {
            let consume_len = room.min(available_len);
            reader.consume(consume_len);
            return Ok(None);
        }
        buf.extend_from_slice(&available[..take_len]);
        reader.consume(take_len);
        if newline_pos.is_some() {
            break;
        }
        if Instant::now() >= header_deadline {
            return Err(ReadLineError::Timeout);
        }
    }
    if Instant::now() > header_deadline {
        return Err(ReadLineError::Timeout);
    }
    *total_bytes = total_bytes.saturating_add(buf.len());
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

/// Streams exactly `len` request-body bytes in bounded chunks while enforcing an aggregate
/// wall-clock deadline (`body_deadline`) and the server's [`BodyMemoryBudget`] so spoofed
/// `Content-Length` values never allocate upfront and raw buffered wire bytes stay bounded.
pub(super) fn read_bounded_body(
    reader: &mut BufReader<TcpStream>,
    len: usize,
    body_deadline: Instant,
    budget: &Arc<BodyMemoryBudget>,
) -> Result<BoundedBody, ReadBodyError> {
    let mut guarded = BoundedBody {
        bytes: Vec::with_capacity(len.min(BODY_READ_CHUNK_BYTES)),
        reserved: 0,
        budget: Some(Arc::clone(budget)),
    };
    let mut chunk = vec![0u8; len.min(BODY_READ_CHUNK_BYTES)];
    while guarded.bytes.len() < len {
        let remaining_time = body_deadline.saturating_duration_since(Instant::now());
        if remaining_time.is_zero() {
            return Err(ReadBodyError::Timeout);
        }
        let _ = reader
            .get_ref()
            .set_read_timeout(Some(remaining_time.min(BODY_READ_IDLE_TIMEOUT)));
        let want = (len - guarded.bytes.len()).min(chunk.len());
        match reader.read(&mut chunk[..want]) {
            Ok(0) => return Err(ReadBodyError::Truncated),
            Ok(n) => {
                if !budget.try_reserve(n) {
                    return Err(ReadBodyError::MemoryBudgetExceeded);
                }
                guarded.reserved += n;
                // Avoid exponential Vec doubling past the declared `Content-Length`.
                if guarded.bytes.capacity() < guarded.bytes.len() + n {
                    let needed = (len - guarded.bytes.len()).min(n.max(BODY_READ_CHUNK_BYTES * 4));
                    guarded.bytes.reserve_exact(needed);
                }
                guarded.bytes.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                return Err(ReadBodyError::Timeout);
            }
            Err(e) => return Err(ReadBodyError::Io(e.to_string())),
        }
    }
    Ok(guarded)
}

/// Streams exactly `len` request-body bytes directly into `sink` using a fixed 64 KiB buffer
/// (charged against `budget` while active), keeping large `POST /api/upload` transfers O(1) RAM.
pub(super) fn stream_bounded_body(
    reader: &mut BufReader<TcpStream>,
    len: usize,
    body_deadline: Instant,
    budget: &Arc<BodyMemoryBudget>,
    sink: &mut impl Write,
) -> Result<usize, ReadBodyError> {
    let chunk_size = len.clamp(1, BODY_READ_CHUNK_BYTES);
    if !budget.try_reserve(chunk_size) {
        return Err(ReadBodyError::MemoryBudgetExceeded);
    }
    struct ChunkGuard {
        size: usize,
        budget: Arc<BodyMemoryBudget>,
    }
    impl Drop for ChunkGuard {
        fn drop(&mut self) {
            self.budget.release(self.size);
        }
    }
    let _guard = ChunkGuard {
        size: chunk_size,
        budget: Arc::clone(budget),
    };

    let mut chunk = vec![0u8; chunk_size];
    let mut written = 0usize;
    while written < len {
        let remaining_time = body_deadline.saturating_duration_since(Instant::now());
        if remaining_time.is_zero() {
            return Err(ReadBodyError::Timeout);
        }
        let _ = reader
            .get_ref()
            .set_read_timeout(Some(remaining_time.min(BODY_READ_IDLE_TIMEOUT)));
        let want = (len - written).min(chunk.len());
        match reader.read(&mut chunk[..want]) {
            Ok(0) => return Err(ReadBodyError::Truncated),
            Ok(n) => {
                sink.write_all(&chunk[..n])
                    .map_err(|e| ReadBodyError::SinkIo(format!("store file: {e}")))?;
                written += n;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                return Err(ReadBodyError::Timeout);
            }
            Err(e) => return Err(ReadBodyError::Io(e.to_string())),
        }
    }
    Ok(written)
}

pub(super) fn prefers_json_over_html(accept: Option<&str>) -> bool {
    let Some(raw) = accept else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();
    lower.contains("application/json") && !lower.contains("text/html")
}

pub(super) fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
            && !v.is_empty()
        {
            return Some(percent_decode(v));
        }
    }
    None
}

pub(super) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
