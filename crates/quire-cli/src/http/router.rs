use std::fs;
use std::io::BufReader;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::Serialize;
use serde_json::json;

use quire_core::command::{
    AcceptWordsArgs, CoreCommand, CoreOutput, EditTextCommand, ListWordOccurrencesArgs,
    OrganizeLiteraryCommand, PreviewImpositionArgs, ReplaceTextArgs, SmartTypographyArgs,
    SplitAtArgs, execute_preview_imposition,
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

use super::ServerEndpoints;
use super::parser::{
    BODY_READ_BASE_DEADLINE, BODY_READ_MIN_BYTES_PER_SEC, BoundedBody, HEADER_READ_DEADLINE,
    HeadParseError, KEEP_ALIVE_IDLE_TIMEOUT, MAX_SESSIONLESS_MCP_BODY_BYTES, ParsedRequestHead,
    ReadBodyError, prefers_json_over_html, query_param, read_bounded_body, read_request_head,
    read_request_head_with_idle_wait, stream_bounded_body,
};
use super::responses::{
    HandlerError, JSON_CONTENT_TYPE, Rejection, ResponseOptions, format_content_disposition,
    write_body, write_embedded_asset, write_head_response, write_json, write_response,
    write_stream_response,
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

/// What the connection does after a handler answered, or why the handler did not answer.
type Answer = Result<ConnAction, HandlerError>;

/// One admitted request and the connection its answer goes to.
struct Exchange<'a> {
    stream: &'a mut TcpStream,
    state: &'a HttpAppState,
    method: &'a str,
    query: &'a str,
    session_id: Option<&'a str>,
    base_url: &'a str,
    cors_origin: Option<&'a str>,
    keep_alive: bool,
}

impl<'a> Exchange<'a> {
    fn opts(&self) -> ResponseOptions<'a> {
        ResponseOptions {
            cors_origin: self.cors_origin,
            keep_alive: self.keep_alive,
            ..Default::default()
        }
    }

    fn json(&mut self, payload: &serde_json::Value, opts: ResponseOptions<'_>) -> Answer {
        write_json(self.stream, payload, opts)?;
        Ok(after(opts))
    }

    /// Answers with `bytes`, or with their headers alone on `HEAD`.
    fn bytes(&mut self, bytes: &[u8], opts: ResponseOptions<'_>) -> Answer {
        write_body(self.stream, self.method, bytes, opts)?;
        Ok(after(opts))
    }

    /// Streams `len` bytes from `file`, or sends headers alone on `HEAD`.
    fn stream(&mut self, file: &mut fs::File, len: u64, opts: ResponseOptions<'_>) -> Answer {
        if self.method == "HEAD" {
            write_head_response(self.stream, "200 OK", len, opts)?;
        } else {
            write_stream_response(self.stream, "200 OK", file, len, opts)
                .map_err(|e| e.to_string())?;
        }
        Ok(after(opts))
    }

    /// Answers with a status that carries no body.
    fn empty(&mut self, status: &str, opts: ResponseOptions<'_>) -> Answer {
        write_response(self.stream, status, &[], opts)?;
        Ok(after(opts))
    }

    fn query_param(&self, name: &str) -> Option<String> {
        query_param(self.query, name)
    }

    fn require_session_id(&self) -> Result<&'a str, Rejection> {
        self.session_id
            .ok_or_else(|| Rejection::invalid_input("missing Mcp-Session-Id header"))
    }

    fn require_session(&self) -> Result<&'a str, Rejection> {
        let sid = self.require_session_id()?;
        match self.state.get_session(sid) {
            Some(_) => Ok(sid),
            None => Err(session_expired("unknown or expired Mcp-Session-Id")),
        }
    }

    fn require_session_slot(
        &self,
    ) -> Result<(&'a str, SharedSession, SessionInflightGuard), Rejection> {
        let sid = self.require_session_id()?;
        let (srv, guard) = acquire_session(self.state, sid)?;
        Ok((sid, srv, guard))
    }
}

fn after(opts: ResponseOptions<'_>) -> ConnAction {
    if opts.keep_alive {
        ConnAction::KeepAlive
    } else {
        ConnAction::Close
    }
}

fn session_expired(message: &str) -> Rejection {
    Rejection::new("404 Not Found", "session_expired", message)
}

fn session_busy(sid: &str) -> Rejection {
    Rejection::new(
        "503 Service Unavailable",
        "server_busy",
        "session busy: too many concurrent requests for this session; retry shortly",
    )
    .in_session(sid)
}

fn internal_error(message: &str) -> Rejection {
    Rejection::new("500 Internal Server Error", "internal", message)
}

fn io_error(message: &str) -> Rejection {
    Rejection::new("500 Internal Server Error", "io_error", message)
}

fn asset_not_found(message: &str) -> Rejection {
    Rejection::new("404 Not Found", ErrorCode::AssetNotFound.as_str(), message)
}

fn acquire_session(
    state: &HttpAppState,
    sid: &str,
) -> Result<(SharedSession, SessionInflightGuard), Rejection> {
    match state.try_acquire_session(sid) {
        SessionAcquire::Ok(srv, guard) => Ok((srv, guard)),
        SessionAcquire::NotFound => Err(session_expired("unknown or expired Mcp-Session-Id")),
        SessionAcquire::Busy => Err(session_busy(sid)),
    }
}

fn is_api_or_mcp_path(path: &str) -> bool {
    path == "/mcp" || path.starts_with("/api/")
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
            Err(HeadParseError::Io(e)) => return Err(e),
            Err(HeadParseError::HeaderTooLarge(msg)) => {
                return Rejection::plain("431 Request Header Fields Too Large", msg)
                    .write(&mut stream, None);
            }
            Err(HeadParseError::Timeout) => {
                let _ = Rejection::plain(
                    "408 Request Timeout",
                    "Timed out waiting for HTTP request headers",
                )
                .write(&mut stream, None);
                return Ok(());
            }
            Err(HeadParseError::BadRequest(msg)) => {
                return Rejection::plain("400 Bad Request", msg).write(&mut stream, None);
            }
            Err(HeadParseError::LengthRequired) => {
                return Rejection::plain(
                    "411 Length Required",
                    "Chunked transfer encoding is not supported; send Content-Length",
                )
                .write(&mut stream, None);
            }
        };

        match handle_single_request(&mut stream, &mut reader, &head, reqs_served, state)? {
            ConnAction::KeepAlive => {}
            ConnAction::Close => break,
        }
    }

    Ok(())
}

