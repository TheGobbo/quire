mod parser;
mod responses;
mod router;
mod security;
mod session_table;
#[cfg(test)]
mod tests;

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use quire_core::model::QUIRE_VERSION;

use crate::embedded_ui;
use crate::host::HostServices;

use self::responses::write_json;
use self::router::handle_connection;
use self::session_table::HttpAppState;

pub struct HttpServerOptions {
    pub host: String,
    pub port: u16,
    pub verbose: bool,
    pub open_browser: bool,
    pub fallback_port_on_busy: bool,
}

#[derive(Clone)]
pub(super) struct ServerEndpoints {
    pub bind_addr: String,
    pub port: u16,
    pub local_mcp_url: String,
}

/// Validates that `host` resolves strictly to canonical loopback (`127.0.0.1` or `::1`) without
/// DNS lookups, matching the `Host` / `Origin` request guards so `quire serve` never binds an
/// address that requests cannot reach.
pub(super) fn validate_loopback_bind_host(host: &str, port: u16) -> Result<IpAddr, String> {
    let trimmed = host.trim();
    if trimmed.eq_ignore_ascii_case("localhost") {
        return Ok(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    let bare = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    if let Ok(ip) = bare.parse::<IpAddr>() {
        let canonical = ip.to_canonical();
        if matches!(
            canonical,
            IpAddr::V4(Ipv4Addr::LOCALHOST) | IpAddr::V6(Ipv6Addr::LOCALHOST)
        ) {
            return Ok(canonical);
        }
    }
    let hint_port = if port == 0 { 7420 } else { port };
    Err(format!(
        "refusing to bind non-loopback address '{host}'; Quire only binds loopback (127.0.0.1 or ::1). For remote access, forward the port with `ssh -L {hint_port}:127.0.0.1:{hint_port} user@host` or `adb reverse tcp:{hint_port} tcp:{hint_port}`."
    ))
}

pub(super) fn format_loopback_base_url(addr: SocketAddr) -> String {
    match addr.ip() {
        IpAddr::V4(v4) => format!("http://{v4}:{}", addr.port()),
        IpAddr::V6(v6) => format!("http://[{v6}]:{}", addr.port()),
    }
}

fn dispatch_accepted_connection(mut stream: TcpStream, state: &Arc<HttpAppState>) {
    let Some(guard) = state.try_acquire_conn() else {
        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
        let _ = write_json(
            &mut stream,
            "503 Service Unavailable",
            &serde_json::json!({ "error": "too many concurrent connections", "code": "server_busy" }),
            None,
            None,
        );
        let _ = stream.shutdown(Shutdown::Write);
        let _ = stream.set_nonblocking(true);
        let mut drain = [0u8; 1024];
        let _ = stream.read(&mut drain);
        return;
    };
    let st = Arc::clone(state);
    let _ = std::thread::Builder::new().spawn(move || {
        let _guard = guard;
        let _ = handle_connection(stream, &st);
    });
}

/// Runs Quire's sync loopback-only HTTP + Streamable HTTP MCP + embedded Studio UI server
/// (`GET /`, `POST /mcp`, `POST /api/upload`, `GET /api/files/<token>`, `GET /api/asset`,
/// `GET /api/theme.css`, `POST /api/shutdown`), with strict per-client isolated MCP sessions,
/// shared host services, bounded request/storage limits, and loopback Host/Origin validation.
pub fn run_http_server(opts: HttpServerOptions) -> Result<(), String> {
    let bind_ip = validate_loopback_bind_host(&opts.host, opts.port)?;
    let bind_addr = SocketAddr::new(bind_ip, opts.port);
    let listener = match TcpListener::bind(bind_addr) {
        Ok(l) => l,
        Err(e)
            if e.kind() == std::io::ErrorKind::AddrInUse
                && opts.fallback_port_on_busy
                && opts.port != 0 =>
        {
            let fallback_addr = SocketAddr::new(bind_ip, 0);
            eprintln!(
                "Port {} is already in use; selecting an available local port...",
                opts.port
            );
            TcpListener::bind(fallback_addr).map_err(|fe| format!("bind {fallback_addr}: {fe}"))?
        }
        Err(e) => return Err(format!("bind {bind_addr}: {e}")),
    };
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;
    let actual_port = local_addr.port();

    let local_ui_url = format_loopback_base_url(local_addr);
    let local_mcp_url = format!("{local_ui_url}/mcp");
    let ssh_target = match local_addr.ip() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    };

    eprintln!("Quire v{QUIRE_VERSION} HTTP + MCP server listening on {local_ui_url}");
    if embedded_ui::has_ui() {
        eprintln!("  Studio UI:  {local_ui_url}");
    }
    eprintln!("  Local MCP:  {local_mcp_url}");
    eprintln!(
        "  (Loopback only. Remote device: ssh -L {actual_port}:{ssh_target}:{actual_port} user@host or adb reverse tcp:{actual_port} tcp:{actual_port})"
    );
    eprintln!("  Add to Codex:       codex mcp add quire --url {local_mcp_url}");
    eprintln!("  Full client snippets: quire mcp-config --port {actual_port}");

    let shutdown = Arc::new(AtomicBool::new(false));
    let endpoints = ServerEndpoints {
        bind_addr: local_addr.to_string(),
        port: actual_port,
        local_mcp_url,
    };
    let host = Arc::new(HostServices::from_env());
    let state = Arc::new(HttpAppState::new(
        endpoints,
        opts.verbose,
        Arc::clone(&shutdown),
        host,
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
        let (stream, peer) = match listener.accept() {
            Ok(accepted) => accepted,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }
        };
        if !peer.ip().to_canonical().is_loopback() {
            continue;
        }
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_nodelay(true);
        dispatch_accepted_connection(stream, &state);
    }

    // Drain in-flight HTTP requests briefly and remove temporary files cleanly before exiting.
    let drain_deadline = Instant::now() + Duration::from_secs(2);
    while state.total_active_conns() > 0 && Instant::now() < drain_deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    state.host.abandon_font_quarantine_on_shutdown();
    state.files.cleanup();
    Ok(())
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
