use std::fs;
use std::io::BufReader;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::json;

use quire_core::command::{
    CoreCommand, CoreOutput, ExportTestPrintArgs, PreviewImpositionArgs, SetCompileLimitArgs,
    SetMemoryProfileArgs, ToggleNodeExcludedArgs, execute_preview_imposition,
};
use quire_core::error::{ErrorCode, SessionError};
use quire_core::model::{AssetId, QUIRE_VERSION};
use quire_core::typeset::MemoryProfile;

use crate::assets::ThemeCssError;
use crate::embedded_ui;
use crate::files::StreamStoreError;
use crate::host::HostOpError;
use crate::mcp::{HttpContext, McpServer, json_rpc_error, panic_payload_message};

use super::parser::{
    BODY_READ_BASE_DEADLINE, BODY_READ_MIN_BYTES_PER_SEC, BoundedBody, HEADER_READ_DEADLINE,
    HeadParseError, MAX_SESSIONLESS_MCP_BODY_BYTES, ReadBodyError, prefers_json_over_html,
    query_param, read_bounded_body, read_request_head, stream_bounded_body,
};
use super::responses::{
    ResponseOptions, format_content_disposition, write_embedded_asset, write_head_response,
    write_json, write_plain, write_response, write_session_error,
};
use super::security::{
    HostCheck, MAX_MCP_BODY_BYTES, SANDBOXED_ASSET_CSP, body_policy_for_route, is_allowed_origin,
    is_allowed_sec_fetch_site, is_safe_host_header, is_valid_session_id, validate_host_header,
};
use super::session_table::{CreateSessionError, HttpAppState, MAX_SESSIONS, SharedSession};

fn is_api_or_mcp_path(path: &str) -> bool {
    path == "/mcp" || path.starts_with("/api/")
}

/// Writes a structured JSON HTTP error response that always carries a stable `"code"` (`P5-10`).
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

