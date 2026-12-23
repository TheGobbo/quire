use std::borrow::Cow;
use std::io::{self, Read, Write};
use std::net::TcpStream;

use serde::Serialize;
use serde_json::json;

use quire_core::error::{ErrorCode, SessionError};

use crate::embedded_ui;

use super::parser::KEEP_ALIVE_IDLE_TIMEOUT_SECS;
use super::router::MAX_KEEP_ALIVE_REQUESTS;
use super::security::STUDIO_HTML_CSP;

/// Bodies up to this size are coalesced with their HTTP headers into one `write_all` call.
const COALESCE_BODY_MAX_BYTES: usize = 64 * 1024;
/// Chunk buffer size used when streaming files to an HTTP response socket.
const STREAM_COPY_BUF_BYTES: usize = 64 * 1024;

pub(super) const JSON_CONTENT_TYPE: &str = "application/json; charset=utf-8";
const PLAIN_CONTENT_TYPE: &str = "text/plain; charset=utf-8";

/// Optional HTTP response headers applied on top of baseline security headers.
#[derive(Default, Clone, Copy)]
pub(super) struct ResponseOptions<'a> {
    pub content_type: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub library_updates: crate::mcp::LibraryUpdates,
    pub content_disposition: Option<&'a str>,
    pub cache_control: Option<&'a str>,
    pub content_security_policy: Option<&'a str>,
    pub cors_origin: Option<&'a str>,
    pub keep_alive: bool,
}

/// A request the server turns down. The connection writes it, adds the CORS header and closes, so
/// a handler only says what went wrong.
#[derive(Debug)]
pub(super) struct Rejection {
    status: &'static str,
    content_type: &'static str,
    body: String,
    session_id: Option<String>,
    headers_only: bool,
}

impl Rejection {
    /// A JSON error with a stable `code` that clients can match on.
    pub(super) fn new(status: &'static str, code: &str, message: &str) -> Self {
        Self::json(status, &json!({ "error": message, "code": code }))
    }

    pub(super) fn invalid_input(message: &str) -> Self {
        Self::new("400 Bad Request", ErrorCode::InvalidInput.as_str(), message)
    }

    /// A 400 with the same fields as MCP `_meta.quire_error`, the message under `error`.
    pub(super) fn structured(error: &impl Serialize) -> Self {
        let mut payload = json!(error);
        if let Some(obj) = payload.as_object_mut()
            && let Some(message) = obj.remove("message")
        {
            obj.insert("error".into(), message);
        }
        Self::json("400 Bad Request", &payload)
    }

    pub(super) fn json(status: &'static str, payload: &serde_json::Value) -> Self {
        Self::with_body(status, JSON_CONTENT_TYPE, payload.to_string())
    }

    pub(super) fn plain(status: &'static str, message: &str) -> Self {
        Self::with_body(status, PLAIN_CONTENT_TYPE, message.into())
    }

    fn with_body(status: &'static str, content_type: &'static str, body: String) -> Self {
        Self {
            status,
            content_type,
            body,
            session_id: None,
            headers_only: false,
        }
    }

    /// Echoes the session the request was sent for.
    pub(super) fn in_session(mut self, session_id: &str) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    /// Leaves the body out when the request was a `HEAD`.
    pub(super) fn for_method(mut self, method: &str) -> Self {
        self.headers_only = method == "HEAD";
        self
    }

    pub(super) fn write(
        &self,
        stream: &mut TcpStream,
        cors_origin: Option<&str>,
    ) -> Result<(), String> {
        let opts = ResponseOptions {
            content_type: Some(self.content_type),
            session_id: self.session_id.as_deref(),
            cors_origin,
            ..Default::default()
        };
        if self.headers_only {
            write_head_response(stream, self.status, self.body.len() as u64, opts)
        } else {
            write_response(stream, self.status, self.body.as_bytes(), opts)
        }
    }
}

impl From<&SessionError> for Rejection {
    fn from(err: &SessionError) -> Self {
        Self::structured(&err.to_structured())
    }
}

/// Why a handler stopped without answering.
pub(super) enum HandlerError {
    Rejected(Box<Rejection>),
    /// The socket failed, so no answer can reach the client.
    Socket(String),
}

impl From<Rejection> for HandlerError {
    fn from(rejection: Rejection) -> Self {
        Self::Rejected(Box::new(rejection))
    }
}

impl From<String> for HandlerError {
    fn from(err: String) -> Self {
        Self::Socket(err)
    }
}

/// Answers 200 with `payload`.
pub(super) fn write_json(
    stream: &mut TcpStream,
    payload: &serde_json::Value,
    opts: ResponseOptions<'_>,
) -> Result<(), String> {
    let opts = ResponseOptions {
        content_type: Some(JSON_CONTENT_TYPE),
        ..opts
    };
    write_response(stream, "200 OK", payload.to_string().as_bytes(), opts)
}

