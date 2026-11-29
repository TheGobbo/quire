use std::io::Write;
use std::net::TcpStream;

use serde_json::json;

use quire_core::error::SessionError;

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
    let se = err.to_structured();
    write_json(
        stream,
        "400 Bad Request",
        &json!({ "error": se.message, "code": se.code, "causes": se.causes }),
        session_id,
        cors_origin,
    )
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

fn build_response_headers(
    status: &str,
    content_length: usize,
    opts: ResponseOptions<'_>,
) -> String {
    let mut header = format!(
        "HTTP/1.1 {status}\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\n\
         X-Frame-Options: DENY\r\n\
         Content-Length: {content_length}\r\n\
         Connection: close\r\n"
    );
    if let Some(orig) = opts.cors_origin {
        header.push_str(&format!(
            "Access-Control-Allow-Origin: {orig}\r\n\
             Vary: Origin\r\n\
             Access-Control-Allow-Methods: GET, HEAD, POST, DELETE, OPTIONS\r\n\
             Access-Control-Allow-Headers: Content-Type, Accept, Authorization, Mcp-Session-Id, X-Filename\r\n\
             Access-Control-Expose-Headers: Mcp-Session-Id\r\n"
        ));
    }
    if let Some(ct) = opts.content_type {
        header.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if let Some(sid) = opts.session_id {
        header.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
    }
    if let Some(disp) = opts.content_disposition {
        header.push_str(&format!("Content-Disposition: {disp}\r\n"));
    }
    if let Some(cc) = opts.cache_control {
        header.push_str(&format!("Cache-Control: {cc}\r\n"));
    }
    if let Some(csp) = opts.content_security_policy {
        header.push_str(&format!("Content-Security-Policy: {csp}\r\n"));
    }
    header.push_str("\r\n");
    header
}