pub(super) fn handle_connection(
    mut stream: TcpStream,
    state: &Arc<HttpAppState>,
) -> Result<(), String> {
    let header_deadline = Instant::now() + HEADER_READ_DEADLINE;
    let _ = stream.set_read_timeout(Some(HEADER_READ_DEADLINE));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);

    let head = match read_request_head(&mut reader, header_deadline) {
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
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "invalid Host header", "code": ErrorCode::InvalidInput.as_str() }),
                    None,
                    None,
                );
            }
            HostCheck::Forbidden => {
                return write_json(
                    &mut stream,
                    "403 Forbidden",
                    &json!({ "error": "Host header rejected (DNS rebinding protection)", "code": "forbidden" }),
                    None,
                    None,
                );
            }
        }
    } else if head.http_version.eq_ignore_ascii_case("HTTP/1.1") || requires_host_on_http10 {
        return write_json(
            &mut stream,
            "400 Bad Request",
            &json!({ "error": "missing Host header", "code": ErrorCode::InvalidInput.as_str() }),
            None,
            None,
        );
    }

    // Validate Mcp-Session-Id before echoing or looking up (reject CR/LF or non-token bytes).
    if let Some(sid) = head.session_id.as_deref()
        && !is_valid_session_id(sid)
    {
        return write_json_error(
            &mut stream,
            "400 Bad Request",
            ErrorCode::InvalidInput.as_str(),
            "invalid Mcp-Session-Id header",
            None,
            None,
        );
    }

    // Strictly validate Origin header so arbitrary websites visited in the user's browser can
    // never drive the local API cross-origin.
    let cors_origin = match head.origin.as_deref() {
        Some(orig) if !is_allowed_origin(orig, endpoints) => {
            return write_json_error(
                &mut stream,
                "403 Forbidden",
                "forbidden",
                "cross-origin request rejected",
                None,
                None,
            );
        }
        Some(orig) => Some(orig),
        None => None,
    };

    let method = head.method.as_str();
    let path = head.path.as_str();
    let query = head.query.as_str();

    // Reject Fetch Metadata cross-site / same-site loads on `/api/*` and `/mcp` routes even when
    // browsers omit the `Origin` header (e.g. `<link rel="stylesheet">` no-cors loads, `R2-26`).
    if is_api_or_mcp_path(path)
        && let Some(sfs) = head.sec_fetch_site.as_deref()
        && !is_allowed_sec_fetch_site(sfs)
    {
        return write_json_error(
            &mut stream,
            "403 Forbidden",
            "forbidden",
            "cross-site request rejected",
            None,
            None,
        );
    }

    if method == "OPTIONS" {
        return write_response(
            &mut stream,
            "204 No Content",
            &[],
            ResponseOptions {
                cors_origin,
                ..Default::default()
            },
        );
    }

    // Enforce route-specific body allowance BEFORE allocating or reading any request bytes.
    let body_policy = body_policy_for_route(method, path);
    if head.content_length.is_none()
        && (body_policy.require_content_length
            || (body_policy.max_bytes > 0 && !reader.buffer().is_empty()))
    {
        return write_plain(
            &mut stream,
            "411 Length Required",
            b"Content-Length header is required",
            ResponseOptions {
                cors_origin,
                ..Default::default()
            },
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
    let len = head.content_length.unwrap_or(0);
    let is_streaming_upload = (method, path) == ("POST", "/api/upload");
    let body_budget = &state.body_budget;
    let mut body = BoundedBody::empty();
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
                return write_json(
                    &mut stream,
                    "404 Not Found",
                    &json!({
                        "error": "unknown or expired Mcp-Session-Id; call initialize again",
                        "code": "session_expired"
                    }),
                    None,
                    cors_origin,
                );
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
            return write_json(
                &mut stream,
                "413 Payload Too Large",
                &json!({ "error": msg, "code": "payload_too_large" }),
                None,
                cors_origin,
            );
        }
        if !is_streaming_upload && len > 0 {
            let extra_secs = (len / BODY_READ_MIN_BYTES_PER_SEC) as u64;
            let body_deadline =
                Instant::now() + BODY_READ_BASE_DEADLINE + Duration::from_secs(extra_secs);
            match read_bounded_body(&mut reader, len, body_deadline, body_budget) {
                Ok(bytes) => body = bytes,
                Err(err) => return write_read_body_error(&mut stream, err, None, cors_origin),
            }
        }
    } else if len > 0
        && matches!(
            (method, path),
            ("GET" | "HEAD", _) | ("DELETE", "/mcp" | "/api/theme.css")
        )
    {
        return write_json(
            &mut stream,
            "413 Payload Too Large",
            &json!({ "error": "request body is not accepted on this endpoint", "code": "payload_too_large" }),
            None,
            cors_origin,
        );
    }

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
            &mut stream,
            method,
            head.accept.as_deref(),
            &request_mcp_url,
            cors_origin,
        ),
        ("GET", "/health") => write_json(
            &mut stream,
            "200 OK",
            &json!({ "status": "ok", "version": QUIRE_VERSION }),
            None,
            cors_origin,
        ),
        ("GET", "/api/info") => {
            handle_info(&mut stream, state, &base_url, &request_mcp_url, cors_origin)
        }
        ("GET" | "HEAD" | "POST" | "DELETE", "/api/theme.css") => {
            handle_theme_css(&mut stream, method, state, &body, cors_origin)
        }
        ("GET" | "HEAD", "/api/asset") => handle_asset(
            &mut stream,
            method,
            query,
            req_session_id,
            state,
            cors_origin,
        ),
        ("POST", "/api/memory-profile") => {
            handle_memory_profile(&mut stream, req_session_id, state, &body, cors_origin)
        }
        ("POST", "/api/compile-limit") => {
            handle_compile_limit(&mut stream, req_session_id, state, &body, cors_origin)
        }
        ("POST", "/api/structure/toggle-exclude") => {
            handle_toggle_exclude(&mut stream, req_session_id, state, &body, cors_origin)
        }
        ("POST", "/api/test-print") => {
            handle_test_print(&mut stream, req_session_id, state, &body, cors_origin)
        }
        ("POST", "/api/impose/preview") => handle_impose_preview(&mut stream, &body, cors_origin),
        ("POST", "/api/close") => handle_close(&mut stream, req_session_id, state, cors_origin),
        ("POST", "/api/shutdown") => handle_shutdown(&mut stream, state, cors_origin),
        ("POST", "/api/upload") => {
            let filename = query_param(query, "filename")
                .or(head.x_filename)
                .unwrap_or_else(|| "upload.epub".to_string());
            handle_upload(
                &mut stream,
                &mut reader,
                UploadParams {
                    len,
                    filename: &filename,
                    req_session_id,
                    base_url: &base_url,
                    cors_origin,
                },
                state,
            )
        }
        (_, "/api/upload") => write_plain(
            &mut stream,
            "405 Method Not Allowed",
            b"Use POST /api/upload?filename=book.epub",
            ResponseOptions {
                cors_origin,
                ..Default::default()
            },
        ),
        ("GET" | "HEAD", p) if p.starts_with("/api/files/") => {
            let token = &p["/api/files/".len()..];
            handle_download_file(
                &mut stream,
                method,
                token,
                req_session_id,
                state,
                cors_origin,
            )
        }
        ("POST", "/mcp") => handle_mcp_post(
            &mut stream,
            req_session_id,
            base_url,
            state,
            body,
            cors_origin,
        ),
        ("DELETE", "/mcp") => handle_mcp_delete(&mut stream, req_session_id, state, cors_origin),
        ("GET", "/mcp") => write_plain(
            &mut stream,
            "405 Method Not Allowed",
            b"Streamable HTTP MCP expects POST /mcp",
            ResponseOptions {
                cors_origin,
                ..Default::default()
            },
        ),
        ("GET" | "HEAD", p)
            if embedded_ui::has_ui()
                && !p.starts_with("/api/")
                && p != "/mcp"
                && p != "/health" =>
        {
            handle_embedded_ui(&mut stream, method, p, cors_origin)
        }
        _ => write_plain(
            &mut stream,
            "404 Not Found",
            b"Not Found",
            ResponseOptions {
                cors_origin,
                ..Default::default()
            },
        ),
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
    cors_origin: Option<&str>,
) -> Result<(), String> {
    if embedded_ui::has_ui()
        && !prefers_json_over_html(accept)
        && let Some(index) = embedded_ui::spa_index()
    {
        return write_embedded_asset(stream, method, index, cors_origin);
    }
    if method == "HEAD" {
        return write_head_response(
            stream,
            "200 OK",
            0,
            ResponseOptions {
                content_type: Some("application/json; charset=utf-8"),
                cors_origin,
                ..Default::default()
            },
        );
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
    write_json(stream, "200 OK", &payload, None, cors_origin)
}

fn handle_info(
    stream: &mut TcpStream,
    state: &HttpAppState,
    base_url: &str,
    request_mcp_url: &str,
    cors_origin: Option<&str>,
) -> Result<(), String> {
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
        "local_mcp_url": endpoints.local_mcp_url
    });
    write_json(stream, "200 OK", &payload, None, cors_origin)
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
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let theme_store = state.host.theme_css();
    match method {
        "GET" | "HEAD" => match theme_store.read() {
            Ok(opt_bytes) => {
                let css_bytes = opt_bytes.as_deref().unwrap_or(&[]);
                let opts = ResponseOptions {
                    content_type: Some("text/css; charset=utf-8"),
                    cache_control: Some("no-cache"),
                    cors_origin,
                    ..Default::default()
                };
                if method == "HEAD" {
                    write_head_response(stream, "200 OK", css_bytes.len(), opts)
                } else {
                    write_response(stream, "200 OK", css_bytes, opts)
                }
            }
            Err(err) => write_theme_css_error(stream, err, cors_origin),
        },
        "POST" => match theme_store.write(body) {
            Ok(()) => write_json(
                stream,
                "200 OK",
                &json!({
                    "custom_theme_css_present": true,
                    "custom_theme_css_path": theme_store.path().display().to_string(),
                    "bytes": body.len(),
                }),
                None,
                cors_origin,
            ),
            Err(err) => write_theme_css_error(stream, err, cors_origin),
        },
        "DELETE" => match theme_store.delete() {
            Ok(removed) => write_json(
                stream,
                "200 OK",
                &json!({
                    "removed": removed,
                    "custom_theme_css_present": false,
                }),
                None,
                cors_origin,
            ),
            Err(err) => write_theme_css_error(stream, err, cors_origin),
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
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let Some(sid) = req_session_id else {
        return write_json_error(
            stream,
            "400 Bad Request",
            ErrorCode::InvalidInput.as_str(),
            "missing Mcp-Session-Id header",
            None,
            cors_origin,
        );
    };
    let Some(asset_id) = query_param(query, "id") else {
        return write_json_error(
            stream,
            "400 Bad Request",
            ErrorCode::InvalidInput.as_str(),
            "missing required 'id' query parameter",
            Some(sid),
            cors_origin,
        );
    };
    let Some(srv) = state.get_session(sid) else {
        return write_json_error(
            stream,
            "404 Not Found",
            "session_expired",
            "unknown or expired Mcp-Session-Id",
            None,
            cors_origin,
        );
    };
    let category = query_param(query, "category");
    let Some(session_asset) = with_session(stream, state, sid, &srv, cors_origin, |server| {
        server.sync_library();
        server
            .session
            .get_asset(&AssetId(asset_id.clone()))
            .map(|(mime, bytes)| (mime.to_string(), bytes.to_vec()))
    })?
    else {
        return Ok(());
    };
    let asset_data = session_asset.or_else(|| {
        state
            .host
            .assets()
            .read_craft_asset(category.as_deref(), &asset_id)
    });
    let Some((mime, bytes)) = asset_data else {
        return write_plain(
            stream,
            "404 Not Found",
            if method == "HEAD" {
                &[]
            } else {
                b"Asset not found"
            },
            ResponseOptions {
                session_id: Some(sid),
                cors_origin,
                ..Default::default()
            },
        );
    };
    let safe_mime = quire_core::sanitize_mime_type(&mime, &bytes);
    let opts = ResponseOptions {
        content_type: Some(&safe_mime),
        session_id: Some(sid),
        cache_control: Some("no-store"),
        content_security_policy: Some(SANDBOXED_ASSET_CSP),
        cors_origin,
        ..Default::default()
    };
    if method == "HEAD" {
        write_head_response(stream, "200 OK", bytes.len(), opts)
    } else {
        write_response(stream, "200 OK", &bytes, opts)
    }
}

fn handle_memory_profile(
    stream: &mut TcpStream,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    body: &[u8],
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let Some((sid, srv)) = require_session(stream, req_session_id, state, cors_origin)? else {
        return Ok(());
    };
    let parsed = serde_json::from_slice::<serde_json::Value>(body).ok();
    let raw_profile = parsed
        .as_ref()
        .and_then(|v| v.get("profile"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let Some(profile) = MemoryProfile::from_str_opt(raw_profile) else {
        return write_session_error(
            stream,
            &SessionError::InvalidInput(
                "invalid profile; expected 'low_memory', 'balanced', or 'fast'".into(),
            ),
            Some(sid),
            cors_origin,
        );
    };
    let Some(result) = with_session(stream, state, sid, &srv, cors_origin, |server| {
        server
            .session
            .execute(CoreCommand::SetMemoryProfile(SetMemoryProfileArgs {
                profile,
            }))
    })?
    else {
        return Ok(());
    };
    match result {
        Ok(CoreOutput::MemoryProfileSet(report)) => {
            write_json(stream, "200 OK", &json!(report), Some(sid), cors_origin)
        }
        Ok(_) => unreachable!(),
        Err(err) => write_session_error(stream, &err, Some(sid), cors_origin),
    }
}

fn handle_compile_limit(
    stream: &mut TcpStream,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    body: &[u8],
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let Some((sid, srv)) = require_session(stream, req_session_id, state, cors_origin)? else {
        return Ok(());
    };
    let args: SetCompileLimitArgs = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => {
            return write_session_error(
                stream,
                &SessionError::InvalidInput(
                    "max_pages must be null or a non-negative integer".into(),
                ),
                Some(sid),
                cors_origin,
            );
        }
    };
    let Some(result) = with_session(stream, state, sid, &srv, cors_origin, |server| {
        server.session.execute(CoreCommand::SetCompileLimit(args))
    })?
    else {
        return Ok(());
    };
    match result {
        Ok(CoreOutput::CompileLimitSet(report)) => {
            write_json(stream, "200 OK", &json!(report), Some(sid), cors_origin)
        }
        Ok(_) => unreachable!(),
        Err(err) => write_session_error(stream, &err, Some(sid), cors_origin),
    }
}

fn handle_toggle_exclude(
    stream: &mut TcpStream,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    body: &[u8],
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let Some((sid, srv)) = require_session(stream, req_session_id, state, cors_origin)? else {
        return Ok(());
    };
    let args: ToggleNodeExcludedArgs = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => {
            return write_session_error(
                stream,
                &SessionError::InvalidInput("node_id must be a valid u32 integer".into()),
                Some(sid),
                cors_origin,
            );
        }
    };
    let Some(result) = with_session(stream, state, sid, &srv, cors_origin, |server| {
        server
            .session
            .execute(CoreCommand::ToggleNodeExcluded(args))
    })?
    else {
        return Ok(());
    };
    match result {
        Ok(CoreOutput::ToggleExcluded(report)) => {
            write_json(stream, "200 OK", &json!(report), Some(sid), cors_origin)
        }
        Ok(_) => unreachable!(),
        Err(err) => write_session_error(stream, &err, Some(sid), cors_origin),
    }
}

fn handle_test_print(
    stream: &mut TcpStream,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    body: &[u8],
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let Some((sid, srv)) = require_session(stream, req_session_id, state, cors_origin)? else {
        return Ok(());
    };
    let args: ExportTestPrintArgs = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => {
            return write_session_error(
                stream,
                &SessionError::InvalidInput(format!("invalid test print request: {e}")),
                Some(sid),
                cors_origin,
            );
        }
    };
    let Some(result) = with_session(stream, state, sid, &srv, cors_origin, |server| {
        server.sync_library();
        let _font_guard =
            state
                .host
                .assets()
                .begin_compile_guard(&server.session, Some(args.volume_id), &[]);
        server.session.execute(CoreCommand::ExportTestPrint(args))
    })?
    else {
        return Ok(());
    };
    match result {
        Ok(CoreOutput::TestPrintPdf { pdf_bytes }) => write_response(
            stream,
            "200 OK",
            &pdf_bytes,
            ResponseOptions {
                content_type: Some("application/pdf"),
                session_id: Some(sid),
                cache_control: Some("no-store"),
                cors_origin,
                ..Default::default()
            },
        ),
        Ok(_) => unreachable!(),
        Err(err) => write_session_error(stream, &err, Some(sid), cors_origin),
    }
}