pub(super) fn write_response(
    stream: &mut TcpStream,
    status: &str,
    body: &[u8],
    opts: ResponseOptions<'_>,
) -> Result<(), String> {
    let header = build_response_headers(status, body.len() as u64, opts);
    if body.is_empty() {
        stream
            .write_all(header.as_bytes())
            .map_err(|e| e.to_string())?;
    } else if body.len() <= COALESCE_BODY_MAX_BYTES {
        let mut buf = Vec::with_capacity(header.len() + body.len());
        buf.extend_from_slice(header.as_bytes());
        buf.extend_from_slice(body);
        stream.write_all(&buf).map_err(|e| e.to_string())?;
    } else {
        stream
            .write_all(header.as_bytes())
            .map_err(|e| e.to_string())?;
        stream.write_all(body).map_err(|e| e.to_string())?;
    }
    stream.flush().map_err(|e| e.to_string())
}

pub(super) fn write_head_response(
    stream: &mut TcpStream,
    status: &str,
    content_length: u64,
    opts: ResponseOptions<'_>,
) -> Result<(), String> {
    let header = build_response_headers(status, content_length, opts);
    stream
        .write_all(header.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())
}

/// Answers 200 with `body`, or with its headers alone when the request was a `HEAD`.
pub(super) fn write_body(
    stream: &mut TcpStream,
    method: &str,
    body: &[u8],
    opts: ResponseOptions<'_>,
) -> Result<(), String> {
    if method == "HEAD" {
        write_head_response(stream, "200 OK", body.len() as u64, opts)
    } else {
        write_response(stream, "200 OK", body, opts)
    }
}

/// Streams exactly `len` bytes from `file` to `stream` using a 64 KiB buffer. Returns
/// `io::ErrorKind::UnexpectedEof` if the file yields fewer than `len` bytes so the caller can
/// close the socket instead of desyncing a persistent keep-alive connection.
pub(super) fn write_stream_response(
    stream: &mut TcpStream,
    status: &str,
    file: &mut std::fs::File,
    len: u64,
    opts: ResponseOptions<'_>,
) -> io::Result<()> {
    let header = build_response_headers(status, len, opts);
    stream.write_all(header.as_bytes())?;
    if len > 0 {
        let mut limited = file.take(len);
        let buf_len = len.min(STREAM_COPY_BUF_BYTES as u64) as usize;
        let mut buf = vec![0u8; buf_len];
        let mut copied = 0u64;
        loop {
            match limited.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    stream.write_all(&buf[..n])?;
                    copied += n as u64;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        if copied != len {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("file truncated during response stream ({copied} of {len} bytes)"),
            ));
        }
    }
    stream.flush()
}

pub(super) fn write_embedded_asset(
    stream: &mut TcpStream,
    method: &str,
    asset: &embedded_ui::EmbeddedAsset,
    opts: ResponseOptions<'_>,
) -> Result<(), String> {
    let opts = ResponseOptions {
        content_type: Some(asset.content_type),
        cache_control: Some(if embedded_ui::is_immutable_asset(asset.path) {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        }),
        content_security_policy: asset
            .content_type
            .starts_with("text/html")
            .then_some(STUDIO_HTML_CSP),
        ..opts
    };
    write_body(stream, method, asset.bytes, opts)
}

/// Formats a strict-ASCII RFC 6266 / RFC 5987 `Content-Disposition` header value.
/// Always includes an ASCII fallback `filename="..."`, and adds `filename*=UTF-8''...`
/// when `filename` contains non-ASCII UTF-8 characters.
pub(super) fn format_content_disposition(kind: &str, filename: &str) -> String {
    let ascii_fallback = crate::files::sanitize_filename(filename);
    if filename.is_ascii() && filename == ascii_fallback {
        return format!("{kind}; filename=\"{ascii_fallback}\"");
    }
    let mut encoded = String::with_capacity(filename.len().saturating_mul(3));
    for &b in filename.as_bytes() {
        // RFC 5987 §3.2.1 `attr-char`
        let is_attr_char = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            );
        if is_attr_char {
            encoded.push(char::from(b));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    format!("{kind}; filename=\"{ascii_fallback}\"; filename*=UTF-8''{encoded}")
}

fn is_disallowed_header_char(c: char) -> bool {
    c.is_ascii_control() && c != '\t'
}

/// Strips CR, LF, NUL, DEL, and all other ASCII control characters (except HTAB) from an HTTP
/// response header value so no value can ever inject a header line or terminate the header block.
fn sanitize_header_value(val: &str) -> Cow<'_, str> {
    if !val.chars().any(is_disallowed_header_char) {
        Cow::Borrowed(val)
    } else {
        Cow::Owned(
            val.chars()
                .filter(|&c| !is_disallowed_header_char(c))
                .collect(),
        )
    }
}

