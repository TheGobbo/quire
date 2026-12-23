use std::fs;
use std::io::BufReader;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::json;

use quire_core::command::{
    CoreCommand, CoreOutput, OrganizeLiteraryCommand, PreviewImpositionArgs, SplitAtArgs,
    execute_preview_imposition,
};
use quire_core::error::{ErrorCode, ErrorReason, SessionError};
use quire_core::library_rules::{
    font_upload_name, is_font_zip_upload, normalized_asset_key, ornament_upload_id,
};
use quire_core::model::{AssetId, QUIRE_VERSION};

use crate::assets::ThemeCssError;
use crate::embedded_ui;
use crate::files::StreamStoreError;
use crate::host::HostOpError;
use crate::mcp::{
    HttpContext, McpServer, json_rpc_error, panic_payload_message, parse_validated_json,
};

use super::parser::{
    BODY_READ_BASE_DEADLINE, BODY_READ_MIN_BYTES_PER_SEC, BoundedBody, HEADER_READ_DEADLINE,
    HeadParseError, KEEP_ALIVE_IDLE_TIMEOUT, MAX_SESSIONLESS_MCP_BODY_BYTES, ParsedRequestHead,
    ReadBodyError, prefers_json_over_html, query_param, read_bounded_body, read_request_head,
    read_request_head_with_idle_wait, stream_bounded_body,
};
use super::responses::{
    ResponseOptions, format_content_disposition, write_embedded_asset, write_head_response,
    write_json, write_json_opts, write_plain, write_response, write_session_error,
    write_stream_response, write_structured_error, write_structured_error_value,
};
use super::security::{
    HostCheck, MAX_MCP_BODY_BYTES, SANDBOXED_ASSET_CSP, body_policy_for_route, is_allowed_origin,
    is_allowed_sec_fetch_site, is_safe_host_header, is_valid_session_id, validate_host_header,
};
use super::session_table::{
    CreateSessionError, HttpAppState, MAX_CONNS, MAX_SESSIONS, SessionAcquire,
    SessionInflightGuard, SharedSession,
};

/// Maximum number of sequential HTTP requests served on one persistent keep-alive connection.
pub(super) const MAX_KEEP_ALIVE_REQUESTS: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnAction {
    KeepAlive,
    Close,
}

impl ConnAction {
    fn from_keep_alive(keep_alive: bool) -> Self {
        if keep_alive {
            Self::KeepAlive
        } else {
            Self::Close
        }
    }
}

#[derive(Clone, Copy)]
struct ReplyContext<'a> {
    cors_origin: Option<&'a str>,
    keep_alive: bool,
}

impl<'a> ReplyContext<'a> {
    fn ok_opts(self) -> ResponseOptions<'a> {
        ResponseOptions {
            cors_origin: self.cors_origin,
            keep_alive: self.keep_alive,
            ..Default::default()
        }
    }

    fn err_opts(self) -> ResponseOptions<'a> {
        ResponseOptions {
            cors_origin: self.cors_origin,
            keep_alive: false,
            ..Default::default()
        }
    }

    fn ok_action(self) -> ConnAction {
        ConnAction::from_keep_alive(self.keep_alive)
    }
}

fn is_api_or_mcp_path(path: &str) -> bool {
    path == "/mcp" || path.starts_with("/api/")
}

/// Writes a structured JSON HTTP error response that always carries a stable `"code"`.
fn write_json_error(
    stream: &mut TcpStream,
    status: &str,
    code: &str,
    message: &str,
    session_id: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    write_json(
        stream,
        status,
        &json!({ "error": message, "code": code }),
        session_id,
        cors_origin,
    )
}

/// Writes a structured JSON HTTP error on `GET` (or header-only JSON error on `HEAD`).
fn write_json_error_for_method(
    stream: &mut TcpStream,
    method: &str,
    status: &str,
    code: &str,
    message: &str,
    session_id: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let payload = json!({ "error": message, "code": code });
    if method == "HEAD" {
        let len = serde_json::to_vec(&payload)
            .map(|b| b.len() as u64)
            .unwrap_or(0);
        write_head_response(
            stream,
            status,
            len,
            ResponseOptions {
                content_type: Some("application/json; charset=utf-8"),
                session_id,
                cors_origin,
                keep_alive: false,
                ..Default::default()
            },
        )
    } else {
        write_json(stream, status, &payload, session_id, cors_origin)
    }
}

pub(super) fn handle_connection(
    mut stream: TcpStream,
    state: &Arc<HttpAppState>,
) -> Result<(), String> {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);

    for reqs_served in 0..MAX_KEEP_ALIVE_REQUESTS {
        let head_res = if reqs_served == 0 {
            let header_deadline = Instant::now() + HEADER_READ_DEADLINE;
            let _ = reader
                .get_ref()
                .set_read_timeout(Some(HEADER_READ_DEADLINE));
            read_request_head(&mut reader, header_deadline)
        } else {
            read_request_head_with_idle_wait(&mut reader, KEEP_ALIVE_IDLE_TIMEOUT, &state.shutdown)
        };

        let head = match head_res {
            Ok(h) => h,
            Err(HeadParseError::Empty) => return Ok(()),
            Err(HeadParseError::HeaderTooLarge(msg)) => {
                return write_plain(
                    &mut stream,
                    "431 Request Header Fields Too Large",
                    msg.as_bytes(),
                    ResponseOptions::default(),
                );
            }
            Err(HeadParseError::Timeout) => {
                let _ = write_plain(
                    &mut stream,
                    "408 Request Timeout",
                    b"Timed out waiting for HTTP request headers",
                    ResponseOptions::default(),
                );
                return Ok(());
            }
            Err(HeadParseError::BadRequest(msg)) => {
                return write_plain(
                    &mut stream,
                    "400 Bad Request",
                    msg.as_bytes(),
                    ResponseOptions::default(),
                );
            }
            Err(HeadParseError::LengthRequired) => {
                return write_plain(
                    &mut stream,
                    "411 Length Required",
                    b"Chunked transfer encoding is not supported; send Content-Length",
                    ResponseOptions::default(),
                );
            }
            Err(HeadParseError::Io(e)) => return Err(e),
        };

        match handle_single_request(&mut stream, &mut reader, head, reqs_served, state)? {
            ConnAction::KeepAlive => {}
            ConnAction::Close => break,
        }
    }

    Ok(())
}