fn handle_single_request(
    stream: &mut TcpStream,
    reader: &mut BufReader<TcpStream>,
    head: &ParsedRequestHead,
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

    // A request that fails these checks never learns the CORS header, so no page can read why.
    if let Err(rejection) = check_request_source(head, &state.endpoints) {
        rejection.write(stream, None)?;
        return Ok(ConnAction::Close);
    }
    match answer_request(stream, reader, head, reqs_served, state) {
        Ok(action) => Ok(action),
        Err(HandlerError::Rejected(rejection)) => {
            rejection.write(stream, head.origin.as_deref())?;
            Ok(ConnAction::Close)
        }
        Err(HandlerError::Socket(err)) => Err(err),
    }
}

/// Turns down requests that did not come from this server's own pages or a local tool.
fn check_request_source(
    head: &ParsedRequestHead,
    endpoints: &ServerEndpoints,
) -> Result<(), Rejection> {
    let forbidden = |message| Rejection::new("403 Forbidden", "forbidden", message);

    // Validate Host header to prevent DNS rebinding against loopback servers and malformed Host values.
    // RFC 9112 §3.2 requires Host on every HTTP/1.1 request; also require Host on HTTP/1.0 `/api/*`
    // and `/mcp` requests so HTTP/1.0 cannot bypass Host validation.
    let host_required =
        head.http_version.eq_ignore_ascii_case("HTTP/1.1") || is_api_or_mcp_path(&head.path);
    match head.host.as_deref() {
        Some(host) => match validate_host_header(host, endpoints) {
            HostCheck::Ok => {}
            HostCheck::Invalid => return Err(Rejection::invalid_input("invalid Host header")),
            HostCheck::Forbidden => {
                return Err(forbidden("Host header rejected (DNS rebinding protection)"));
            }
        },
        None if host_required => return Err(Rejection::invalid_input("missing Host header")),
        None => {}
    }

    // Validate Mcp-Session-Id before echoing or looking up (reject CR/LF or non-token bytes).
    if let Some(sid) = head.session_id.as_deref()
        && !is_valid_session_id(sid)
    {
        return Err(Rejection::invalid_input("invalid Mcp-Session-Id header"));
    }

    // Strictly validate Origin header so arbitrary websites visited in the user's browser can
    // never drive the local API cross-origin.
    if let Some(origin) = head.origin.as_deref()
        && !is_allowed_origin(origin, endpoints)
    {
        return Err(forbidden("cross-origin request rejected"));
    }

    // Reject Fetch Metadata cross-site / same-site loads on `/api/*` and `/mcp` routes even when
    // browsers omit the `Origin` header (e.g. `<link rel="stylesheet">` no-cors loads).
    if is_api_or_mcp_path(&head.path)
        && let Some(sfs) = head.sec_fetch_site.as_deref()
        && !is_allowed_sec_fetch_site(sfs)
    {
        return Err(forbidden("cross-site request rejected"));
    }
    Ok(())
}