fn deserialize_json_with_path<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, String> {
    let mut de = serde_json::Deserializer::from_slice(body);
    let parsed: T = serde_path_to_error::deserialize(&mut de).map_err(|err| {
        let path = err.path().to_string();
        let inner = err.into_inner();
        if path.is_empty() || path == "." {
            inner.to_string()
        } else {
            format!("field '{path}': {inner}")
        }
    })?;
    de.end().map_err(|e| e.to_string())?;
    Ok(parsed)
}

fn default_true() -> bool {
    true
}

#[derive(serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
struct StrictSewingMarksSpec {
    mode: quire_core::impose::SewingMarksMode,
    stations: usize,
    margin_mm: f64,
    tape_width_mm: f64,
    style: quire_core::impose::SewingMarkStyle,
}

impl Default for StrictSewingMarksSpec {
    fn default() -> Self {
        let d = quire_core::impose::SewingMarksSpec::default();
        Self {
            mode: d.mode,
            stations: d.stations,
            margin_mm: d.margin_mm,
            tape_width_mm: d.tape_width_mm,
            style: d.style,
        }
    }
}

impl From<StrictSewingMarksSpec> for quire_core::impose::SewingMarksSpec {
    fn from(s: StrictSewingMarksSpec) -> Self {
        Self {
            mode: s.mode,
            stations: s.stations,
            margin_mm: s.margin_mm,
            tape_width_mm: s.tape_width_mm,
            style: s.style,
        }
    }
}

