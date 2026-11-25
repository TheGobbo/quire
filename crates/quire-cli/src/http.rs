use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;

use quire_core::model::QUIRE_VERSION;

use crate::files::{FileStore, MAX_FILE_BYTES, generate_opaque_token};
use crate::mcp::{HttpContext, McpServer};

const MAX_CONCURRENT_CONNS: usize = 32;
const MAX_ACTIVE_SESSIONS: usize = 32;
/// Short TTL for empty sessions that never loaded a book (defeats bare-initialize slot exhaustion).
const EMPTY_SESSION_TTL: Duration = Duration::from_secs(2 * 60);
/// Generous TTL for sessions holding a loaded book project so a binder pausing work doesn't lose edits.
const PROJECT_SESSION_TTL: Duration = Duration::from_secs(8 * 60 * 60);
/// When all 32 slots hold loaded projects, evict the oldest session idle for at least 30 minutes
/// before returning 503 so abandoned sessions never lock out active users for 8 hours.
const IDLE_LOADED_EVICT_AFTER: Duration = Duration::from_secs(30 * 60);
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_HEADER_LINES: usize = 64;

#[derive(Clone)]
struct ServerEndpoints {
    bind_addr: String,
    port: u16,
    lan_enabled: bool,
    auth_token: Option<String>,
    local_mcp_url: String,
    lan_mcp_url: Option<String>,
}

struct SessionEntry {
    server: Arc<Mutex<McpServer>>,
    last_active: Instant,
}

enum CreateSessionError {
    AtCapacity,
    Internal(String),
}

struct SessionTable {
    map: HashMap<String, SessionEntry>,
}

struct HttpAppState {
    endpoints: ServerEndpoints,
    verbose: bool,
    sessions: Mutex<SessionTable>,
    session_counter: AtomicU64,
    active_conns: AtomicUsize,
    files: Arc<FileStore>,
}

impl HttpAppState {
    fn new(endpoints: ServerEndpoints, verbose: bool) -> Result<Self, String> {
        Ok(Self {
            endpoints,
            verbose,
            sessions: Mutex::new(SessionTable {
                map: HashMap::new(),
            }),
            session_counter: AtomicU64::new(1),
            active_conns: AtomicUsize::new(0),
            files: Arc::new(FileStore::new()?),
        })
    }

    fn create_session(&self) -> Result<(String, Arc<Mutex<McpServer>>), CreateSessionError> {
        self.create_session_at(Instant::now())
    }

    fn create_session_at(
        &self,
        now: Instant,
    ) -> Result<(String, Arc<Mutex<McpServer>>), CreateSessionError> {
        let mut table = self
            .sessions
            .lock()
            .map_err(|_| CreateSessionError::Internal("session table lock poisoned".to_string()))?;

        // 1. Reclaim expired sessions using two-tier TTL (short for empty sessions, long for loaded projects).
        let verbose = self.verbose;
        table.map.retain(|sid, entry| {
            let has_project = entry
                .server
                .lock()
                .map(|g| g.session.has_project())
                .unwrap_or(false);
            let ttl = if has_project {
                PROJECT_SESSION_TTL
            } else {
                EMPTY_SESSION_TTL
            };
            let keep = now.saturating_duration_since(entry.last_active) < ttl;
            if !keep && verbose {
                eprintln!("[quire session] expired sid={sid} has_project={has_project}");
            }
            keep
        });

        // 2. If still at capacity, evict the oldest EMPTY (no-project) session first so bare
        //    `initialize` floods can never lock out real users; if all slots hold loaded projects,
        //    evict the oldest loaded session idle for >= 30 minutes before returning 503.
        if table.map.len() >= MAX_ACTIVE_SESSIONS {
            let oldest_empty = table
                .map
                .iter()
                .filter(|(_, entry)| {
                    entry
                        .server
                        .lock()
                        .map(|g| !g.session.has_project())
                        .unwrap_or(true)
                })
                .min_by_key(|(_, entry)| entry.last_active)
                .map(|(k, _)| k.clone());
            if let Some(evict_id) = oldest_empty {
                if verbose {
                    eprintln!("[quire session] evicted empty sid={evict_id} (capacity)");
                }
                table.map.remove(&evict_id);
            } else {
                let oldest_idle_loaded = table
                    .map
                    .iter()
                    .filter(|(_, entry)| {
                        now.saturating_duration_since(entry.last_active) >= IDLE_LOADED_EVICT_AFTER
                    })
                    .min_by_key(|(_, entry)| entry.last_active)
                    .map(|(k, _)| k.clone());
                if let Some(evict_id) = oldest_idle_loaded {
                    if verbose {
                        eprintln!("[quire session] evicted idle loaded sid={evict_id} (capacity)");
                    }
                    table.map.remove(&evict_id);
                } else {
                    return Err(CreateSessionError::AtCapacity);
                }
            }
        }

        let seq = self.session_counter.fetch_add(1, Ordering::Relaxed);
        let sid = format!("quire-{}", generate_opaque_token(seq));
        let srv = Arc::new(Mutex::new(McpServer::new_with_verbose(self.verbose)));
        table.map.insert(
            sid.clone(),
            SessionEntry {
                server: Arc::clone(&srv),
                last_active: now,
            },
        );
        Ok((sid, srv))
    }