fn handle_single_request(
    stream: &mut TcpStream,
    reader: &mut BufReader<TcpStream>,
    head: ParsedRequestHead,
    reqs_served: usize,
    state: &Arc<HttpAppState>,
) -> Result<ConnAction, String> {
    if state.verbose {
        eprintln!("[quire http] {} {}", head.method, head.path);
    }

    // Restore generous read timeout for request body transfers now that headers are complete.
    let _ = reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(30)));

    let endpoints = &state.endpoints;

    // Validate Host header to prevent DNS rebinding against loopback servers and malformed Host values.
    // RFC 9112 §3.2 requires Host on every HTTP/1.1 request; also require Host on HTTP/1.0 `/api/*`
    // and `/mcp` requests so HTTP/1.0 cannot bypass Host validation.
    let requires_host_on_http10 = is_api_or_mcp_path(&head.path);
    if let Some(h) = head.host.as_deref() {
        match validate_host_header(h, endpoints) {
            HostCheck::Ok => {}
            HostCheck::Invalid => {
                write_json(
                    stream,
                    "400 Bad Request",
                    &json!({ "error": "invalid Host header", "code": ErrorCode::InvalidInput.as_str() }),
                    None,
                    None,
                )?;
                return Ok(ConnAction::Close);
            }
            HostCheck::Forbidden => {
                write_json(
                    stream,
                    "403 Forbidden",
                    &json!({ "error": "Host header rejected (DNS rebinding protection)", "code": "forbidden" }),
                    None,
                    None,
                )?;
                return Ok(ConnAction::Close);
            }
        }
    } else if head.http_version.eq_ignore_ascii_case("HTTP/1.1") || requires_host_on_http10 {
        write_json(
            stream,
            "400 Bad Request",
            &json!({ "error": "missing Host header", "code": ErrorCode::InvalidInput.as_str() }),
            None,
            None,
        )?;
        return Ok(ConnAction::Close);
    }

    // Validate Mcp-Session-Id before echoing or looking up (reject CR/LF or non-token bytes).
    if let Some(sid) = head.session_id.as_deref()
        && !is_valid_session_id(sid)
    {
        write_json_error(
            stream,
            "400 Bad Request",
            ErrorCode::InvalidInput.as_str(),
            "invalid Mcp-Session-Id header",
            None,
            None,
        )?;
        return Ok(ConnAction::Close);
    }

    // Strictly validate Origin header so arbitrary websites visited in the user's browser can
    // never drive the local API cross-origin.
    let cors_origin = match head.origin.as_deref() {
        Some(orig) if !is_allowed_origin(orig, endpoints) => {
            write_json_error(
                stream,
                "403 Forbidden",
                "forbidden",
                "cross-origin request rejected",
                None,
                None,
            )?;
            return Ok(ConnAction::Close);
        }
        Some(orig) => Some(orig),
        None => None,
    };

    let method = head.method.as_str();
    let path = head.path.as_str();
    let query = head.query.as_str();

    // Reject Fetch Metadata cross-site / same-site loads on `/api/*` and `/mcp` routes even when
    // browsers omit the `Origin` header (e.g. `<link rel="stylesheet">` no-cors loads).
    if is_api_or_mcp_path(path)
        && let Some(sfs) = head.sec_fetch_site.as_deref()
        && !is_allowed_sec_fetch_site(sfs)
    {
        write_json_error(
            stream,
            "403 Forbidden",
            "forbidden",
            "cross-site request rejected",
            None,
            None,
        )?;
        return Ok(ConnAction::Close);
    }

    let client_wants_keep_alive = !head.connection_close
        && (head.http_version == "HTTP/1.1"
            || (head.http_version == "HTTP/1.0" && head.connection_keep_alive));
    let keep_alive_slot_ok = !state.shutdown.load(Ordering::Relaxed)
        && reqs_served + 1 < MAX_KEEP_ALIVE_REQUESTS
        && state.total_active_conns() < MAX_CONNS / 2;
    let keep_alive_eligible = client_wants_keep_alive && keep_alive_slot_ok;

    let len = head.content_length.unwrap_or(0);

    if method == "OPTIONS" {
        let keep_alive = keep_alive_eligible && len == 0;
        write_response(
            stream,
            "204 No Content",
            &[],
            ResponseOptions {
                cors_origin,
                keep_alive,
                ..Default::default()
            },
        )?;
        return Ok(ConnAction::from_keep_alive(keep_alive));
    }

    // Enforce route-specific body allowance BEFORE allocating or reading any request bytes.
    let body_policy = body_policy_for_route(method, path);
    if head.content_length.is_none()
        && (body_policy.require_content_length
            || (body_policy.max_bytes > 0 && !reader.buffer().is_empty()))
    {
        write_plain(
            stream,
            "411 Length Required",
            b"Content-Length header is required",
            ResponseOptions {
                cors_origin,
                ..Default::default()
            },
        )?;
        return Ok(ConnAction::Close);
    }
    let has_live_session = head
        .session_id
        .as_deref()
        .is_some_and(|sid| state.get_session(sid).is_some());
    let max_body_bytes = if (method, path) == ("POST", "/mcp") && !has_live_session {
        body_policy.max_bytes.min(MAX_SESSIONLESS_MCP_BODY_BYTES)
    } else {
        body_policy.max_bytes
    };
    let is_streaming_upload = (method, path) == ("POST", "/api/upload");
    let body_budget = &state.body_budget;
    let mut body = BoundedBody::empty();
    let mut body_consumed = len == 0;
    if max_body_bytes > 0 {
        if len > max_body_bytes {
            // An expired/unknown `Mcp-Session-Id` on a normal-sized MCP request (>64 KiB,
            // <=16 MiB) must still report `404 session_expired` so Studio clients auto-recover
            // with a fresh `initialize`, without reading a single byte of the body.
            if path == "/mcp"
                && head.session_id.is_some()
                && !has_live_session
                && len <= MAX_MCP_BODY_BYTES
            {
                write_json(
                    stream,
                    "404 Not Found",
                    &json!({
                        "error": "unknown or expired Mcp-Session-Id; call initialize again",
                        "code": "session_expired"
                    }),
                    None,
                    cors_origin,
                )?;
                return Ok(ConnAction::Close);
            }
            let msg = if path == "/mcp" && !has_live_session && len <= MAX_MCP_BODY_BYTES {
                format!(
                    "sessionless MCP JSON-RPC body exceeds {max_body_bytes} byte limit; initialize a session first or upload large files via POST /api/upload"
                )
            } else if path == "/mcp" {
                format!(
                    "MCP JSON-RPC body exceeds {} MiB limit; upload large files via POST /api/upload and pass the returned upload_id",
                    MAX_MCP_BODY_BYTES / (1024 * 1024)
                )
            } else {
                format!("request body exceeds {max_body_bytes} byte limit")
            };
            write_json(
                stream,
                "413 Payload Too Large",
                &json!({ "error": msg, "code": "payload_too_large", "limit": max_body_bytes }),
                None,
                cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
        if !is_streaming_upload && len > 0 {
            let extra_secs = (len / BODY_READ_MIN_BYTES_PER_SEC) as u64;
            let body_deadline =
                Instant::now() + BODY_READ_BASE_DEADLINE + Duration::from_secs(extra_secs);
            match read_bounded_body(reader, len, body_deadline, body_budget) {
                Ok(bytes) => {
                    body = bytes;
                    body_consumed = true;
                }
                Err(err) => {
                    write_read_body_error(stream, err, None, cors_origin)?;
                    return Ok(ConnAction::Close);
                }
            }
        }
    } else if len > 0
        && matches!(
            (method, path),
            ("GET" | "HEAD", _) | ("DELETE", "/mcp" | "/api/theme.css")
        )
    {
        write_json(
            stream,
            "413 Payload Too Large",
            &json!({ "error": "request body is not accepted on this endpoint", "code": "payload_too_large" }),
            None,
            cors_origin,
        )?;
        return Ok(ConnAction::Close);
    }

    let reply = ReplyContext {
        cors_origin,
        keep_alive: keep_alive_eligible && body_consumed,
    };

    let base_url = head
        .host
        .as_deref()
        .filter(|h| is_safe_host_header(h))
        .map(|h| format!("http://{h}"))
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", endpoints.port));
    let request_mcp_url = format!("{base_url}/mcp");
    let req_session_id = head.session_id.as_deref();

    match (method, path) {
        ("GET" | "HEAD", "/") => handle_root(
            stream,
            method,
            head.accept.as_deref(),
            &request_mcp_url,
            reply,
        ),
        ("GET", "/health") => {
            write_json_opts(
                stream,
                "200 OK",
                &json!({ "status": "ok", "version": QUIRE_VERSION }),
                reply.ok_opts(),
            )?;
            Ok(reply.ok_action())
        }
        ("GET", "/api/info") => handle_info(stream, state, &base_url, &request_mcp_url, reply),
        ("GET" | "HEAD" | "POST" | "DELETE", "/api/theme.css") => {
            handle_theme_css(stream, method, state, &body, reply)
        }
        ("GET" | "HEAD", "/api/asset") => {
            handle_asset(stream, method, query, req_session_id, state, reply)
        }
        ("GET" | "HEAD", "/api/bookshelf/download" | "/api/bookshelf/cover") => {
            handle_bookshelf_file(
                stream,
                method,
                query,
                req_session_id,
                state,
                reply,
                path == "/api/bookshelf/cover",
            )
        }
        ("POST", "/api/font-name") => handle_font_name(stream, &body, reply),
        ("POST", "/api/ornament-name") => handle_ornament_name(stream, &body, reply),
        ("POST", "/api/initial-letters") => handle_initial_letters(stream, &body, reply),
        ("POST", "/api/impose/preview") => {
            handle_impose_preview(stream, &body, req_session_id, state, reply)
        }
        ("POST", "/api/chapter-breaks") => handle_session_command(
            stream,
            &body,
            req_session_id,
            state,
            reply,
            CoreCommand::FindChapterBreaks,
        ),
        ("POST", "/api/set-nodes-excluded") => handle_session_command(
            stream,
            &body,
            req_session_id,
            state,
            reply,
            CoreCommand::SetNodesExcluded,
        ),
        ("POST", "/api/split-paragraph") => handle_session_command(
            stream,
            &body,
            req_session_id,
            state,
            reply,
            CoreCommand::SplitParagraph,
        ),
        ("POST", "/api/join-paragraph") => handle_session_command(
            stream,
            &body,
            req_session_id,
            state,
            reply,
            CoreCommand::JoinParagraph,
        ),
        ("POST", "/api/move-figure") => handle_session_command(
            stream,
            &body,
            req_session_id,
            state,
            reply,
            CoreCommand::MoveFigure,
        ),
        ("POST", "/api/split-at") => handle_session_command(
            stream,
            &body,
            req_session_id,
            state,
            reply,
            |args: SplitAtArgs| {
                CoreCommand::OrganizeLiterary(OrganizeLiteraryCommand::SplitAt(args))
            },
        ),
        ("POST", "/api/close") => handle_close(stream, req_session_id, state, reply),
        ("POST", "/api/shutdown") => handle_shutdown(stream, state, cors_origin),
        ("POST", "/api/upload") => {
            let filename = query_param(query, "filename")
                .or(head.x_filename)
                .unwrap_or_else(|| "upload.epub".to_string());
            let upload_reply = ReplyContext {
                cors_origin,
                keep_alive: keep_alive_eligible,
            };
            handle_upload(
                stream,
                reader,
                UploadParams {
                    len,
                    filename: &filename,
                    req_session_id,
                    base_url: &base_url,
                    reply: upload_reply,
                },
                state,
            )
        }
        (_, "/api/upload") => {
            write_plain(
                stream,
                "405 Method Not Allowed",
                b"Use POST /api/upload?filename=book.epub",
                reply.err_opts(),
            )?;
            Ok(ConnAction::Close)
        }
        ("GET" | "HEAD", p) if p.starts_with("/api/files/") => {
            let token = &p["/api/files/".len()..];
            handle_download_file(stream, method, token, req_session_id, state, reply)
        }
        ("POST", "/mcp") => handle_mcp_post(
            stream,
            req_session_id,
            base_url,
            head.skip_file_output,
            state,
            body,
            reply,
        ),
        ("DELETE", "/mcp") => handle_mcp_delete(stream, req_session_id, state, reply),
        ("GET", "/mcp") => {
            write_plain(
                stream,
                "405 Method Not Allowed",
                b"Streamable HTTP MCP expects POST /mcp",
                reply.err_opts(),
            )?;
            Ok(ConnAction::Close)
        }
        ("GET" | "HEAD", p)
            if embedded_ui::has_ui()
                && !p.starts_with("/api/")
                && p != "/mcp"
                && p != "/health" =>
        {
            handle_embedded_ui(stream, method, p, reply)
        }
        _ => {
            write_plain(stream, "404 Not Found", b"Not Found", reply.err_opts())?;
            Ok(ConnAction::Close)
        }
    }
}

fn write_read_body_error(
    stream: &mut TcpStream,
    err: ReadBodyError,
    session_id: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    match err {
        ReadBodyError::Timeout => {
            let _ = write_json(
                stream,
                "408 Request Timeout",
                &json!({ "error": "timed out waiting for HTTP request body", "code": "request_timeout" }),
                session_id,
                cors_origin,
            );
            Ok(())
        }
        ReadBodyError::Truncated => write_json(
            stream,
            "400 Bad Request",
            &json!({ "error": "incomplete HTTP request body", "code": ErrorCode::InvalidInput.as_str() }),
            session_id,
            cors_origin,
        ),
        ReadBodyError::MemoryBudgetExceeded => write_json(
            stream,
            "503 Service Unavailable",
            &json!({ "error": "server busy: concurrent request memory limit reached; retry shortly", "code": "server_busy" }),
            session_id,
            cors_origin,
        ),
        ReadBodyError::SinkIo(msg) => write_json(
            stream,
            "500 Internal Server Error",
            &json!({ "error": msg, "code": "io_error" }),
            session_id,
            cors_origin,
        ),
        ReadBodyError::Io(e) => Err(e),
    }
}

fn require_session<'a>(
    stream: &mut TcpStream,
    req_session_id: Option<&'a str>,
    state: &HttpAppState,
    cors_origin: Option<&str>,
) -> Result<Option<(&'a str, SharedSession)>, String> {
    let Some(sid) = req_session_id else {
        write_json(
            stream,
            "400 Bad Request",
            &json!({ "error": "missing Mcp-Session-Id header", "code": ErrorCode::InvalidInput.as_str() }),
            None,
            cors_origin,
        )?;
        return Ok(None);
    };
    let Some(srv) = state.get_session(sid) else {
        write_json(
            stream,
            "404 Not Found",
            &json!({ "error": "unknown or expired Mcp-Session-Id", "code": "session_expired" }),
            None,
            cors_origin,
        )?;
        return Ok(None);
    };
    Ok(Some((sid, srv)))
}