/// Strict `deny_unknown_fields` wrapper for HTTP `/api/impose/preview` so typos such as
/// `creep_mmm: 5` return `400 invalid_input` instead of silently falling back to defaults,
/// while keeping `ImpositionSpec` lenient for forward-compatible `.quire` archives (`R2-27`).
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictImpositionSpec {
    sheet_width_mm: f64,
    sheet_height_mm: f64,
    #[serde(default)]
    format: quire_core::impose::ImpositionFormat,
    sheets_per_signature: usize,
    balance_signatures: bool,
    #[serde(default)]
    uniform_signatures: bool,
    #[serde(default)]
    custom_signatures: Option<Vec<usize>>,
    flip_edge: quire_core::impose::FlipEdge,
    #[serde(default)]
    duplex_mode: quire_core::impose::DuplexMode,
    #[serde(default = "default_true")]
    reverse_manual_backs: bool,
    creep_mm: f64,
    #[serde(default)]
    creep_mode: quire_core::impose::CreepMode,
    back_offset_x_mm: f64,
    back_offset_y_mm: f64,
    #[serde(default)]
    sheet_margin_mm: f64,
    #[serde(default)]
    scaling_mode: quire_core::impose::ScalingMode,
    #[serde(default)]
    page_positioning: quire_core::impose::PagePositioning,
    fold_marks: bool,
    trim_marks: bool,
    collation_marks: bool,
    #[serde(default)]
    spine_bounds_marks: bool,
    #[serde(default)]
    mark_tone: quire_core::impose::MarkTone,
    #[serde(default)]
    mark_line_style: quire_core::impose::MarkLineStyle,
    #[serde(default)]
    sewing_marks: StrictSewingMarksSpec,
    #[serde(default)]
    page_direction: quire_core::model::PageDirection,
    #[serde(default)]
    blank_placement: quire_core::impose::BlankPlacement,
    #[serde(default)]
    front_flyleaves: usize,
    #[serde(default)]
    back_flyleaves: usize,
    #[serde(default)]
    page_range: Option<String>,
    #[serde(default)]
    source_rotation: quire_core::impose::SourceRotation,
}

