use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use serde_json::json;

use quire_core::model::{AssetId, QUIRE_VERSION};

use crate::assets::{
    MAX_CUSTOM_THEME_CSS_BYTES, custom_theme_css_path, delete_custom_theme_css_at,
    read_custom_theme_css_from, write_custom_theme_css_to,
};
use crate::embedded_ui;
use crate::files::{FileStore, MAX_FILE_BYTES, generate_opaque_token};
use crate::mcp::{HttpContext, McpServer};

pub struct HttpServerOptions {
    pub host: String,
    pub port: u16,
    pub verbose: bool,
    pub auth_token: Option<String>,
    pub open_browser: bool,
    pub fallback_port_on_busy: bool,
}

const MAX_CONCURRENT_CONNS: usize = 32;
const MAX_ACTIVE_SESSIONS: usize = 32;
/// TTL for empty sessions that never loaded a book (generous enough for users browsing the
/// Welcome/Tutorial screen, while oldest empty sessions are still evicted first under capacity).
const EMPTY_SESSION_TTL: Duration = Duration::from_secs(15 * 60);
/// Generous TTL for sessions holding a loaded book project so a binder pausing work doesn't lose edits.
const PROJECT_SESSION_TTL: Duration = Duration::from_secs(8 * 60 * 60);
/// When all 32 slots hold loaded projects, evict the oldest session idle for at least 30 minutes
/// before returning 503 so abandoned sessions never lock out active users for 8 hours.
const IDLE_LOADED_EVICT_AFTER: Duration = Duration::from_secs(30 * 60);
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_HEADER_LINES: usize = 64;
/// Overall deadline for receiving the complete HTTP request line + headers (mitigates slowloris).
const HEADER_READ_DEADLINE: Duration = Duration::from_secs(10);
/// Per-read inactivity timeout while streaming an HTTP request body.
const BODY_READ_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Base aggregate wall-clock budget for reading a request body; scales up with `Content-Length`
/// (~256 KiB/s floor) so large `--lan` uploads succeed while slow-drip connections still time out.
const BODY_READ_BASE_DEADLINE: Duration = Duration::from_secs(30);
const BODY_READ_MIN_BYTES_PER_SEC: usize = 256 * 1024;
/// Incremental chunk size for streaming HTTP request bodies without upfront `Content-Length` allocation.
const BODY_READ_CHUNK_BYTES: usize = 64 * 1024;
/// Sandboxed CSP applied to user-supplied/uploaded assets & download files so inline SVGs cannot
/// execute scripts or access the local Studio/MCP origin.
const SANDBOXED_ASSET_CSP: &str =
    "default-src 'none'; img-src data:; style-src 'unsafe-inline'; sandbox";
/// Baseline CSP for embedded Studio HTML mirroring `web/public/_headers` (also inherited by any
/// `blob:` URLs created by the Studio UI, blocking inline scripts in SVG blobs).
const STUDIO_HTML_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' https://quire.magician.party; worker-src 'self' blob:; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";
/// Maximum JSON-RPC request body size accepted by `POST /mcp` (16 MiB). Large binaries belong on
/// `POST /api/upload`, which accepts up to `MAX_FILE_BYTES`.
const MAX_MCP_BODY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
struct ServerEndpoints {
    bind_addr: String,
    port: u16,
    lan_enabled: bool,
    lan_host: Option<String>,
    auth_token: Option<String>,
    local_mcp_url: String,
    lan_mcp_url: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionOccupancy {
    /// Currently executing a tool call (mutex locked on another thread) — never evict.
    Busy,
    /// Idle with a loaded book project.
    Loaded,
    /// Idle with no loaded project (or poisoned lock).
    Empty,
}

fn session_occupancy(entry: &SessionEntry) -> SessionOccupancy {
    match entry.server.try_lock() {
        Ok(guard) => {
            if guard.session.has_project() {
                SessionOccupancy::Loaded
            } else {
                SessionOccupancy::Empty
            }
        }
        Err(TryLockError::WouldBlock) => SessionOccupancy::Busy,
        Err(TryLockError::Poisoned(_)) => SessionOccupancy::Empty,
    }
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
    shutdown: Arc<AtomicBool>,
    #[cfg(test)]
    theme_css_override: Option<std::path::PathBuf>,
}

impl HttpAppState {
    fn new(
        endpoints: ServerEndpoints,
        verbose: bool,
        shutdown: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        Ok(Self {
            endpoints,
            verbose,
            sessions: Mutex::new(SessionTable {
                map: HashMap::new(),
            }),
            session_counter: AtomicU64::new(1),
            active_conns: AtomicUsize::new(0),
            files: Arc::new(FileStore::new()?),
            shutdown,
            #[cfg(test)]
            theme_css_override: None,
        })
    }

    fn resolve_theme_css_path(&self) -> std::path::PathBuf {
        #[cfg(test)]
        if let Some(ref p) = self.theme_css_override {
            return p.clone();
        }
        custom_theme_css_path()
    }

    fn create_session(&self) -> Result<(String, Arc<Mutex<McpServer>>), CreateSessionError> {
        self.create_session_at(Instant::now())
    }

