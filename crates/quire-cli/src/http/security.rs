use std::net::IpAddr;

use crate::assets::MAX_CUSTOM_THEME_CSS_BYTES;
use crate::files::MAX_FILE_BYTES;

use super::ServerEndpoints;

/// Sandboxed CSP applied to user-supplied/uploaded assets & download files so inline SVGs cannot
/// execute scripts or access the local Studio/MCP origin.
pub(super) const SANDBOXED_ASSET_CSP: &str =
    "default-src 'none'; img-src data:; style-src 'unsafe-inline'; sandbox";

/// Baseline CSP for embedded Studio HTML mirroring `web/public/_headers` (also inherited by any
/// `blob:` URLs created by the Studio UI, blocking inline scripts in SVG blobs).
/// `connect-src` allows the public site (`homepage` in the workspace `Cargo.toml`) so the native
/// Studio can fetch its `/release.json` on an explicit update check.
pub(super) const STUDIO_HTML_CSP: &str = concat!(
    "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' ",
    env!("CARGO_PKG_HOMEPAGE"),
    "; worker-src 'self' blob:; frame-ancestors 'none'; base-uri 'self'; form-action 'self'"
);

/// Maximum JSON-RPC request body size accepted by `POST /mcp` (16 MiB). Large binaries belong on
/// `POST /api/upload`, which accepts up to `MAX_FILE_BYTES`.
pub(super) const MAX_MCP_BODY_BYTES: usize = 16 * 1024 * 1024;

pub(super) enum HostCheck {
    Ok,
    Invalid,
    Forbidden,
}

/// True when the TCP peer is this machine (127.0.0.0/8, `::1`, or IPv4-mapped loopback on a
/// dual-stack socket). Based on the socket peer address, never on client-supplied headers.
pub(super) fn is_loopback_peer(peer_ip: IpAddr) -> bool {
    peer_ip.to_canonical().is_loopback()
}

pub(super) struct RouteBodyPolicy {
    pub max_bytes: usize,
    pub require_content_length: bool,
}

/// Returns the accepted request body policy for a given `(method, path)` pair before
/// allocating or reading any request bytes.
pub(super) fn body_policy_for_route(method: &str, path: &str) -> RouteBodyPolicy {
    let required = |max_bytes| RouteBodyPolicy {
        max_bytes,
        require_content_length: true,
    };
    match (method, path) {
        ("POST", "/api/upload") => required(MAX_FILE_BYTES),
        ("POST", "/mcp") => required(MAX_MCP_BODY_BYTES),
        ("POST", "/api/theme.css") => required(MAX_CUSTOM_THEME_CSS_BYTES),
        ("POST", "/api/memory-profile") => required(4 * 1024),
        ("POST", "/api/compile-limit") => required(4 * 1024),
        ("POST", "/api/test-print") => required(4 * 1024),
        ("POST", "/api/impose/preview") => required(16 * 1024),
        ("POST", "/api/structure/toggle-exclude") => required(4 * 1024),
        ("POST", "/api/shutdown") | ("POST", "/api/close") => RouteBodyPolicy {
            max_bytes: 1024,
            require_content_length: false,
        },
        _ => RouteBodyPolicy {
            max_bytes: 0,
            require_content_length: false,
        },
    }
}

/// Constant-time Bearer token check (case-insensitive scheme per RFC 7235).
pub(super) fn check_bearer_auth(auth_header: Option<&str>, expected: &str) -> bool {
    let provided = auth_header.and_then(|h| {
        let (scheme, tok) = h.split_once(' ')?;
        scheme.eq_ignore_ascii_case("bearer").then_some(tok.trim())
    });
    provided.is_some_and(|tok| ct_eq(tok.as_bytes(), expected.as_bytes()))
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

pub(super) fn is_valid_session_id(sid: &str) -> bool {
    !sid.is_empty()
        && sid.len() <= 128
        && sid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub(super) fn is_safe_host_header(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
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
    if host.starts_with('[') {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    if lower.starts_with('.') {
        return false;
    }
    !lower.contains('.')
        || lower.ends_with(".local")
        || lower.ends_with(".lan")
        || lower.ends_with(".home.arpa")
}

pub(super) fn validate_host_header(host_header: &str, endpoints: &ServerEndpoints) -> HostCheck {
    let Some((host, port)) = parse_host_and_port(host_header) else {
        return HostCheck::Invalid;
    };
    if endpoints.port != 0 && port.unwrap_or(80) != endpoints.port {
        return HostCheck::Forbidden;
    }
    if !endpoints.lan_enabled {
        if !is_loopback_host(host) {
            return HostCheck::Forbidden;
        }
    } else if !is_local_network_host(host)
        && !endpoints
            .lan_host
            .as_deref()
            .is_some_and(|lan_h| host.eq_ignore_ascii_case(lan_h))
    {
        return HostCheck::Forbidden;
    }
    HostCheck::Ok
}

pub(super) fn is_allowed_origin(
    origin: &str,
    host_header: Option<&str>,
    endpoints: &ServerEndpoints,
) -> bool {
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