/// Reads the body that the route accepts, and says whether the connection is past it. Enforces
/// the route's allowance BEFORE allocating or reading any request bytes.
fn read_request_body(
    reader: &mut BufReader<TcpStream>,
    head: &ParsedRequestHead,
    state: &HttpAppState,
) -> Result<(BoundedBody, bool), HandlerError> {
    let (method, path) = (head.method.as_str(), head.path.as_str());
    let len = head.content_length.unwrap_or(0);
    let body_policy = body_policy_for_route(method, path);
    if head.content_length.is_none()
        && (body_policy.require_content_length
            || (body_policy.max_bytes > 0 && !reader.buffer().is_empty()))
    {
        return Err(
            Rejection::plain("411 Length Required", "Content-Length header is required").into(),
        );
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
    if max_body_bytes == 0 {
        if len > 0
            && matches!(
                (method, path),
                ("GET" | "HEAD", _) | ("DELETE", "/mcp" | "/api/theme.css" | "/api/dictionaries")
            )
        {
            return Err(Rejection::new(
                "413 Payload Too Large",
                "payload_too_large",
                "request body is not accepted on this endpoint",
            )
            .into());
        }
        return Ok((BoundedBody::empty(), len == 0));
    }
    if len > max_body_bytes {
        let fits_with_session = path == "/mcp" && !has_live_session && len <= MAX_MCP_BODY_BYTES;
        // An expired/unknown `Mcp-Session-Id` on a normal-sized MCP request (>64 KiB,
        // <=16 MiB) must still report `404 session_expired` so Studio clients auto-recover
        // with a fresh `initialize`, without reading a single byte of the body.
        if fits_with_session && head.session_id.is_some() {
            return Err(session_expired(
                "unknown or expired Mcp-Session-Id; call initialize again",
            )
            .into());
        }
        let msg = if fits_with_session {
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
        return Err(Rejection::json(
            "413 Payload Too Large",
            &json!({ "error": msg, "code": "payload_too_large", "limit": max_body_bytes }),
        )
        .into());
    }
    // An upload streams its body to disk itself.
    if len == 0 || (method, path) == ("POST", "/api/upload") {
        return Ok((BoundedBody::empty(), len == 0));
    }
    read_bounded_body(reader, len, body_deadline(len), &state.body_budget)
        .map(|body| (body, true))
        .map_err(|err| read_body_failure(err, None))
}

fn body_deadline(len: usize) -> Instant {
    let extra_secs = (len / BODY_READ_MIN_BYTES_PER_SEC) as u64;
    Instant::now() + BODY_READ_BASE_DEADLINE + Duration::from_secs(extra_secs)
}

fn read_body_failure(err: ReadBodyError, session_id: Option<&str>) -> HandlerError {
    let rejection = match err {
        ReadBodyError::Timeout => Rejection::new(
            "408 Request Timeout",
            "request_timeout",
            "timed out waiting for HTTP request body",
        ),
        ReadBodyError::Truncated => Rejection::invalid_input("incomplete HTTP request body"),
        ReadBodyError::MemoryBudgetExceeded => Rejection::new(
            "503 Service Unavailable",
            "server_busy",
            "server busy: concurrent request memory limit reached; retry shortly",
        ),
        ReadBodyError::SinkIo(msg) => io_error(&msg),
        ReadBodyError::Io(e) => return HandlerError::Socket(e),
    };
    match session_id {
        Some(sid) => rejection.in_session(sid),
        None => rejection,
    }
    .into()
}

fn answer_request(
    stream: &mut TcpStream,
    reader: &mut BufReader<TcpStream>,
    head: &ParsedRequestHead,
    reqs_served: usize,
    state: &Arc<HttpAppState>,
) -> Answer {
    let (method, path) = (head.method.as_str(), head.path.as_str());
    let len = head.content_length.unwrap_or(0);

    let client_wants_keep_alive = !head.connection_close
        && (head.http_version == "HTTP/1.1"
            || (head.http_version == "HTTP/1.0" && head.connection_keep_alive));
    let keep_alive_slot_ok = !state.shutdown.load(Ordering::Relaxed)
        && reqs_served + 1 < MAX_KEEP_ALIVE_REQUESTS
        && state.total_active_conns() < MAX_CONNS / 2;
    let keep_alive_eligible = client_wants_keep_alive && keep_alive_slot_ok;

    let base_url = head
        .host
        .as_deref()
        .filter(|h| is_safe_host_header(h))
        .map(|h| format!("http://{h}"))
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", state.endpoints.port));
    let mut ex = Exchange {
        stream,
        state,
        method,
        query: &head.query,
        session_id: head.session_id.as_deref(),
        base_url: &base_url,
        cors_origin: head.origin.as_deref(),
        keep_alive: keep_alive_eligible && len == 0,
    };
    if method == "OPTIONS" {
        return ex.empty("204 No Content", ex.opts());
    }

    let (body, body_consumed) = read_request_body(reader, head, state)?;
    ex.keep_alive = keep_alive_eligible && body_consumed;

    match (method, path) {
        ("GET" | "HEAD", "/") => handle_root(&mut ex, head.accept.as_deref()),
        ("GET", "/health") => ex.json(
            &json!({ "status": "ok", "version": QUIRE_VERSION }),
            ex.opts(),
        ),
        ("GET", "/api/info") => handle_info(&mut ex),
        ("GET" | "HEAD" | "POST" | "DELETE", "/api/theme.css") => handle_theme_css(&mut ex, &body),
        ("GET" | "HEAD", "/api/asset") => handle_asset(&mut ex),
        ("GET" | "HEAD", "/api/bookshelf/download") => handle_bookshelf_file(&mut ex, false),
        ("GET" | "HEAD", "/api/bookshelf/cover") => handle_bookshelf_file(&mut ex, true),
        ("POST", "/api/font-name") => handle_font_name(&mut ex, &body),
        ("POST", "/api/ornament-name") => handle_ornament_name(&mut ex, &body),
        ("POST", "/api/initial-letters") => {
            let names: Vec<String> = parse_body(&body)?;
            let letters = quire_core::library_rules::initial_asset_letters(&names);
            ex.json(&json!(letters), ex.opts())
        }
        ("POST", "/api/impose/preview") => handle_impose_preview(&mut ex, &body),
        ("POST", "/api/chapter-breaks") => {
            handle_session_command(&mut ex, &body, CoreCommand::FindChapterBreaks)
        }
        ("POST", "/api/set-nodes-excluded") => {
            handle_session_command(&mut ex, &body, CoreCommand::SetNodesExcluded)
        }
        ("POST", "/api/split-paragraph") => {
            handle_session_command(&mut ex, &body, CoreCommand::SplitParagraph)
        }
        ("POST", "/api/join-paragraph") => {
            handle_session_command(&mut ex, &body, CoreCommand::JoinParagraph)
        }
        ("POST", "/api/move-figure") => {
            handle_session_command(&mut ex, &body, CoreCommand::MoveFigure)
        }
        ("POST", "/api/split-at") => handle_session_command(&mut ex, &body, |args: SplitAtArgs| {
            CoreCommand::OrganizeLiterary(OrganizeLiteraryCommand::SplitAt(args))
        }),
        // The review of the Studio also pages inside a block and edits a part without its chapters.
        ("POST", "/api/replace-text") => {
            handle_session_command(&mut ex, &body, |args: ReplaceTextArgs| {
                CoreCommand::EditText(EditTextCommand::Replace(args))
            })
        }
        ("POST", "/api/smart-typography") => {
            handle_session_command(&mut ex, &body, |args: SmartTypographyArgs| {
                CoreCommand::EditText(EditTextCommand::SmartTypography(args))
            })
        }
        ("GET" | "POST" | "DELETE", "/api/dictionaries") => handle_dictionaries(&mut ex, &body),
        ("POST", "/api/review-words") => handle_review_words(&mut ex, &body),
        ("POST", "/api/word-occurrences") => handle_word_occurrences(&mut ex, &body),
        ("POST", "/api/accept-words") => handle_accept_words(&mut ex, &body, true),
        ("POST", "/api/remove-accepted-words") => handle_accept_words(&mut ex, &body, false),
        ("POST", "/api/list-accepted-words") => handle_list_accepted_words_post(&mut ex, &body),
        ("GET", "/api/accepted-words") => handle_list_accepted_words(&mut ex),
        // Earlier clients listed spellings with an empty JSON object.
        ("POST", "/api/accepted-words") if body.trim_ascii() == b"{}" => {
            handle_list_accepted_words(&mut ex)
        }
        ("POST", "/api/accepted-words") => handle_accept_words(&mut ex, &body, true),
        ("DELETE", "/api/accepted-words") => handle_accept_words(&mut ex, &body, false),
        ("POST", "/api/close") => handle_close(&mut ex),
        ("POST", "/api/shutdown") => {
            state.shutdown.store(true, Ordering::SeqCst);
            ex.keep_alive = false;
            ex.json(&json!({ "shutting_down": true }), ex.opts())
        }
        ("POST", "/api/upload") => {
            // The handler reads the body to its end, so the connection can be reused.
            ex.keep_alive = keep_alive_eligible;
            handle_upload(&mut ex, reader, len, head.x_filename.as_deref())
        }
        (_, "/api/upload") => Err(Rejection::plain(
            "405 Method Not Allowed",
            "Use POST /api/upload?filename=book.epub",
        )
        .into()),
        ("GET" | "HEAD", p) if p.starts_with("/api/files/") => {
            handle_download_file(&mut ex, &p["/api/files/".len()..])
        }
        ("POST", "/mcp") => handle_mcp_post(&mut ex, body, head.skip_file_output),
        ("DELETE", "/mcp") => handle_mcp_delete(&mut ex),
        ("GET", "/mcp") => Err(Rejection::plain(
            "405 Method Not Allowed",
            "Streamable HTTP MCP expects POST /mcp",
        )
        .into()),
        ("GET" | "HEAD", p)
            if embedded_ui::has_ui()
                && !p.starts_with("/api/")
                && p != "/mcp"
                && p != "/health" =>
        {
            handle_embedded_ui(&mut ex, p)
        }
        _ => Err(Rejection::plain("404 Not Found", "Not Found").into()),
    }
}

/// Reads the whole body as one JSON value of `T`.
fn parse_body<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, Rejection> {
    let value = quire_core::json_strict::parse_json_value_strict(body)
        .map_err(|e| Rejection::invalid_input(&e.to_string()))?;
    serde_json::from_value(value).map_err(|e| Rejection::invalid_input(&e.to_string()))
}

/// Reads the whole body as the arguments of a core command, checked against their MCP schema.
fn parse_command_args<A>(body: &[u8]) -> Result<A, Rejection>
where
    A: serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
{
    let value: serde_json::Value = quire_core::json_strict::parse_json_value_strict(body)
        .map_err(|e| Rejection::from(&SessionError::InvalidInput(e.to_string())))?;
    parse_validated_json(&value).map_err(|structured| Rejection::structured(&structured))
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
/// the client gets a 500 after the session is evicted and its tokens are revoked.
pub(super) fn with_session<T>(
    state: &HttpAppState,
    sid: &str,
    srv: &SharedSession,
    f: impl FnOnce(&mut McpServer) -> T,
) -> Result<T, Rejection> {
    lock_session_isolated(state, sid, srv, f).map_err(|_| internal_error(SESSION_INVALIDATED_MSG))
}

fn handle_root(ex: &mut Exchange<'_>, accept: Option<&str>) -> Answer {
    if embedded_ui::has_ui()
        && !prefers_json_over_html(accept)
        && let Some(index) = embedded_ui::spa_index()
    {
        return embedded_asset(ex, index);
    }
    if ex.method == "HEAD" {
        let opts = ResponseOptions {
            content_type: Some(JSON_CONTENT_TYPE),
            ..ex.opts()
        };
        return ex.bytes(&[], opts);
    }
    let mcp_url = format!("{}/mcp", ex.base_url);
    let payload = json!({
        "name": "quire",
        "version": QUIRE_VERSION,
        "status": "ok",
        "ui_embedded": embedded_ui::has_ui(),
        "mcp_url": mcp_url,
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
                    "url": mcp_url
                }
            }
        }
    });
    ex.json(&payload, ex.opts())
}