fn require_session_slot<'a>(
    stream: &mut TcpStream,
    req_session_id: Option<&'a str>,
    state: &HttpAppState,
    cors_origin: Option<&str>,
) -> Result<Option<(&'a str, SharedSession, SessionInflightGuard)>, String> {
    let Some(sid) = req_session_id else {
        write_json(
            stream,
            "400 Bad Request",
            &json!({ "error": "missing Mcp-Session-Id header", "code": ErrorCode::InvalidInput.as_str() }),
            None,
            cors_origin,
        )?;
        return Ok(None);
    };
    match state.try_acquire_session(sid) {
        SessionAcquire::Ok(srv, guard) => Ok(Some((sid, srv, guard))),
        SessionAcquire::NotFound => {
            write_json(
                stream,
                "404 Not Found",
                &json!({ "error": "unknown or expired Mcp-Session-Id", "code": "session_expired" }),
                None,
                cors_origin,
            )?;
            Ok(None)
        }
        SessionAcquire::Busy => {
            write_json_error(
                stream,
                "503 Service Unavailable",
                "server_busy",
                "session busy: too many concurrent requests for this session; retry shortly",
                Some(sid),
                cors_origin,
            )?;
            Ok(None)
        }
    }
}

const SESSION_INVALIDATED_MSG: &str = "session state invalidated; re-initialize session";