impl From<StrictImpositionSpec> for quire_core::impose::ImpositionSpec {
    fn from(s: StrictImpositionSpec) -> Self {
        Self {
            sheet_width_mm: s.sheet_width_mm,
            sheet_height_mm: s.sheet_height_mm,
            format: s.format,
            sheets_per_signature: s.sheets_per_signature,
            balance_signatures: s.balance_signatures,
            uniform_signatures: s.uniform_signatures,
            custom_signatures: s.custom_signatures,
            flip_edge: s.flip_edge,
            duplex_mode: s.duplex_mode,
            reverse_manual_backs: s.reverse_manual_backs,
            creep_mm: s.creep_mm,
            creep_mode: s.creep_mode,
            back_offset_x_mm: s.back_offset_x_mm,
            back_offset_y_mm: s.back_offset_y_mm,
            sheet_margin_mm: s.sheet_margin_mm,
            scaling_mode: s.scaling_mode,
            page_positioning: s.page_positioning,
            fold_marks: s.fold_marks,
            trim_marks: s.trim_marks,
            collation_marks: s.collation_marks,
            spine_bounds_marks: s.spine_bounds_marks,
            mark_tone: s.mark_tone,
            mark_line_style: s.mark_line_style,
            sewing_marks: s.sewing_marks.into(),
            page_direction: s.page_direction,
            blank_placement: s.blank_placement,
            front_flyleaves: s.front_flyleaves,
            back_flyleaves: s.back_flyleaves,
            page_range: s.page_range,
            source_rotation: s.source_rotation,
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictPreviewImpositionRequest {
    spec: StrictImpositionSpec,
    #[serde(default)]
    query: quire_core::impose::ImpositionPreviewQuery,
}

fn handle_impose_preview(
    stream: &mut TcpStream,
    body: &[u8],
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let strict: StrictPreviewImpositionRequest = match deserialize_json_with_path(body) {
        Ok(v) => v,
        Err(e) => {
            return write_session_error(
                stream,
                &SessionError::InvalidInput(format!("invalid imposition preview request: {e}")),
                None,
                cors_origin,
            );
        }
    };
    let req = PreviewImpositionArgs {
        spec: strict.spec.into(),
        query: strict.query,
    };
    let result = match execute_preview_imposition(&req) {
        Ok(v) => v,
        Err(err) => {
            return write_session_error(stream, &err, None, cors_origin);
        }
    };
    match serde_json::to_value(&result) {
        Ok(value) => write_json(stream, "200 OK", &value, None, cors_origin),
        Err(e) => write_json_error(
            stream,
            "500 Internal Server Error",
            "internal",
            &format!("failed to serialize imposition preview: {e}"),
            None,
            cors_origin,
        ),
    }
}

fn handle_close(
    stream: &mut TcpStream,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let Some((sid, srv)) = require_session(stream, req_session_id, state, cors_origin)? else {
        return Ok(());
    };
    let Some(result) = with_session(stream, state, sid, &srv, cors_origin, |server| {
        server.close_project()
    })?
    else {
        return Ok(());
    };
    match result {
        Ok(()) => {
            state.files.revoke_session(sid);
            write_json(
                stream,
                "200 OK",
                &json!({ "closed": true }),
                Some(sid),
                cors_origin,
            )
        }
        Err(err) => write_session_error(stream, &err, Some(sid), cors_origin),
    }
}

fn handle_shutdown(
    stream: &mut TcpStream,
    state: &HttpAppState,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    state.shutdown.store(true, Ordering::SeqCst);
    write_json(
        stream,
        "200 OK",
        &json!({ "shutting_down": true }),
        None,
        cors_origin,
    )
}

struct UploadParams<'a> {
    len: usize,
    filename: &'a str,
    req_session_id: Option<&'a str>,
    base_url: &'a str,
    cors_origin: Option<&'a str>,
}

fn handle_upload(
    stream: &mut TcpStream,
    reader: &mut BufReader<TcpStream>,
    params: UploadParams<'_>,
    state: &HttpAppState,
) -> Result<(), String> {
    // Session validation runs before streaming any upload bytes so invalid/expired sessions
    // cannot pin a thread or touch disk.
    let Some((sid, _srv)) =
        require_session(stream, params.req_session_id, state, params.cors_origin)?
    else {
        return Ok(());
    };
    if params.len == 0 {
        return write_json(
            stream,
            "400 Bad Request",
            &json!({ "error": "empty upload body", "code": ErrorCode::InvalidInput.as_str() }),
            Some(sid),
            params.cors_origin,
        );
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
                return write_json(
                    stream,
                    "404 Not Found",
                    &json!({
                        "error": "unknown or expired Mcp-Session-Id; call initialize again",
                        "code": "session_expired"
                    }),
                    None,
                    params.cors_origin,
                );
            }
            write_json(
                stream,
                "200 OK",
                &json!({
                    "upload_id": token,
                    "filename": stored.filename,
                    "bytes": stored.size,
                    "download_url": format!("{}/api/files/{token}", params.base_url)
                }),
                Some(sid),
                params.cors_origin,
            )
        }
        Err(StreamStoreError::Source(err)) => {
            write_read_body_error(stream, err, Some(sid), params.cors_origin)
        }
        Err(StreamStoreError::Host(HostOpError::InvalidInput(msg))) => write_json(
            stream,
            "400 Bad Request",
            &json!({ "error": msg, "code": ErrorCode::InvalidInput.as_str() }),
            Some(sid),
            params.cors_origin,
        ),
        Err(StreamStoreError::Host(HostOpError::ProjectArchiveFull(msg))) => write_json(
            stream,
            "400 Bad Request",
            &json!({ "error": msg, "code": ErrorCode::ProjectArchiveFull.as_str() }),
            Some(sid),
            params.cors_origin,
        ),
        Err(StreamStoreError::Busy(msg)) => write_json(
            stream,
            "503 Service Unavailable",
            &json!({ "error": msg, "code": "server_busy" }),
            Some(sid),
            params.cors_origin,
        ),
        Err(StreamStoreError::Host(HostOpError::Conflict(msg) | HostOpError::Io(msg))) => {
            write_json(
                stream,
                "500 Internal Server Error",
                &json!({ "error": msg, "code": "io_error" }),
                Some(sid),
                params.cors_origin,
            )
        }
    }
}