fn handle_info(ex: &mut Exchange<'_>) -> Answer {
    let endpoints = &ex.state.endpoints;
    let theme_store = ex.state.host.theme_css();
    let base_url = ex.base_url;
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
        "active_mcp_sessions": ex.state.session_count(),
        "mcp_url": format!("{base_url}/mcp"),
        "upload_url": format!("{base_url}/api/upload"),
        "local_mcp_url": endpoints.local_mcp_url,
        "import_bounds": quire_core::model::ContractBounds::current().import
    });
    ex.json(&payload, ex.opts())
}

impl From<ThemeCssError> for Rejection {
    fn from(err: ThemeCssError) -> Self {
        match err {
            ThemeCssError::TooLarge(e) => {
                Self::new("413 Payload Too Large", "payload_too_large", &e)
            }
            ThemeCssError::InvalidInput(e) => Self::invalid_input(&e),
            ThemeCssError::Io(e) => io_error(&e),
        }
    }
}

fn handle_theme_css(ex: &mut Exchange<'_>, body: &[u8]) -> Answer {
    let theme_store = ex.state.host.theme_css();
    let payload = match ex.method {
        "POST" => {
            theme_store.write(body).map_err(Rejection::from)?;
            json!({
                "custom_theme_css_present": true,
                "custom_theme_css_path": theme_store.path().display().to_string(),
                "bytes": body.len(),
            })
        }
        "DELETE" => json!({
            "removed": theme_store.delete().map_err(Rejection::from)?,
            "custom_theme_css_present": false,
        }),
        _ => {
            let css = theme_store.read().map_err(Rejection::from)?;
            let opts = ResponseOptions {
                content_type: Some("text/css; charset=utf-8"),
                cache_control: Some("no-cache"),
                ..ex.opts()
            };
            return ex.bytes(css.as_deref().unwrap_or(&[]), opts);
        }
    };
    ex.json(&payload, ex.opts())
}

