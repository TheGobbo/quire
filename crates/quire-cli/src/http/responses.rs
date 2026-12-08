use std::borrow::Cow;
use std::io::Write;
use std::net::TcpStream;

use serde_json::json;

use quire_core::error::{SessionError, StructuredError};

use crate::embedded_ui;

use super::security::STUDIO_HTML_CSP;

/// Optional HTTP response headers applied on top of baseline security headers.
#[derive(Default, Clone, Copy)]
pub(super) struct ResponseOptions<'a> {
    pub content_type: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub content_disposition: Option<&'a str>,
    pub cache_control: Option<&'a str>,
    pub content_security_policy: Option<&'a str>,
    pub cors_origin: Option<&'a str>,
}

pub(super) fn write_session_error(
    stream: &mut TcpStream,
    err: &SessionError,
    session_id: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    write_structured_error(stream, err.to_structured(), session_id, cors_origin)
}

/// Writes a 400 with the same fields as MCP `_meta.quire_error`, the message under `error`.
pub(super) fn write_structured_error(
    stream: &mut TcpStream,
    se: StructuredError,
    session_id: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let mut payload = json!(se);
    if let Some(obj) = payload.as_object_mut()
        && let Some(message) = obj.remove("message")
    {
        obj.insert("error".into(), message);
    }
    write_json(stream, "400 Bad Request", &payload, session_id, cors_origin)
}

pub(super) fn write_json(
    stream: &mut TcpStream,
    status: &str,
    payload: &serde_json::Value,
    session_id: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let bytes = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    write_response(
        stream,
        status,
        &bytes,
        ResponseOptions {
            content_type: Some("application/json; charset=utf-8"),
            session_id,
            cors_origin,
            ..Default::default()
        },
    )
}

pub(super) fn write_plain(
    stream: &mut TcpStream,
    status: &str,
    body: &[u8],
    opts: ResponseOptions<'_>,
) -> Result<(), String> {
    write_response(
        stream,
        status,
        body,
        ResponseOptions {
            content_type: Some("text/plain; charset=utf-8"),
            ..opts
        },
    )
}

pub(super) fn write_response(
    stream: &mut TcpStream,
    status: &str,
    body: &[u8],
    opts: ResponseOptions<'_>,
) -> Result<(), String> {
    let header = build_response_headers(status, body.len(), opts);
    stream
        .write_all(header.as_bytes())
        .map_err(|e| e.to_string())?;
    if !body.is_empty() {
        stream.write_all(body).map_err(|e| e.to_string())?;
    }
    stream.flush().map_err(|e| e.to_string())
}

pub(super) fn write_head_response(
    stream: &mut TcpStream,
    status: &str,
    content_length: usize,
    opts: ResponseOptions<'_>,
) -> Result<(), String> {
    let header = build_response_headers(status, content_length, opts);
    stream
        .write_all(header.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())
}

pub(super) fn write_embedded_asset(
    stream: &mut TcpStream,
    method: &str,
    asset: &embedded_ui::EmbeddedAsset,
    cors_origin: Option<&str>,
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
        cors_origin,
        ..Default::default()
    };
    if method == "HEAD" {
        write_head_response(stream, "200 OK", asset.bytes.len(), opts)
    } else {
        write_response(stream, "200 OK", asset.bytes, opts)
    }
}

/// Formats a strict-ASCII RFC 6266 / RFC 5987 `Content-Disposition` header value.
/// Always includes an ASCII fallback `filename="..."`, and adds `filename*=UTF-8''...`
/// when `filename` contains non-ASCII UTF-8 characters (`R2-21`).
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
    content_length: usize,
    opts: ResponseOptions<'_>,
) -> String {
    let status = sanitize_header_value(status);
    let mut header = format!(
        "HTTP/1.1 {status}\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\n\
         X-Frame-Options: DENY\r\n\
         Content-Length: {content_length}\r\n\
         Connection: close\r\n"
    );
    if let Some(orig) = opts.cors_origin {
        let orig = sanitize_header_value(orig);
        header.push_str(&format!(
            "Access-Control-Allow-Origin: {orig}\r\n\
             Vary: Origin\r\n\
             Access-Control-Allow-Methods: GET, HEAD, POST, DELETE, OPTIONS\r\n\
             Access-Control-Allow-Headers: Content-Type, Accept, Mcp-Session-Id, X-Filename\r\n\
             Access-Control-Expose-Headers: Mcp-Session-Id\r\n"
        ));
    }
    if let Some(ct) = opts.content_type {
        let ct = sanitize_header_value(ct);
        header.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if let Some(sid) = opts.session_id {
        let sid = sanitize_header_value(sid);
        header.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
    }
    if let Some(disp) = opts.content_disposition {
        let disp = sanitize_header_value(disp);
        header.push_str(&format!("Content-Disposition: {disp}\r\n"));
    }
    if let Some(cc) = opts.cache_control {
        let cc = sanitize_header_value(cc);
        header.push_str(&format!("Cache-Control: {cc}\r\n"));
    }
    if let Some(csp) = opts.content_security_policy {
        let csp = sanitize_header_value(csp);
        header.push_str(&format!("Content-Security-Policy: {csp}\r\n"));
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
                cache_control: Some("no-store\nX-Cc: bad"),
                content_security_policy: Some("default-src 'none'\rX-Csp: bad"),
            },
        );
        // Header block must end with exactly one CRLFCRLF terminator (no split response body).
        assert_eq!(raw.matches("\r\n\r\n").count(), 1, "{raw:?}");
        assert!(raw.ends_with("\r\n\r\n"));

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
}