/// Single shared panic-isolated session lock wrapper used by every HTTP route that touches
/// session state. If `f` panics (poisoning the lock for any concurrent holder) or the lock is
/// already poisoned, removes the session from the table and revokes its upload/download tokens.
fn lock_session_isolated<T>(
    state: &HttpAppState,
    sid: &str,
    srv: &SharedSession,
    f: impl FnOnce(&mut McpServer) -> T,
) -> Result<T, Option<String>> {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut guard = srv.lock().ok()?;
        Some(f(&mut guard))
    }));
    match outcome {
        Ok(Some(value)) => Ok(value),
        Ok(None) => {
            state.delete_session(Some(sid));
            if state.verbose {
                eprintln!("[quire session] invalidated sid={sid} (poisoned lock)");
            }
            Err(None)
        }
        Err(panic_payload) => {
            state.delete_session(Some(sid));
            let detail = panic_payload_message(&*panic_payload);
            if state.verbose {
                eprintln!("[quire session] invalidated sid={sid} (panic: {detail})");
            }
            Err(Some(detail))
        }
    }
}

/// Runs `f` with the session locked via [`lock_session_isolated`]. On panic or poisoned lock,
/// answers the client with a 500 JSON error (`Ok(None)`) after evicting the session and revoking
/// its tokens.
pub(super) fn with_session<T>(
    stream: &mut TcpStream,
    state: &HttpAppState,
    sid: &str,
    srv: &SharedSession,
    cors_origin: Option<&str>,
    f: impl FnOnce(&mut McpServer) -> T,
) -> Result<Option<T>, String> {
    match lock_session_isolated(state, sid, srv, f) {
        Ok(value) => Ok(Some(value)),
        Err(_) => {
            write_json_error(
                stream,
                "500 Internal Server Error",
                "internal",
                SESSION_INVALIDATED_MSG,
                None,
                cors_origin,
            )?;
            Ok(None)
        }
    }
}

fn handle_root(
    stream: &mut TcpStream,
    method: &str,
    accept: Option<&str>,
    request_mcp_url: &str,
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    if embedded_ui::has_ui()
        && !prefers_json_over_html(accept)
        && let Some(index) = embedded_ui::spa_index()
    {
        write_embedded_asset(stream, method, index, reply.cors_origin, reply.keep_alive)?;
        return Ok(reply.ok_action());
    }
    if method == "HEAD" {
        write_head_response(
            stream,
            "200 OK",
            0,
            ResponseOptions {
                content_type: Some("application/json; charset=utf-8"),
                ..reply.ok_opts()
            },
        )?;
        return Ok(reply.ok_action());
    }
    let payload = json!({
        "name": "quire",
        "version": QUIRE_VERSION,
        "status": "ok",
        "ui_embedded": embedded_ui::has_ui(),
        "mcp_url": request_mcp_url,
        "endpoints": {
            "mcp": "/mcp",
            "upload": "/api/upload?filename=book.epub",
            "files": "/api/files/<token>",
            "asset": "/api/asset?id=<asset_id>",
            "theme_css": "/api/theme.css",
            "info": "/api/info",
            "health": "/health"
        },
        "mcp_client_config": {
            "mcpServers": {
                "quire": {
                    "type": "http",
                    "url": request_mcp_url
                }
            }
        }
    });
    write_json_opts(stream, "200 OK", &payload, reply.ok_opts())?;
    Ok(reply.ok_action())
}

fn handle_info(
    stream: &mut TcpStream,
    state: &HttpAppState,
    base_url: &str,
    request_mcp_url: &str,
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    let endpoints = &state.endpoints;
    let theme_store = state.host.theme_css();
    let payload = json!({
        "name": "quire",
        "mode": "local_native",
        "version": QUIRE_VERSION,
        "ui_embedded": embedded_ui::has_ui(),
        "can_shutdown": true,
        "custom_theme_css_present": theme_store.is_present(),
        "custom_theme_css_path": theme_store.path().display().to_string(),
        "bind_addr": endpoints.bind_addr,
        "port": endpoints.port,
        "active_mcp_sessions": state.session_count(),
        "mcp_url": request_mcp_url,
        "upload_url": format!("{base_url}/api/upload"),
        "local_mcp_url": endpoints.local_mcp_url,
        "import_bounds": quire_core::model::ContractBounds::current().import
    });
    write_json_opts(stream, "200 OK", &payload, reply.ok_opts())?;
    Ok(reply.ok_action())
}

fn write_theme_css_error(
    stream: &mut TcpStream,
    err: ThemeCssError,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    match err {
        ThemeCssError::TooLarge(e) => write_json(
            stream,
            "413 Payload Too Large",
            &json!({ "error": e, "code": "payload_too_large" }),
            None,
            cors_origin,
        ),
        ThemeCssError::InvalidInput(e) => write_json(
            stream,
            "400 Bad Request",
            &json!({ "error": e, "code": ErrorCode::InvalidInput.as_str() }),
            None,
            cors_origin,
        ),
        ThemeCssError::Io(e) => write_json(
            stream,
            "500 Internal Server Error",
            &json!({ "error": e, "code": "io_error" }),
            None,
            cors_origin,
        ),
    }
}

fn handle_theme_css(
    stream: &mut TcpStream,
    method: &str,
    state: &HttpAppState,
    body: &[u8],
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    let theme_store = state.host.theme_css();
    match method {
        "GET" | "HEAD" => match theme_store.read() {
            Ok(opt_bytes) => {
                let css_bytes = opt_bytes.as_deref().unwrap_or(&[]);
                let opts = ResponseOptions {
                    content_type: Some("text/css; charset=utf-8"),
                    cache_control: Some("no-cache"),
                    ..reply.ok_opts()
                };
                if method == "HEAD" {
                    write_head_response(stream, "200 OK", css_bytes.len() as u64, opts)?;
                } else {
                    write_response(stream, "200 OK", css_bytes, opts)?;
                }
                Ok(reply.ok_action())
            }
            Err(err) => {
                write_theme_css_error(stream, err, reply.cors_origin)?;
                Ok(ConnAction::Close)
            }
        },
        "POST" => match theme_store.write(body) {
            Ok(()) => {
                write_json_opts(
                    stream,
                    "200 OK",
                    &json!({
                        "custom_theme_css_present": true,
                        "custom_theme_css_path": theme_store.path().display().to_string(),
                        "bytes": body.len(),
                    }),
                    reply.ok_opts(),
                )?;
                Ok(reply.ok_action())
            }
            Err(err) => {
                write_theme_css_error(stream, err, reply.cors_origin)?;
                Ok(ConnAction::Close)
            }
        },
        "DELETE" => match theme_store.delete() {
            Ok(removed) => {
                write_json_opts(
                    stream,
                    "200 OK",
                    &json!({
                        "removed": removed,
                        "custom_theme_css_present": false,
                    }),
                    reply.ok_opts(),
                )?;
                Ok(reply.ok_action())
            }
            Err(err) => {
                write_theme_css_error(stream, err, reply.cors_origin)?;
                Ok(ConnAction::Close)
            }
        },
        _ => unreachable!(),
    }
}