fn handle_asset(ex: &mut Exchange<'_>) -> Answer {
    let sid = ex.require_session_id()?;
    let asset_id = ex.query_param("id").ok_or_else(|| {
        Rejection::invalid_input("missing required 'id' query parameter").in_session(sid)
    })?;
    let (srv, _slot_guard) = acquire_session(ex.state, sid)?;
    let category = ex.query_param("category");
    let preview = ex.query_param("preview").as_deref() == Some("1");
    let download =
        !preview && category.is_none() && ex.query_param("download").as_deref() == Some("1");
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

    let (session_asset, export_name, library_updates) =
        with_session(ex.state, sid, &srv, |server| {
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
        })?;
    let asset_data = session_asset.or_else(|| {
        ex.state
            .host
            .assets()
            .read_craft_asset(category.as_deref(), &asset_id)
            .map(|(mime, bytes)| (mime, AssetBytes::Owned(bytes)))
    });
    let opts = ResponseOptions {
        session_id: Some(sid),
        library_updates,
        cache_control: Some("no-store"),
        ..ex.opts()
    };
    let Some((mime, bytes_handle)) = asset_data else {
        // A thumbnail can outlive its row during a removal or project switch.
        // Explicit downloads still report the missing asset.
        if preview {
            return ex.empty("204 No Content", opts);
        }
        return Err(asset_not_found("Asset not found")
            .in_session(sid)
            .for_method(ex.method)
            .into());
    };
    let bytes = bytes_handle.as_slice();
    let safe_mime = quire_core::sanitize_mime_type(&mime, bytes);
    let disposition = export_name.map(|name| format_content_disposition("attachment", &name));
    let opts = ResponseOptions {
        content_type: Some(&safe_mime),
        content_disposition: disposition.as_deref(),
        content_security_policy: Some(SANDBOXED_ASSET_CSP),
        ..opts
    };
    if preview && quire_core::images::check_image_preview(&safe_mime, bytes).is_err() {
        return ex.empty("204 No Content", opts);
    }
    ex.bytes(bytes, opts)
}

fn handle_bookshelf_file(ex: &mut Exchange<'_>, cover: bool) -> Answer {
    let sid = ex.require_session()?;
    let method = ex.method;
    let reject = |rejection: Rejection| rejection.in_session(sid).for_method(method);
    let project_id = ex
        .query_param("id")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            reject(Rejection::invalid_input(
                "missing required 'id' query parameter",
            ))
        })?;
    let checkpoint = ex
        .query_param("checkpoint")
        .filter(|s| !s.trim().is_empty());
    let book_key = ex.query_param("book_key");
    let shelf = ex.state.host.bookshelf();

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
    }
    .map_err(|err| {
        reject(match err {
            HostOpError::BookshelfChanged => {
                Rejection::new("409 Conflict", "bookshelf_changed", err.message())
            }
            HostOpError::InvalidInput(msg) => Rejection::invalid_input(&msg),
            _ => io_error(err.message()),
        })
    })?;
    let opts = ResponseOptions {
        session_id: Some(sid),
        cache_control: Some("no-store"),
        ..ex.opts()
    };
    let Some(payload) = payload else {
        if cover {
            return ex.empty("204 No Content", opts);
        }
        let message = format!("bookshelf project '{project_id}' not found");
        return Err(reject(asset_not_found(&message)).into());
    };
    let disposition = format_content_disposition("attachment", &format!("{project_id}.quire"));
    let opts = ResponseOptions {
        content_type: Some(if cover {
            "image/png"
        } else {
            "application/octet-stream"
        }),
        content_disposition: (!cover).then_some(disposition.as_str()),
        content_security_policy: Some(SANDBOXED_ASSET_CSP),
        ..opts
    };
    match payload {
        ShelfPayload::Bytes(bytes) => ex.bytes(&bytes, opts),
        ShelfPayload::Stream(mut file, len) => ex.stream(&mut file, len, opts),
    }
}

fn handle_ornament_name(ex: &mut Exchange<'_>, body: &[u8]) -> Answer {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct OrnamentNameRequest {
        filename: String,
        typed: String,
        existing: Vec<String>,
    }
    let req: OrnamentNameRequest = parse_body(body)?;
    let id = ornament_upload_id(&req.filename, &req.typed, &req.existing).ok();
    ex.json(&json!({ "id": id }), ex.opts())
}

fn handle_font_name(ex: &mut Exchange<'_>, body: &[u8]) -> Answer {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct FontNameRequest {
        filename: String,
        #[serde(default)]
        header_base64: Option<String>,
    }
    let req: FontNameRequest = parse_body(body)?;
    let header_bytes = match req.header_base64.as_deref() {
        Some(raw) => BASE64_STANDARD
            .decode(raw)
            .map_err(|e| Rejection::invalid_input(&format!("invalid header_base64: {e}")))?,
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
    let payload = match font_upload_name(&req.filename, &header_bytes) {
        Ok(stored_name) => json!({
            "stored_name": stored_name,
            "key": normalized_asset_key(&stored_name),
            "zip": zip,
        }),
        Err(err) => {
            let mut payload = json!({
                "stored_name": null,
                "zip": zip,
                "error": err.message,
                "code": err.code.as_str(),
            });
            if let Some(adm) = err.font_admission_code {
                payload["font_admission_code"] = json!(adm);
            }
            payload
        }
    };
    ex.json(&payload, ex.opts())
}

fn handle_impose_preview(ex: &mut Exchange<'_>, body: &[u8]) -> Answer {
    let req: PreviewImpositionArgs = parse_command_args(body)?;
    let preview = if req.source_volume_id.is_some() {
        let (sid, srv, _slot_guard) = ex.require_session_slot()?;
        with_session(ex.state, sid, &srv, |server| {
            server
                .session
                .execute(CoreCommand::PreviewImposition(Box::new(req)))
                .map(|out| match out {
                    CoreOutput::ImpositionPreview(preview) => *preview,
                    _ => unreachable!(),
                })
        })?
    } else {
        execute_preview_imposition(&req)
    }
    .map_err(|err| Rejection::from(&err))?;
    ex.json(&to_payload("imposition preview", &preview)?, ex.opts())
}

fn to_payload(what: &str, value: &impl Serialize) -> Result<serde_json::Value, Rejection> {
    serde_json::to_value(value)
        .map_err(|e| internal_error(&format!("failed to serialize {what}: {e}")))
}