pub(super) fn build_response_headers(
    status: &str,
    content_length: u64,
    opts: ResponseOptions<'_>,
) -> String {
    use std::fmt::Write as _;

    let status = sanitize_header_value(status);
    let mut header = String::with_capacity(256);
    let _ = write!(
        header,
        "HTTP/1.1 {status}\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\n\
         X-Frame-Options: DENY\r\n\
         Content-Length: {content_length}\r\n"
    );
    if opts.keep_alive {
        let _ = write!(
            header,
            "Connection: keep-alive\r\n\
             Keep-Alive: timeout={KEEP_ALIVE_IDLE_TIMEOUT_SECS}, max={MAX_KEEP_ALIVE_REQUESTS}\r\n"
        );
    } else {
        header.push_str("Connection: close\r\n");
    }
    if let Some(orig) = opts.cors_origin {
        let orig = sanitize_header_value(orig);
        let _ = write!(
            header,
            "Access-Control-Allow-Origin: {orig}\r\n\
             Vary: Origin\r\n\
             Access-Control-Allow-Methods: GET, HEAD, POST, DELETE, OPTIONS\r\n\
             Access-Control-Allow-Headers: Content-Type, Accept, Mcp-Session-Id, X-Filename, X-Quire-Skip-File-Output\r\n\
             Access-Control-Expose-Headers: Content-Disposition, Mcp-Session-Id, X-Quire-Library-Revision, X-Quire-Book-Asset-Revision\r\n"
        );
    }
    if let Some(ct) = opts.content_type {
        let ct = sanitize_header_value(ct);
        let _ = write!(header, "Content-Type: {ct}\r\n");
    }
    if let Some(sid) = opts.session_id {
        let sid = sanitize_header_value(sid);
        let _ = write!(header, "Mcp-Session-Id: {sid}\r\n");
        let updates = opts.library_updates;
        if updates.revision != 0 {
            let _ = write!(
                header,
                "X-Quire-Library-Revision: {}\r\nX-Quire-Book-Asset-Revision: {}\r\n",
                updates.revision, updates.book_revision
            );
        }
    }
    if let Some(disp) = opts.content_disposition {
        let disp = sanitize_header_value(disp);
        let _ = write!(header, "Content-Disposition: {disp}\r\n");
    }
    if let Some(cc) = opts.cache_control {
        let cc = sanitize_header_value(cc);
        let _ = write!(header, "Cache-Control: {cc}\r\n");
    }
    if let Some(csp) = opts.content_security_policy {
        let csp = sanitize_header_value(csp);
        let _ = write!(header, "Content-Security-Policy: {csp}\r\n");
    }
    header.push_str("\r\n");
    header
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_response_headers_strips_crlf_and_control_bytes_from_all_fields() {
        let raw = build_response_headers(
            "200 OK\r\nX-Status-Inject: bad",
            42,
            ResponseOptions {
                content_type: Some("image/png\r\nX-Injected: yes\r\nSet-Cookie: pwn=1\0\x7f"),
                content_disposition: Some(
                    "attachment; filename=\"a.pdf\"\r\nX-Disp-Inject: evil\x01\tkeep",
                ),
                cors_origin: Some("http://127.0.0.1:7420\r\nX-Cors: bad"),
                session_id: Some("quire-1\r\nX-Sid: bad"),
                library_updates: Default::default(),
                cache_control: Some("no-store\nX-Cc: bad"),
                content_security_policy: Some("default-src 'none'\rX-Csp: bad"),
                keep_alive: false,
            },
        );
        // Header block must end with exactly one CRLFCRLF terminator (no split response body).
        assert_eq!(raw.matches("\r\n\r\n").count(), 1, "{raw:?}");
        assert!(raw.ends_with("\r\n\r\n"));
        assert!(raw.contains("Connection: close\r\n"), "{raw:?}");

        let lines: Vec<&str> = raw.trim_end_matches("\r\n\r\n").split("\r\n").collect();
        for line in &lines {
            assert!(
                !line.starts_with("X-Injected:")
                    && !line.starts_with("Set-Cookie:")
                    && !line.starts_with("X-Status-Inject:")
                    && !line.starts_with("X-Disp-Inject:")
                    && !line.starts_with("X-Cors:")
                    && !line.starts_with("X-Sid:")
                    && !line.starts_with("X-Cc:")
                    && !line.starts_with("X-Csp:"),
                "injected header line survived sanitization: {line:?}"
            );
            assert!(
                !line.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f),
                "control byte survived sanitization: {line:?}"
            );
        }
        // HTAB is preserved as valid HTTP OWS inside header field values.
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Content-Disposition:") && l.contains("\tkeep")),
            "expected HTAB to be preserved in Content-Disposition: {lines:?}"
        );
    }

    #[test]
    fn build_response_headers_emits_keep_alive_and_u64_content_length() {
        let large_len = u64::from(u32::MAX) + 1024;
        let ka = build_response_headers(
            "200 OK",
            large_len,
            ResponseOptions {
                keep_alive: true,
                ..Default::default()
            },
        );
        assert!(ka.contains(&format!("Content-Length: {large_len}\r\n")));
        assert!(ka.contains("Connection: keep-alive\r\n"));
        assert!(ka.contains("Keep-Alive: timeout=5, max=100\r\n"));
        assert!(!ka.contains("Connection: close"));

        let close = build_response_headers("200 OK", 0, ResponseOptions::default());
        assert!(close.contains("Connection: close\r\n"));
        assert!(!close.contains("Keep-Alive:"));
    }
}