fn handle_download_file(
    stream: &mut TcpStream,
    method: &str,
    token: &str,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let Some((sid, _srv)) = require_session(stream, req_session_id, state, cors_origin)? else {
        return Ok(());
    };
    let Some(entry) = state.files.get_for_session(token, sid) else {
        return write_plain(
            stream,
            "404 Not Found",
            if method == "HEAD" {
                &[]
            } else {
                b"File not found"
            },
            ResponseOptions {
                session_id: Some(sid),
                cors_origin,
                ..Default::default()
            },
        );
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
        cors_origin,
    };
    if method == "HEAD" {
        match fs::metadata(&entry.path) {
            Ok(meta) => write_head_response(stream, "200 OK", meta.len() as usize, opts),
            Err(_) => write_plain(
                stream,
                "404 Not Found",
                &[],
                ResponseOptions {
                    session_id: Some(sid),
                    cors_origin,
                    ..Default::default()
                },
            ),
        }
    } else {
        match fs::read(&entry.path) {
            Ok(bytes) => write_response(stream, "200 OK", &bytes, opts),
            Err(_) => write_plain(
                stream,
                "404 Not Found",
                b"File expired or removed",
                ResponseOptions {
                    session_id: Some(sid),
                    cors_origin,
                    ..Default::default()
                },
            ),
        }
    }
}