/// Runs one session command whose arguments are the whole JSON body, answering with its
/// output. Studio-only commands use this route without adding agent tools.
fn handle_session_command<A>(
    ex: &mut Exchange<'_>,
    body: &[u8],
    command: impl FnOnce(A) -> CoreCommand,
) -> Answer
where
    A: serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
{
    let args = parse_command_args(body)?;
    let (sid, srv, _slot_guard) = ex.require_session_slot()?;
    let (result, library_updates) = with_session(ex.state, sid, &srv, |server| {
        // A font removed or added in another tab must not reach this edit unseen.
        server.sync_library();
        let result = server
            .execute(command(args))
            .map(|out| to_payload("the result", &out));
        (result, server.library_updates)
    })?;
    let payload = result.map_err(|err| Rejection::from(&err))??;
    let opts = ResponseOptions {
        session_id: Some(sid),
        library_updates,
        ..ex.opts()
    };
    ex.json(&payload, opts)
}

fn handle_dictionaries(ex: &mut Exchange<'_>, body: &[u8]) -> Answer {
    let store = ex.state.host.dictionaries();
    match ex.method {
        "GET" => {
            let list = store.list().map_err(|e| Rejection::from(&e))?;
            ex.json(&json!({ "dictionaries": list }), ex.opts())
        }
        "DELETE" => {
            let raw_id = ex
                .query_param("id")
                .ok_or_else(|| Rejection::invalid_input("missing required 'id' query parameter"))?;
            let id = quire_core::spell::validate_dictionary_id(&raw_id)
                .map_err(|e| Rejection::from(&e))?;
            let removed = store.remove(&id).map_err(|e| Rejection::from(&e))?;
            if removed
                && let Some(sid) = ex.session_id
                && let Ok((srv, _guard)) = acquire_session(ex.state, sid)
            {
                let _ = with_session(ex.state, sid, &srv, |server| {
                    if server
                        .session
                        .active_dictionary_info()
                        .is_some_and(|d| d.id == id)
                    {
                        server.session.clear_active_dictionary();
                    }
                });
            }
            ex.json(&json!({ "removed": removed, "id": id }), ex.opts())
        }
        "POST" => {
            let is_zip = ex.query_param("format").as_deref() == Some("zip");
            if is_zip {
                let id_ov = ex.query_param("id");
                let name_ov = ex.query_param("name");
                let lang_ov = ex.query_param("language");
                let source = ex.query_param("source");
                let license_ov = ex.query_param("license");
                let stem = ex.query_param("stem");
                let (info, _loaded, available_stems) = store
                    .install_archive(
                        id_ov.as_deref(),
                        name_ov.as_deref(),
                        lang_ov.as_deref(),
                        source,
                        license_ov,
                        stem.as_deref(),
                        body,
                    )
                    .map_err(|e| Rejection::from(&e))?;
                ex.json(
                    &json!({ "dictionary": info, "available_stems": available_stems }),
                    ex.opts(),
                )
            } else {
                use base64::Engine as _;
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct DictPairUpload {
                    id: String,
                    name: String,
                    #[serde(default)]
                    language: Option<String>,
                    #[serde(default)]
                    source: Option<String>,
                    #[serde(default)]
                    license: Option<String>,
                    aff_b64: String,
                    dic_b64: String,
                }
                let req: DictPairUpload = parse_body(body)?;
                let aff_raw = base64::engine::general_purpose::STANDARD
                    .decode(req.aff_b64.trim())
                    .map_err(|e| Rejection::invalid_input(&format!("invalid aff_b64: {e}")))?;
                let dic_raw = base64::engine::general_purpose::STANDARD
                    .decode(req.dic_b64.trim())
                    .map_err(|e| Rejection::invalid_input(&format!("invalid dic_b64: {e}")))?;
                let (info, _loaded) = store
                    .install_pair(
                        &req.id,
                        &req.name,
                        req.language.as_deref(),
                        req.source,
                        req.license,
                        &aff_raw,
                        &dic_raw,
                    )
                    .map_err(|e| Rejection::from(&e))?;
                ex.json(&json!({ "dictionary": info }), ex.opts())
            }
        }
        _ => Err(Rejection::plain("405 Method Not Allowed", "Method Not Allowed").into()),
    }
}

fn ensure_session_dictionary(
    store: &crate::assets::DictionaryStore,
    session: &mut quire_core::session::QuireSession,
    dictionary_id: Option<&str>,
) -> Result<(), quire_core::error::SessionError> {
    match dictionary_id.map(str::trim).filter(|s| !s.is_empty()) {
        None => {
            session.clear_active_dictionary();
            Ok(())
        }
        Some(id) => {
            let disk_meta = store.read_meta(id)?;
            if let (Some(active), Some(meta)) =
                (session.active_dictionary_info(), disk_meta.as_ref())
                && active == meta
            {
                return Ok(());
            }
            let loaded = store.load(id)?;
            session.set_active_dictionary(loaded);
            Ok(())
        }
    }
}

fn handle_review_words(ex: &mut Exchange<'_>, body: &[u8]) -> Answer {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ReviewWordsHttpArgs {
        #[serde(default)]
        dictionary_id: Option<String>,
        #[serde(flatten)]
        options: quire_core::spell::WordReviewOptions,
    }
    let req: ReviewWordsHttpArgs = parse_body(body)?;
    let (sid, srv, _slot_guard) = ex.require_session_slot()?;
    let store = ex.state.host.dictionaries();
    let result = with_session(ex.state, sid, &srv, |server| {
        ensure_session_dictionary(store, &mut server.session, req.dictionary_id.as_deref())?;
        server
            .execute(CoreCommand::ReviewWords(req.options))
            .map(|out| to_payload("word review", &out))
    })?;
    let payload = result.map_err(|err| Rejection::from(&err))??;
    ex.json(
        &payload,
        ResponseOptions {
            session_id: Some(sid),
            ..ex.opts()
        },
    )
}

