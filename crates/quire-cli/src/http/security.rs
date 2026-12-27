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
        // An ornament proposal can include the full reviewed ID list from list_local_assets, and
        // a reviewed edit can list every change it leaves out.
        // Keep them within the existing JSON envelope; no artwork bytes travel on these routes.
        ("POST", "/mcp" | "/api/ornament-name" | "/api/replace-text" | "/api/smart-typography") => {
            required(MAX_MCP_BODY_BYTES)
        }
        ("POST", "/api/theme.css") => required(MAX_CUSTOM_THEME_CSS_BYTES),
        ("POST", "/api/impose/preview" | "/api/initial-letters") => required(16 * 1024),
        (
            "POST",
            "/api/font-name" | "/api/split-paragraph" | "/api/join-paragraph" | "/api/move-figure",
        ) => required(4 * 1024),
        // A scope may list every node of the largest book.
        ("POST", "/api/chapter-breaks" | "/api/set-nodes-excluded") => required(256 * 1024),
        ("POST", "/api/review-words" | "/api/word-occurrences" | "/api/list-accepted-words") => {
            required(512 * 1024)
        }
        // Holds up to MAX_ACCEPTED_WORDS (10,000) * MAX_ACCEPTED_WORD_BYTES (128) with worst-case JSON escaping.
        ("POST" | "DELETE", "/api/accepted-words")
        | ("POST", "/api/accept-words" | "/api/remove-accepted-words") => required(4 * 1024 * 1024),
        // Accepts raw .zip/.oxt dictionary packs (<= 16 MiB) or base64 JSON .aff+.dic pairs (up to 8+16 MiB raw).
        ("POST", "/api/dictionaries") => required(34 * 1024 * 1024),
        // 5,000 split points of about 50 bytes each.
        ("POST", "/api/split-at") => required(512 * 1024),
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

pub(super) fn validate_host_header(host_header: &str, endpoints: &ServerEndpoints) -> HostCheck {
    let Some((host, port)) = parse_host_and_port(host_header) else {
        return HostCheck::Invalid;
    };
    if endpoints.port != 0 && port.unwrap_or(80) != endpoints.port {
        return HostCheck::Forbidden;
    }
    if !is_loopback_host(host) {
        return HostCheck::Forbidden;
    }
    HostCheck::Ok
}

pub(super) fn is_allowed_origin(origin: &str, endpoints: &ServerEndpoints) -> bool {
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
    is_loopback_host(orig_host)
}

/// Validates Fetch Metadata `Sec-Fetch-Site` on `/api/*` and `/mcp` routes so cross-site or
/// same-site no-CORS requests (such as `<link rel="stylesheet">` loading `/api/theme.css`
/// without an `Origin` header) are rejected.
pub(super) fn is_allowed_sec_fetch_site(val: &str) -> bool {
    val.eq_ignore_ascii_case("same-origin") || val.eq_ignore_ascii_case("none")
}