    fn get_session(&self, sid: &str) -> Option<Arc<Mutex<McpServer>>> {
        let mut table = self.sessions.lock().ok()?;
        let entry = table.map.get_mut(sid)?;
        entry.last_active = Instant::now();
        Some(Arc::clone(&entry.server))
    }

    fn delete_session(&self, sid: Option<&str>) -> bool {
        let Some(id) = sid else { return false };
        if let Ok(mut table) = self.sessions.lock() {
            return table.map.remove(id).is_some();
        }
        false
    }

    fn session_count(&self) -> usize {
        self.sessions.lock().map(|t| t.map.len()).unwrap_or(0)
    }
}

struct ConnGuard {
    state: Arc<HttpAppState>,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.state.active_conns.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Runs Quire's zero-bloat local HTTP + Streamable HTTP MCP server (`POST /mcp`,
/// `POST /api/upload`, `GET /api/files/<token>`), with strict per-client isolated MCP sessions,
/// bounded request/storage limits, and loopback Origin validation.
pub fn run_http_server(
    host: &str,
    port: u16,
    verbose: bool,
    auth_token: Option<String>,
) -> Result<(), String> {
    let addr = format!("{host}:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("bind {addr}: {e}"))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;
    let actual_port = local_addr.port();
    let lan_enabled = !local_addr.ip().is_loopback();

    let local_mcp_url = format!("http://127.0.0.1:{actual_port}/mcp");
    let lan_mcp_url = if lan_enabled {
        let lan_ip = if local_addr.ip().is_unspecified() {
            detect_lan_ipv4()
        } else {
            Some(local_addr.ip())
        };
        lan_ip.map(|ip| format!("http://{ip}:{actual_port}/mcp"))
    } else {
        None
    };

    let display_url = lan_mcp_url.as_deref().unwrap_or(&local_mcp_url);
    eprintln!("Quire v{QUIRE_VERSION} HTTP + MCP server listening on http://{local_addr}");
    eprintln!("  Local MCP:  {local_mcp_url}");
    if lan_enabled {
        if let Some(ref lan_url) = lan_mcp_url {
            eprintln!("  LAN MCP:    {lan_url}");
        }
        if auth_token.is_some() {
            eprintln!("  Auth:       Bearer token required (Authorization: Bearer <token>)");
        } else {
            eprintln!(
                "  Warning:    LAN access enabled without --token. Host filesystem paths are disabled over HTTP; pass --token <secret> (or QUIRE_TOKEN) to require auth."
            );
        }
    } else {
        if auth_token.is_some() {
            eprintln!("  Auth:       Bearer token required (Authorization: Bearer <token>)");
        }
        eprintln!(
            "  (Loopback only; pass --lan to allow connections from other devices on your LAN.)"
        );
    }
    eprintln!(
        "  Add to Claude Code: claude mcp add --scope user --transport http quire {display_url}"
    );
    eprintln!(
        "  Full client snippets: quire mcp-config{} --port {actual_port}",
        if lan_enabled { " --lan" } else { "" }
    );

    let endpoints = ServerEndpoints {
        bind_addr: local_addr.to_string(),
        port: actual_port,
        lan_enabled,
        auth_token,
        local_mcp_url,
        lan_mcp_url,
    };
    let state = Arc::new(HttpAppState::new(endpoints, verbose)?);
    if verbose {
        eprintln!("  Verbose:    enabled (mirroring session traces to stderr)");
    }

    let shutdown = Arc::new(AtomicBool::new(false));
    {
        let flag = Arc::clone(&shutdown);
        let _ = ctrlc::set_handler(move || {
            flag.store(true, Ordering::SeqCst);
        });
    }
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("set_nonblocking: {e}"))?;

    while !shutdown.load(Ordering::Relaxed) {
        let mut stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        let _ = stream.set_nonblocking(false);
        let prev = state.active_conns.fetch_add(1, Ordering::AcqRel);
        if prev >= MAX_CONCURRENT_CONNS {
            state.active_conns.fetch_sub(1, Ordering::AcqRel);
            let _ = write_response(
                &mut stream,
                "503 Service Unavailable",
                Some("text/plain; charset=utf-8"),
                b"Too many concurrent connections",
                None,
                None,
                None,
            );
            continue;
        }
        let st = Arc::clone(&state);
        std::thread::spawn(move || {
            let _guard = ConnGuard {
                state: Arc::clone(&st),
            };
            let _ = handle_connection(stream, &st);
        });
    }

    // Drain in-flight HTTP requests briefly and remove temporary files cleanly before exiting.
    let drain_deadline = Instant::now() + Duration::from_secs(2);
    while state.active_conns.load(Ordering::Acquire) > 0 && Instant::now() < drain_deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    state.files.cleanup();
    Ok(())
}

/// Queries the OS routing table via an unconnected UDP socket to find the primary LAN IPv4
/// without sending any network packets.
pub fn detect_lan_ipv4() -> Option<IpAddr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:80").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

fn handle_connection(mut stream: TcpStream, state: &Arc<HttpAppState>) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);

    let mut total_header_bytes = 0usize;
    let Some(request_line) = read_bounded_line(&mut reader, &mut total_header_bytes)? else {
        return Ok(());
    };
    if request_line.is_empty() {
        return Ok(());
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");
    let (path, query) = raw_target.split_once('?').unwrap_or((raw_target, ""));
    if state.verbose {
        eprintln!("[quire http] {method} {path}");
    }

    let mut content_length: Option<usize> = None;
    let mut host_header: Option<String> = None;
    let mut origin_header: Option<String> = None;
    let mut auth_header: Option<String> = None;
    let mut req_session_id: Option<String> = None;
    let mut x_filename: Option<String> = None;
    let mut header_count = 0usize;

    loop {
        let Some(line) = read_bounded_line(&mut reader, &mut total_header_bytes)? else {
            return write_response(
                &mut stream,
                "431 Request Header Fields Too Large",
                Some("text/plain; charset=utf-8"),
                b"Request headers exceed limit",
                None,
                None,
                None,
            );
        };
        if line.is_empty() || line == "\r\n" || line == "\n" {
            break;
        }
        header_count += 1;
        if header_count > MAX_HEADER_LINES {
            return write_response(
                &mut stream,
                "431 Request Header Fields Too Large",
                Some("text/plain; charset=utf-8"),
                b"Too many HTTP headers",
                None,
                None,
                None,
            );
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("content-length") {
                match val.parse::<usize>() {
                    Ok(n) => content_length = Some(n),
                    Err(_) => {
                        return write_response(
                            &mut stream,
                            "400 Bad Request",
                            Some("text/plain; charset=utf-8"),
                            b"Invalid Content-Length header",
                            None,
                            None,
                            None,
                        );
                    }
                }
            } else if key.eq_ignore_ascii_case("transfer-encoding") {
                return write_response(
                    &mut stream,
                    "411 Length Required",
                    Some("text/plain; charset=utf-8"),
                    b"Chunked transfer encoding is not supported; send Content-Length",
                    None,
                    None,
                    None,
                );
            } else if key.eq_ignore_ascii_case("host") && !val.is_empty() {
                host_header = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("origin") && !val.is_empty() {
                origin_header = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("authorization") && !val.is_empty() {
                auth_header = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("mcp-session-id") && !val.is_empty() {
                req_session_id = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("x-filename") && !val.is_empty() {
                x_filename = Some(val.to_string());
            }
        }
    }

    let endpoints = &state.endpoints;
    // Validate Origin header against loopback when not running in LAN mode (defeats cross-origin browser attacks).
    let cors_origin = match origin_header.as_deref() {
        Some(orig) if !endpoints.lan_enabled && !is_loopback_origin(orig) => {
            return write_json(
                &mut stream,
                "403 Forbidden",
                &json!({ "error": "cross-origin request rejected on loopback server" }),
                None,
                None,
            );
        }
        Some(orig) => Some(orig),
        None => None,
    };

    if method == "OPTIONS" {
        return write_response(
            &mut stream,
            "204 No Content",
            None,
            &[],
            None,
            None,
            cors_origin,
        );
    }

    // Optional Bearer token authentication (case-insensitive scheme per RFC 7235; always allows GET /health).
    if let Some(ref expected) = endpoints.auth_token
        && path != "/health"
    {
        let provided = auth_header.as_deref().and_then(|h| {
            let (scheme, tok) = h.split_once(' ')?;
            scheme.eq_ignore_ascii_case("bearer").then_some(tok.trim())
        });
        if provided != Some(expected.as_str()) {
            return write_json(
                &mut stream,
                "401 Unauthorized",
                &json!({ "error": "missing or invalid Authorization: Bearer token" }),
                None,
                cors_origin,
            );
        }
    }

    let len = content_length.unwrap_or(0);
    if len > MAX_FILE_BYTES {
        return write_json(
            &mut stream,
            "413 Payload Too Large",
            &json!({ "error": format!("request body exceeds {} byte limit", MAX_FILE_BYTES) }),
            None,
            cors_origin,
        );
    }

    let mut body = vec![0u8; len];
    if !body.is_empty() {
        reader.read_exact(&mut body).map_err(|e| e.to_string())?;
    }

    let base_url = host_header
        .as_deref()
        .filter(|h| is_safe_host_header(h))
        .map(|h| format!("http://{h}"))
        .or_else(|| {
            endpoints
                .lan_mcp_url
                .as_deref()
                .map(|u| u.trim_end_matches("/mcp").to_string())
        })
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", endpoints.port));
    let request_mcp_url = format!("{base_url}/mcp");

    match (method, path) {
        ("GET", "/") => {
            let payload = json!({
                "name": "quire",
                "version": QUIRE_VERSION,
                "status": "ok",
                "mcp_url": request_mcp_url,
                "endpoints": {
                    "mcp": "/mcp",
                    "upload": "/api/upload?filename=book.epub",
                    "files": "/api/files/<token>",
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
            write_json(&mut stream, "200 OK", &payload, None, cors_origin)
        }
        ("GET", "/health") => {
            let payload = json!({ "status": "ok", "version": QUIRE_VERSION });
            write_json(&mut stream, "200 OK", &payload, None, cors_origin)
        }
        ("GET", "/api/info") => {
            let payload = json!({
                "name": "quire",
                "mode": "local_native",
                "version": QUIRE_VERSION,
                "bind_addr": endpoints.bind_addr,
                "port": endpoints.port,
                "lan_enabled": endpoints.lan_enabled,
                "auth_required": endpoints.auth_token.is_some(),
                "active_mcp_sessions": state.session_count(),
                "mcp_url": request_mcp_url,
                "upload_url": format!("{base_url}/api/upload"),
                "local_mcp_url": endpoints.local_mcp_url,
                "lan_mcp_url": endpoints.lan_mcp_url
            });
            write_json(&mut stream, "200 OK", &payload, None, cors_origin)
        }
        ("POST", "/api/upload") => {
            if body.is_empty() {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "empty upload body" }),
                    None,
                    cors_origin,
                );
            }
            let filename = query_param(query, "filename")
                .or(x_filename)
                .unwrap_or_else(|| "upload.epub".to_string());
            match state
                .files
                .put(&filename, "application/octet-stream", &body)
            {
                Ok((token, stored)) => write_json(
                    &mut stream,
                    "200 OK",
                    &json!({
                        "upload_id": token,
                        "filename": stored.filename,
                        "bytes": stored.size,
                        "download_url": format!("{base_url}/api/files/{token}")
                    }),
                    None,
                    cors_origin,
                ),
                Err(e) => write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &json!({ "error": e }),
                    None,
                    cors_origin,
                ),
            }
        }
        (_, "/api/upload") if method != "POST" => write_response(
            &mut stream,
            "405 Method Not Allowed",
            Some("text/plain; charset=utf-8"),
            b"Use POST /api/upload?filename=book.epub",
            None,
            None,
            cors_origin,
        ),
        ("GET" | "HEAD", p) if p.starts_with("/api/files/") => {
            let token = &p["/api/files/".len()..];
            let Some(entry) = state.files.get(token) else {
                return write_response(
                    &mut stream,
                    "404 Not Found",
                    Some("text/plain; charset=utf-8"),
                    if method == "HEAD" {
                        &[]
                    } else {
                        b"File not found"
                    },
                    None,
                    None,
                    cors_origin,
                );
            };
            let kind = if entry.content_type.starts_with("image/svg") {
                "inline"
            } else {
                "attachment"
            };
            let disp = format!("{kind}; filename=\"{}\"", entry.filename);
            if method == "HEAD" {
                match fs::metadata(&entry.path) {
                    Ok(meta) => write_head_response(
                        &mut stream,
                        "200 OK",
                        Some(&entry.content_type),
                        meta.len() as usize,
                        Some(&disp),
                        cors_origin,
                    ),
                    Err(_) => write_response(
                        &mut stream,
                        "404 Not Found",
                        Some("text/plain; charset=utf-8"),
                        &[],
                        None,
                        None,
                        cors_origin,
                    ),
                }
            } else {
                match fs::read(&entry.path) {
                    Ok(bytes) => write_response(
                        &mut stream,
                        "200 OK",
                        Some(&entry.content_type),
                        &bytes,
                        None,
                        Some(&disp),
                        cors_origin,
                    ),
                    Err(_) => write_response(
                        &mut stream,
                        "404 Not Found",
                        Some("text/plain; charset=utf-8"),
                        b"File expired or removed",
                        None,
                        None,
                        cors_origin,
                    ),
                }
            }
        }
        ("POST", "/mcp") => {
            let raw = String::from_utf8_lossy(&body);
            let parsed = serde_json::from_str::<serde_json::Value>(&raw).ok();
            if matches!(parsed, Some(serde_json::Value::Array(_))) {
                return write_json(
                    &mut stream,
                    "200 OK",
                    &json!({
                        "jsonrpc": "2.0",
                        "id": serde_json::Value::Null,
                        "error": {
                            "code": -32600,
                            "message": "invalid request: expected a single JSON-RPC object (batch arrays are not supported)"
                        }
                    }),
                    req_session_id.as_deref(),
                    cors_origin,
                );
            }
            let is_init_request = parsed
                .as_ref()
                .map(|v| {
                    v.get("method").and_then(|m| m.as_str()) == Some("initialize")
                        && v.get("id").is_some()
                })
                .unwrap_or(false);
            let is_init_notification = parsed
                .as_ref()
                .map(|v| {
                    v.get("method").and_then(|m| m.as_str()) == Some("initialize")
                        && v.get("id").is_none()
                })
                .unwrap_or(false);
            if is_init_notification {
                return write_response(
                    &mut stream,
                    "202 Accepted",
                    None,
                    &[],
                    req_session_id.as_deref(),
                    None,
                    cors_origin,
                );
            }

            let (active_sid, srv) = if is_init_request {
                if let Some(existing_sid) = req_session_id.as_deref()
                    && let Some(existing_srv) = state.get_session(existing_sid)
                {
                    (existing_sid.to_string(), existing_srv)
                } else {
                    match state.create_session() {
                        Ok((sid, srv)) => (sid, srv),
                        Err(CreateSessionError::AtCapacity) => {
                            return write_json(
                                &mut stream,
                                "503 Service Unavailable",
                                &json!({ "error": format!("maximum active MCP sessions with loaded projects reached ({MAX_ACTIVE_SESSIONS}); close an unused session with DELETE /mcp or retry later") }),
                                None,
                                cors_origin,
                            );
                        }
                        Err(CreateSessionError::Internal(msg)) => {
                            return write_json(
                                &mut stream,
                                "500 Internal Server Error",
                                &json!({ "error": msg }),
                                None,
                                cors_origin,
                            );
                        }
                    }
                }
            } else {
                let Some(sid) = req_session_id.as_deref() else {
                    return write_json(
                        &mut stream,
                        "400 Bad Request",
                        &json!({ "error": "missing Mcp-Session-Id header; call initialize first" }),
                        None,
                        cors_origin,
                    );
                };
                let Some(srv) = state.get_session(sid) else {
                    return write_json(
                        &mut stream,
                        "404 Not Found",
                        &json!({ "error": "unknown or expired Mcp-Session-Id; call initialize to start a new session" }),
                        None,
                        cors_origin,
                    );
                };
                (sid.to_string(), srv)
            };

            let http_ctx = HttpContext {
                base_url,
                files: Arc::clone(&state.files),
            };
            let reply = {
                let mut guard = match srv.lock() {
                    Ok(g) => g,
                    Err(_) => {
                        state.delete_session(Some(&active_sid));
                        return write_json(
                            &mut stream,
                            "500 Internal Server Error",
                            &json!({ "error": "session state invalidated; re-initialize session" }),
                            None,
                            cors_origin,
                        );
                    }
                };
                guard.handle_message(&raw, Some(&http_ctx))
            };
            match reply {
                Some(resp) => {
                    write_json(&mut stream, "200 OK", &resp, Some(&active_sid), cors_origin)
                }
                None => write_response(
                    &mut stream,
                    "202 Accepted",
                    None,
                    &[],
                    Some(&active_sid),
                    None,
                    cors_origin,
                ),
            }
        }
        ("DELETE", "/mcp") => {
            let removed = state.delete_session(req_session_id.as_deref());
            if state.verbose {
                eprintln!(
                    "[quire session] DELETE /mcp sid={} closed={removed}",
                    req_session_id.as_deref().unwrap_or("<none>")
                );
            }
            write_json(
                &mut stream,
                "200 OK",
                &json!({ "closed": removed }),
                req_session_id.as_deref(),
                cors_origin,
            )
        }
        ("GET", "/mcp") => write_response(
            &mut stream,
            "405 Method Not Allowed",
            Some("text/plain; charset=utf-8"),
            b"Streamable HTTP MCP expects POST /mcp",
            None,
            None,
            cors_origin,
        ),
        _ => write_response(
            &mut stream,
            "404 Not Found",
            Some("text/plain; charset=utf-8"),
            b"Not Found",
            None,
            None,
            cors_origin,
        ),
    }
}

/// Reads a single header line while enforcing an aggregate `MAX_HEADER_BYTES` cap.
/// Returns `Ok(None)` if the cap is exceeded.
fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    total_bytes: &mut usize,
) -> Result<Option<String>, String> {
    let remaining = MAX_HEADER_BYTES.saturating_sub(*total_bytes);
    if remaining == 0 {
        return Ok(None);
    }
    let mut buf = Vec::new();
    let mut limited = reader.take(remaining.saturating_add(1) as u64);
    let n = limited
        .read_until(b'\n', &mut buf)
        .map_err(|e| e.to_string())?;
    if n > remaining {
        return Ok(None);
    }
    *total_bytes = total_bytes.saturating_add(n);
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn is_loopback_origin(origin: &str) -> bool {
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        .unwrap_or("");
    let host_port = rest.split('/').next().unwrap_or("");
    if host_port.starts_with("[::1]") {
        return true;
    }
    let host = host_port.split(':').next().unwrap_or("");
    matches!(host, "localhost" | "127.0.0.1")
}

fn is_safe_host_header(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
}

fn query_param(query: &str, key: &str) -> Option<String> {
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

pub(crate) fn percent_decode(input: &str) -> String {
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

fn write_json(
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
        Some("application/json; charset=utf-8"),
        &bytes,
        session_id,
        None,
        cors_origin,
    )
}

#[allow(clippy::too_many_arguments)]
fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: Option<&str>,
    body: &[u8],
    session_id: Option<&str>,
    content_disposition: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let allow_origin = cors_origin.unwrap_or("*");
    let mut header = format!(
        "HTTP/1.1 {status}\r\n\
         Access-Control-Allow-Origin: {allow_origin}\r\n\
         Access-Control-Allow-Methods: GET, HEAD, POST, DELETE, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type, Accept, Authorization, Mcp-Session-Id, X-Filename\r\n\
         Access-Control-Expose-Headers: Mcp-Session-Id\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n",
        body.len()
    );
    if let Some(ct) = content_type {
        header.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if let Some(sid) = session_id {
        header.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
    }
    if let Some(disp) = content_disposition {
        header.push_str(&format!("Content-Disposition: {disp}\r\n"));
    }
    header.push_str("\r\n");

    stream
        .write_all(header.as_bytes())
        .map_err(|e| e.to_string())?;
    if !body.is_empty() {
        stream.write_all(body).map_err(|e| e.to_string())?;
    }
    stream.flush().map_err(|e| e.to_string())
}

fn write_head_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: Option<&str>,
    content_length: usize,
    content_disposition: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let allow_origin = cors_origin.unwrap_or("*");
    let mut header = format!(
        "HTTP/1.1 {status}\r\n\
         Access-Control-Allow-Origin: {allow_origin}\r\n\
         Access-Control-Allow-Methods: GET, HEAD, POST, DELETE, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type, Accept, Authorization, Mcp-Session-Id, X-Filename\r\n\
         Access-Control-Expose-Headers: Mcp-Session-Id\r\n\
         Content-Length: {content_length}\r\n\
         Connection: close\r\n"
    );
    if let Some(ct) = content_type {
        header.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if let Some(disp) = content_disposition {
        header.push_str(&format!("Content-Disposition: {disp}\r\n"));
    }
    header.push_str("\r\n");
    stream
        .write_all(header.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decode_handles_utf8_and_reserved_characters() {
        assert_eq!(
            percent_decode("Caf%C3%A9%20%26%20Book%20%281%29.epub"),
            "Café & Book (1).epub"
        );
        // Malformed percent sequences pass through safely without panicking.
        assert_eq!(percent_decode("100%ZZ.epub"), "100%ZZ.epub");
    }

    #[test]
    fn empty_sessions_evict_before_lockout_while_loaded_projects_stay_protected() {
        use quire_core::archive::export_project_archive;
        use quire_core::model::{AssetStore, LiteraryNode, NodeId, NodeKind, Project, Work};

        let sample_archive = export_project_archive(&Project::from_work(Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: Vec::new(),
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        }))
        .unwrap();

        let state = HttpAppState::new(
            ServerEndpoints {
                bind_addr: "127.0.0.1:0".into(),
                port: 0,
                lan_enabled: false,
                auth_token: None,
                local_mcp_url: "http://127.0.0.1:0/mcp".into(),
                lan_mcp_url: None,
            },
            false,
        )
        .unwrap();

        // Fill all 32 slots with EMPTY sessions -> 33rd session evicts oldest empty session (no DoS lockout!).
        let mut empty_ids = Vec::new();
        for _ in 0..MAX_ACTIVE_SESSIONS {
            let (sid, _) = state.create_session().ok().expect("empty session");
            empty_ids.push(sid);
        }
        assert!(
            state.create_session().is_ok(),
            "empty initialize flood must not lock out new clients"
        );
        assert!(state.get_session(&empty_ids[0]).is_none());

        // Now fill all 32 slots with sessions that have LOADED projects -> 33rd returns AtCapacity!
        for sid in empty_ids.iter().skip(1) {
            state.delete_session(Some(sid));
        }
        let state2 = HttpAppState::new(
            ServerEndpoints {
                bind_addr: "127.0.0.1:0".into(),
                port: 0,
                lan_enabled: false,
                auth_token: None,
                local_mcp_url: "http://127.0.0.1:0/mcp".into(),
                lan_mcp_url: None,
            },
            false,
        )
        .unwrap();
        let mut loaded_ids = Vec::new();
        for _ in 0..MAX_ACTIVE_SESSIONS {
            let (sid, srv) = state2.create_session().ok().expect("loaded session");
            srv.lock()
                .unwrap()
                .session
                .load_project_archive(&sample_archive)
                .unwrap();
            loaded_ids.push(sid);
        }

        assert!(matches!(
            state2.create_session(),
            Err(CreateSessionError::AtCapacity)
        ));
        assert!(
            state2.get_session(&loaded_ids[0]).is_some(),
            "recently active loaded project session must NEVER be silently evicted"
        );

        // Once the oldest loaded session has been idle >= 30 min (even well under the 8h TTL),
        // a 33rd client evicts that idle loaded session instead of deadlocking for 8 hours!
        let oldest_sid = loaded_ids[1].clone();
        let future_now = Instant::now() + IDLE_LOADED_EVICT_AFTER + Duration::from_secs(1);
        {
            let mut tbl = state2.sessions.lock().unwrap();
            // Keep all other sessions "fresh" relative to future_now except `oldest_sid`.
            for (k, entry) in tbl.map.iter_mut() {
                if k != &oldest_sid {
                    entry.last_active = future_now;
                }
            }
        }
        assert!(
            state2.create_session_at(future_now).is_ok(),
            "idle (>30m) loaded session should be evicted when all 32 slots are full"
        );
        assert!(
            state2.get_session(&oldest_sid).is_none(),
            "evicted idle loaded session should be removed"
        );

        assert!(state2.delete_session(Some(&loaded_ids[0])));
        assert!(state2.create_session_at(future_now).is_ok());

        // Verify FileStore creates mode 0700 directory on Unix and removes it on Drop.
        let store_path = {
            let fs_store = FileStore::new().unwrap();
            let p = fs_store.root_dir().to_path_buf();
            assert!(p.is_dir());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o700, "temp file store must be mode 0700");
            }
            p
        };
        assert!(
            !store_path.exists(),
            "FileStore Drop must remove its temporary directory"
        );
    }
}