fn handle_word_occurrences(ex: &mut Exchange<'_>, body: &[u8]) -> Answer {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct WordOccurrencesHttpArgs {
        #[serde(default)]
        dictionary_id: Option<String>,
        #[serde(flatten)]
        args: ListWordOccurrencesArgs,
    }
    let req: WordOccurrencesHttpArgs = parse_body(body)?;
    let (sid, srv, _slot_guard) = ex.require_session_slot()?;
    let store = ex.state.host.dictionaries();
    let result = with_session(ex.state, sid, &srv, |server| {
        ensure_session_dictionary(store, &mut server.session, req.dictionary_id.as_deref())?;
        server
            .execute(CoreCommand::ListWordOccurrences(req.args))
            .map(|out| to_payload("word occurrences", &out))
    })?;
    let payload = result.map_err(|err| Rejection::from(&err))??;
    ex.json(
        &payload,
        ResponseOptions {
            session_id: Some(sid),
            ..ex.opts()
        },
    )
}

fn handle_accept_words(ex: &mut Exchange<'_>, body: &[u8], add: bool) -> Answer {
    let args: AcceptWordsArgs = parse_body(body)?;
    let (sid, srv, _slot_guard) = ex.require_session_slot()?;
    let cmd = if add {
        CoreCommand::AcceptWords(args)
    } else {
        CoreCommand::RemoveAcceptedWords(args)
    };
    let result = with_session(ex.state, sid, &srv, |server| {
        server
            .execute(cmd)
            .map(|out| to_payload("accepted words", &out))
    })?;
    let payload = result.map_err(|err| Rejection::from(&err))??;
    ex.json(
        &payload,
        ResponseOptions {
            session_id: Some(sid),
            ..ex.opts()
        },
    )
}

fn handle_list_accepted_words(ex: &mut Exchange<'_>) -> Answer {
    let filter = ex.query_param("filter");
    run_list_accepted_words(ex, quire_core::command::ListAcceptedWordsArgs { filter })
}

fn handle_list_accepted_words_post(ex: &mut Exchange<'_>, body: &[u8]) -> Answer {
    let args: quire_core::command::ListAcceptedWordsArgs = parse_body(body)?;
    run_list_accepted_words(ex, args)
}

fn run_list_accepted_words(
    ex: &mut Exchange<'_>,
    args: quire_core::command::ListAcceptedWordsArgs,
) -> Answer {
    let (sid, srv, _slot_guard) = ex.require_session_slot()?;
    let result = with_session(ex.state, sid, &srv, |server| {
        server
            .execute(CoreCommand::ListAcceptedWords(args))
            .map(|out| to_payload("accepted words", &out))
    })?;
    let payload = result.map_err(|err| Rejection::from(&err))??;
    ex.json(
        &payload,
        ResponseOptions {
            session_id: Some(sid),
            ..ex.opts()
        },
    )
}

fn handle_close(ex: &mut Exchange<'_>) -> Answer {
    let (sid, srv, _slot_guard) = ex.require_session_slot()?;
    with_session(ex.state, sid, &srv, McpServer::close_project)?
        .map_err(|err| Rejection::from(&err).in_session(sid))?;
    ex.state.files.revoke_session(sid);
    let opts = ResponseOptions {
        session_id: Some(sid),
        ..ex.opts()
    };
    ex.json(&json!({ "closed": true }), opts)
}

fn handle_upload(
    ex: &mut Exchange<'_>,
    reader: &mut BufReader<TcpStream>,
    len: usize,
    header_filename: Option<&str>,
) -> Answer {
    // Session validation runs before streaming any upload bytes so invalid/expired sessions
    // cannot pin a thread or touch disk.
    let sid = ex.require_session()?;
    let state = ex.state;
    let filename = ex
        .query_param("filename")
        .or(header_filename.map(str::to_string))
        .unwrap_or_else(|| "upload.epub".to_string());
    if len == 0 {
        return Err(Rejection::json(
            "400 Bad Request",
            &json!({
                "error": "empty upload body",
                "code": ErrorCode::InvalidInput.as_str(),
                "reason": ErrorReason::EmptyFile,
            }),
        )
        .in_session(sid)
        .into());
    }
    let deadline = body_deadline(len);
    let (token, stored) = state
        .files
        .put_from_writer(sid, &filename, "application/octet-stream", len, |file| {
            stream_bounded_body(reader, len, deadline, &state.body_budget, file)
        })
        .map_err(|err| match err {
            StreamStoreError::Source(err) => read_body_failure(err, Some(sid)),
            StreamStoreError::Host(err) => store_failure(err).in_session(sid).into(),
        })?;
    // Re-verify the session is still live after streaming; an empty first-import session
    // could have been evicted while the bytes were in flight, so never leave an orphaned file.
    if state.get_session(sid).is_none() {
        state.files.remove_token(&token);
        return Err(
            session_expired("unknown or expired Mcp-Session-Id; call initialize again").into(),
        );
    }
    let payload = json!({
        "upload_id": token,
        "filename": stored.filename,
        "bytes": stored.size,
        "download_url": format!("{}/api/files/{token}", ex.base_url)
    });
    let opts = ResponseOptions {
        session_id: Some(sid),
        keep_alive: ex.keep_alive && !state.shutdown.load(Ordering::Relaxed),
        ..ex.opts()
    };
    ex.json(&payload, opts)
}

fn store_failure(err: HostOpError) -> Rejection {
    match err {
        HostOpError::InvalidInput(msg) => Rejection::invalid_input(&msg),
        HostOpError::FontAdmission {
            message,
            admission_code,
        } => Rejection::json(
            "400 Bad Request",
            &json!({
                "error": message,
                "code": ErrorCode::InvalidInput.as_str(),
                "font_admission_code": admission_code,
            }),
        ),
        HostOpError::Session(se) => Rejection::structured(&se),
        HostOpError::Busy(msg) => Rejection::new("503 Service Unavailable", "server_busy", &msg),
        err => io_error(err.message()),
    }
}

