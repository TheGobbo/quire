mod parser;
mod responses;
mod router;
mod security;
mod session_table;
#[cfg(test)]
mod tests;

use std::io::Read;
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream, UdpSocket};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use quire_core::model::QUIRE_VERSION;

use crate::embedded_ui;
use crate::host::HostServices;

use self::responses::{ResponseOptions, write_plain};
use self::router::handle_connection;
use self::session_table::HttpAppState;

pub struct HttpServerOptions {
    pub host: String,
    pub port: u16,
    pub verbose: bool,
    pub auth_token: Option<String>,
    pub open_browser: bool,
    pub fallback_port_on_busy: bool,
}

#[derive(Clone)]
pub(super) struct ServerEndpoints {
    pub bind_addr: String,
    pub port: u16,
    pub lan_enabled: bool,
    pub lan_host: Option<String>,
    pub auth_token: Option<String>,
    pub local_mcp_url: String,
    pub lan_mcp_url: Option<String>,
}

fn dispatch_accepted_connection(mut stream: TcpStream, peer_ip: IpAddr, state: &Arc<HttpAppState>) {
    let Some(guard) = state.try_acquire_conn(peer_ip) else {
        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
        let _ = write_plain(
            &mut stream,
            "503 Service Unavailable",
            b"Too many concurrent connections",
            ResponseOptions::default(),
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
        let _ = handle_connection(stream, peer_ip, &st);
    });
}

/// Runs Quire's zero-bloat sync local HTTP + Streamable HTTP MCP + embedded Studio UI server
/// (`GET /`, `POST /mcp`, `POST /api/upload`, `GET /api/files/<token>`, `GET /api/asset`,
/// `GET /api/theme.css`, `POST /api/shutdown`), with strict per-client isolated MCP sessions,
/// shared host services, bounded request/storage limits, and loopback Origin validation.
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
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }
        };
        let _ = stream.set_nonblocking(false);
        dispatch_accepted_connection(stream, peer.ip(), &state);
    }

    // Drain in-flight HTTP requests briefly and remove temporary files cleanly before exiting.
    let drain_deadline = Instant::now() + Duration::from_secs(2);
    while state.total_active_conns() > 0 && Instant::now() < drain_deadline {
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

fn format_ip_host(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    }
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