fn handle_asset(
    stream: &mut TcpStream,
    method: &str,
    query: &str,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    let Some(sid) = req_session_id else {
        write_json_error(
            stream,
            "400 Bad Request",
            ErrorCode::InvalidInput.as_str(),
            "missing Mcp-Session-Id header",
            None,
            reply.cors_origin,
        )?;
        return Ok(ConnAction::Close);
    };
    let Some(asset_id) = query_param(query, "id") else {
        write_json_error(
            stream,
            "400 Bad Request",
            ErrorCode::InvalidInput.as_str(),
            "missing required 'id' query parameter",
            Some(sid),
            reply.cors_origin,
        )?;
        return Ok(ConnAction::Close);
    };
    let (srv, _slot_guard) = match state.try_acquire_session(sid) {
        SessionAcquire::Ok(srv, guard) => (srv, guard),
        SessionAcquire::NotFound => {
            write_json_error(
                stream,
                "404 Not Found",
                "session_expired",
                "unknown or expired Mcp-Session-Id",
                None,
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
        SessionAcquire::Busy => {
            write_json_error(
                stream,
                "503 Service Unavailable",
                "server_busy",
                "session busy: too many concurrent requests for this session; retry shortly",
                Some(sid),
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
    };
    let category = query_param(query, "category");
    let preview = query_param(query, "preview").as_deref() == Some("1");
    let download =
        !preview && category.is_none() && query_param(query, "download").as_deref() == Some("1");
    enum AssetBytes {
        Shared(quire_core::model::SharedBytes),
        Owned(Vec<u8>),
    }
    impl AssetBytes {
        fn as_slice(&self) -> &[u8] {
            match self {
                Self::Shared(b) => b.as_slice(),
                Self::Owned(b) => b.as_slice(),
            }
        }
    }

    let Some((session_asset, export_name, library_updates)) =
        with_session(stream, state, sid, &srv, reply.cors_origin, |server| {
            server.sync_library();
            let id = AssetId(asset_id.clone());
            let asset = server
                .session
                .get_asset_shared(&id)
                .map(|(mime, bytes)| (mime.to_string(), AssetBytes::Shared(bytes)));
            let export_name = if download {
                server.session.book_asset_export_name(&id)
            } else {
                None
            };
            (asset, export_name, server.library_updates)
        })?
    else {
        return Ok(ConnAction::Close);
    };
    let asset_data = session_asset.or_else(|| {
        state
            .host
            .assets()
            .read_craft_asset(category.as_deref(), &asset_id)
            .map(|(mime, bytes)| (mime, AssetBytes::Owned(bytes)))
    });
    let Some((mime, bytes_handle)) = asset_data else {
        // A thumbnail can outlive its row during a removal or project switch.
        // Explicit downloads still report the missing asset.
        if preview {
            write_response(
                stream,
                "204 No Content",
                &[],
                ResponseOptions {
                    session_id: Some(sid),
                    library_updates,
                    cache_control: Some("no-store"),
                    ..reply.ok_opts()
                },
            )?;
            return Ok(reply.ok_action());
        }
        write_json_error_for_method(
            stream,
            method,
            "404 Not Found",
            ErrorCode::AssetNotFound.as_str(),
            "Asset not found",
            Some(sid),
            reply.cors_origin,
        )?;
        return Ok(ConnAction::Close);
    };
    let bytes = bytes_handle.as_slice();
    let safe_mime = quire_core::sanitize_mime_type(&mime, bytes);
    let disposition = export_name.map(|name| format_content_disposition("attachment", &name));
    let opts = ResponseOptions {
        content_type: Some(&safe_mime),
        content_disposition: disposition.as_deref(),
        session_id: Some(sid),
        library_updates,
        cache_control: Some("no-store"),
        content_security_policy: Some(SANDBOXED_ASSET_CSP),
        ..reply.ok_opts()
    };
    if preview && quire_core::images::check_image_preview(&safe_mime, bytes).is_err() {
        write_response(stream, "204 No Content", &[], opts)?;
    } else if method == "HEAD" {
        write_head_response(stream, "200 OK", bytes.len() as u64, opts)?;
    } else {
        write_response(stream, "200 OK", bytes, opts)?;
    }
    Ok(reply.ok_action())
}

fn handle_bookshelf_file(
    stream: &mut TcpStream,
    method: &str,
    query: &str,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    reply: ReplyContext<'_>,
    cover: bool,
) -> Result<ConnAction, String> {
    let Some((sid, _srv)) = require_session(stream, req_session_id, state, reply.cors_origin)?
    else {
        return Ok(ConnAction::Close);
    };
    let Some(project_id) = query_param(query, "id").filter(|s| !s.trim().is_empty()) else {
        write_json_error_for_method(
            stream,
            method,
            "400 Bad Request",
            ErrorCode::InvalidInput.as_str(),
            "missing required 'id' query parameter",
            Some(sid),
            reply.cors_origin,
        )?;
        return Ok(ConnAction::Close);
    };
    let checkpoint = query_param(query, "checkpoint").filter(|s| !s.trim().is_empty());
    let book_key = query_param(query, "book_key");
    let shelf = state.host.bookshelf();

    enum ShelfPayload {
        Bytes(Vec<u8>),
        Stream(fs::File, u64),
    }

    let payload = if cover {
        shelf
            .cover(&project_id, book_key.as_deref())
            .map(|opt| opt.map(ShelfPayload::Bytes))
    } else {
        shelf
            .open_archive(&project_id, checkpoint.as_deref(), book_key.as_deref())
            .map(|opt| opt.map(|(file, len)| ShelfPayload::Stream(file, len)))
    };
    let payload = match payload {
        Ok(Some(p)) => p,
        Ok(None) if cover => {
            write_response(
                stream,
                "204 No Content",
                &[],
                ResponseOptions {
                    session_id: Some(sid),
                    cache_control: Some("no-store"),
                    ..reply.ok_opts()
                },
            )?;
            return Ok(reply.ok_action());
        }
        Ok(None) => {
            write_json_error_for_method(
                stream,
                method,
                "404 Not Found",
                ErrorCode::AssetNotFound.as_str(),
                &format!("bookshelf project '{project_id}' not found"),
                Some(sid),
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
        Err(err @ HostOpError::BookshelfChanged) => {
            write_json_error_for_method(
                stream,
                method,
                "409 Conflict",
                "bookshelf_changed",
                err.message(),
                Some(sid),
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
        Err(HostOpError::InvalidInput(msg)) => {
            write_json_error_for_method(
                stream,
                method,
                "400 Bad Request",
                ErrorCode::InvalidInput.as_str(),
                &msg,
                Some(sid),
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
        Err(err) => {
            write_json_error_for_method(
                stream,
                method,
                "500 Internal Server Error",
                "io_error",
                err.message(),
                Some(sid),
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
    };
    let filename = format!("{project_id}.quire");
    let disp = format_content_disposition("attachment", &filename);
    let opts = ResponseOptions {
        content_type: Some(if cover {
            "image/png"
        } else {
            "application/octet-stream"
        }),
        content_disposition: (!cover).then_some(disp.as_str()),
        session_id: Some(sid),
        cache_control: Some("no-store"),
        content_security_policy: Some(SANDBOXED_ASSET_CSP),
        ..reply.ok_opts()
    };
    match payload {
        ShelfPayload::Bytes(bytes) => {
            if method == "HEAD" {
                write_head_response(stream, "200 OK", bytes.len() as u64, opts)?;
            } else {
                write_response(stream, "200 OK", &bytes, opts)?;
            }
        }
        ShelfPayload::Stream(mut file, len) => {
            if method == "HEAD" {
                write_head_response(stream, "200 OK", len, opts)?;
            } else {
                write_stream_response(stream, "200 OK", &mut file, len, opts)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(reply.ok_action())
}

fn handle_initial_letters(
    stream: &mut TcpStream,
    body: &[u8],
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    let names: Vec<String> = match serde_json::from_slice(body) {
        Ok(names) => names,
        Err(err) => {
            write_json_error(
                stream,
                "400 Bad Request",
                ErrorCode::InvalidInput.as_str(),
                &err.to_string(),
                None,
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
    };
    let letters = quire_core::library_rules::initial_asset_letters(&names);
    write_json_opts(stream, "200 OK", &json!(letters), reply.ok_opts())?;
    Ok(reply.ok_action())
}

fn handle_ornament_name(
    stream: &mut TcpStream,
    body: &[u8],
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct OrnamentNameRequest {
        filename: String,
        typed: String,
        existing: Vec<String>,
    }
    let req: OrnamentNameRequest = match serde_json::from_slice(body) {
        Ok(req) => req,
        Err(err) => {
            write_json_error(
                stream,
                "400 Bad Request",
                ErrorCode::InvalidInput.as_str(),
                &err.to_string(),
                None,
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
    };
    let id = ornament_upload_id(&req.filename, &req.typed, &req.existing).ok();
    write_json_opts(stream, "200 OK", &json!({ "id": id }), reply.ok_opts())?;
    Ok(reply.ok_action())
}

fn handle_font_name(
    stream: &mut TcpStream,
    body: &[u8],
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct FontNameRequest {
        filename: String,
        #[serde(default)]
        header_base64: Option<String>,
    }
    let req: FontNameRequest = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => {
            write_json_error(
                stream,
                "400 Bad Request",
                ErrorCode::InvalidInput.as_str(),
                &e.to_string(),
                None,
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
    };
    let header_bytes = match req.header_base64.as_deref() {
        Some(raw) => match BASE64_STANDARD.decode(raw) {
            Ok(b) => b,
            Err(e) => {
                write_json_error(
                    stream,
                    "400 Bad Request",
                    ErrorCode::InvalidInput.as_str(),
                    &format!("invalid header_base64: {e}"),
                    None,
                    reply.cors_origin,
                )?;
                return Ok(ConnAction::Close);
            }
        },
        None => match req
            .filename
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref()
        {
            Some("otf") => b"OTTO".to_vec(),
            Some("ttc") => b"ttcf".to_vec(),
            _ => b"\x00\x01\x00\x00".to_vec(),
        },
    };
    let zip = is_font_zip_upload(&req.filename, &header_bytes);
    match font_upload_name(&req.filename, &header_bytes) {
        Ok(stored_name) => {
            write_json_opts(
                stream,
                "200 OK",
                &json!({ "stored_name": stored_name, "key": normalized_asset_key(&stored_name), "zip": zip }),
                reply.ok_opts(),
            )?;
            Ok(reply.ok_action())
        }
        Err(err) => {
            let mut payload = json!({
                "stored_name": null,
                "zip": zip,
                "error": err.message,
                "code": err.code.as_str(),
            });
            if let Some(adm) = err.font_admission_code
                && let Some(obj) = payload.as_object_mut()
            {
                obj.insert("font_admission_code".into(), json!(adm));
            }
            write_json_opts(stream, "200 OK", &payload, reply.ok_opts())?;
            Ok(reply.ok_action())
        }
    }
}

fn handle_impose_preview(
    stream: &mut TcpStream,
    body: &[u8],
    req_session_id: Option<&str>,
    state: &HttpAppState,
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    let value = match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(v) => v,
        Err(e) => {
            write_session_error(
                stream,
                &SessionError::InvalidInput(e.to_string()),
                None,
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
    };
    let req = match parse_validated_json::<PreviewImpositionArgs>(&value) {
        Ok(v) => v,
        Err(structured) => {
            write_structured_error_value(stream, json!(structured), None, reply.cors_origin)?;
            return Ok(ConnAction::Close);
        }
    };
    let result = if req.source_volume_id.is_some() {
        let Some((sid, srv, _slot_guard)) =
            require_session_slot(stream, req_session_id, state, reply.cors_origin)?
        else {
            return Ok(ConnAction::Close);
        };
        let Some(result) = with_session(stream, state, sid, &srv, reply.cors_origin, |server| {
            server
                .session
                .execute(CoreCommand::PreviewImposition(Box::new(req)))
                .map(|out| match out {
                    CoreOutput::ImpositionPreview(preview) => *preview,
                    _ => unreachable!(),
                })
        })?
        else {
            return Ok(ConnAction::Close);
        };
        result
    } else {
        execute_preview_imposition(&req)
    };
    let result = match result {
        Ok(v) => v,
        Err(err) => {
            write_session_error(stream, &err, None, reply.cors_origin)?;
            return Ok(ConnAction::Close);
        }
    };
    match serde_json::to_value(&result) {
        Ok(value) => {
            write_json_opts(stream, "200 OK", &value, reply.ok_opts())?;
            Ok(reply.ok_action())
        }
        Err(e) => {
            write_json_error(
                stream,
                "500 Internal Server Error",
                "internal",
                &format!("failed to serialize imposition preview: {e}"),
                None,
                reply.cors_origin,
            )?;
            Ok(ConnAction::Close)
        }
    }
}

/// Runs one session command whose arguments are the whole JSON body, answering with its
/// output. Studio-only commands use this route without adding agent tools.
fn handle_session_command<A>(
    stream: &mut TcpStream,
    body: &[u8],
    req_session_id: Option<&str>,
    state: &HttpAppState,
    reply: ReplyContext<'_>,
    command: impl FnOnce(A) -> CoreCommand,
) -> Result<ConnAction, String>
where
    A: serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
{
    let value = match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(v) => v,
        Err(e) => {
            write_session_error(
                stream,
                &SessionError::InvalidInput(e.to_string()),
                None,
                reply.cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
    };
    let args = match parse_validated_json::<A>(&value) {
        Ok(v) => v,
        Err(structured) => {
            write_structured_error_value(stream, json!(structured), None, reply.cors_origin)?;
            return Ok(ConnAction::Close);
        }
    };
    let Some((sid, srv, _slot_guard)) =
        require_session_slot(stream, req_session_id, state, reply.cors_origin)?
    else {
        return Ok(ConnAction::Close);
    };
    let Some((result, library_updates)) =
        with_session(stream, state, sid, &srv, reply.cors_origin, |server| {
            // A font removed or added in another tab must not reach this edit unseen.
            server.sync_library();
            let result = server
                .session
                .execute(command(args))
                .map(|out| serde_json::to_value(&out));
            (result, server.library_updates)
        })?
    else {
        return Ok(ConnAction::Close);
    };
    match result {
        Ok(Ok(value)) => {
            write_json_opts(
                stream,
                "200 OK",
                &value,
                ResponseOptions {
                    session_id: Some(sid),
                    library_updates,
                    ..reply.ok_opts()
                },
            )?;
            Ok(reply.ok_action())
        }
        Ok(Err(e)) => {
            write_json_error(
                stream,
                "500 Internal Server Error",
                "internal",
                &format!("failed to serialize the result: {e}"),
                None,
                reply.cors_origin,
            )?;
            Ok(ConnAction::Close)
        }
        Err(err) => {
            write_session_error(stream, &err, None, reply.cors_origin)?;
            Ok(ConnAction::Close)
        }
    }
}

fn handle_close(
    stream: &mut TcpStream,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    let Some((sid, srv, _slot_guard)) =
        require_session_slot(stream, req_session_id, state, reply.cors_origin)?
    else {
        return Ok(ConnAction::Close);
    };
    let Some(result) = with_session(stream, state, sid, &srv, reply.cors_origin, |server| {
        server.close_project()
    })?
    else {
        return Ok(ConnAction::Close);
    };
    match result {
        Ok(()) => {
            state.files.revoke_session(sid);
            write_json_opts(
                stream,
                "200 OK",
                &json!({ "closed": true }),
                ResponseOptions {
                    session_id: Some(sid),
                    ..reply.ok_opts()
                },
            )?;
            Ok(reply.ok_action())
        }
        Err(err) => {
            write_session_error(stream, &err, Some(sid), reply.cors_origin)?;
            Ok(ConnAction::Close)
        }
    }
}

fn handle_shutdown(
    stream: &mut TcpStream,
    state: &HttpAppState,
    cors_origin: Option<&str>,
) -> Result<ConnAction, String> {
    state.shutdown.store(true, Ordering::SeqCst);
    write_json(
        stream,
        "200 OK",
        &json!({ "shutting_down": true }),
        None,
        cors_origin,
    )?;
    Ok(ConnAction::Close)
}

struct UploadParams<'a> {
    len: usize,
    filename: &'a str,
    req_session_id: Option<&'a str>,
    base_url: &'a str,
    reply: ReplyContext<'a>,
}

fn handle_upload(
    stream: &mut TcpStream,
    reader: &mut BufReader<TcpStream>,
    params: UploadParams<'_>,
    state: &HttpAppState,
) -> Result<ConnAction, String> {
    let cors_origin = params.reply.cors_origin;
    // Session validation runs before streaming any upload bytes so invalid/expired sessions
    // cannot pin a thread or touch disk.
    let Some((sid, _srv)) = require_session(stream, params.req_session_id, state, cors_origin)?
    else {
        return Ok(ConnAction::Close);
    };
    if params.len == 0 {
        write_json(
            stream,
            "400 Bad Request",
            &json!({
                "error": "empty upload body",
                "code": ErrorCode::InvalidInput.as_str(),
                "reason": ErrorReason::EmptyFile,
            }),
            Some(sid),
            cors_origin,
        )?;
        return Ok(ConnAction::Close);
    }
    let body_budget = &state.body_budget;
    let extra_secs = (params.len / BODY_READ_MIN_BYTES_PER_SEC) as u64;
    let body_deadline = Instant::now() + BODY_READ_BASE_DEADLINE + Duration::from_secs(extra_secs);
    match state.files.put_from_writer(
        sid,
        params.filename,
        "application/octet-stream",
        params.len,
        |file| stream_bounded_body(reader, params.len, body_deadline, body_budget, file),
    ) {
        Ok((token, stored)) => {
            // Re-verify the session is still live after streaming; an empty first-import session
            // could have been evicted while the bytes were in flight, so never leave an orphaned file.
            if state.get_session(sid).is_none() {
                state.files.remove_token(&token);
                write_json(
                    stream,
                    "404 Not Found",
                    &json!({
                        "error": "unknown or expired Mcp-Session-Id; call initialize again",
                        "code": "session_expired"
                    }),
                    None,
                    cors_origin,
                )?;
                return Ok(ConnAction::Close);
            }
            let keep_alive = params.reply.keep_alive && !state.shutdown.load(Ordering::Relaxed);
            write_json_opts(
                stream,
                "200 OK",
                &json!({
                    "upload_id": token,
                    "filename": stored.filename,
                    "bytes": stored.size,
                    "download_url": format!("{}/api/files/{token}", params.base_url)
                }),
                ResponseOptions {
                    session_id: Some(sid),
                    cors_origin,
                    keep_alive,
                    ..Default::default()
                },
            )?;
            Ok(ConnAction::from_keep_alive(keep_alive))
        }
        Err(StreamStoreError::Source(err)) => {
            write_read_body_error(stream, err, Some(sid), cors_origin)?;
            Ok(ConnAction::Close)
        }
        Err(StreamStoreError::Host(HostOpError::InvalidInput(msg))) => {
            write_json(
                stream,
                "400 Bad Request",
                &json!({ "error": msg, "code": ErrorCode::InvalidInput.as_str() }),
                Some(sid),
                cors_origin,
            )?;
            Ok(ConnAction::Close)
        }
        Err(StreamStoreError::Host(HostOpError::FontAdmission {
            message,
            admission_code,
        })) => {
            write_json(
                stream,
                "400 Bad Request",
                &json!({
                    "error": message,
                    "code": ErrorCode::InvalidInput.as_str(),
                    "font_admission_code": admission_code,
                }),
                Some(sid),
                cors_origin,
            )?;
            Ok(ConnAction::Close)
        }
        Err(StreamStoreError::Host(HostOpError::Session(se))) => {
            write_structured_error(stream, *se, Some(sid), cors_origin)?;
            Ok(ConnAction::Close)
        }
        Err(StreamStoreError::Host(HostOpError::Busy(msg))) => {
            write_json(
                stream,
                "503 Service Unavailable",
                &json!({ "error": msg, "code": "server_busy" }),
                Some(sid),
                cors_origin,
            )?;
            Ok(ConnAction::Close)
        }
        Err(StreamStoreError::Host(err)) => {
            write_json(
                stream,
                "500 Internal Server Error",
                &json!({ "error": err.message(), "code": "io_error" }),
                Some(sid),
                cors_origin,
            )?;
            Ok(ConnAction::Close)
        }
    }
}

fn handle_download_file(
    stream: &mut TcpStream,
    method: &str,
    token: &str,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    let Some((sid, _srv)) = require_session(stream, req_session_id, state, reply.cors_origin)?
    else {
        return Ok(ConnAction::Close);
    };
    let Some(entry) = state.files.get_for_session(token, sid) else {
        write_json_error_for_method(
            stream,
            method,
            "404 Not Found",
            ErrorCode::AssetNotFound.as_str(),
            "File not found",
            Some(sid),
            reply.cors_origin,
        )?;
        return Ok(ConnAction::Close);
    };
    let kind = if entry.content_type.starts_with("image/svg") {
        "inline"
    } else {
        "attachment"
    };
    let disp = format_content_disposition(kind, &entry.filename);
    let opts = ResponseOptions {
        content_type: Some(&entry.content_type),
        content_disposition: Some(&disp),
        session_id: Some(sid),
        cache_control: Some("no-store"),
        content_security_policy: Some(SANDBOXED_ASSET_CSP),
        ..reply.ok_opts()
    };
    if method == "HEAD" {
        match fs::metadata(&entry.path) {
            Ok(meta) => {
                write_head_response(stream, "200 OK", meta.len(), opts)?;
                Ok(reply.ok_action())
            }
            Err(_) => {
                write_json_error_for_method(
                    stream,
                    method,
                    "404 Not Found",
                    ErrorCode::AssetNotFound.as_str(),
                    "File expired or removed",
                    Some(sid),
                    reply.cors_origin,
                )?;
                Ok(ConnAction::Close)
            }
        }
    } else {
        let opened = fs::File::open(&entry.path).and_then(|file| {
            let len = file.metadata()?.len();
            Ok((file, len))
        });
        match opened {
            Ok((mut file, len)) => {
                write_stream_response(stream, "200 OK", &mut file, len, opts)
                    .map_err(|e| e.to_string())?;
                state.files.mark_fetched(token, sid);
                Ok(reply.ok_action())
            }
            Err(_) => {
                write_json_error_for_method(
                    stream,
                    method,
                    "404 Not Found",
                    ErrorCode::AssetNotFound.as_str(),
                    "File expired or removed",
                    Some(sid),
                    reply.cors_origin,
                )?;
                Ok(ConnAction::Close)
            }
        }
    }
}

fn handle_mcp_post(
    stream: &mut TcpStream,
    req_session_id: Option<&str>,
    base_url: String,
    skip_file_output: bool,
    state: &HttpAppState,
    body: BoundedBody,
    reply_ctx: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    let cors_origin = reply_ctx.cors_origin;
    // Parse the JSON-RPC body exactly once and drop the raw byte buffer immediately before
    // tool dispatch so large payloads do not double RSS.
    let parsed_res = serde_json::from_slice::<serde_json::Value>(&body);
    drop(body);
    if matches!(parsed_res, Ok(serde_json::Value::Array(_))) {
        let payload = json_rpc_error(
            serde_json::Value::Null,
            -32600,
            ErrorCode::InvalidInput.as_str(),
            "invalid request: expected a single JSON-RPC object (batch arrays are not supported)",
        );
        write_json_opts(
            stream,
            "200 OK",
            &payload,
            ResponseOptions {
                session_id: req_session_id,
                ..reply_ctx.ok_opts()
            },
        )?;
        return Ok(reply_ctx.ok_action());
    }
    let is_init_request = parsed_res
        .as_ref()
        .ok()
        .map(|v| {
            v.get("method").and_then(|m| m.as_str()) == Some("initialize") && v.get("id").is_some()
        })
        .unwrap_or(false);
    let is_init_notification = parsed_res
        .as_ref()
        .ok()
        .map(|v| {
            v.get("method").and_then(|m| m.as_str()) == Some("initialize") && v.get("id").is_none()
        })
        .unwrap_or(false);
    if is_init_notification {
        write_response(
            stream,
            "202 Accepted",
            &[],
            ResponseOptions {
                session_id: req_session_id,
                ..reply_ctx.ok_opts()
            },
        )?;
        return Ok(reply_ctx.ok_action());
    }

    let (active_sid, srv, _slot_guard) = if is_init_request {
        if let Some(existing_sid) = req_session_id {
            match state.try_acquire_session(existing_sid) {
                SessionAcquire::Ok(existing_srv, guard) => {
                    (existing_sid.to_string(), existing_srv, Some(guard))
                }
                SessionAcquire::Busy => {
                    write_json_error(
                        stream,
                        "503 Service Unavailable",
                        "server_busy",
                        "session busy: too many concurrent requests for this session; retry shortly",
                        Some(existing_sid),
                        cors_origin,
                    )?;
                    return Ok(ConnAction::Close);
                }
                SessionAcquire::NotFound => match state.create_session() {
                    Ok((sid, srv)) => (sid, srv, None),
                    Err(CreateSessionError::AtCapacity) => {
                        write_json(
                            stream,
                            "503 Service Unavailable",
                            &json!({
                                "error": format!("maximum active MCP sessions with loaded projects reached ({MAX_SESSIONS}); close an unused session with DELETE /mcp or retry later"),
                                "code": "session_limit"
                            }),
                            None,
                            cors_origin,
                        )?;
                        return Ok(ConnAction::Close);
                    }
                    Err(CreateSessionError::Internal(msg)) => {
                        write_json_error(
                            stream,
                            "500 Internal Server Error",
                            "internal",
                            &msg,
                            None,
                            cors_origin,
                        )?;
                        return Ok(ConnAction::Close);
                    }
                },
            }
        } else {
            match state.create_session() {
                Ok((sid, srv)) => (sid, srv, None),
                Err(CreateSessionError::AtCapacity) => {
                    write_json(
                        stream,
                        "503 Service Unavailable",
                        &json!({
                            "error": format!("maximum active MCP sessions with loaded projects reached ({MAX_SESSIONS}); close an unused session with DELETE /mcp or retry later"),
                            "code": "session_limit"
                        }),
                        None,
                        cors_origin,
                    )?;
                    return Ok(ConnAction::Close);
                }
                Err(CreateSessionError::Internal(msg)) => {
                    write_json_error(
                        stream,
                        "500 Internal Server Error",
                        "internal",
                        &msg,
                        None,
                        cors_origin,
                    )?;
                    return Ok(ConnAction::Close);
                }
            }
        }
    } else {
        let Some(sid) = req_session_id else {
            write_json_error(
                stream,
                "400 Bad Request",
                ErrorCode::InvalidInput.as_str(),
                "missing Mcp-Session-Id header; call initialize first",
                None,
                cors_origin,
            )?;
            return Ok(ConnAction::Close);
        };
        match state.try_acquire_session(sid) {
            SessionAcquire::Ok(srv, guard) => (sid.to_string(), srv, Some(guard)),
            SessionAcquire::NotFound => {
                write_json_error(
                    stream,
                    "404 Not Found",
                    "session_expired",
                    "unknown or expired Mcp-Session-Id; call initialize to start a new session",
                    None,
                    cors_origin,
                )?;
                return Ok(ConnAction::Close);
            }
            SessionAcquire::Busy => {
                write_json_error(
                    stream,
                    "503 Service Unavailable",
                    "server_busy",
                    "session busy: too many concurrent requests for this session; retry shortly",
                    Some(sid),
                    cors_origin,
                )?;
                return Ok(ConnAction::Close);
            }
        }
    };

    let req_value = match parsed_res {
        Ok(v) => v,
        Err(e) => {
            let payload = json_rpc_error(
                serde_json::Value::Null,
                -32700,
                ErrorCode::InvalidInput.as_str(),
                &format!("parse error: {e}"),
            );
            write_json_opts(
                stream,
                "200 OK",
                &payload,
                ResponseOptions {
                    session_id: Some(&active_sid),
                    ..reply_ctx.ok_opts()
                },
            )?;
            return Ok(reply_ctx.ok_action());
        }
    };

    let req_id = req_value
        .get("id")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let http_ctx = HttpContext {
        base_url,
        session_id: active_sid.clone(),
        files: Arc::clone(&state.files),
        skip_file_output,
    };
    let (reply, library_updates) = match lock_session_isolated(state, &active_sid, &srv, |server| {
        let reply = server.handle_parsed_value(req_value, Some(&http_ctx));
        (reply, server.library_updates)
    }) {
        Ok(reply) => reply,
        Err(detail) => {
            let message = match detail.as_deref().filter(|s| !s.is_empty()) {
                Some(d) => format!("{SESSION_INVALIDATED_MSG}: {d}"),
                None => SESSION_INVALIDATED_MSG.to_string(),
            };
            let payload = json_rpc_error(req_id, -32603, "internal", &message);
            write_json(
                stream,
                "500 Internal Server Error",
                &payload,
                None,
                cors_origin,
            )?;
            return Ok(ConnAction::Close);
        }
    };
    // Re-verify the session is still registered after executing the tool; if `DELETE /mcp` (or TTL
    // eviction) closed it mid-call, revoke any files stored during the call so nothing leaks on
    // disk and return 404 `session_expired`.
    if state.get_session(&active_sid).is_none() {
        state.files.revoke_session(&active_sid);
        write_json_error(
            stream,
            "404 Not Found",
            "session_expired",
            "unknown or expired Mcp-Session-Id; call initialize to start a new session",
            None,
            cors_origin,
        )?;
        return Ok(ConnAction::Close);
    }
    let keep_alive = reply_ctx.keep_alive && !state.shutdown.load(Ordering::Relaxed);
    let opts = ResponseOptions {
        session_id: Some(&active_sid),
        library_updates,
        cors_origin,
        keep_alive,
        ..Default::default()
    };
    match reply {
        Some(resp) => write_json_opts(stream, "200 OK", &resp, opts)?,
        None => write_response(stream, "202 Accepted", &[], opts)?,
    }
    Ok(ConnAction::from_keep_alive(keep_alive))
}

fn handle_mcp_delete(
    stream: &mut TcpStream,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    let removed = state.delete_session(req_session_id);
    if state.verbose {
        eprintln!(
            "[quire session] DELETE /mcp sid={} closed={removed}",
            req_session_id.unwrap_or("<none>")
        );
    }
    write_json_opts(
        stream,
        "200 OK",
        &json!({ "closed": removed }),
        ResponseOptions {
            session_id: req_session_id,
            ..reply.ok_opts()
        },
    )?;
    Ok(reply.ok_action())
}

fn handle_embedded_ui(
    stream: &mut TcpStream,
    method: &str,
    path: &str,
    reply: ReplyContext<'_>,
) -> Result<ConnAction, String> {
    if let Some(asset) = embedded_ui::lookup(path) {
        write_embedded_asset(stream, method, asset, reply.cors_origin, reply.keep_alive)?;
        Ok(reply.ok_action())
    } else if !path.contains('.')
        && let Some(index) = embedded_ui::spa_index()
    {
        write_embedded_asset(stream, method, index, reply.cors_origin, reply.keep_alive)?;
        Ok(reply.ok_action())
    } else {
        write_plain(
            stream,
            "404 Not Found",
            if method == "HEAD" { &[] } else { b"Not Found" },
            reply.err_opts(),
        )?;
        Ok(ConnAction::Close)
    }
}