fn handle_mcp_post(
    stream: &mut TcpStream,
    req_session_id: Option<&str>,
    base_url: String,
    state: &HttpAppState,
    body: BoundedBody,
    cors_origin: Option<&str>,
) -> Result<(), String> {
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
        return write_json(stream, "200 OK", &payload, req_session_id, cors_origin);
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
        return write_response(
            stream,
            "202 Accepted",
            &[],
            ResponseOptions {
                session_id: req_session_id,
                cors_origin,
                ..Default::default()
            },
        );
    }

    let (active_sid, srv) = if is_init_request {
        if let Some(existing_sid) = req_session_id
            && let Some(existing_srv) = state.get_session(existing_sid)
        {
            (existing_sid.to_string(), existing_srv)
        } else {
            match state.create_session() {
                Ok((sid, srv)) => (sid, srv),
                Err(CreateSessionError::AtCapacity) => {
                    return write_json(
                        stream,
                        "503 Service Unavailable",
                        &json!({
                            "error": format!("maximum active MCP sessions with loaded projects reached ({MAX_SESSIONS}); close an unused session with DELETE /mcp or retry later"),
                            "code": "server_busy"
                        }),
                        None,
                        cors_origin,
                    );
                }
                Err(CreateSessionError::Internal(msg)) => {
                    return write_json_error(
                        stream,
                        "500 Internal Server Error",
                        "internal",
                        &msg,
                        None,
                        cors_origin,
                    );
                }
            }
        }
    } else {
        let Some(sid) = req_session_id else {
            return write_json_error(
                stream,
                "400 Bad Request",
                ErrorCode::InvalidInput.as_str(),
                "missing Mcp-Session-Id header; call initialize first",
                None,
                cors_origin,
            );
        };
        let Some(srv) = state.get_session(sid) else {
            return write_json_error(
                stream,
                "404 Not Found",
                "session_expired",
                "unknown or expired Mcp-Session-Id; call initialize to start a new session",
                None,
                cors_origin,
            );
        };
        (sid.to_string(), srv)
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
            return write_json(stream, "200 OK", &payload, Some(&active_sid), cors_origin);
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
    };
    let reply = match lock_session_isolated(state, &active_sid, &srv, |server| {
        server.handle_parsed_value(req_value, Some(&http_ctx))
    }) {
        Ok(reply) => reply,
        Err(detail) => {
            let message = match detail.as_deref().filter(|s| !s.is_empty()) {
                Some(d) => format!("{SESSION_INVALIDATED_MSG}: {d}"),
                None => SESSION_INVALIDATED_MSG.to_string(),
            };
            let payload = json_rpc_error(req_id, -32603, "internal", &message);
            return write_json(
                stream,
                "500 Internal Server Error",
                &payload,
                None,
                cors_origin,
            );
        }
    };
    // Re-verify the session is still registered after executing the tool; if `DELETE /mcp` (or TTL
    // eviction) closed it mid-call, revoke any files stored during the call so nothing leaks on
    // disk and return 404 `session_expired` (`P5-19`).
    if state.get_session(&active_sid).is_none() {
        state.files.revoke_session(&active_sid);
        return write_json_error(
            stream,
            "404 Not Found",
            "session_expired",
            "unknown or expired Mcp-Session-Id; call initialize to start a new session",
            None,
            cors_origin,
        );
    }
    match reply {
        Some(resp) => write_json(stream, "200 OK", &resp, Some(&active_sid), cors_origin),
        None => write_response(
            stream,
            "202 Accepted",
            &[],
            ResponseOptions {
                session_id: Some(&active_sid),
                cors_origin,
                ..Default::default()
            },
        ),
    }
}

fn handle_mcp_delete(
    stream: &mut TcpStream,
    req_session_id: Option<&str>,
    state: &HttpAppState,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let removed = state.delete_session(req_session_id);
    if state.verbose {
        eprintln!(
            "[quire session] DELETE /mcp sid={} closed={removed}",
            req_session_id.unwrap_or("<none>")
        );
    }
    write_json(
        stream,
        "200 OK",
        &json!({ "closed": removed }),
        req_session_id,
        cors_origin,
    )
}

fn handle_embedded_ui(
    stream: &mut TcpStream,
    method: &str,
    path: &str,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    if let Some(asset) = embedded_ui::lookup(path) {
        write_embedded_asset(stream, method, asset, cors_origin)
    } else if !path.contains('.')
        && let Some(index) = embedded_ui::spa_index()
    {
        write_embedded_asset(stream, method, index, cors_origin)
    } else {
        write_plain(
            stream,
            "404 Not Found",
            if method == "HEAD" { &[] } else { b"Not Found" },
            ResponseOptions {
                cors_origin,
                ..Default::default()
            },
        )
    }
}