fn handle_download_file(ex: &mut Exchange<'_>, token: &str) -> Answer {
    let sid = ex.require_session()?;
    let method = ex.method;
    let gone = |message: &str| asset_not_found(message).in_session(sid).for_method(method);
    let entry = ex
        .state
        .files
        .get_for_session(token, sid)
        .ok_or_else(|| gone("File not found"))?;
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
        ..ex.opts()
    };
    let expired = |_| gone("File expired or removed");
    if method == "HEAD" {
        let len = fs::metadata(&entry.path).map_err(expired)?.len();
        write_head_response(ex.stream, "200 OK", len, opts)?;
    } else {
        let mut file = fs::File::open(&entry.path).map_err(expired)?;
        let len = file.metadata().map_err(expired)?.len();
        write_stream_response(ex.stream, "200 OK", &mut file, len, opts)
            .map_err(|e| e.to_string())?;
        ex.state.files.mark_fetched(token, sid);
    }
    Ok(after(opts))
}

/// Starts a session for an `initialize` call that names none, or one that has expired.
fn start_session(state: &HttpAppState) -> Result<(String, SharedSession), Rejection> {
    state.create_session().map_err(|err| match err {
        CreateSessionError::AtCapacity => Rejection::new(
            "503 Service Unavailable",
            "session_limit",
            &format!(
                "maximum active MCP sessions with loaded projects reached ({MAX_SESSIONS}); close an unused session with DELETE /mcp or retry later"
            ),
        ),
        CreateSessionError::Internal(msg) => internal_error(&msg),
    })
}

fn handle_mcp_post(ex: &mut Exchange<'_>, body: BoundedBody, skip_file_output: bool) -> Answer {
    const EXPIRED_MSG: &str =
        "unknown or expired Mcp-Session-Id; call initialize to start a new session";
    let state = ex.state;
    // Parse the JSON-RPC body exactly once (rejecting duplicate keys identically to WASM direct
    // deserialization) and drop the raw byte buffer before tool dispatch.
    let parsed_res = quire_core::json_strict::parse_json_value_strict(&body);
    drop(body);
    let opts = ResponseOptions {
        session_id: ex.session_id,
        ..ex.opts()
    };
    if matches!(parsed_res, Ok(serde_json::Value::Array(_))) {
        let payload = json_rpc_error(
            serde_json::Value::Null,
            -32600,
            ErrorCode::InvalidInput.as_str(),
            "invalid request: expected a single JSON-RPC object (batch arrays are not supported)",
        );
        return ex.json(&payload, opts);
    }
    let initialize = parsed_res
        .as_ref()
        .ok()
        .filter(|v| v.get("method").and_then(|m| m.as_str()) == Some("initialize"));
    if initialize.is_some_and(|v| v.get("id").is_none()) {
        return ex.empty("202 Accepted", opts);
    }

    let (active_sid, srv, _slot_guard) = match ex.session_id {
        Some(sid) => match state.try_acquire_session(sid) {
            SessionAcquire::Ok(srv, guard) => (sid.to_string(), srv, Some(guard)),
            SessionAcquire::Busy => return Err(session_busy(sid).into()),
            SessionAcquire::NotFound if initialize.is_some() => {
                let (sid, srv) = start_session(state)?;
                (sid, srv, None)
            }
            SessionAcquire::NotFound => return Err(session_expired(EXPIRED_MSG).into()),
        },
        None if initialize.is_some() => {
            let (sid, srv) = start_session(state)?;
            (sid, srv, None)
        }
        None => {
            return Err(Rejection::invalid_input(
                "missing Mcp-Session-Id header; call initialize first",
            )
            .into());
        }
    };
    let opts = ResponseOptions {
        session_id: Some(&active_sid),
        ..ex.opts()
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
            return ex.json(&payload, opts);
        }
    };

    let req_id = req_value
        .get("id")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let http_ctx = HttpContext {
        base_url: ex.base_url.to_string(),
        session_id: active_sid.clone(),
        files: Arc::clone(&state.files),
        skip_file_output,
    };
    let (reply, library_updates) = lock_session_isolated(state, &active_sid, &srv, |server| {
        let reply = server.handle_parsed_value(req_value, Some(&http_ctx));
        (reply, server.library_updates)
    })
    .map_err(|detail| {
        let message = match detail.as_deref().filter(|s| !s.is_empty()) {
            Some(d) => format!("{SESSION_INVALIDATED_MSG}: {d}"),
            None => SESSION_INVALIDATED_MSG.to_string(),
        };
        Rejection::json(
            "500 Internal Server Error",
            &json_rpc_error(req_id, -32603, "internal", &message),
        )
    })?;
    // Re-verify the session is still registered after executing the tool; if `DELETE /mcp` (or TTL
    // eviction) closed it mid-call, revoke any files stored during the call so nothing leaks on
    // disk and return 404 `session_expired`.
    if state.get_session(&active_sid).is_none() {
        state.files.revoke_session(&active_sid);
        return Err(session_expired(EXPIRED_MSG).into());
    }
    let opts = ResponseOptions {
        library_updates,
        keep_alive: ex.keep_alive && !state.shutdown.load(Ordering::Relaxed),
        ..opts
    };
    match reply {
        Some(resp) => ex.json(&resp, opts),
        None => ex.empty("202 Accepted", opts),
    }
}

fn handle_mcp_delete(ex: &mut Exchange<'_>) -> Answer {
    let removed = ex.state.delete_session(ex.session_id);
    if ex.state.verbose {
        eprintln!(
            "[quire session] DELETE /mcp sid={} closed={removed}",
            ex.session_id.unwrap_or("<none>")
        );
    }
    let opts = ResponseOptions {
        session_id: ex.session_id,
        ..ex.opts()
    };
    ex.json(&json!({ "closed": removed }), opts)
}

fn handle_embedded_ui(ex: &mut Exchange<'_>, path: &str) -> Answer {
    let spa_route = || (!path.contains('.')).then(embedded_ui::spa_index).flatten();
    match embedded_ui::lookup(path).or_else(spa_route) {
        Some(asset) => embedded_asset(ex, asset),
        None => {
            let body = if ex.method == "HEAD" { "" } else { "Not Found" };
            Err(Rejection::plain("404 Not Found", body).into())
        }
    }
}

fn embedded_asset(ex: &mut Exchange<'_>, asset: &embedded_ui::EmbeddedAsset) -> Answer {
    let opts = ex.opts();
    write_embedded_asset(ex.stream, ex.method, asset, opts)?;
    Ok(after(opts))
}