    fn create_session_at(
        &self,
        now: Instant,
    ) -> Result<(String, Arc<Mutex<McpServer>>), CreateSessionError> {
        // Initialize the session and load default/user fonts BEFORE locking `self.sessions` so
        // disk/font I/O never stalls concurrent session lookups or health checks.
        let srv = Arc::new(Mutex::new(McpServer::new_with_verbose(self.verbose)));

        let mut table = self
            .sessions
            .lock()
            .map_err(|_| CreateSessionError::Internal("session table lock poisoned".to_string()))?;

        // 1. Reclaim expired sessions using two-tier TTL (short for empty sessions, long for loaded projects).
        //    Uses `try_lock()` so creating a new session never blocks behind another session's compile.
        let verbose = self.verbose;
        table.map.retain(|sid, entry| {
            let occ = session_occupancy(entry);
            if occ == SessionOccupancy::Busy {
                return true;
            }
            let has_project = occ == SessionOccupancy::Loaded;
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

        // 2. If still at capacity, evict the oldest idle EMPTY (no-project) session first so bare
        //    `initialize` floods can never lock out real users; if all slots hold loaded/busy sessions,
        //    evict the oldest idle loaded session idle for >= 30 minutes before returning 503.
        if table.map.len() >= MAX_ACTIVE_SESSIONS {
            let oldest_empty = table
                .map
                .iter()
                .filter(|(_, entry)| session_occupancy(entry) == SessionOccupancy::Empty)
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
                        session_occupancy(entry) == SessionOccupancy::Loaded
                            && now.saturating_duration_since(entry.last_active)
                                >= IDLE_LOADED_EVICT_AFTER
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

/// Runs Quire's zero-bloat local HTTP + Streamable HTTP MCP + embedded Studio UI server
/// (`GET /`, `POST /mcp`, `POST /api/upload`, `GET /api/files/<token>`, `GET /api/asset`,
/// `GET /api/theme.css`, `POST /api/shutdown`), with strict per-client isolated MCP sessions,
/// bounded request/storage limits, and loopback Origin validation.
pub fn run_http_server(opts: HttpServerOptions) -> Result<(), String> {
    let addr = format!("{}:{}", opts.host, opts.port);
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e)
            if e.kind() == std::io::ErrorKind::AddrInUse
                && opts.fallback_port_on_busy
                && opts.port != 0 =>
        {
            let fallback_addr = format!("{}:0", opts.host);
            eprintln!(
                "Port {} is already in use; selecting an available local port...",
                opts.port
            );
            TcpListener::bind(&fallback_addr).map_err(|fe| format!("bind {fallback_addr}: {fe}"))?
        }
        Err(e) => return Err(format!("bind {addr}: {e}")),
    };
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;
    let actual_port = local_addr.port();
    let lan_enabled = !local_addr.ip().is_loopback();

    let local_ui_url = format!("http://127.0.0.1:{actual_port}");
    let local_mcp_url = format!("{local_ui_url}/mcp");
    let lan_host = if lan_enabled {
        let lan_ip = if local_addr.ip().is_unspecified() {
            detect_lan_ipv4()
        } else {
            Some(local_addr.ip())
        };
        lan_ip.map(format_ip_host)
    } else {
        None
    };
    let lan_ui_url = lan_host
        .as_deref()
        .map(|h| format!("http://{h}:{actual_port}"));
    let lan_mcp_url = lan_ui_url.as_deref().map(|u| format!("{u}/mcp"));

    let display_url = lan_mcp_url.as_deref().unwrap_or(&local_mcp_url);
    eprintln!("Quire v{QUIRE_VERSION} HTTP + MCP server listening on http://{local_addr}");
    if embedded_ui::has_ui() {
        eprintln!("  Studio UI:  {local_ui_url}");
        if let Some(ref lan_ui) = lan_ui_url {
            eprintln!("  LAN UI:     {lan_ui}");
        }
    }
    eprintln!("  Local MCP:  {local_mcp_url}");
    if lan_enabled {
        if let Some(ref lan_url) = lan_mcp_url {
            eprintln!("  LAN MCP:    {lan_url}");
        }
        if opts.auth_token.is_some() {
            eprintln!("  Auth:       Bearer token required (Authorization: Bearer <token>)");
        } else {
            eprintln!(
                "  Warning:    LAN access enabled without --token. Host filesystem paths are disabled over HTTP; pass --token <secret> (or QUIRE_TOKEN) to require auth."
            );
        }
    } else {
        if opts.auth_token.is_some() {
            eprintln!("  Auth:       Bearer token required (Authorization: Bearer <token>)");
        }
        eprintln!(
            "  (Loopback only; pass --lan to allow connections from other devices on your LAN.)"
        );
    }
    eprintln!("  Add to Codex:       codex mcp add quire --url {display_url}");
    eprintln!(
        "  Full client snippets: quire mcp-config{} --port {actual_port}",
        if lan_enabled { " --lan" } else { "" }
    );

    let shutdown = Arc::new(AtomicBool::new(false));
    let endpoints = ServerEndpoints {
        bind_addr: local_addr.to_string(),
        port: actual_port,
        lan_enabled,
        lan_host,
        auth_token: opts.auth_token,
        local_mcp_url,
        lan_mcp_url,
    };
    let state = Arc::new(HttpAppState::new(
        endpoints,
        opts.verbose,
        Arc::clone(&shutdown),
    )?);
    if opts.verbose {
        eprintln!("  Verbose:    enabled (mirroring session traces to stderr)");
    }

    {
        let flag = Arc::clone(&shutdown);
        let _ = ctrlc::set_handler(move || {
            flag.store(true, Ordering::SeqCst);
        });
    }
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("set_nonblocking: {e}"))?;

    if opts.open_browser {
        open_browser_url(&local_ui_url);
    }

    while !shutdown.load(Ordering::Relaxed) {
        let (mut stream, peer) = match listener.accept() {
            Ok(accepted) => accepted,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(8));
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
            let _ = handle_connection(stream, peer.ip(), &st);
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

/// True when the TCP peer is this machine (127.0.0.0/8, `::1`, or IPv4-mapped loopback on a
/// dual-stack socket). Based on the socket peer address, never on client-supplied headers.
fn is_loopback_peer(peer_ip: IpAddr) -> bool {
    peer_ip.to_canonical().is_loopback()
}

fn handle_connection(
    mut stream: TcpStream,
    peer_ip: IpAddr,
    state: &Arc<HttpAppState>,
) -> Result<(), String> {
    let header_deadline = Instant::now() + HEADER_READ_DEADLINE;
    let _ = stream.set_read_timeout(Some(HEADER_READ_DEADLINE));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);

    let mut total_header_bytes = 0usize;
    let request_line =
        match read_bounded_line(&mut reader, &mut total_header_bytes, header_deadline) {
            Ok(Some(line)) => line,
            Ok(None) => {
                return write_response(
                    &mut stream,
                    "431 Request Header Fields Too Large",
                    Some("text/plain; charset=utf-8"),
                    b"Request line exceeds header limit",
                    None,
                    None,
                    None,
                );
            }
            Err(ReadLineError::Timeout) => {
                let _ = write_response(
                    &mut stream,
                    "408 Request Timeout",
                    Some("text/plain; charset=utf-8"),
                    b"Timed out waiting for HTTP request headers",
                    None,
                    None,
                    None,
                );
                return Ok(());
            }
            Err(ReadLineError::Io(e)) => return Err(e),
        };
    if request_line.is_empty() {
        return Ok(());
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");
    let http_version = parts.next().unwrap_or("");
    let (path, query) = raw_target.split_once('?').unwrap_or((raw_target, ""));
    if state.verbose {
        eprintln!("[quire http] {method} {path}");
    }

    let mut content_length: Option<usize> = None;
    let mut host_header: Option<String> = None;
    let mut origin_header: Option<String> = None;
    let mut accept_header: Option<String> = None;
    let mut auth_header: Option<String> = None;
    let mut req_session_id: Option<String> = None;
    let mut x_filename: Option<String> = None;
    let mut header_count = 0usize;

    loop {
        let line = match read_bounded_line(&mut reader, &mut total_header_bytes, header_deadline) {
            Ok(Some(l)) => l,
            Ok(None) => {
                return write_response(
                    &mut stream,
                    "431 Request Header Fields Too Large",
                    Some("text/plain; charset=utf-8"),
                    b"Request headers exceed limit",
                    None,
                    None,
                    None,
                );
            }
            Err(ReadLineError::Timeout) => {
                let _ = write_response(
                    &mut stream,
                    "408 Request Timeout",
                    Some("text/plain; charset=utf-8"),
                    b"Timed out waiting for HTTP request headers",
                    None,
                    None,
                    None,
                );
                return Ok(());
            }
            Err(ReadLineError::Io(e)) => return Err(e),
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
                if content_length.is_some() {
                    return write_response(
                        &mut stream,
                        "400 Bad Request",
                        Some("text/plain; charset=utf-8"),
                        b"Duplicate Content-Length header",
                        None,
                        None,
                        None,
                    );
                }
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
            } else if key.eq_ignore_ascii_case("host") {
                if host_header.is_some() {
                    return write_response(
                        &mut stream,
                        "400 Bad Request",
                        Some("text/plain; charset=utf-8"),
                        b"Duplicate Host header",
                        None,
                        None,
                        None,
                    );
                }
                if !val.is_empty() {
                    host_header = Some(val.to_string());
                }
            } else if key.eq_ignore_ascii_case("origin") && !val.is_empty() {
                origin_header = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("accept") && !val.is_empty() {
                accept_header = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("authorization") && !val.is_empty() {
                auth_header = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("mcp-session-id") && !val.is_empty() {
                req_session_id = Some(val.to_string());
            } else if key.eq_ignore_ascii_case("x-filename") && !val.is_empty() {
                x_filename = Some(val.to_string());
            }
        }
    }

    // Restore generous read timeout for authorized body transfers now that headers are complete.
    let _ = reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(30)));

    let endpoints = &state.endpoints;
    // Host-only controls stay available to the machine running `quire serve --lan`, but not to
    // other devices on the LAN.
    let can_override_compile_limit = !endpoints.lan_enabled || is_loopback_peer(peer_ip);
    // Validate Host header to prevent DNS rebinding against loopback servers and malformed Host values.
    // RFC 9112 §3.2 requires Host on every HTTP/1.1 request; reject missing Host instead of bypassing validation.
    if let Some(h) = host_header.as_deref() {
        match validate_host_header(h, endpoints) {
            HostCheck::Ok => {}
            HostCheck::Invalid => {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "invalid Host header" }),
                    None,
                    None,
                );
            }
            HostCheck::Forbidden => {
                return write_json(
                    &mut stream,
                    "403 Forbidden",
                    &json!({ "error": "Host header rejected (DNS rebinding protection)" }),
                    None,
                    None,
                );
            }
        }
    } else if http_version.eq_ignore_ascii_case("HTTP/1.1") {
        return write_json(
            &mut stream,
            "400 Bad Request",
            &json!({ "error": "missing Host header" }),
            None,
            None,
        );
    }

    // Validate Mcp-Session-Id before echoing or looking up (reject CR/LF or non-token bytes).
    if let Some(sid) = req_session_id.as_deref()
        && !is_valid_session_id(sid)
    {
        return write_json(
            &mut stream,
            "400 Bad Request",
            &json!({ "error": "invalid Mcp-Session-Id header" }),
            None,
            None,
        );
    }

    // Strictly validate Origin header in BOTH loopback and --lan modes so arbitrary websites
    // visited in the user's browser can never drive the local/LAN API cross-origin.
    let cors_origin = match origin_header.as_deref() {
        Some(orig) if !is_allowed_origin(orig, host_header.as_deref(), endpoints) => {
            return write_json(
                &mut stream,
                "403 Forbidden",
                &json!({ "error": "cross-origin request rejected" }),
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

    // Optional Bearer token authentication (case-insensitive scheme per RFC 7235, constant-time compare).
    // Protects `/mcp` and all `/api/*` endpoints while keeping `/health` and static UI shell reachable.
    let requires_auth = path == "/mcp" || path.starts_with("/api/");
    if let Some(ref expected) = endpoints.auth_token
        && requires_auth
    {
        let provided = auth_header.as_deref().and_then(|h| {
            let (scheme, tok) = h.split_once(' ')?;
            scheme.eq_ignore_ascii_case("bearer").then_some(tok.trim())
        });
        let authed = provided.is_some_and(|tok| ct_eq(tok.as_bytes(), expected.as_bytes()));
        if !authed {
            let body = if path == "/api/info" {
                json!({
                    "name": "quire",
                    "mode": "local_native",
                    "auth_required": true,
                    "error": "missing or invalid Authorization: Bearer token"
                })
            } else {
                json!({ "error": "missing or invalid Authorization: Bearer token" })
            };
            return write_json(&mut stream, "401 Unauthorized", &body, None, cors_origin);
        }
    }

    // Determine route-specific body allowance BEFORE allocating or reading any request bytes so
    // unauthenticated GET/unknown routes can never be used to amplify memory or tie up sockets.
    let max_body_bytes = match (method, path) {
        ("POST", "/api/upload") => MAX_FILE_BYTES,
        ("POST", "/mcp") => MAX_MCP_BODY_BYTES,
        ("POST", "/api/theme.css") => MAX_CUSTOM_THEME_CSS_BYTES,
        ("POST", "/api/memory-profile") => 4 * 1024,
        ("POST", "/api/compile-limit") => 4 * 1024,
        ("POST", "/api/test-print") => 4 * 1024,
        ("POST", "/api/impose/preview") => 16 * 1024,
        ("POST", "/api/structure/toggle-exclude") => 4 * 1024,
        ("POST", "/api/shutdown") => 1024,
        _ => 0,
    };
    let len = content_length.unwrap_or(0);
    let mut body = Vec::new();
    if max_body_bytes > 0 {
        if len > max_body_bytes {
            let msg = if path == "/mcp" {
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
                &json!({ "error": msg }),
                None,
                cors_origin,
            );
        }
        if len > 0 {
            let extra_secs = (len / BODY_READ_MIN_BYTES_PER_SEC) as u64;
            let body_deadline =
                Instant::now() + BODY_READ_BASE_DEADLINE + Duration::from_secs(extra_secs);
            match read_bounded_body(&mut reader, len, body_deadline) {
                Ok(bytes) => body = bytes,
                Err(ReadBodyError::Timeout) => {
                    let _ = write_json(
                        &mut stream,
                        "408 Request Timeout",
                        &json!({ "error": "timed out waiting for HTTP request body" }),
                        None,
                        cors_origin,
                    );
                    return Ok(());
                }
                Err(ReadBodyError::Truncated) => {
                    return write_json(
                        &mut stream,
                        "400 Bad Request",
                        &json!({ "error": "incomplete HTTP request body" }),
                        None,
                        cors_origin,
                    );
                }
                Err(ReadBodyError::Io(e)) => return Err(e),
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
            &json!({ "error": "request body is not accepted on this endpoint" }),
            None,
            cors_origin,
        );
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
        ("GET" | "HEAD", "/") => {
            if embedded_ui::has_ui()
                && !prefers_json_over_html(accept_header.as_deref())
                && let Some(index) = embedded_ui::spa_index()
            {
                return write_embedded_asset(&mut stream, method, index, cors_origin);
            }
            if method == "HEAD" {
                return write_head_response(
                    &mut stream,
                    "200 OK",
                    Some("application/json; charset=utf-8"),
                    0,
                    None,
                    cors_origin,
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
            write_json(&mut stream, "200 OK", &payload, None, cors_origin)
        }
        ("GET", "/health") => {
            let payload = json!({ "status": "ok", "version": QUIRE_VERSION });
            write_json(&mut stream, "200 OK", &payload, None, cors_origin)
        }
        ("GET", "/api/info") => {
            let theme_path = state.resolve_theme_css_path();
            let theme_present = theme_path.is_file();
            let payload = json!({
                "name": "quire",
                "mode": "local_native",
                "version": QUIRE_VERSION,
                "ui_embedded": embedded_ui::has_ui(),
                "can_shutdown": !endpoints.lan_enabled,
                "can_override_compile_limit": can_override_compile_limit,
                "custom_theme_css_present": theme_present,
                "custom_theme_css_path": (!endpoints.lan_enabled).then(|| theme_path.display().to_string()),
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
        ("GET" | "HEAD", "/api/theme.css") => {
            let theme_path = state.resolve_theme_css_path();
            match read_custom_theme_css_from(&theme_path) {
                Ok(Some(css_bytes)) => {
                    if method == "HEAD" {
                        write_head_response(
                            &mut stream,
                            "200 OK",
                            Some("text/css; charset=utf-8"),
                            css_bytes.len(),
                            None,
                            cors_origin,
                        )
                    } else {
                        write_response_with_cache(
                            &mut stream,
                            "200 OK",
                            Some("text/css; charset=utf-8"),
                            &css_bytes,
                            None,
                            None,
                            Some("no-cache"),
                            cors_origin,
                        )
                    }
                }
                Ok(None) => write_response(
                    &mut stream,
                    "204 No Content",
                    None,
                    &[],
                    None,
                    None,
                    cors_origin,
                ),
                Err(e) => write_json(
                    &mut stream,
                    "413 Payload Too Large",
                    &json!({ "error": e }),
                    None,
                    cors_origin,
                ),
            }
        }
        ("POST", "/api/theme.css") => {
            if endpoints.lan_enabled {
                return write_json(
                    &mut stream,
                    "403 Forbidden",
                    &json!({ "error": "custom theme CSS editing is disabled in --lan mode" }),
                    None,
                    cors_origin,
                );
            }
            let theme_path = state.resolve_theme_css_path();
            match write_custom_theme_css_to(&theme_path, &body) {
                Ok(()) => write_json(
                    &mut stream,
                    "200 OK",
                    &json!({
                        "custom_theme_css_present": true,
                        "custom_theme_css_path": theme_path.display().to_string(),
                        "bytes": body.len(),
                    }),
                    None,
                    cors_origin,
                ),
                Err(e) => write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": e }),
                    None,
                    cors_origin,
                ),
            }
        }
        ("DELETE", "/api/theme.css") => {
            if endpoints.lan_enabled {
                return write_json(
                    &mut stream,
                    "403 Forbidden",
                    &json!({ "error": "custom theme CSS editing is disabled in --lan mode" }),
                    None,
                    cors_origin,
                );
            }
            let theme_path = state.resolve_theme_css_path();
            match delete_custom_theme_css_at(&theme_path) {
                Ok(removed) => write_json(
                    &mut stream,
                    "200 OK",
                    &json!({
                        "removed": removed,
                        "custom_theme_css_present": false,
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
        ("GET" | "HEAD", "/api/asset") => {
            let Some(sid) = req_session_id.as_deref() else {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "missing Mcp-Session-Id header" }),
                    None,
                    cors_origin,
                );
            };
            let Some(asset_id) = query_param(query, "id") else {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "missing required 'id' query parameter" }),
                    Some(sid),
                    cors_origin,
                );
            };
            let Some(srv) = state.get_session(sid) else {
                return write_json(
                    &mut stream,
                    "404 Not Found",
                    &json!({ "error": "unknown or expired Mcp-Session-Id" }),
                    None,
                    cors_origin,
                );
            };
            let category = query_param(query, "category");
            let asset_data = {
                let Ok(guard) = srv.lock() else {
                    return write_json(
                        &mut stream,
                        "500 Internal Server Error",
                        &json!({ "error": "session state invalidated" }),
                        None,
                        cors_origin,
                    );
                };
                guard
                    .session
                    .get_asset(&AssetId(asset_id.clone()))
                    .map(|(mime, bytes)| (mime.to_string(), bytes.to_vec()))
            }
            .or_else(|| crate::assets::read_local_craft_asset(category.as_deref(), &asset_id));
            let Some((mime, bytes)) = asset_data else {
                return write_response(
                    &mut stream,
                    "404 Not Found",
                    Some("text/plain; charset=utf-8"),
                    if method == "HEAD" {
                        &[]
                    } else {
                        b"Asset not found"
                    },
                    Some(sid),
                    None,
                    cors_origin,
                );
            };
            if method == "HEAD" {
                write_head_response_with_options(
                    &mut stream,
                    "200 OK",
                    Some(&mime),
                    bytes.len(),
                    Some(sid),
                    None,
                    Some("no-store"),
                    Some(SANDBOXED_ASSET_CSP),
                    cors_origin,
                )
            } else {
                write_response_with_options(
                    &mut stream,
                    "200 OK",
                    Some(&mime),
                    &bytes,
                    Some(sid),
                    None,
                    Some("no-store"),
                    Some(SANDBOXED_ASSET_CSP),
                    cors_origin,
                )
            }
        }
        ("POST", "/api/memory-profile") => {
            let Some(sid) = req_session_id.as_deref() else {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "missing Mcp-Session-Id header" }),
                    None,
                    cors_origin,
                );
            };
            let Some(srv) = state.get_session(sid) else {
                return write_json(
                    &mut stream,
                    "404 Not Found",
                    &json!({ "error": "unknown or expired Mcp-Session-Id" }),
                    None,
                    cors_origin,
                );
            };
            let parsed = serde_json::from_slice::<serde_json::Value>(&body).ok();
            let raw_profile = parsed
                .as_ref()
                .and_then(|v| v.get("profile"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let Some(profile) = quire_core::typeset::MemoryProfile::from_str_opt(raw_profile)
            else {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "invalid profile; expected 'low_memory', 'balanced', or 'fast'" }),
                    Some(sid),
                    cors_origin,
                );
            };
            let Ok(mut guard) = srv.lock() else {
                return write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &json!({ "error": "session state invalidated" }),
                    None,
                    cors_origin,
                );
            };
            guard.session.set_memory_profile(profile);
            write_json(
                &mut stream,
                "200 OK",
                &json!({ "profile": profile }),
                Some(sid),
                cors_origin,
            )
        }
        ("POST", "/api/compile-limit") => {
            if !can_override_compile_limit {
                return write_json(
                    &mut stream,
                    "403 Forbidden",
                    &json!({ "error": "Compile-limit override is restricted to the host machine in --lan mode." }),
                    None,
                    cors_origin,
                );
            }
            let Some(sid) = req_session_id.as_deref() else {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "missing Mcp-Session-Id header" }),
                    None,
                    cors_origin,
                );
            };
            let Some(srv) = state.get_session(sid) else {
                return write_json(
                    &mut stream,
                    "404 Not Found",
                    &json!({ "error": "unknown or expired Mcp-Session-Id" }),
                    None,
                    cors_origin,
                );
            };
            let parsed = match serde_json::from_slice::<serde_json::Value>(&body) {
                Ok(v) if v.is_object() => v,
                _ => {
                    return write_json(
                        &mut stream,
                        "400 Bad Request",
                        &json!({ "error": "request body must be a JSON object" }),
                        Some(sid),
                        cors_origin,
                    );
                }
            };
            let max_pages = match parsed.get("max_pages") {
                None | Some(serde_json::Value::Null) => None,
                Some(v) => match v.as_u64().and_then(|n| usize::try_from(n).ok()) {
                    Some(n) => Some(n),
                    None => {
                        return write_json(
                            &mut stream,
                            "400 Bad Request",
                            &json!({ "error": "max_pages must be null or a non-negative integer" }),
                            Some(sid),
                            cors_origin,
                        );
                    }
                },
            };
            let Ok(mut guard) = srv.lock() else {
                return write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &json!({ "error": "session state invalidated" }),
                    None,
                    cors_origin,
                );
            };
            guard.session.set_max_compile_pages_override(max_pages);
            let (eff_words, eff_pages) = guard.session.effective_compile_limits_info();
            write_json(
                &mut stream,
                "200 OK",
                &json!({
                    "max_pages": max_pages,
                    "effective_max_pages": if eff_pages == usize::MAX { serde_json::Value::Null } else { json!(eff_pages) },
                    "effective_max_words": if eff_words == usize::MAX { serde_json::Value::Null } else { json!(eff_words) },
                }),
                Some(sid),
                cors_origin,
            )
        }
        ("POST", "/api/structure/toggle-exclude") => {
            let Some(sid) = req_session_id.as_deref() else {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "missing Mcp-Session-Id header" }),
                    None,
                    cors_origin,
                );
            };
            let Some(srv) = state.get_session(sid) else {
                return write_json(
                    &mut stream,
                    "404 Not Found",
                    &json!({ "error": "unknown or expired Mcp-Session-Id" }),
                    None,
                    cors_origin,
                );
            };
            let parsed = match serde_json::from_slice::<serde_json::Value>(&body) {
                Ok(v) if v.is_object() => v,
                _ => {
                    return write_json(
                        &mut stream,
                        "400 Bad Request",
                        &json!({ "error": "request body must be a JSON object" }),
                        Some(sid),
                        cors_origin,
                    );
                }
            };
            let Some(node_id) = parsed
                .get("node_id")
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok())
            else {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "node_id must be a valid u32 integer" }),
                    Some(sid),
                    cors_origin,
                );
            };
            let Ok(mut guard) = srv.lock() else {
                return write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &json!({ "error": "session state invalidated" }),
                    None,
                    cors_origin,
                );
            };
            match guard
                .session
                .toggle_node_excluded(quire_core::model::NodeId(node_id))
            {
                Ok(excluded) => write_json(
                    &mut stream,
                    "200 OK",
                    &json!({ "node_id": node_id, "excluded": excluded }),
                    Some(sid),
                    cors_origin,
                ),
                Err(err) => write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": quire_core::error::format_error_chain(&err) }),
                    Some(sid),
                    cors_origin,
                ),
            }
        }
        ("POST", "/api/test-print") => {
            let Some(sid) = req_session_id.as_deref() else {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": "missing Mcp-Session-Id header" }),
                    None,
                    cors_origin,
                );
            };
            let Some(srv) = state.get_session(sid) else {
                return write_json(
                    &mut stream,
                    "404 Not Found",
                    &json!({ "error": "unknown or expired Mcp-Session-Id" }),
                    None,
                    cors_origin,
                );
            };
            let parsed = match serde_json::from_slice::<serde_json::Value>(&body) {
                Ok(v) if v.is_object() => v,
                _ => {
                    return write_json(
                        &mut stream,
                        "400 Bad Request",
                        &json!({ "error": "request body must be a JSON object" }),
                        Some(sid),
                        cors_origin,
                    );
                }
            };
            let volume_id = match parsed.get("volume_id") {
                None | Some(serde_json::Value::Null) => 1u32,
                Some(v) => match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
                    Some(n) => n,
                    None => {
                        return write_json(
                            &mut stream,
                            "400 Bad Request",
                            &json!({ "error": "volume_id must be a valid u32 integer" }),
                            Some(sid),
                            cors_origin,
                        );
                    }
                },
            };
            let node_id = match parsed.get("node_id") {
                None | Some(serde_json::Value::Null) => None,
                Some(v) => match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
                    Some(n) => Some(quire_core::model::NodeId(n)),
                    None => {
                        return write_json(
                            &mut stream,
                            "400 Bad Request",
                            &json!({ "error": "node_id must be null or a valid u32 integer" }),
                            Some(sid),
                            cors_origin,
                        );
                    }
                },
            };
            let page_1based = match parsed.get("page") {
                None | Some(serde_json::Value::Null) => 1usize,
                Some(v) => match v.as_u64().and_then(|n| usize::try_from(n).ok()) {
                    Some(n) if n >= 1 => n,
                    _ => {
                        return write_json(
                            &mut stream,
                            "400 Bad Request",
                            &json!({ "error": "page must be an integer >= 1" }),
                            Some(sid),
                            cors_origin,
                        );
                    }
                },
            };
            let imposed_sheet = parsed
                .get("imposed_sheet")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let Ok(mut guard) = srv.lock() else {
                return write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &json!({ "error": "session state invalidated" }),
                    None,
                    cors_origin,
                );
            };
            match guard.session.export_test_print_pdf(
                volume_id,
                node_id,
                page_1based,
                imposed_sheet,
            ) {
                Ok(pdf_bytes) => write_response_with_cache(
                    &mut stream,
                    "200 OK",
                    Some("application/pdf"),
                    &pdf_bytes,
                    Some(sid),
                    None,
                    Some("no-store"),
                    cors_origin,
                ),
                Err(err) => write_json(
                    &mut stream,
                    "400 Bad Request",
                    &json!({ "error": quire_core::error::format_error_chain(&err) }),
                    Some(sid),
                    cors_origin,
                ),
            }
        }
        ("POST", "/api/impose/preview") => {
            #[derive(serde::Deserialize)]
            struct PreviewRequest {
                spec: quire_core::impose::ImpositionSpec,
                #[serde(default)]
                query: quire_core::impose::ImpositionPreviewQuery,
            }
            let req: PreviewRequest = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(e) => {
                    return write_json(
                        &mut stream,
                        "400 Bad Request",
                        &json!({ "error": format!("invalid imposition preview request: {e}") }),
                        None,
                        cors_origin,
                    );
                }
            };
            let result = match quire_core::impose::preview_imposition(&req.spec, &req.query) {
                Ok(v) => v,
                Err(e) => {
                    return write_json(
                        &mut stream,
                        "400 Bad Request",
                        &json!({ "error": e }),
                        None,
                        cors_origin,
                    );
                }
            };
            match serde_json::to_value(&result) {
                Ok(value) => write_json(&mut stream, "200 OK", &value, None, cors_origin),
                Err(e) => write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &json!({ "error": format!("failed to serialize imposition preview: {e}") }),
                    None,
                    cors_origin,
                ),
            }
        }
        ("POST", "/api/shutdown") => {
            if endpoints.lan_enabled {
                return write_json(
                    &mut stream,
                    "403 Forbidden",
                    &json!({ "error": "HTTP shutdown is disabled in --lan mode" }),
                    None,
                    cors_origin,
                );
            }
            state.shutdown.store(true, Ordering::SeqCst);
            write_json(
                &mut stream,
                "200 OK",
                &json!({ "shutting_down": true }),
                None,
                cors_origin,
            )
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
                    Ok(meta) => write_head_response_with_options(
                        &mut stream,
                        "200 OK",
                        Some(&entry.content_type),
                        meta.len() as usize,
                        None,
                        Some(&disp),
                        Some("no-store"),
                        Some(SANDBOXED_ASSET_CSP),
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
                    Ok(bytes) => write_response_with_options(
                        &mut stream,
                        "200 OK",
                        Some(&entry.content_type),
                        &bytes,
                        None,
                        Some(&disp),
                        Some("no-store"),
                        Some(SANDBOXED_ASSET_CSP),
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
            // Parse the JSON-RPC body exactly once and drop the raw byte buffer immediately before
            // tool dispatch so large payloads do not double RSS.
            let parsed_res = serde_json::from_slice::<serde_json::Value>(&body);
            drop(body);
            if matches!(parsed_res, Ok(serde_json::Value::Array(_))) {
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
            let is_init_request = parsed_res
                .as_ref()
                .ok()
                .map(|v| {
                    v.get("method").and_then(|m| m.as_str()) == Some("initialize")
                        && v.get("id").is_some()
                })
                .unwrap_or(false);
            let is_init_notification = parsed_res
                .as_ref()
                .ok()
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

            let req_value = match parsed_res {
                Ok(v) => v,
                Err(e) => {
                    return write_json(
                        &mut stream,
                        "200 OK",
                        &json!({
                            "jsonrpc": "2.0",
                            "id": serde_json::Value::Null,
                            "error": {
                                "code": -32700,
                                "message": format!("parse error: {e}")
                            }
                        }),
                        Some(&active_sid),
                        cors_origin,
                    );
                }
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
                guard.handle_parsed_value(req_value, Some(&http_ctx))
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
        ("GET" | "HEAD", p)
            if embedded_ui::has_ui()
                && !p.starts_with("/api/")
                && p != "/mcp"
                && p != "/health" =>
        {
            if let Some(asset) = embedded_ui::lookup(p) {
                write_embedded_asset(&mut stream, method, asset, cors_origin)
            } else if !p.contains('.')
                && let Some(index) = embedded_ui::spa_index()
            {
                write_embedded_asset(&mut stream, method, index, cors_origin)
            } else {
                write_response(
                    &mut stream,
                    "404 Not Found",
                    Some("text/plain; charset=utf-8"),
                    if method == "HEAD" { &[] } else { b"Not Found" },
                    None,
                    None,
                    cors_origin,
                )
            }
        }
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

fn prefers_json_over_html(accept: Option<&str>) -> bool {
    let Some(raw) = accept else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();
    lower.contains("application/json") && !lower.contains("text/html")
}

fn open_browser_url(url: &str) {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    let res = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Err(e) = res {
        eprintln!("  Note: could not open browser automatically ({e}); visit {url}");
    }
}

fn write_embedded_asset(
    stream: &mut TcpStream,
    method: &str,
    asset: &embedded_ui::EmbeddedAsset,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let cache_control = if embedded_ui::is_immutable_asset(asset.path) {
        Some("public, max-age=31536000, immutable")
    } else {
        Some("no-cache")
    };
    let csp = if asset.content_type.starts_with("text/html") {
        Some(STUDIO_HTML_CSP)
    } else {
        None
    };
    if method == "HEAD" {
        write_head_response_with_options(
            stream,
            "200 OK",
            Some(asset.content_type),
            asset.bytes.len(),
            None,
            None,
            cache_control,
            csp,
            cors_origin,
        )
    } else {
        write_response_with_options(
            stream,
            "200 OK",
            Some(asset.content_type),
            asset.bytes,
            None,
            None,
            cache_control,
            csp,
            cors_origin,
        )
    }
}

enum ReadLineError {
    Timeout,
    Io(String),
}

/// Reads a single header line while enforcing an aggregate `MAX_HEADER_BYTES` cap and an overall
/// wall-clock deadline (`header_deadline`) across all header reads.
/// Returns `Ok(None)` if the byte cap is exceeded.
fn read_bounded_line(
    reader: &mut BufReader<TcpStream>,
    total_bytes: &mut usize,
    header_deadline: Instant,
) -> Result<Option<String>, ReadLineError> {
    let remaining_time = header_deadline.saturating_duration_since(Instant::now());
    if remaining_time.is_zero() {
        return Err(ReadLineError::Timeout);
    }
    let _ = reader.get_ref().set_read_timeout(Some(remaining_time));

    let remaining = MAX_HEADER_BYTES.saturating_sub(*total_bytes);
    if remaining == 0 {
        return Ok(None);
    }
    let mut buf = Vec::new();
    let mut limited = reader.take(remaining.saturating_add(1) as u64);
    let n = limited.read_until(b'\n', &mut buf).map_err(|e| {
        if matches!(
            e.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        ) {
            ReadLineError::Timeout
        } else {
            ReadLineError::Io(e.to_string())
        }
    })?;
    if Instant::now() > header_deadline {
        return Err(ReadLineError::Timeout);
    }
    if n > remaining {
        return Ok(None);
    }
    *total_bytes = total_bytes.saturating_add(n);
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

enum ReadBodyError {
    Timeout,
    Truncated,
    Io(String),
}

/// Streams exactly `len` request-body bytes in bounded chunks while enforcing an aggregate
/// wall-clock deadline (`body_deadline`) so a spoofed large `Content-Length` never allocates
/// upfront or pins a worker thread indefinitely.
fn read_bounded_body(
    reader: &mut BufReader<TcpStream>,
    len: usize,
    body_deadline: Instant,
) -> Result<Vec<u8>, ReadBodyError> {
    let mut body = Vec::with_capacity(len.min(BODY_READ_CHUNK_BYTES));
    let mut chunk = vec![0u8; BODY_READ_CHUNK_BYTES];
    while body.len() < len {
        let remaining_time = body_deadline.saturating_duration_since(Instant::now());
        if remaining_time.is_zero() {
            return Err(ReadBodyError::Timeout);
        }
        let _ = reader
            .get_ref()
            .set_read_timeout(Some(remaining_time.min(BODY_READ_IDLE_TIMEOUT)));
        let want = (len - body.len()).min(chunk.len());
        match reader.read(&mut chunk[..want]) {
            Ok(0) => return Err(ReadBodyError::Truncated),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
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
    Ok(body)
}

fn format_ip_host(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_valid_session_id(sid: &str) -> bool {
    !sid.is_empty()
        && sid.len() <= 128
        && sid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn parse_host_and_port(host_port: &str) -> Option<(&str, Option<u16>)> {
    if !is_safe_host_header(host_port) {
        return None;
    }
    if let Some(rest) = host_port.strip_prefix('[') {
        let (ip, after) = rest.split_once(']')?;
        if ip.is_empty() || ip.contains('[') || ip.contains(']') {
            return None;
        }
        let bracketed = &host_port[..ip.len() + 2];
        if after.is_empty() {
            return Some((bracketed, None));
        }
        let port_str = after.strip_prefix(':')?;
        let port = port_str.parse::<u16>().ok()?;
        return Some((bracketed, Some(port)));
    }
    if host_port.contains('[') || host_port.contains(']') {
        return None;
    }
    if let Some((host, port_str)) = host_port.rsplit_once(':') {
        if host.is_empty() || host.contains(':') {
            return None;
        }
        let port = port_str.parse::<u16>().ok()?;
        return Some((host, Some(port)));
    }
    Some((host_port, None))
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "[::1]"
        || host.eq_ignore_ascii_case("[::ffff:127.0.0.1]")
}

fn is_local_network_host(host: &str) -> bool {
    if is_loopback_host(host) {
        return true;
    }
    let bare = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                let oct = v4.octets();
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || (oct[0] == 100 && (oct[1] & 0b1100_0000) == 64)
            }
            IpAddr::V6(v6) => {
                if let Some(v4) = v6.to_ipv4_mapped() {
                    let oct = v4.octets();
                    v4.is_loopback()
                        || v4.is_private()
                        || v4.is_link_local()
                        || (oct[0] == 100 && (oct[1] & 0b1100_0000) == 64)
                } else {
                    let seg0 = v6.segments()[0];
                    v6.is_loopback() || (seg0 & 0xfe00) == 0xfc00 || (seg0 & 0xffc0) == 0xfe80
                }
            }
        };
    }
    let lower = host.to_ascii_lowercase();
    !lower.contains('.')
        || lower.ends_with(".local")
        || lower.ends_with(".lan")
        || lower.ends_with(".home.arpa")
}

enum HostCheck {
    Ok,
    Invalid,
    Forbidden,
}

fn validate_host_header(host_header: &str, endpoints: &ServerEndpoints) -> HostCheck {
    let Some((host, port)) = parse_host_and_port(host_header) else {
        return HostCheck::Invalid;
    };
    if let Some(p) = port
        && endpoints.port != 0
        && p != endpoints.port
    {
        return HostCheck::Forbidden;
    }
    if !endpoints.lan_enabled && !is_loopback_host(host) {
        return HostCheck::Forbidden;
    }
    HostCheck::Ok
}

fn is_allowed_origin(origin: &str, host_header: Option<&str>, endpoints: &ServerEndpoints) -> bool {
    let Some(rest) = origin.strip_prefix("http://") else {
        return false;
    };
    if rest.contains('/') || rest.contains('?') || rest.contains('#') || rest.contains('@') {
        return false;
    }
    let Some((orig_host, orig_port)) = parse_host_and_port(rest) else {
        return false;
    };
    let effective_port = orig_port.unwrap_or(80);
    if endpoints.port != 0 && effective_port != endpoints.port {
        return false;
    }
    if is_loopback_host(orig_host) {
        return true;
    }
    if !endpoints.lan_enabled {
        return false;
    }
    if endpoints
        .lan_host
        .as_deref()
        .is_some_and(|lan_h| orig_host.eq_ignore_ascii_case(lan_h))
    {
        return true;
    }
    if let Some((req_host, _)) = host_header.and_then(parse_host_and_port)
        && orig_host.eq_ignore_ascii_case(req_host)
        && is_local_network_host(orig_host)
    {
        return true;
    }
    false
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
    write_response_with_cache(
        stream,
        status,
        content_type,
        body,
        session_id,
        content_disposition,
        None,
        cors_origin,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_response_headers(
    status: &str,
    content_type: Option<&str>,
    content_length: usize,
    session_id: Option<&str>,
    content_disposition: Option<&str>,
    cache_control: Option<&str>,
    content_security_policy: Option<&str>,
    cors_origin: Option<&str>,
) -> String {
    let mut header = format!(
        "HTTP/1.1 {status}\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\n\
         X-Frame-Options: DENY\r\n\
         Content-Length: {content_length}\r\n\
         Connection: close\r\n"
    );
    if let Some(orig) = cors_origin {
        header.push_str(&format!(
            "Access-Control-Allow-Origin: {orig}\r\n\
             Vary: Origin\r\n\
             Access-Control-Allow-Methods: GET, HEAD, POST, DELETE, OPTIONS\r\n\
             Access-Control-Allow-Headers: Content-Type, Accept, Authorization, Mcp-Session-Id, X-Filename\r\n\
             Access-Control-Expose-Headers: Mcp-Session-Id\r\n"
        ));
    }
    if let Some(ct) = content_type {
        header.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if let Some(sid) = session_id {
        header.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
    }
    if let Some(disp) = content_disposition {
        header.push_str(&format!("Content-Disposition: {disp}\r\n"));
    }
    if let Some(cc) = cache_control {
        header.push_str(&format!("Cache-Control: {cc}\r\n"));
    }
    if let Some(csp) = content_security_policy {
        header.push_str(&format!("Content-Security-Policy: {csp}\r\n"));
    }
    header.push_str("\r\n");
    header
}

#[allow(clippy::too_many_arguments)]
fn write_response_with_cache(
    stream: &mut TcpStream,
    status: &str,
    content_type: Option<&str>,
    body: &[u8],
    session_id: Option<&str>,
    content_disposition: Option<&str>,
    cache_control: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    write_response_with_options(
        stream,
        status,
        content_type,
        body,
        session_id,
        content_disposition,
        cache_control,
        None,
        cors_origin,
    )
}

#[allow(clippy::too_many_arguments)]
fn write_response_with_options(
    stream: &mut TcpStream,
    status: &str,
    content_type: Option<&str>,
    body: &[u8],
    session_id: Option<&str>,
    content_disposition: Option<&str>,
    cache_control: Option<&str>,
    content_security_policy: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let header = build_response_headers(
        status,
        content_type,
        body.len(),
        session_id,
        content_disposition,
        cache_control,
        content_security_policy,
        cors_origin,
    );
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
    write_head_response_with_options(
        stream,
        status,
        content_type,
        content_length,
        None,
        content_disposition,
        None,
        None,
        cors_origin,
    )
}

#[allow(clippy::too_many_arguments)]
fn write_head_response_with_options(
    stream: &mut TcpStream,
    status: &str,
    content_type: Option<&str>,
    content_length: usize,
    session_id: Option<&str>,
    content_disposition: Option<&str>,
    cache_control: Option<&str>,
    content_security_policy: Option<&str>,
    cors_origin: Option<&str>,
) -> Result<(), String> {
    let header = build_response_headers(
        status,
        content_type,
        content_length,
        session_id,
        content_disposition,
        cache_control,
        content_security_policy,
        cors_origin,
    );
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
                lan_host: None,
                auth_token: None,
                local_mcp_url: "http://127.0.0.1:0/mcp".into(),
                lan_mcp_url: None,
            },
            false,
            Arc::new(AtomicBool::new(false)),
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
                lan_host: None,
                auth_token: None,
                local_mcp_url: "http://127.0.0.1:0/mcp".into(),
                lan_mcp_url: None,
            },
            false,
            Arc::new(AtomicBool::new(false)),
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

    fn send_raw_http(state: &Arc<HttpAppState>, raw_req: &str) -> String {
        send_raw_http_from(state, None, raw_req)
    }

    /// Sends `raw_req` over a real loopback socket. `peer_override` substitutes the peer IP the
    /// handler sees, so tests can exercise how the server treats remote LAN clients.
    fn send_raw_http_from(
        state: &Arc<HttpAppState>,
        peer_override: Option<IpAddr>,
        raw_req: &str,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let st = Arc::clone(state);
        let srv_handle = std::thread::spawn(move || {
            let (stream, peer) = listener.accept().unwrap();
            handle_connection(stream, peer_override.unwrap_or(peer.ip()), &st).unwrap();
        });
        let mut client = TcpStream::connect(addr).unwrap();
        client.write_all(raw_req.as_bytes()).unwrap();
        client.flush().unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).unwrap();
        srv_handle.join().unwrap();
        resp
    }

    #[test]
    fn phase2_http_endpoints_serve_assets_theme_css_and_loopback_only_shutdown() {
        use quire_core::archive::export_project_archive;
        use quire_core::model::{AssetStore, LiteraryNode, NodeId, NodeKind, Project, Work};

        let tmp_theme =
            std::env::temp_dir().join(format!("quire-theme-test-{}.css", std::process::id()));
        let _ = fs::remove_file(&tmp_theme);

        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let mut state_raw = HttpAppState::new(
            ServerEndpoints {
                bind_addr: "127.0.0.1:7420".into(),
                port: 7420,
                lan_enabled: false,
                lan_host: None,
                auth_token: None,
                local_mcp_url: "http://127.0.0.1:7420/mcp".into(),
                lan_mcp_url: None,
            },
            false,
            Arc::clone(&shutdown_flag),
        )
        .unwrap();
        state_raw.theme_css_override = Some(tmp_theme.clone());
        let state = Arc::new(state_raw);

        // 1. Missing theme.css -> 204 No Content.
        let no_theme = send_raw_http(
            &state,
            "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(no_theme.starts_with("HTTP/1.1 204 No Content"));

        // 2. Present theme.css -> 200 OK with text/css body.
        fs::write(&tmp_theme, ":root { --q-accent: #123456; }").unwrap();
        let has_theme = send_raw_http(
            &state,
            "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(has_theme.starts_with("HTTP/1.1 200 OK"));
        assert!(has_theme.contains("Content-Type: text/css; charset=utf-8"));
        assert!(has_theme.contains("--q-accent: #123456"));

        // 2b. Loopback POST / DELETE /api/theme.css update and remove theme.css cleanly.
        let new_css = ":root { --q-accent: #abcdef; }\n";
        let post_theme = send_raw_http(
            &state,
            &format!(
                "POST /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/css\r\nContent-Length: {}\r\n\r\n{new_css}",
                new_css.len()
            ),
        );
        assert!(post_theme.starts_with("HTTP/1.1 200 OK"));
        assert!(post_theme.contains("\"custom_theme_css_present\":true"));
        let updated_theme = send_raw_http(
            &state,
            "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(updated_theme.contains("--q-accent: #abcdef"));

        let del_theme = send_raw_http(
            &state,
            "DELETE /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(del_theme.starts_with("HTTP/1.1 200 OK"));
        assert!(del_theme.contains("\"removed\":true"));
        let cleared_theme = send_raw_http(
            &state,
            "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(cleared_theme.starts_with("HTTP/1.1 204 No Content"));

        // 3. Session-scoped GET /api/asset serves imported and custom assets with exact MIME.
        let mut work_assets = AssetStore::default();
        let svg_bytes = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"/>"#;
        work_assets.insert("fig-1", "image/svg+xml", svg_bytes.to_vec());
        let archive = export_project_archive(&Project::from_work(Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: Vec::new(),
                children: Vec::new(),
            }],
            assets: work_assets,
            ..Default::default()
        }))
        .unwrap();
        let (sid, srv) = state.create_session().ok().unwrap();
        {
            let mut guard = srv.lock().unwrap();
            guard.session.load_project_archive(&archive).unwrap();
            guard
                .session
                .add_custom_asset("orn-1", "image/svg+xml", svg_bytes.to_vec())
                .unwrap();
            assert_eq!(guard.session.custom_asset_ids(), vec!["orn-1"]);
        }

        let missing_sid = send_raw_http(
            &state,
            "GET /api/asset?id=fig-1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(missing_sid.starts_with("HTTP/1.1 400 Bad Request"));

        let asset_ok = send_raw_http(
            &state,
            &format!(
                "GET /api/asset?id=fig-1 HTTP/1.1\r\nHost: 127.0.0.1\r\nMcp-Session-Id: {sid}\r\n\r\n"
            ),
        );
        assert!(asset_ok.starts_with("HTTP/1.1 200 OK"));
        assert!(asset_ok.contains("Content-Type: image/svg+xml"));
        assert!(asset_ok.contains("<svg "));

        let custom_ok = send_raw_http(
            &state,
            &format!(
                "GET /api/asset?id=orn-1 HTTP/1.1\r\nHost: 127.0.0.1\r\nMcp-Session-Id: {sid}\r\n\r\n"
            ),
        );
        assert!(custom_ok.starts_with("HTTP/1.1 200 OK"));

        // 4. Loopback POST /api/shutdown triggers shutdown flag.
        assert!(!shutdown_flag.load(Ordering::SeqCst));
        let shut_ok = send_raw_http(
            &state,
            "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\n\r\n",
        );
        assert!(shut_ok.starts_with("HTTP/1.1 200 OK"));
        assert!(shutdown_flag.load(Ordering::SeqCst));

        // 5. LAN mode refuses POST /api/shutdown with 403 and hides host theme path in /api/info.
        let lan_shutdown = Arc::new(AtomicBool::new(false));
        let lan_state = Arc::new(
            HttpAppState::new(
                ServerEndpoints {
                    bind_addr: "0.0.0.0:7420".into(),
                    port: 7420,
                    lan_enabled: true,
                    lan_host: Some("192.168.1.10".into()),
                    auth_token: None,
                    local_mcp_url: "http://127.0.0.1:7420/mcp".into(),
                    lan_mcp_url: Some("http://192.168.1.10:7420/mcp".into()),
                },
                false,
                Arc::clone(&lan_shutdown),
            )
            .unwrap(),
        );
        let lan_deny = send_raw_http(
            &lan_state,
            "POST /api/shutdown HTTP/1.1\r\nHost: 192.168.1.10:7420\r\nContent-Length: 0\r\n\r\n",
        );
        assert!(lan_deny.starts_with("HTTP/1.1 403 Forbidden"));
        assert!(!lan_shutdown.load(Ordering::SeqCst));

        let lan_info = send_raw_http(
            &lan_state,
            "GET /api/info HTTP/1.1\r\nHost: 192.168.1.10:7420\r\n\r\n",
        );
        assert!(lan_info.contains("\"can_shutdown\":false"));
        assert!(lan_info.contains("\"custom_theme_css_path\":null"));
        let lan_theme_post = send_raw_http(
            &lan_state,
            "POST /api/theme.css HTTP/1.1\r\nHost: 192.168.1.10:7420\r\nContent-Length: 4\r\n\r\nbody",
        );
        assert!(lan_theme_post.starts_with("HTTP/1.1 403 Forbidden"));
        let lan_theme_del = send_raw_http(
            &lan_state,
            "DELETE /api/theme.css HTTP/1.1\r\nHost: 192.168.1.10:7420\r\n\r\n",
        );
        assert!(lan_theme_del.starts_with("HTTP/1.1 403 Forbidden"));

        // 5b. Token-protected /api/info returns 401 with auth_required marker so the UI prompts
        //     for the Bearer token instead of silently falling back to Browser WASM mode.
        let auth_state = Arc::new(
            HttpAppState::new(
                ServerEndpoints {
                    bind_addr: "127.0.0.1:7420".into(),
                    port: 7420,
                    lan_enabled: false,
                    lan_host: None,
                    auth_token: Some("bindery-secret".into()),
                    local_mcp_url: "http://127.0.0.1:7420/mcp".into(),
                    lan_mcp_url: None,
                },
                false,
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap(),
        );
        let unauth_info = send_raw_http(
            &auth_state,
            "GET /api/info HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
        );
        assert!(unauth_info.starts_with("HTTP/1.1 401 Unauthorized"));
        assert!(unauth_info.contains("\"auth_required\":true"));
        assert!(unauth_info.contains("\"mode\":\"local_native\""));

        let authed_info = send_raw_http(
            &auth_state,
            "GET /api/info HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nAuthorization: Bearer bindery-secret\r\n\r\n",
        );
        assert!(authed_info.starts_with("HTTP/1.1 200 OK"));
        assert!(authed_info.contains("\"auth_required\":true"));

        // 6. Accept header negotiation helper for GET /.
        assert!(prefers_json_over_html(Some("application/json")));
        assert!(!prefers_json_over_html(Some("text/html,application/json")));
        assert!(!prefers_json_over_html(None));

        let _ = fs::remove_file(&tmp_theme);
    }

    fn test_endpoints(lan_enabled: bool) -> ServerEndpoints {
        if lan_enabled {
            ServerEndpoints {
                bind_addr: "0.0.0.0:7420".into(),
                port: 7420,
                lan_enabled: true,
                lan_host: Some("192.168.1.10".into()),
                auth_token: None,
                local_mcp_url: "http://127.0.0.1:7420/mcp".into(),
                lan_mcp_url: Some("http://192.168.1.10:7420/mcp".into()),
            }
        } else {
            ServerEndpoints {
                bind_addr: "127.0.0.1:7420".into(),
                port: 7420,
                lan_enabled: false,
                lan_host: None,
                auth_token: None,
                local_mcp_url: "http://127.0.0.1:7420/mcp".into(),
                lan_mcp_url: None,
            }
        }
    }

    #[test]
    fn compile_limit_override_is_host_only_in_lan_mode() {
        let remote_peer: IpAddr = "192.168.1.42".parse().unwrap();
        let mapped_loopback: IpAddr = "::ffff:127.0.0.1".parse().unwrap();
        assert!(is_loopback_peer(mapped_loopback));
        assert!(!is_loopback_peer(remote_peer));

        let post_limit = |state: &Arc<HttpAppState>, peer: Option<IpAddr>, host: &str| {
            let (sid, _) = state.create_session().ok().unwrap();
            let body = r#"{"max_pages":1200}"#;
            send_raw_http_from(
                state,
                peer,
                &format!(
                    "POST /api/compile-limit HTTP/1.1\r\nHost: {host}\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                ),
            )
        };
        let get_info = |state: &Arc<HttpAppState>, peer: Option<IpAddr>, host: &str| {
            send_raw_http_from(
                state,
                peer,
                &format!("GET /api/info HTTP/1.1\r\nHost: {host}\r\n\r\n"),
            )
        };

        // (a) Loopback-only server: override allowed.
        let loop_state = Arc::new(
            HttpAppState::new(
                test_endpoints(false),
                false,
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap(),
        );
        let loop_ok = post_limit(&loop_state, None, "127.0.0.1:7420");
        assert!(loop_ok.starts_with("HTTP/1.1 200 OK"), "{loop_ok}");
        assert!(loop_ok.contains("\"max_pages\":1200"));
        let loop_info = get_info(&loop_state, None, "127.0.0.1:7420");
        assert!(loop_info.contains("\"can_override_compile_limit\":true"));

        let lan_state = Arc::new(
            HttpAppState::new(
                test_endpoints(true),
                false,
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap(),
        );

        // (b) --lan server, request from the host machine itself: override allowed.
        let lan_local_ok = post_limit(&lan_state, None, "127.0.0.1:7420");
        assert!(
            lan_local_ok.starts_with("HTTP/1.1 200 OK"),
            "{lan_local_ok}"
        );
        let lan_local_info = get_info(&lan_state, None, "127.0.0.1:7420");
        assert!(lan_local_info.contains("\"lan_enabled\":true"));
        assert!(lan_local_info.contains("\"can_override_compile_limit\":true"));

        // (c) --lan server, request from another LAN device: 403, and /api/info says so.
        let lan_remote = post_limit(&lan_state, Some(remote_peer), "192.168.1.10:7420");
        assert!(
            lan_remote.starts_with("HTTP/1.1 403 Forbidden"),
            "{lan_remote}"
        );
        assert!(
            lan_remote.contains(
                "Compile-limit override is restricted to the host machine in --lan mode."
            )
        );
        let lan_remote_info = get_info(&lan_state, Some(remote_peer), "192.168.1.10:7420");
        assert!(lan_remote_info.contains("\"can_override_compile_limit\":false"));
    }

    #[test]
    fn http_security_hardening_lan_origin_host_rebinding_session_id_and_body_caps() {
        let lan_state = Arc::new(
            HttpAppState::new(
                ServerEndpoints {
                    bind_addr: "0.0.0.0:7420".into(),
                    port: 7420,
                    lan_enabled: true,
                    lan_host: Some("192.168.1.10".into()),
                    auth_token: None,
                    local_mcp_url: "http://127.0.0.1:7420/mcp".into(),
                    lan_mcp_url: Some("http://192.168.1.10:7420/mcp".into()),
                },
                false,
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap(),
        );
        let loop_state = Arc::new(
            HttpAppState::new(
                ServerEndpoints {
                    bind_addr: "127.0.0.1:7420".into(),
                    port: 7420,
                    lan_enabled: false,
                    lan_host: None,
                    auth_token: None,
                    local_mcp_url: "http://127.0.0.1:7420/mcp".into(),
                    lan_mcp_url: None,
                },
                false,
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap(),
        );

        // P1-2: Cross-origin website requests in --lan mode must be rejected with 403 and NO ACAO header.
        for bad_origin in [
            "https://evil.example",
            "http://evil.example:7420",
            "null",
            "file://",
            "chrome-extension://abcdef",
            "http://localhost:3000",
            "http://[::1].evil.example:7420",
        ] {
            let resp = send_raw_http(
                &lan_state,
                &format!(
                    "OPTIONS /mcp HTTP/1.1\r\nHost: 192.168.1.10:7420\r\nOrigin: {bad_origin}\r\n\r\n"
                ),
            );
            assert!(
                resp.starts_with("HTTP/1.1 403 Forbidden"),
                "expected 403 for Origin={bad_origin}, got: {resp}"
            );
            assert!(!resp.contains("Access-Control-Allow-Origin"));
        }

        // Legitimate same-origin LAN & loopback-same-port origins pass with exact ACAO echo.
        let lan_ok = send_raw_http(
            &lan_state,
            "OPTIONS /mcp HTTP/1.1\r\nHost: 192.168.1.10:7420\r\nOrigin: http://192.168.1.10:7420\r\n\r\n",
        );
        assert!(lan_ok.starts_with("HTTP/1.1 204 No Content"));
        assert!(lan_ok.contains("Access-Control-Allow-Origin: http://192.168.1.10:7420"));

        // Requests without Origin must NEVER receive Access-Control-Allow-Origin: * and must include security headers.
        let health = send_raw_http(
            &loop_state,
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
        );
        assert!(health.starts_with("HTTP/1.1 200 OK"));
        assert!(!health.contains("Access-Control-Allow-Origin"));
        assert!(health.contains("X-Content-Type-Options: nosniff"));
        assert!(health.contains("X-Frame-Options: DENY"));
        assert!(health.contains("Referrer-Policy: no-referrer"));

        // DNS rebinding via non-loopback Host header on loopback server -> 403.
        let rebind = send_raw_http(
            &loop_state,
            "GET /api/info HTTP/1.1\r\nHost: evil.example:7420\r\n\r\n",
        );
        assert!(rebind.starts_with("HTTP/1.1 403 Forbidden"));

        // Invalid Mcp-Session-Id containing control/non-token chars -> 400 and not echoed.
        let bad_sid = send_raw_http(
            &loop_state,
            "DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: bad sid!\r\n\r\n",
        );
        assert!(bad_sid.starts_with("HTTP/1.1 400 Bad Request"));
        assert!(!bad_sid.contains("Mcp-Session-Id:"));

        // P2-9: Huge Content-Length on GET /health or POST /health is rejected immediately without reading body.
        let huge_health_post = send_raw_http(
            &loop_state,
            "POST /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 134217728\r\n\r\n",
        );
        assert!(huge_health_post.starts_with("HTTP/1.1 404 Not Found"));

        let huge_health_get = send_raw_http(
            &loop_state,
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 134217728\r\n\r\n",
        );
        assert!(huge_health_get.starts_with("HTTP/1.1 413 Payload Too Large"));

        // P2-10: Oversized POST /mcp (>16 MiB) is rejected upfront with 413 guiding to /api/upload.
        let huge_mcp = send_raw_http(
            &loop_state,
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 20000000\r\n\r\n",
        );
        assert!(huge_mcp.starts_with("HTTP/1.1 413 Payload Too Large"));
        assert!(huge_mcp.contains("/api/upload"));

        // Wave 0 hardening: missing/duplicate Host on HTTP/1.1 -> 400; duplicate Content-Length -> 400.
        let missing_host = send_raw_http(&loop_state, "GET /api/info HTTP/1.1\r\n\r\n");
        assert!(
            missing_host.starts_with("HTTP/1.1 400 Bad Request"),
            "missing Host must be rejected: {missing_host}"
        );
        let dup_host = send_raw_http(
            &loop_state,
            "GET /api/info HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nHost: 127.0.0.1:7420\r\n\r\n",
        );
        assert!(
            dup_host.starts_with("HTTP/1.1 400 Bad Request"),
            "duplicate Host must be rejected: {dup_host}"
        );
        let dup_cl = send_raw_http(
            &loop_state,
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n{}",
        );
        assert!(
            dup_cl.starts_with("HTTP/1.1 400 Bad Request"),
            "duplicate Content-Length must be rejected: {dup_cl}"
        );

        // Wave 0 hardening: /api/files and /api/asset serve SVG with sandboxed CSP to block same-origin XSS.
        let (tok, _) = loop_state
            .files
            .put(
                "preview.svg",
                "image/svg+xml",
                b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>",
            )
            .unwrap();
        let svg_file = send_raw_http(
            &loop_state,
            &format!("GET /api/files/{tok} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n"),
        );
        assert!(svg_file.starts_with("HTTP/1.1 200 OK"), "{svg_file}");
        assert!(
            svg_file.contains("Content-Security-Policy: default-src 'none';"),
            "missing sandboxed CSP on /api/files: {svg_file}"
        );
        assert!(svg_file.contains("sandbox"));
    }

    #[test]
    fn impose_preview_endpoint_returns_geometry_and_summary() {
        let state = Arc::new(
            HttpAppState::new(
                ServerEndpoints {
                    bind_addr: "127.0.0.1:7420".into(),
                    port: 7420,
                    lan_enabled: false,
                    lan_host: None,
                    auth_token: None,
                    local_mcp_url: "http://127.0.0.1:7420/mcp".into(),
                    lan_mcp_url: None,
                },
                false,
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap(),
        );
        let body = serde_json::json!({
            "spec": quire_core::impose::ImpositionSpec::default(),
            "query": {
                "is_back": false,
                "sheet_in_sig": 0,
                "logical_pages": 32,
                "source_page_w_mm": 127.0,
                "source_page_h_mm": 203.2,
                "upright_source": true,
                "caliper_mm": 0.1
            }
        })
        .to_string();
        let resp = send_raw_http(
            &state,
            &format!(
                "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        let json_body = resp.split("\r\n\r\n").nth(1).unwrap_or("");
        let parsed: serde_json::Value = serde_json::from_str(json_body).unwrap();
        assert_eq!(
            parsed["sheet"]["cells"].as_array().map(|a| a.len()),
            Some(2)
        );
        assert_eq!(parsed["summary"]["pages_per_sheet"], 4);
        assert!(parsed["plan"]["total_sheets"].as_u64().unwrap_or(0) >= 8);

        // Negative sheet dimensions and extreme logical_pages must return 400 Bad Request cleanly.
        let bad_spec = quire_core::impose::ImpositionSpec {
            sheet_width_mm: -1.0,
            trim_marks: true,
            ..Default::default()
        };
        let bad_dim_body = serde_json::json!({ "spec": bad_spec, "query": {} }).to_string();
        let bad_dim_resp = send_raw_http(
            &state,
            &format!(
                "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{bad_dim_body}",
                bad_dim_body.len()
            ),
        );
        assert!(
            bad_dim_resp.starts_with("HTTP/1.1 400 Bad Request"),
            "{bad_dim_resp}"
        );

        let huge_pages_body = serde_json::json!({
            "spec": quire_core::impose::ImpositionSpec::default(),
            "query": { "logical_pages": 2_000_000_000usize }
        })
        .to_string();
        let huge_resp = send_raw_http(
            &state,
            &format!(
                "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{huge_pages_body}",
                huge_pages_body.len()
            ),
        );
        assert!(
            huge_resp.starts_with("HTTP/1.1 400 Bad Request"),
            "{huge_resp}"
        );
    }
}
